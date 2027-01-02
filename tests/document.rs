use serde_json::json;
use stem::{
    core::{CellRef, RangeRef},
    document::Document,
    printing::{self, What},
    search,
};

fn cell(a1: &str) -> CellRef {
    CellRef::parse(a1).unwrap()
}

fn range(a1: &str) -> RangeRef {
    RangeRef::parse(a1).unwrap()
}

#[test]
fn what_is_written_survives_saving_and_opening() {
    let path = std::env::temp_dir().join(format!("stem-prueba-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Prueba".into());
    assert!(!doc.is_dirty());
    doc.enter(0, cell("A1"), "12", false, false).unwrap();
    doc.enter(0, cell("A2"), "=A1*2", false, false).unwrap();
    doc.enter(0, cell("A3"), "camión", false, false).unwrap();
    assert!(doc.is_dirty());
    doc.save(&path).unwrap();
    assert!(!doc.is_dirty());
    let back = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(!back.is_dirty() && back.losses().is_empty());
    assert_eq!(back.sheet().value(cell("A2")).as_f64(), Some(24.0));
    assert_eq!(back.edit_text(cell("A2")), "=A1*2");
    assert_eq!(back.edit_text(cell("A3")), "camión");
}

#[test]
fn a_table_can_be_filtered_and_cleared() {
    let mut doc = Document::blank("Prueba".into());
    for (c, text) in [("A1", "Fruta"), ("B1", "Kilos"), ("A2", "Pera"), ("B2", "3"), ("A3", "Uva"), ("B3", "5")] {
        doc.enter(0, cell(c), text, false, false).unwrap();
    }
    doc.run("insert.table", serde_json::json!({"range": "A1:B3"})).unwrap();
    let choices = doc.filter_choices(cell("A1")).unwrap();
    assert_eq!(choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Pera", "Uva"]);
    let picked: Vec<_> = choices.iter().map(|c| (c, c.label == "Uva")).collect();
    let params = stem::engine::cmd::data::filter_choices_params("A", &picked);
    doc.filter(cell("A1"), params).unwrap();
    assert!(doc.sheet().is_row_hidden(1) && !doc.sheet().is_row_hidden(2));
    doc.filter(cell("A1"), serde_json::json!({"column": "A", "clear": true})).unwrap();
    assert!(!doc.sheet().is_row_hidden(1));
}

#[test]
fn old_formats_ask_for_another_file() {
    let doc = Document::from_bytes("notas.ods".as_ref(), b"", None);
    assert!(doc.is_err());
    let doc = Document::from_bytes("notas.csv".as_ref(), b"a;b\n1;2\n", None).unwrap();
    assert!(!doc.import_only());
}

/// Las páginas de un PDF.
fn pages(doc: &Document, what: What) -> usize {
    let pdf = doc.to_print(what).pdf().unwrap();
    assert!(pdf.bytes.starts_with(b"%PDF") && !pdf.cut);
    let text = String::from_utf8_lossy(&pdf.bytes).replace("/Type /Pages", "");
    text.matches("/Type /Page").count()
}

#[test]
fn a_sheet_some_cells_or_the_whole_workbook_become_a_pdf() {
    let mut doc = Document::blank("Prueba".into());
    for row in 1..=100 {
        doc.enter(0, cell(&format!("A{row}")), "Hola", false, false).unwrap();
    }
    doc.run("home.insertSheet", serde_json::json!({})).unwrap();
    doc.enter(1, cell("A1"), "Adiós", false, false).unwrap();
    assert_eq!(pages(&doc, What::Sheet), 1);
    assert_eq!(pages(&doc, What::Workbook), 4);
    doc.run("sheet.activate", serde_json::json!({"sheet": 0})).unwrap();
    assert_eq!(pages(&doc, What::Sheet), 3);
    assert_eq!(pages(&doc, What::Cells(vec![range("A1:B3"), range("A9")])), 2);
    assert!(doc.to_print(What::Chart("No está".into())).pdf().is_err());
}

#[test]
fn the_page_of_a_sheet_is_changed_at_once_and_kept_in_its_file() {
    use stem::model::{Orientation, PrintSettings};
    let mut doc = Document::blank("Prueba".into());
    let paper = printing::usual_paper();
    assert_eq!(doc.sheet().print.paper, paper);
    assert!(!doc.is_dirty());
    let before = doc.sheet().print.clone();
    assert_eq!(printing::changes(&before, &before, false), None);
    let after = PrintSettings {
        orientation: Orientation::Landscape,
        paper: "A3".into(),
        margins: [0.5, 0.6, 0.7, 0.8, 0.3, 0.3],
        fit_to: Some((1, 0)),
        print_area: Some(range("A1:F40")),
        title_rows: Some((0, 1)),
        title_cols: Some((0, 0)),
        header: printing::header("", &["Informe".into(), String::new(), "A & B".into()]),
        footer: "&CHola".into(),
        ..before.clone()
    };
    doc.run("pageLayout.pageSetup", printing::changes(&before, &after, false).unwrap()).unwrap();
    assert_eq!(doc.sheet().print, after);
    // Una hoja nueva va en el papel de la de al lado.
    doc.run("home.insertSheet", serde_json::json!({})).unwrap();
    assert_eq!(doc.sheet().print.paper, "A3");
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert_eq!(doc.wb().sheets.len(), 1);

    let path = std::env::temp_dir().join(format!("stem-pagina-{}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let again = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(again.sheet().print, after);

    doc.run("pageLayout.pageSetup", printing::changes(&after, &before, false).unwrap()).unwrap();
    assert_eq!(doc.sheet().print, before);
}

/// Un libro con «Hola mundo» en A1, con la segunda palabra en negrita y rojo.
fn rich_book(path: &std::path::Path) {
    let mut doc = Document::blank("Prueba".into());
    doc.enter(0, cell("A1"), "Hola mundo", false, false).unwrap();
    let wb = std::sync::Arc::make_mut(&mut doc.session.active_mut().unwrap().wb);
    let red = stem::model::Font { bold: true, color: stem::model::Color::Rgb(0xFF0000), ..Default::default() };
    let runs = [(5, None), (5, Some(red))].map(|(len, font)| stem::model::TextRun { len, font, source: None });
    let sheet = wb.sheet_mut(0).unwrap();
    let mut c = sheet.cell(cell("A1")).unwrap().clone();
    c.rich = stem::model::RichText::new("Hola mundo".into(), runs.into()).map(std::sync::Arc::new);
    sheet.set_cell(cell("A1"), c);
    doc.save(path).unwrap();
}

fn parts(doc: &Document) -> Vec<(String, bool)> {
    let Some(rich) = doc.sheet().cell(cell("A1")).and_then(|c| c.rich_text()) else { return Vec::new() };
    rich.spans().into_iter().map(|(t, run)| (t.to_string(), run.font.as_ref().is_some_and(|f| f.bold))).collect()
}

#[test]
fn correcting_a_text_keeps_the_format_of_its_parts() {
    let path = std::env::temp_dir().join(format!("stem-formatos-{}.xlsx", std::process::id()));
    rich_book(&path);
    let mut doc = Document::open(&path, None).unwrap();
    doc.enter(0, cell("A1"), "Hola, mundo", false, true).unwrap();
    doc.save(&path).unwrap();
    let mut back = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(parts(&back), [("Hola, ".to_string(), false), ("mundo".to_string(), true)]);
    // Escribir encima lo sustituye entero.
    back.enter(0, cell("A1"), "Hola, mundos", false, false).unwrap();
    assert!(parts(&back).is_empty());
}

#[test]
fn another_version_is_compared_and_restored() {
    let dir = std::env::temp_dir().join(format!("stem-compare-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("antes.xlsx");
    let mut doc = Document::blank("a".into());
    doc.enter(0, CellRef::parse("B4").unwrap(), "120", false, false).unwrap();
    doc.save(&path).unwrap();
    doc.enter(0, CellRef::parse("B4").unwrap(), "135", false, false).unwrap();
    let version = Document::read_version(&path, None).unwrap();
    doc.compare_with("antes.xlsx".into(), version);
    let found = doc.run("review.revisions", serde_json::json!({})).unwrap();
    assert_eq!(found["changes"][0]["range"], "B4");
    let left = doc.run("review.accept", serde_json::json!({"index": 0})).unwrap();
    assert_eq!(left["left"], 0);
    assert_eq!(doc.edit_text(CellRef::parse("B4").unwrap()), "120");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// El motor busca en lo que se ve y sustituye en lo guardado: podía cambiar lo que no enseñaba.
#[test]
fn only_what_is_listed_is_replaced() {
    let at = |a: &str| CellRef::parse(a).unwrap();
    let mut doc = Document::blank("a".into());
    for (cell, text) in [("A1", "1290"), ("A2", "=A1+1"), ("A3", "Piso 1"), ("A4", "46001"), ("A5", "Resto")] {
        doc.enter(0, at(cell), text, false, false).unwrap();
    }
    doc.select(&[stem::core::RangeRef::parse("A4").unwrap()], at("A4"));
    doc.run("home.numberFormat", serde_json::json!({"code": "yyyy"})).unwrap();
    let query = search::Query { text: "1".into(), replacing: true, ..Default::default() };
    let found = search::find(doc.wb(), &query);
    let before: Vec<String> = (1..=5).map(|r| doc.edit_text(at(&format!("A{r}")))).collect();
    let listed: Vec<u32> = found.iter().map(|f| f.cell.row).collect();
    let steps = doc.state().undo.len();
    let done = search::replace(&mut doc, &query, &found, "2");
    assert_eq!(done.changed + done.left, found.len());
    assert_eq!(doc.state().undo.len(), steps + 1, "es un solo paso");
    for row in 0..5u32 {
        let now = doc.edit_text(at(&format!("A{}", row + 1)));
        assert_eq!(now != before[row as usize], listed.contains(&row), "A{}: {} -> {now}", row + 1, before[row as usize]);
    }
    assert_eq!(doc.edit_text(at("A1")), "2290");
    assert_eq!(doc.edit_text(at("A2")), "=A2+2");
    assert!(listed.contains(&2) && !listed.contains(&4));
}

/// Todas las celdas a la vez acaban como una por una, también con su formato; la fórmula que no se
/// puede leer se queda como estaba.
#[test]
fn replacing_in_many_cells_is_as_one_by_one() {
    let at = |a: &str| CellRef::parse(a).unwrap();
    let book = || {
        let mut doc = Document::blank("a".into());
        for (cell, text) in [("A1", "x1"), ("A2", "=SUM(C1:C2)+1"), ("A3", "1 x"), ("A4", "x15%"), ("A5", "x1/2/2024"), ("B1", "x"), ("B2", "=\"x\"&1"), ("C1", "5"), ("C2", "x7")] {
            doc.enter(0, at(cell), text, false, false).unwrap();
        }
        doc.run("home.numberFormat", serde_json::json!({"range": "C2", "code": "0.00"})).unwrap();
        doc
    };
    for (what, with) in [("x", ""), ("x", "3"), ("1", "1)"), ("x", "$")] {
        let query = search::Query { text: what.into(), replacing: true, ..Default::default() };
        let (mut all, mut each) = (book(), book());
        let found = search::find(all.wb(), &query);
        let steps = all.state().undo.len();
        let done = search::replace(&mut all, &query, &found, with);
        let mut one_by_one = search::Replaced::default();
        for f in &found {
            let one = search::replace(&mut each, &query, std::slice::from_ref(f), with);
            one_by_one.changed += one.changed;
            one_by_one.left += one.left;
            one_by_one.reason = one_by_one.reason.or(one.reason);
        }
        assert_eq!(done, one_by_one, "{what} por {with}");
        assert_eq!(all.state().undo.len(), steps + 1);
        let cells = |doc: &Document| {
            let sheet = doc.sheet();
            sheet.cells.iter().map(|(c, cell)| (c, doc.edit_text(c), cell.value.clone(), doc.wb().styles.get(cell.style).num_fmt.clone())).collect::<Vec<_>>()
        };
        assert_eq!(cells(&all), cells(&each), "{what} por {with}");
    }
}

#[test]
fn the_last_formats_are_repeated_in_one_step() {
    let at = |a: &str| CellRef::parse(a).unwrap();
    let go = |doc: &mut Document, a: &str| doc.select(&[stem::core::RangeRef::parse(a).unwrap()], at(a));
    let mut doc = Document::blank("a".into());
    go(&mut doc, "A1");
    doc.run("home.bold", serde_json::json!({"on": true})).unwrap();
    doc.run("home.fontSize", serde_json::json!({"size": 14})).unwrap();
    doc.run("home.fontSize", serde_json::json!({"size": 16})).unwrap();
    assert_eq!(doc.repeatable().len(), 2);
    go(&mut doc, "B2");
    let steps = doc.state().undo.len();
    doc.repeat(2).unwrap();
    let font = doc.wb().styles.get(doc.sheet().style_id(at("B2"))).font.clone();
    assert!(font.bold && font.size == 16.0);
    assert_eq!(doc.state().undo.len(), steps + 1);
    assert_eq!(doc.repeatable().len(), 2);
}

#[test]
fn repeating_never_goes_back_past_something_else() {
    let at = |a: &str| CellRef::parse(a).unwrap();
    let mut doc = Document::blank("a".into());
    doc.run("home.bold", serde_json::json!({"on": true})).unwrap();
    doc.enter(0, at("A1"), "hola", false, false).unwrap();
    doc.run("edit.clearContents", serde_json::json!({})).unwrap();
    doc.enter(0, at("A1"), "hola", false, false).unwrap();
    assert_eq!(doc.repeatable().len(), 1);
    doc.run("edit.copy", serde_json::json!({})).unwrap();
    doc.select(&[stem::core::RangeRef::parse("B2").unwrap()], at("B2"));
    doc.run("edit.paste", serde_json::json!({})).unwrap();
    assert!(doc.repeatable().is_empty());
}

#[test]
fn what_is_written_keeps_its_currency_and_fits() {
    let mut doc = Document::blank("Prueba".into());
    doc.session.set_region_override(stem::core::region::find("es-ES").unwrap());
    let shown = |doc: &Document, a1: &str| stem::engine::display::cell_text(doc.wb(), doc.sheet(), cell(a1));
    doc.enter(0, cell("A1"), "10 €", false, false).unwrap();
    doc.enter(0, cell("A2"), "1234,5 €", false, false).unwrap();
    assert_eq!((shown(&doc, "A1"), shown(&doc, "A2")), ("10 €".into(), "1.234,50 €".into()));
    let before = doc.sheet().col_width(1);
    let steps = doc.state().undo.len();
    doc.enter(0, cell("B1"), "15/12/2027 10:30:15", false, false).unwrap();
    assert!(doc.sheet().col_width(1) > before);
    assert_eq!(doc.state().undo.len(), steps + 1);
    // Una medida a mano se respeta, y un formato puesto también.
    doc.run("home.columnWidth", serde_json::json!({"cols": "C:C", "width": 30})).unwrap();
    doc.enter(0, cell("C1"), "15/12/2027", false, false).unwrap();
    assert_eq!(doc.sheet().col_width(2), 30.0);
    doc.run("home.numberFormat", serde_json::json!({"range": "D1", "code": "0.000"})).unwrap();
    doc.enter(0, cell("D1"), "5 €", false, false).unwrap();
    assert_eq!(shown(&doc, "D1"), "5,000");
}

#[test]
fn a_formula_takes_the_format_of_what_it_uses() {
    let mut doc = Document::blank("Prueba".into());
    doc.session.set_region_override(stem::core::region::find("es-ES").unwrap());
    let shown = |doc: &Document, a1: &str| stem::engine::display::cell_text(doc.wb(), doc.sheet(), cell(a1));
    for (a1, text) in [("A1", "10 €"), ("A2", "20,50 €"), ("B1", "5/1/2027"), ("B2", "7/1/2027"), ("C1", "10%"), ("C2", "3")] {
        doc.enter(0, cell(a1), text, false, false).unwrap();
    }
    for (a1, text, expected) in [
        ("D1", "=A2+A1", "30,50 €"),
        ("D2", "=B1+1", "06/01/2027"),
        ("D3", "=B2-B1", "2"),
        ("D4", "=C2*C1", "0,3"),
        ("D5", "=C2*A2", "61,50 €"),
        ("D6", "=A2/A1", "2,05"),
        ("D7", "=C1", "10%"),
    ] {
        doc.enter(0, cell(a1), text, false, false).unwrap();
        assert_eq!(shown(&doc, a1), expected, "{text}");
    }
    doc.select(&[stem::core::RangeRef::parse("A1:A3").unwrap()], cell("A1"));
    let steps = doc.state().undo.len();
    doc.run("formulas.autoSum", serde_json::json!({})).unwrap();
    assert_eq!(shown(&doc, "A3"), "30,50 €");
    assert_eq!(doc.state().undo.len(), steps + 1);
}

#[test]
fn a_foreign_text_is_pasted_as_if_it_was_typed() {
    let mut doc = Document::blank("Prueba".into());
    doc.session.set_region_override(stem::core::region::find("es-ES").unwrap());
    let shown = |doc: &Document, a1: &str| stem::engine::display::cell_text(doc.wb(), doc.sheet(), cell(a1));
    doc.select(&[stem::core::RangeRef::parse("B2").unwrap()], cell("B2"));
    let steps = doc.state().undo.len();
    doc.run("edit.paste", serde_json::json!({"text": "Pan\t05/01/2027\t1.234,50\nLeche\t06/01/2027\t12,5 €\n007\t\"1\n2\"\tv1.5\n"})).unwrap();
    assert_eq!(doc.state().undo.len(), steps + 1);
    let got = ["C3", "D2", "D3", "C4", "D4"].map(|a| shown(&doc, a));
    assert_eq!(got, ["06/01/2027", "1.234,50", "12,50 €", "1\n2", "v1.5"]);
    assert_eq!(doc.sheet().value(cell("C2")).as_f64(), Some(46392.0));
    assert!(doc.sheet().col_width(2) > doc.sheet().col_width(8));
}

#[test]
fn a_password_is_kept() {
    let path = std::env::temp_dir().join(format!("stem-clave-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Prueba".into());
    doc.enter(0, cell("A1"), "secreto", false, false).unwrap();
    doc.save(&path).unwrap();
    let password = stem::engine::io::Password::new("clave").unwrap();
    std::fs::write(&path, stem::engine::io::encrypt(&std::fs::read(&path).unwrap(), &password).unwrap()).unwrap();
    let mut doc = Document::open(&path, Some("clave")).unwrap();
    doc.enter(0, cell("A2"), "más", false, false).unwrap();
    doc.save(&path).unwrap();
    assert!(Document::open(&path, None).is_err());
    let back = Document::open(&path, Some("clave")).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(back.edit_text(cell("A2")), "más");
}

#[test]
fn a_double_click_fills_as_far_as_the_data_beside_it() {
    let mut doc = Document::blank("Prueba".into());
    let put = |doc: &mut Document, c: &str, text: &str| doc.enter(0, cell(c), text, false, false).unwrap();
    for row in 1..=5 {
        put(&mut doc, &format!("A{row}"), &row.to_string());
    }
    put(&mut doc, "B1", "=A1*2");
    let range = |r: &str| stem::core::RangeRef::parse(r).unwrap();
    let target = |doc: &Document, r: &str| stem::reach::fill_down(doc.sheet(), range(r)).map(|r| r.a1());
    assert_eq!(target(&doc, "B1").as_deref(), Some("B1:B5"));
    assert_eq!(target(&doc, "D1"), None, "sin datos al lado");
    assert_eq!(target(&doc, "A5"), None, "ya está al final");
    // No pisa lo que haya más abajo, como un total.
    put(&mut doc, "B5", "total");
    assert_eq!(target(&doc, "B1").as_deref(), Some("B1:B4"));
    doc.auto_fill(range("B1"), range("B1:B4")).unwrap();
    assert_eq!(doc.edit_text(cell("B4")), "=A4*2");
    // Con datos justo debajo, se rellenan otra vez esos.
    assert_eq!(target(&doc, "B2").as_deref(), Some("B2:B5"));
    // Ctrl+A: primero los datos, después todo.
    assert_eq!(stem::reach::around(doc.sheet(), cell("A2"), &[range("A2")]), Some(range("A1:B5")));
    assert_eq!(stem::reach::around(doc.sheet(), cell("A2"), &[range("A1:B5")]), None);
    assert_eq!(stem::reach::around(doc.sheet(), cell("F9"), &[range("F9")]), None);
}

#[test]
fn moved_cells_keep_their_formulas_and_ask_before_replacing() {
    let mut doc = Document::blank("Prueba".into());
    for (c, text) in [("A1", "3"), ("B1", "=A1*2"), ("D4", "ocupada")] {
        doc.enter(0, cell(c), text, false, false).unwrap();
    }
    let from = stem::core::RangeRef::parse("A1").unwrap();
    assert_eq!(doc.move_cells(from, cell("D4"), false), Ok(false));
    assert_eq!(doc.edit_text(cell("A1")), "3");
    assert_eq!(doc.move_cells(from, cell("C2"), false), Ok(true));
    assert_eq!((doc.edit_text(cell("C2")), doc.edit_text(cell("B1"))), ("3".into(), "=C2*2".into()));
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert_eq!(doc.edit_text(cell("A1")), "3");
}

#[test]
fn a_typed_address_is_a_link_that_one_undo_turns_back_into_text() {
    let mut doc = Document::blank("Prueba".into());
    doc.enter(0, cell("B2"), "www.gnome.org", false, false).unwrap();
    assert_eq!(doc.sheet().hyperlinks[&cell("B2")].target, "https://www.gnome.org");
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert!(doc.sheet().hyperlinks.is_empty());
    assert_eq!(doc.edit_text(cell("B2")), "www.gnome.org");
}

#[test]
fn a_password_is_put_changed_and_removed() {
    let path = std::env::temp_dir().join(format!("stem-poner-clave-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Prueba".into());
    doc.enter(0, cell("A1"), "secreto", false, false).unwrap();
    doc.save(&path).unwrap();
    doc.set_password(Some("uno")).unwrap();
    assert!(doc.is_dirty(), "falta guardarlo");
    doc.save(&path).unwrap();
    assert!(!doc.is_dirty());
    assert!(matches!(Document::open(&path, None), Err(stem::document::OpenError::NeedsPassword)));
    let mut back = Document::open(&path, Some("uno")).unwrap();
    back.set_password(None).unwrap();
    back.save(&path).unwrap();
    assert_eq!(Document::open(&path, None).unwrap().edit_text(cell("A1")), "secreto");
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_formula_knows_the_file_it_is_in() {
    let folder = std::env::temp_dir().join(format!("stem-nombre-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let (first, second) = (folder.join("uno.xlsx"), folder.join("dos.xlsx"));
    let name = |doc: &Document| doc.sheet().value(cell("A1")).display();
    let mut doc = Document::blank("Prueba".into());
    doc.enter(0, cell("A1"), "=CELL(\"filename\",B1)", false, false).unwrap();
    assert_eq!(name(&doc), "");
    doc.save(&first).unwrap();
    assert!(!doc.is_dirty());
    let mut back = Document::open(&first, None).unwrap();
    assert!(!back.is_dirty() && name(&back).contains("[uno.xlsx]"));
    back.save(&second).unwrap();
    assert!(!back.is_dirty());
    back.enter(0, cell("B2"), "1", false, false).unwrap();
    assert!(name(&back).contains("[dos.xlsx]"));
    // Una copia de recuperación sigue siendo el libro de donde salió, y no el archivo de la copia.
    let recovered = Document::recovered(&second, "dos".into(), Some(first.clone()), None).unwrap();
    assert!(name(&recovered).contains("[uno.xlsx]"));
    assert_eq!(name(&Document::from_template(&first, "nuevo".into()).unwrap()), "");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_trendline_is_put_changed_kept_and_removed() {
    use serde_json::json;
    use stem::model::TrendlineKind;
    let path = std::env::temp_dir().join(format!("stem-tendencia-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Prueba".into());
    for (i, y) in ["Y", "3", "5", "7", "9.5"].iter().enumerate() {
        doc.enter(0, cell(&format!("A{}", i + 1)), if i == 0 { "X" } else { ["1", "2", "3", "4"][i - 1] }, false, false).unwrap();
        doc.enter(0, cell(&format!("B{}", i + 1)), y, false, false).unwrap();
    }
    doc.run("selection.set", json!({"range": "A1:B5"})).unwrap();
    doc.run("insert.chart", json!({"type": "scatter", "range": "A1:B5"})).unwrap();
    let id = doc.sheet().charts[0].id;
    let lines = |doc: &Document| doc.sheet().charts[0].series[0].trendlines.clone();
    doc.run("chart.trendline", json!({"chart": id, "forward": 2, "displayEquation": true, "displayRSquared": true})).unwrap();
    doc.run("chart.trendline", json!({"chart": id, "type": "polynomial", "order": 3, "displayEquation": true})).unwrap();
    let is = lines(&doc);
    assert_eq!((is.len(), is[0].kind, is[0].forward, is[0].display_equation, is[0].display_r_squared), (1, TrendlineKind::Polynomial(3), 2.0, true, false));
    doc.run("edit.undo", json!({})).unwrap();
    let is = lines(&doc);
    assert_eq!((is.len(), is[0].kind, is[0].display_r_squared), (1, TrendlineKind::Linear, true));
    doc.save(&path).unwrap();
    let mut back = Document::open(&path, None).unwrap();
    // El color vuelve como se escribió, no como color del tema.
    let kept = lines(&back);
    assert_eq!((kept.len(), kept[0].kind, kept[0].forward, kept[0].display_equation, kept[0].dash), (1, is[0].kind, 2.0, true, is[0].dash));
    back.run("chart.trendline", json!({"chart": back.sheet().charts[0].id, "on": false})).unwrap();
    assert!(lines(&back).is_empty());
    std::fs::remove_file(&path).unwrap();
}

/// Corregir un porcentaje no lo divide entre cien.
#[test]
fn a_percentage_is_edited_with_its_sign() {
    let mut doc = Document::blank("Libro".into());
    let at = |a1: &str| CellRef::parse(a1).unwrap();
    for (a1, n) in [("A1", 1.5), ("A2", 1.0), ("A3", 0.07), ("A4", -0.125), ("A5", 0.0), ("A6", 1.0 / 3.0)] {
        doc.run("cell.set", serde_json::json!({"cell": a1, "input": n.to_string()})).unwrap();
    }
    doc.run("home.numberFormat", serde_json::json!({"range": "A1:A6", "code": "0.0%"})).unwrap();
    let texts: Vec<String> = (1..=5).map(|r| doc.edit_text(at(&format!("A{r}")))).collect();
    assert_eq!(texts, ["150%", "100%", "7%", "-12.5%", "0%"].map(|t| if doc.region().decimal == ',' { t.replace('.', ",") } else { t.into() }));
    for a1 in ["A1", "A2", "A3", "A4", "A5", "A6"] {
        let (was, text) = (doc.sheet().value(at(a1)).as_f64().unwrap(), doc.edit_text(at(a1)));
        doc.enter(0, at(a1), &text, false, true).unwrap();
        assert!((doc.sheet().value(at(a1)).as_f64().unwrap() - was).abs() < 1e-14, "{a1} «{text}»");
    }
}

/// Un libro con el cálculo manual enseña resultados al día y conserva ese ajuste en el archivo.
#[test]
fn a_workbook_with_manual_calculation_is_always_up_to_date() {
    use stem::model::CalcMode;
    let at = |a1: &str| CellRef::parse(a1).unwrap();
    let path = std::env::temp_dir().join(format!("stem-manual-{}.xlsx", std::process::id()));
    let mut wb = (**Document::blank("Libro".into()).wb()).clone();
    wb.calc.mode = CalcMode::Manual;
    std::fs::write(&path, stem::engine::io::save_file_bytes(&wb, "a.xlsx").unwrap()).unwrap();
    let mut doc = Document::open(&path, None).unwrap();
    doc.enter(0, at("B1"), "=A1*2", false, false).unwrap();
    doc.enter(0, at("A1"), "21", false, false).unwrap();
    assert_eq!(doc.sheet().value(at("B1")).as_f64(), Some(42.0));
    doc.save(&path).unwrap();
    assert!(!doc.is_dirty());
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(stem::engine::io::open_bytes("a.xlsx", &bytes).unwrap().0.calc.mode, CalcMode::Manual);
}

#[test]
fn error_bars_are_put_changed_kept_and_removed() {
    use serde_json::json;
    use stem::model::ErrorAmount;
    let path = std::env::temp_dir().join(format!("stem-errores-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Prueba".into());
    for (i, [x, y, sd]) in [["X", "Y", "SD"], ["1", "3", "0.5"], ["2", "5", "0.7"], ["3", "8", "1"]].iter().enumerate() {
        for (col, text) in [("A", x), ("B", y), ("C", sd)] {
            doc.enter(0, cell(&format!("{col}{}", i + 1)), text, false, false).unwrap();
        }
    }
    doc.run("insert.chart", json!({"type": "scatter", "range": "A1:B4"})).unwrap();
    let bars = |doc: &Document| doc.sheet().charts[0].series[0].error_bars.clone();
    doc.run("chart.addElement", json!({"element": "errorBars", "type": "percentage", "value": 5.0})).unwrap();
    assert_eq!(bars(&doc)[0].amount, ErrorAmount::Percentage(5.0));
    doc.run("chart.addElement", json!({"element": "errorBars", "type": "cells", "plus": "C2:C4"})).unwrap();
    assert!(doc.run("chart.addElement", json!({"element": "errorBars", "type": "cells", "plus": "nada"})).is_err());
    doc.save(&path).unwrap();
    let mut back = Document::open(&path, None).unwrap();
    let (was, is) = (bars(&doc), bars(&back));
    assert_eq!((is.len(), &is[0].amount), (1, &was[0].amount));
    // Una línea de tendencia no se lleva las barras que traía el archivo.
    back.run("chart.trendline", json!({"chart": back.sheet().charts[0].id, "displayEquation": true})).unwrap();
    back.save(&path).unwrap();
    let mut back = Document::open(&path, None).unwrap();
    assert_eq!((bars(&back).len(), back.sheet().charts[0].series[0].trendlines.len()), (1, 1));
    back.run("chart.addElement", json!({"element": "errorBars", "on": false})).unwrap();
    assert!(bars(&back).is_empty());
    std::fs::remove_file(&path).unwrap();
}

fn sales() -> Document {
    let mut doc = Document::blank("Prueba".into());
    for (row, fields) in [["Zona", "Mes", "Ventas"], ["Norte", "Enero", "10"], ["Sur", "Enero", "5"], ["norte", "Febrero", "20"], ["Sur", "Febrero", "7"]].iter().enumerate() {
        for (col, text) in fields.iter().enumerate() {
            doc.enter(0, CellRef::new(row as u32, col as u32), text, false, false).unwrap();
        }
    }
    doc
}

#[test]
fn subtotals_are_put_redone_and_removed() {
    use stem::subtotals::{Choice, Function, list, scattered};
    let mut doc = sales();
    let found = list(&doc).unwrap();
    assert!(found.now.is_none() && found.columns[2].numbers && !found.columns[1].numbers);
    assert!(scattered(doc.wb(), doc.sheet(), found.range, 0));
    let before = doc.wb().clone();
    let steps = doc.state().undo.len();
    let mut choice = Choice { range: found.range, by: 0, function: Function::Sum, columns: vec![2] };
    doc.put_subtotals(&choice).unwrap();
    assert_eq!(doc.state().undo.len(), steps + 1);
    let value = |doc: &Document, a1: &str| doc.sheet().value(cell(a1)).as_f64();
    assert_eq!([value(&doc, "C4"), value(&doc, "C7"), value(&doc, "C8")], [Some(30.0), Some(12.0), Some(42.0)]);
    let level = |doc: &Document, row: u32| doc.sheet().rows.get(&row).map_or(0, |r| r.outline);
    assert_eq!((0..9).map(|r| level(&doc, r)).collect::<Vec<_>>(), [0, 2, 2, 1, 2, 2, 1, 0, 0]);

    // Otra vez, con otra función: sustituyen a los que había.
    let found = list(&doc).unwrap();
    let now = found.now.unwrap();
    assert_eq!((now.by, now.function, now.columns), (0, Function::Sum, vec![2]));
    (choice.range, choice.function) = (found.range, Function::Count);
    doc.put_subtotals(&choice).unwrap();
    assert_eq!([value(&doc, "C4"), value(&doc, "C7"), value(&doc, "C8")], [Some(2.0), Some(2.0), Some(4.0)]);
    assert_eq!(level(&doc, 1), 2);

    let range = list(&doc).unwrap().range;
    doc.remove_subtotals(range).unwrap();
    assert_eq!(list(&doc).unwrap().range.a1(), "A1:C5");
    assert!((0..9).all(|r| level(&doc, r) == 0));
    for _ in 0..3 {
        doc.run("edit.undo", serde_json::json!({})).unwrap();
    }
    assert!(stem::engine::outline::max_level(&doc.sheet().rows) == 0 && doc.sheet().used_range() == before.sheet(0).unwrap().used_range());
    assert_eq!(doc.edit_text(cell("A3")), "Sur");
}

#[test]
fn blank_cells_stay_with_the_group_above() {
    use stem::subtotals::{Choice, Function, list, scattered};
    let mut doc = Document::blank("Prueba".into());
    for (a1, text) in [("A1", "Zona"), ("B1", "Ventas"), ("A2", "Norte"), ("B2", "1"), ("B3", "2"), ("A4", "Sur"), ("B4", "3"), ("B5", "4")] {
        doc.enter(0, cell(a1), text, false, false).unwrap();
    }
    let range = list(&doc).unwrap().range;
    assert!(!scattered(doc.wb(), doc.sheet(), range, 0));
    doc.put_subtotals(&Choice { range, by: 0, function: Function::Max, columns: vec![1] }).unwrap();
    assert_eq!(["B4", "B7", "B8"].map(|c| doc.sheet().value(cell(c)).as_f64()), [Some(2.0), Some(4.0), Some(4.0)]);
}

#[test]
fn what_was_grouped_or_hidden_before_stays_so() {
    use serde_json::json;
    use stem::subtotals::{Choice, Function, list};
    let mut doc = sales();
    doc.run("data.sortAscending", json!({"range": "A1:C5", "column": "A"})).unwrap();
    doc.run("data.group", json!({"rows": "2:5"})).unwrap();
    doc.run("home.hideRows", json!({"rows": "3:3"})).unwrap();
    let range = list(&doc).unwrap().range;
    doc.put_subtotals(&Choice { range, by: 0, function: Function::Sum, columns: vec![2] }).unwrap();
    // Lo que se cierra por sus subtotales sí se enseña al quitarlos.
    doc.run("data.hideDetail", json!({"rows": "5:6", "level": 3})).unwrap();
    let range = list(&doc).unwrap().range;
    doc.remove_subtotals(range).unwrap();
    let rows = &doc.sheet().rows;
    assert!((1..5).all(|r| rows[&r].outline == 1), "{rows:?}");
    assert_eq!((0..6).filter(|r| doc.sheet().is_row_hidden(*r)).collect::<Vec<_>>(), [2]);
}

#[test]
fn closed_subtotals_are_shown_when_put_again_and_calculated_once() {
    use serde_json::json;
    use stem::subtotals::{Choice, Function, list};
    let mut doc = Document::blank("Prueba".into());
    for row in 0..3000u32 {
        for (col, text) in [(0, if row == 0 { "Zona".into() } else { format!("Zona {}", row / 2) }), (1, if row == 0 { "Ventas".into() } else { row.to_string() })] {
            doc.enter(0, CellRef::new(row, col), &text, false, false).unwrap();
        }
    }
    let choice = |range| Choice { range, by: 0, function: Function::Sum, columns: vec![1] };
    let range = list(&doc).unwrap().range;
    let start = std::time::Instant::now();
    doc.put_subtotals(&choice(range)).unwrap();
    let first = start.elapsed();
    doc.run("data.showLevels", json!({"rows": 2})).unwrap();
    assert!(doc.sheet().is_row_hidden(1) && !doc.sheet().is_row_hidden(2));
    let range = list(&doc).unwrap().range;
    let start = std::time::Instant::now();
    doc.put_subtotals(&choice(range)).unwrap();
    // Si cada grupo se enseña por separado, tarda unas treinta veces más que la primera vez.
    assert!(start.elapsed() < first * 15, "{first:?} y {:?}", start.elapsed());
    let range = list(&doc).unwrap().range;
    assert!((range.start.row..=range.end.row).all(|r| !doc.sheet().is_row_hidden(r)));
    doc.remove_subtotals(range).unwrap();
    assert_eq!(list(&doc).unwrap().range.a1(), "A1:B3000");
}

/// Cuánto tarda en listas largas: `cargo test --release subtotals_speed -- --ignored --nocapture`.
#[test]
#[ignore]
fn subtotals_speed() {
    use stem::subtotals::{Choice, Function, list};
    for (rows, groups) in [(2000u32, 200u32), (20000, 200), (20000, 2000)] {
        let mut text = String::from("a,b,c\n");
        for i in 0..rows {
            text += &format!("n{:05},{i},{}\n", i / (rows / groups), i * 2);
        }
        let mut doc = Document::from_bytes("x.csv".as_ref(), text.as_bytes(), None).unwrap();
        let range = list(&doc).unwrap().range;
        let t = std::time::Instant::now();
        doc.put_subtotals(&Choice { range, by: 0, function: Function::Sum, columns: vec![1, 2] }).unwrap();
        println!("{rows} filas, {groups} grupos: {} ms", t.elapsed().as_millis());
    }
}

#[test]
fn a_color_rule_changes_without_touching_the_others() {
    use stem::{
        core::RangeRef,
        engine::cf::CfCache,
        model::{CfOperator, CfRule, CfValueKind},
        rules::{self, Choice, When},
    };
    let path = std::env::temp_dir().join(format!("stem-reglas-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Prueba".into());
    for (i, n) in [3, 5, 8, 10].iter().enumerate() {
        doc.enter(0, CellRef::new(i as u32, 0), &n.to_string(), false, false).unwrap();
    }
    let ranges = |text: &str| rules::read_ranges(text).unwrap();
    let choice = |when, a: &str| Choice { when, values: [a.into(), String::new()], count: 2, period: "today".into(), style: rules::styles()[2].1.clone() };
    let lit = |doc: &Document| {
        let mut cache = CfCache::new();
        (0..4).map(|r| cache.look(doc.wb(), 0, CellRef::new(r, 0)).is_some_and(|l| l.style.is_some())).collect::<Vec<_>>()
    };
    let area = ranges("A1:A4");
    let less = doc.rule_of(&choice(When::Is(CfOperator::Less), "5"), cell("A1"), &area, None).unwrap();
    doc.add_rule(area.clone(), less).unwrap();
    assert_eq!(lit(&doc), [true, false, false, false]);
    doc.add_rule(ranges("A1:A4"), rules::bars()[0].1.clone()).unwrap();
    doc.add_rule(ranges("A1:A4"), rules::scales()[0].1.clone()).unwrap();
    doc.add_rule(ranges("A1:A4"), rules::dots(true)).unwrap();
    assert!(doc.rule_of(&choice(When::Contains, ""), cell("A1"), &area, None).is_err());
    assert!(doc.rule_of(&choice(When::Formula, "=A1>("), cell("A1"), &area, None).is_err());
    assert!(rules::read_ranges("hola!").is_err());
    doc.save(&path).unwrap();
    let mut doc = Document::open(&path, None).unwrap();
    let before = doc.sheet().cond_formats.clone();
    let order: Vec<_> = doc.rules().iter().map(|(_, r)| doc.describe_rule(r)).collect();
    assert_eq!(order.len(), 4);

    // Una regla leída de un archivo ofrece el mismo color con el que se creó.
    let (index, rule) = doc.rules().into_iter().next_back().map(|(i, r)| (i, r.clone())).unwrap();
    let was = doc.rule_choice(&rule).unwrap();
    assert_eq!((was.when, was.values[0].as_str(), &was.style), (When::Is(CfOperator::Less), "5", &rules::styles()[2].1));

    // Cambiar los límites de una no toca las demás, y se deshace de una vez.
    let new = doc.rule_of(&Choice { values: ["9".into(), String::new()], ..was }, cell("A1"), &area, Some(&rule)).unwrap();
    doc.change_rule(index, area.clone(), new).unwrap();
    assert_eq!(lit(&doc), [true, true, true, false]);
    let others = |list: &[stem::model::CondFormat]| list.iter().enumerate().filter(|(i, _)| *i != index).map(|(_, r)| r.clone()).collect::<Vec<_>>();
    assert_eq!(others(&doc.sheet().cond_formats), others(&before));
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert_eq!(doc.sheet().cond_formats, before);

    // Otro color conserva el eje y los límites de las barras.
    let bars = doc.rules().into_iter().find(|(_, r)| matches!(r.rule, CfRule::DataBar { .. })).map(|(i, r)| (i, r.clone())).unwrap();
    let CfRule::DataBar { look, max, .. } = &bars.1.rule else { unreachable!() };
    assert!(look.as_ref().is_some_and(|l| l.auto_min && l.negative.is_some()));
    let CfRule::DataBar { look: kept, max: kept_max, .. } = rules::recolored(&bars.1.rule, &rules::bars()[1].1) else { unreachable!() };
    assert_eq!((&kept, &kept_max), (look, max));
    assert_eq!(*max, CfValueKind::Max);

    // Una fórmula sigue mirando lo mismo al cambiar las celdas.
    let formula = doc.rule_of(&choice(When::Formula, "=A1>$A$2"), cell("A1"), &ranges("A2:A4"), None).unwrap();
    assert!(matches!(&formula, CfRule::Expression { formula, .. } if formula == "A2>$A$2"), "{formula:?}");
    let count = doc.rules().len();
    doc.add_rule(vec![RangeRef::parse("A2:A4").unwrap()], formula).unwrap();
    assert_eq!(doc.rules()[0].1.priority, 1);
    let first = doc.rules()[0].0;
    doc.remove_rule(first).unwrap();
    assert_eq!(doc.rules().len(), count);
    std::fs::remove_file(&path).unwrap();
}

fn filled(rows: &[&[&str]]) -> Document {
    let mut doc = Document::blank("Prueba".into());
    for (r, row) in rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            doc.enter(0, CellRef::new(r as u32, c as u32), text, false, false).unwrap();
        }
    }
    doc
}

fn shown(doc: &Document, range: &str) -> Vec<String> {
    stem::core::RangeRef::parse(range).unwrap().iter().map(|c| doc.sheet().value(c).display()).collect()
}

fn select(doc: &mut Document, range: &str) {
    let range = stem::core::RangeRef::parse(range).unwrap();
    doc.select(&[range], range.start);
}

#[test]
fn rows_are_sorted_whole_by_several_columns() {
    let mut doc = filled(&[&["Zona", "Kilos"], &["Sur", "1"], &["Norte", "2"], &["Sur", "3"]]);
    // Con solo una columna seleccionada, las de al lado van con ella.
    select(&mut doc, "A1:A4");
    let block = doc.block().unwrap();
    assert!(block.header);
    let range = block.beside.unwrap();
    assert_eq!(range.a1(), "A1:B4");
    doc.sort(range, true, &[(0, false), (1, true)]).unwrap();
    assert_eq!(shown(&doc, "A1:B4"), ["Zona", "Kilos", "Norte", "2", "Sur", "3", "Sur", "1"]);
    doc.run("data.sortDescending", serde_json::json!({})).unwrap();
    assert_eq!(shown(&doc, "A2:B4"), ["Sur", "3", "Sur", "1", "Norte", "2"]);
    doc.run("edit.undo", serde_json::json!({"steps": 2})).unwrap();
    assert_eq!(shown(&doc, "A2:B4"), ["Sur", "1", "Norte", "2", "Sur", "3"]);
}

#[test]
fn a_table_without_its_duplicates_has_no_empty_rows() {
    let mut doc = filled(&[&["Fruta", "Kilos", "Doble"], &["Pera", "3", "=B2*2"], &["pera", "3", "=B3*2"], &["Uva", "5", "=B4*2"], &["Total", "", "=SUM(C2:C4)"]]);
    doc.run("insert.table", serde_json::json!({"range": "A1:C4"})).unwrap();
    select(&mut doc, "A2");
    let block = doc.block().unwrap();
    assert_eq!(block.range.a1(), "A1:C4");
    assert_eq!(doc.drop_duplicates(block.range, block.header, &[0, 1]).unwrap(), 1);
    assert_eq!(doc.sheet().tables[0].range.a1(), "A1:C3");
    assert_eq!(shown(&doc, "A2:C4"), ["Pera", "3", "6", "Uva", "5", "10", "Total", "", "16"]);
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert_eq!(doc.sheet().tables[0].range.a1(), "A1:C4");
    assert_eq!(shown(&doc, "A5:C5"), ["Total", "", "22"]);
}

#[test]
fn splitting_texts_writes_over_nothing_and_keeps_codes() {
    let mut doc = filled(&[&["'Gil; 007; +34 600", "antes"], &["12", "x"], &["'Ruiz; 5; =A1", "después"]]);
    select(&mut doc, "A1:A3");
    assert_eq!(stem::tidy::guess_separator(&doc.texts()), Some(";"));
    doc.split_texts(";").unwrap();
    assert_eq!(shown(&doc, "A1:D3"), ["Gil", "007", "+34 600", "antes", "12", "", "", "x", "Ruiz", "5", "=A1", "después"]);
    assert_eq!(doc.sheet().value(cell("B3")).as_f64(), Some(5.0));
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert_eq!(shown(&doc, "A3:B3"), ["Ruiz; 5; =A1", "después"]);
    // Si hay sitio, no se inserta nada.
    select(&mut doc, "B1");
    doc.enter(0, cell("B1"), "a|b", false, false).unwrap();
    doc.split_texts("|").unwrap();
    assert_eq!(shown(&doc, "B1:C1"), ["a", "b"]);
    // Nada acaba escondido dentro de unas celdas combinadas.
    let mut doc = filled(&[&["a b", "", "x"], &["c d", "", ""]]);
    doc.run("home.mergeCells", serde_json::json!({"range": "B2:C2"})).unwrap();
    select(&mut doc, "A1:A2");
    doc.split_texts(" ").unwrap();
    assert_eq!((shown(&doc, "A1:B2"), doc.sheet().merges.clone()), (["a", "b", "c", "d"].map(String::from).to_vec(), vec![RangeRef::parse("C2:D2").unwrap()]));
    doc.run("home.mergeCells", serde_json::json!({"range": "A1:B1"})).unwrap();
    select(&mut doc, "A1");
    assert!(doc.enter(0, cell("A1"), "a b", false, false).is_ok() && doc.split_texts(" ").is_err());
}

#[test]
fn a_format_can_be_applied_again() {
    let mut doc = filled(&[&["a", "b"], &["c", "d"]]);
    select(&mut doc, "A1");
    doc.run("home.bold", serde_json::json!({"on": true})).unwrap();
    doc.take_format().unwrap();
    select(&mut doc, "B1");
    doc.run("edit.formatPainter", serde_json::json!({"apply": true})).unwrap();
    select(&mut doc, "A2:B2");
    doc.repeat(1).unwrap();
    let bold = |doc: &Document, at| doc.wb().styles.get(doc.sheet().style_id(cell(at))).font.bold;
    assert!(["B1", "A2", "B2"].iter().all(|at| bold(&doc, at)));
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert!(bold(&doc, "B1") && !bold(&doc, "A2"));
    // Al escribir o pegar otra cosa se suelta el libro de entonces.
    doc.run("home.insertRows", serde_json::json!({})).unwrap();
    doc.run("data.filter", serde_json::json!({})).unwrap();
    assert!(doc.session.format_painter.is_none());
}

/// Se enseña con lo que trae el archivo, y nada se cambia hasta tener los resultados de verdad.
#[test]
fn a_book_with_many_formulas_is_shown_before_it_is_calculated() {
    let path = std::env::temp_dir().join(format!("stem-muchas-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Muchas".into());
    doc.enter(0, cell("A1"), "1", false, false).unwrap();
    doc.run("cell.set", serde_json::json!({"cell": "C1", "input": "suelta"})).unwrap();
    doc.run("selection.set", serde_json::json!({"range": "A2:A25000"})).unwrap();
    doc.enter(0, cell("A2"), "=A1+1", true, false).unwrap();
    doc.save(&path).unwrap();
    // Otro programa dejó un resultado sin poner al día.
    let wrong = {
        let mut wb = stem::model::Workbook::clone(doc.wb());
        let sheet = wb.sheet_mut(0).unwrap();
        sheet.cells.get_mut(cell("A24999")).unwrap().value = stem::core::Value::Number(7.0);
        stem::engine::io::save_bytes(&wb, path.to_str().unwrap()).unwrap()
    };
    std::fs::write(&path, wrong).unwrap();

    let mut soon = Document::open_soon(&path, None).unwrap();
    assert_eq!(soon.sheet().value(cell("A24999")).as_f64(), Some(7.0), "lo que dice el archivo");
    assert!(!soon.is_dirty());
    soon.enter(0, cell("A1"), "11", false, false).unwrap();
    assert_eq!(soon.sheet().value(cell("A24999")).as_f64(), Some(25009.0));
    assert_eq!(soon.edit_text(cell("C1")), "suelta");
    soon.run("edit.undo", serde_json::json!({})).unwrap();
    assert!(!soon.is_dirty());

    let now = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(**now.wb() == **soon.wb() || now.sheet().cells == soon.sheet().cells);
    assert!(!now.is_dirty() && !now.session.is_calculating());
}

/// Ni los libros nuevos ni las hojas que se añaden salen siempre en papel Carta.
#[test]
fn what_states_no_paper_goes_on_the_usual_one() {
    let usual = stem::printing::usual_paper();
    let mut doc = Document::blank("Prueba".into());
    assert_eq!(doc.sheet().print.paper, usual);
    assert!(!doc.is_dirty());
    doc.run("home.insertSheet", serde_json::json!({})).unwrap();
    assert_eq!(doc.sheet().print.paper, usual);
    doc.run("pageLayout.size", serde_json::json!({"paper": "A3"})).unwrap();
    doc.run("home.insertSheet", serde_json::json!({})).unwrap();
    assert_eq!(doc.sheet().print.paper, "A3", "el de la hoja en la que se estaba");
    let csv = Document::from_bytes(std::path::Path::new("datos.csv"), b"a,b\n1,2\n", None).unwrap();
    assert_eq!(csv.sheet().print.paper, usual);
}

/// Lo que hace «Comentar»: en Excel es un comentario que se puede responder, no una nota.
#[test]
fn a_new_comment_can_be_answered_and_stays_in_the_file() {
    let mut doc = Document::blank("Prueba".into());
    doc.run("review.newComment", json!({"cell": "C5", "text": "¿Incluye el agua?", "author": "Ana"})).unwrap();
    let path = std::env::temp_dir().join(format!("stem-comentario-{}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let mut doc = Document::open(&path, None).unwrap();
    doc.run("review.replyComment", json!({"cell": "C5", "text": "Sí", "author": "Luis"})).unwrap();
    doc.save(&path).unwrap();
    let doc = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    let comment = &doc.sheet().comments[&stem::core::CellRef::parse("C5").unwrap()];
    assert!(comment.threaded && comment.dates.len() == 2 && !comment.dates[0].is_empty());
    assert_eq!((comment.author.as_str(), comment.text.as_str()), ("Ana", "¿Incluye el agua?"));
    assert_eq!(comment.replies, [("Luis".to_string(), "Sí".to_string())]);
}

/// Una nota en su lugar borraría las respuestas.
#[test]
fn a_comment_with_replies_is_not_edited_as_a_note() {
    let mut doc = Document::blank("Prueba".into());
    assert_eq!(doc.note(cell("C5")).as_deref(), Some(""));
    doc.run("review.newNote", json!({"cell": "C5", "text": "Una nota"})).unwrap();
    assert_eq!(doc.note(cell("C5")).as_deref(), Some("Una nota"));
    doc.run("review.newComment", json!({"cell": "D5", "text": "¿Incluye el agua?", "author": "Ana"})).unwrap();
    doc.run("review.replyComment", json!({"cell": "D5", "text": "Sí", "author": "Luis"})).unwrap();
    assert_eq!(doc.note(cell("D5")), None);
}

fn report(doc: &Document) -> Vec<Vec<String>> {
    let sheet = doc.sheet();
    let r = sheet.pivots[0].last_range.unwrap();
    (r.start.row..=r.end.row).map(|row| (r.start.col..=r.end.col).map(|col| doc.edit_text(CellRef::new(row, col))).collect()).collect()
}

#[test]
fn a_pivot_table_is_created_changed_and_kept() {
    use gridcraft_model::PivotFunc;
    use stem::pivots::{Area, Plan, at};
    let mut doc = sales();
    doc.select(&[range("B3:B3")], cell("B3"));
    let mut plan = Plan::new(&doc).unwrap();
    assert!(plan.is_new() && plan.is_ready());
    assert_eq!((plan.names(Area::Rows).len(), plan.names(Area::Values).len()), (1, 1));
    doc.put_pivot(&plan).unwrap();
    assert_eq!((doc.wb().sheets.len(), doc.sheet_index()), (2, 0));
    // Sin datos en la celda de arriba, pero dentro del informe.
    let place = at(&doc, doc.sheet().pivots[0].last_range.unwrap().start).unwrap();
    let simple = report(&doc);

    // Un campo pasa de filas a columnas, sale de donde estaba.
    plan = Plan::of(&doc, place).unwrap();
    assert!(!plan.is_new());
    let rows = plan.fields.iter().position(|f| f.name == plan.names(Area::Rows)[0]).unwrap();
    plan.add(Area::Columns, rows);
    assert!(plan.names(Area::Rows).is_empty());
    plan.set_function(0, PivotFunc::Max);
    let other = plan.offered(Area::Filters).into_iter().find(|i| *i != rows && !plan.fields[*i].numbers).unwrap();
    plan.add(Area::Filters, other);
    let items = plan.items(&doc, 0);
    assert!(items.iter().all(|i| i.on));
    plan.set_filter(0, Some(vec![items[0].label.clone()]));
    doc.put_pivot(&plan).unwrap();
    let changed = report(&doc);
    assert_ne!(changed, simple);

    let path = std::env::temp_dir().join(format!("stem-pivot-{}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let mut back = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(report(&back), changed);
    back.refresh_pivot((0, 0)).unwrap();
    assert_eq!(report(&back), changed);
    let plan = Plan::of(&back, (0, 0)).unwrap();
    assert_eq!(plan.selected(0), Some(vec![items[0].shown.clone()]));

    // Cada cosa se deshace de una vez, también la hoja que se creó.
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert_eq!(report(&doc), simple);
    doc.run("edit.undo", serde_json::json!({})).unwrap();
    assert_eq!(doc.wb().sheets.len(), 1);
}

#[test]
fn a_pivot_table_is_sorted_refused_and_deleted() {
    use stem::pivots::{Area, Plan};
    let mut doc = sales();
    let plan = Plan::new(&doc).unwrap();
    doc.put_pivot(&plan).unwrap();
    let names = |doc: &Document| report(doc)[1..3].iter().map(|r| r[0].clone()).collect::<Vec<_>>();
    assert_eq!(names(&doc), ["Norte", "Sur"]);
    doc.select(&[range("B4:B4")], cell("B4"));
    doc.sort_pivot((0, 0), false).unwrap();
    assert_eq!(names(&doc), ["Sur", "Norte"]);
    doc.select(&[range("A4:A4")], cell("A4"));
    doc.sort_pivot((0, 0), false).unwrap();
    assert_eq!(names(&doc), ["Norte", "Sur"]);

    // Lo que hay debajo no se pisa, y la tabla queda como estaba.
    doc.enter(0, cell("A9"), "mío", false, false).unwrap();
    let before = report(&doc);
    let mut plan = Plan::of(&doc, (0, 0)).unwrap();
    plan.add(Area::Rows, 1);
    let error = doc.put_pivot(&plan).unwrap_err();
    assert!(error.contains("A9"), "{error}");
    assert_eq!((report(&doc), doc.edit_text(cell("A9"))), (before, "mío".into()));
    assert_eq!(doc.sheet().pivots[0].rows.len(), 1);

    // Con más filtros que filas libres encima, la tabla baja.
    let mut plan = Plan::new(&{ let mut d = sales(); d.select(&[range("A1:A1")], cell("A1")); d }).unwrap();
    plan.remove(Area::Rows, 0);
    for i in 0..3 {
        plan.add(Area::Filters, i);
    }
    let mut other = sales();
    other.put_pivot(&plan).unwrap();
    assert_eq!(other.sheet().pivots[0].last_range.unwrap().a1(), "A1:B6");

    doc.delete_pivot((0, 0)).unwrap();
    assert!(doc.sheet().pivots.is_empty() && doc.edit_text(cell("A3")).is_empty());
}

#[test]
fn a_pivot_table_shows_its_own_names_and_keeps_what_it_cannot_do() {
    use gridcraft_model::{PivotDateGroup, PivotField, PivotFilter};
    use stem::pivots::{Area, Plan};
    let mut doc = sales();
    let mut plan = Plan::new(&doc).unwrap();
    let rows = plan.table.rows[0].source_col.clone();
    plan.table.rows[0].caption = Some("Zona".into());
    plan.table.rows.push(PivotField { source_col: rows.clone(), date_group: PivotDateGroup::Months, ..Default::default() });
    assert_eq!(plan.names(Area::Rows)[0], "Zona");
    assert_eq!(plan.names(Area::Rows)[1], rows);
    plan.table.rows.remove(1);
    let column = plan.fields.iter().position(|f| f.name == rows).unwrap();
    plan.add(Area::Columns, column);
    assert_eq!((plan.names(Area::Rows).len(), plan.names(Area::Columns).len()), (0, 1));

    // El filtro de una segmentación no se ve en el informe, pero se puede añadir.
    let other = plan.offered(Area::Filters).into_iter().find(|i| *i != column).unwrap();
    let source_col = plan.fields[other].name.clone();
    plan.table.filters.push(PivotFilter { source_col, selected: Some(vec!["x".into()]), off_report: true, ..Default::default() });
    assert!(plan.names(Area::Filters).is_empty() && plan.offered(Area::Filters).contains(&other));
    plan.add(Area::Filters, other);
    assert_eq!((plan.names(Area::Filters).len(), plan.table.filters.len()), (1, 1));

    // Con algo que aquí no se sabe calcular, ni se abre ni se toca.
    doc.put_pivot(&Plan::new(&doc).unwrap()).unwrap();
    let mut plan = Plan::of(&doc, (0, 0)).unwrap();
    let before = report(&doc);
    plan.table.not_modelled = Some("calculated items".into());
    let error = doc.put_pivot(&plan).unwrap_err();
    assert!(!error.contains("PivotTable"), "{error}");
    assert_eq!(report(&doc), before);

    // Con elementos agrupados a mano, tampoco: solo se actualiza.
    use gridcraft_model::{PivotGroupBy, PivotGroups};
    plan.table.not_modelled = None;
    let base = plan.table.rows[0].source_col.clone();
    plan.table.groups.push(PivotGroups { name: format!("{base}2"), base, by: PivotGroupBy::Items(Vec::new()) });
    let grouped = doc.put_pivot(&plan).unwrap_err();
    assert!(!grouped.contains("PivotTable") && grouped != error, "{grouped}");
    assert_eq!(report(&doc), before);
}

#[test]
fn a_pivot_table_groups_its_dates() {
    use gridcraft_model::PivotDateGroup::{Months, None as Each, Quarters, Years};
    use stem::pivots::{Area, Plan};
    let mut doc = Document::blank("Prueba".into());
    let rows = [("Fecha", "Importe"), ("2025-01-07", "10"), ("2025-01-20", "20"), ("2025-06-01", "40"), ("2026-01-15", "80"), ("", "160")];
    for (i, (date, amount)) in rows.iter().enumerate() {
        doc.enter(0, CellRef::new(i as u32, 0), date, false, false).unwrap();
        doc.enter(0, CellRef::new(i as u32, 1), amount, false, false).unwrap();
    }
    doc.select(&[range("A2:A2")], cell("A2"));
    let mut plan = Plan::new(&doc).unwrap();
    assert!(plan.date_groups(Area::Values, 0).is_empty());
    while !plan.names(Area::Rows).is_empty() {
        plan.remove(Area::Rows, 0);
    }
    plan.add(Area::Rows, 0);
    assert_eq!(plan.date_groups(Area::Rows, 0), [Each, Months, Quarters, Years]);

    // Lo que se elegía por sus fechas no vale para los meses, que van dentro de su año.
    plan.table.filters.push(gridcraft_model::PivotFilter { source_col: "Fecha".into(), selected: Some(vec!["x".into()]), ..Default::default() });
    assert_eq!(plan.set_date_group(Area::Rows, 0, Months), 1);
    assert!(plan.table.filters.is_empty());
    let groups = |plan: &Plan, area| (0..plan.names(area).len()).map(|i| plan.date_group(area, i)).collect::<Vec<_>>();
    assert_eq!(groups(&plan, Area::Rows), [Years, Months]);
    assert_eq!(plan.names(Area::Rows), ["Fecha", "Fecha"]);
    assert_eq!(plan.date_groups(Area::Rows, 1), [Months, Quarters]);
    doc.put_pivot(&plan).unwrap();
    let amounts = |doc: &Document| report(doc)[1..].iter().filter_map(|r| r.last()?.parse::<f64>().ok()).collect::<Vec<_>>();
    let nested = amounts(&doc);
    assert!([30.0, 40.0, 70.0, 80.0, 160.0, 310.0].iter().all(|n| nested.contains(n)), "{:?}", report(&doc));

    // Ordenar llega a los dos grupos.
    doc.sort_pivot((0, 0), true).unwrap();
    let table = &doc.sheet().pivots[0];
    assert!(table.rows.iter().all(|f| f.sort == table.rows[0].sort));
    doc.sort_pivot((0, 0), false).unwrap();

    // Al añadirla a las columnas van los años, para ver cada mes de un año y de otro.
    let mut plan = Plan::of(&doc, (0, 0)).unwrap();
    plan.add(Area::Columns, 0);
    assert_eq!((groups(&plan, Area::Rows), groups(&plan, Area::Columns)), (vec![Months], vec![Years]));
    doc.put_pivot(&plan).unwrap();
    let crossed = report(&doc);
    assert!(crossed.iter().any(|r| r.contains(&"30".into()) && r.contains(&"80".into())), "{crossed:?}");

    let path = std::env::temp_dir().join(format!("stem-pivot-dates-{}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let mut back = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(report(&back), crossed);
    back.refresh_pivot((0, 0)).unwrap();
    assert_eq!(report(&back), crossed);
    let mut plan = Plan::of(&back, (0, 0)).unwrap();
    assert_eq!((groups(&plan, Area::Rows), groups(&plan, Area::Columns)), (vec![Months], vec![Years]));
    assert_eq!((plan.names(Area::Rows), plan.names(Area::Columns)), (vec!["Fecha".to_string()], vec!["Fecha".to_string()]));

    // Una tercera vez, los trimestres, entre los años y los meses; y ya no hay más.
    plan.add(Area::Rows, 0);
    assert_eq!(groups(&plan, Area::Rows), [Quarters, Months]);
    assert!(!plan.offered(Area::Rows).contains(&0));
    plan.add(Area::Filters, 0);
    assert!(plan.names(Area::Rows).is_empty() && plan.names(Area::Columns).is_empty());
}

#[test]
fn a_pivot_filter_of_numbers_is_named_as_in_its_list_after_reopening() {
    use stem::pivots::{Area, Plan};
    let mut doc = sales();
    let mut plan = Plan::new(&{ let mut d = sales(); d.select(&[range("A1:A1")], cell("A1")); d }).unwrap();
    let number = plan.fields.iter().rposition(|f| f.numbers).unwrap();
    let column = range(&format!("{0}2:{0}9", ["A", "B", "C", "D", "E", "F"][number]));
    doc.select(&[column], column.start);
    doc.run("home.numberFormat", serde_json::json!({"format": "0.00"})).unwrap();
    doc.select(&[range("A1:A1")], cell("A1"));
    plan = Plan::new(&doc).unwrap();
    plan.add(Area::Filters, number);
    let items = plan.items(&doc, 0);
    assert!(items[0].label.ends_with(".00") || items[0].label.ends_with(",00"), "{items:?}");
    plan.set_filter(0, Some(vec![items[0].label.clone()]));
    doc.put_pivot(&plan).unwrap();
    let path = std::env::temp_dir().join(format!("stem-pivot-number-{}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let back = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    let plan = Plan::of(&back, (0, 0)).unwrap();
    assert_eq!(plan.selected(0), Some(vec![items[0].shown.clone()]));
    assert_eq!(plan.items(&back, 0).iter().filter(|i| i.on).count(), 1);
}
