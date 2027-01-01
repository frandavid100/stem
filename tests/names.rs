use serde_json::json;
use stem::{
    core::{CellRef, RangeRef},
    document::Document,
    names,
};

fn cell(a1: &str) -> CellRef {
    CellRef::parse(a1).unwrap()
}

fn select(doc: &mut Document, ranges: &[&str]) {
    let ranges: Vec<_> = ranges.iter().map(|r| RangeRef::parse(r).unwrap()).collect();
    doc.select(&ranges, ranges[0].start);
}

fn book() -> Document {
    let mut doc = Document::blank("Prueba".into());
    for (c, text) in [("A1", "2"), ("A2", "3"), ("A3", "4"), ("C1", "10")] {
        doc.enter(0, cell(c), text, false, false).unwrap();
    }
    doc
}

fn number(doc: &Document, at: &str) -> Option<f64> {
    doc.sheet().value(cell(at)).as_f64()
}

#[test]
fn selected_cells_get_a_name_that_formulas_and_files_keep() {
    let mut doc = book();
    doc.run("sheet.rename", json!({"sheet": 0, "name": "Año, 'uno' y dos"})).unwrap();
    select(&mut doc, &["A1:A3", "C1"]);
    assert_eq!(names::name_selection(&mut doc, "Ventas").unwrap(), "A1:A3, C1");
    assert_eq!(names::of_selection(&doc).as_deref(), Some("Ventas"));
    doc.enter(0, cell("E1"), "=SUM(Ventas)", false, false).unwrap();
    assert_eq!(number(&doc, "E1"), Some(19.0));
    assert!(names::name_selection(&mut doc, "ventas").is_err() && names::name_selection(&mut doc, "Mis ventas").is_err());
    assert_eq!(names::starting_with(&doc, "ven"), ["Ventas"]);

    names::change(&mut doc, 0, "Total_1", Some("A1:A2")).unwrap();
    assert_eq!((doc.edit_text(cell("E1")).as_str(), number(&doc, "E1")), ("=SUM(Total_1)", Some(5.0)));
    let path = std::env::temp_dir().join(format!("stem-nombres-{}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let mut doc = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(names::cells(doc.wb(), &doc.wb().names[0]).unwrap(), (0, vec![RangeRef::parse("A1:A2").unwrap()]));
    names::delete(&mut doc, 0).unwrap();
    assert!(doc.wb().names.is_empty() && doc.sheet().value(cell("E1")).is_error());
    doc.run("edit.undo", json!({})).unwrap();
    assert_eq!(number(&doc, "E1"), Some(5.0));
}

#[test]
fn a_name_that_moves_with_the_cell_still_does_after_renaming_it() {
    let mut doc = book();
    select(&mut doc, &["A1"]);
    doc.run("formulas.defineName", json!({"name": "Aqui", "refersTo": "=Sheet1!B1"})).unwrap();
    let before = doc.wb().names[0].formula.clone();
    select(&mut doc, &["D7"]);
    names::change(&mut doc, 0, "Alli", None).unwrap();
    assert_eq!((doc.wb().names[0].name.as_str(), &doc.wb().names[0].formula), ("Alli", &before));
    assert_eq!(doc.selection().active, cell("D7"));
}

#[test]
fn whole_columns_merged_cells_and_wrong_text() {
    let mut doc = book();
    let wb = doc.wb().clone();
    let sheet = wb.sheets[0].name.clone();
    for (text, formula) in [("B:C", "!$B:$C"), ("2:3", "!$2:$3"), ("$D$4", "!$D$4")] {
        let (_, ranges) = names::parse(&wb, Some(0), text).unwrap();
        let written = names::formula(&sheet, &ranges);
        assert!(written.ends_with(formula), "{written}");
        assert_eq!(names::parse(&wb, None, &written), Some((0, ranges)));
    }
    assert!(names::parse(&wb, Some(0), "").is_none() && names::parse(&wb, Some(0), "B2:").is_none() && names::parse(&wb, None, "0.21").is_none());
    assert!(names::looks_like_name("Ventas") && !names::looks_like_name("Hoja9!A1") && !names::looks_like_name("7B"));
    doc.run("home.mergeCells", json!({"range": "A1:B2"})).unwrap();
    select(&mut doc, &["A1:B2"]);
    assert_eq!(names::name_selection(&mut doc, "Título").unwrap(), "A1");
    assert_eq!(names::of_selection(&doc).as_deref(), Some("Título"));
}
