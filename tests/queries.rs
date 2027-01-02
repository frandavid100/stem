//! Datos de una carpeta y de otros libros: cómo llegan, cómo se insertan y cómo se actualizan.
use serde_json::json;
use std::path::PathBuf;
use stem::{
    arrange::{Condition, Group, Shape},
    core::{CellRef, Value},
    document::Document,
    engine::{cmd::query, query::read_ahead},
    model::query::{AggOp, FilterOp, StepOp},
    queries::{self, Choice},
};

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        // Los números de las pruebas están escritos como en España.
        static REGION: std::sync::Once = std::sync::Once::new();
        REGION.call_once(|| unsafe { std::env::set_var("LC_ALL", "es_ES.UTF-8") });
        let path = std::env::temp_dir().join(format!("stem-datos-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
    fn write(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn insert(doc: &mut Document, choice: &Choice) -> String {
    let look = queries::look(doc.wb(), choice).unwrap();
    doc.session.query_sources = look.read.clone();
    let params = json!({"source": look.source, "steps": look.steps(), "sheet": doc.sheet().name, "cell": "A1"});
    let done = doc.insert_data("query.create", params, &look.arranged.amounts).unwrap();
    doc.session.query_sources = Vec::new();
    done["query"].as_str().unwrap().to_string()
}

fn cell(doc: &Document, at: &str) -> Value {
    doc.sheet().value(CellRef::parse(at).unwrap())
}

#[test]
fn a_folder_becomes_a_table_and_an_update_brings_its_new_files() {
    let folder = Folder::new("carpeta");
    folder.write("enero.csv", "Producto;Importe\nCafé;1250,5\n");
    folder.write("febrero.csv", "Producto;Importe\nTé;3\n");
    folder.write("leeme.txt", "no son datos");
    let mut doc = Document::blank("Prueba".into());
    let choice = Choice::new(folder.0.clone(), true);
    let look = queries::look(doc.wb(), &choice).unwrap();
    assert_eq!((look.arranged.result.rows, look.extensions[0].clone()), (2, ("csv".to_string(), 2)));
    let name = insert(&mut doc, &choice);
    assert_eq!((cell(&doc, "B2"), cell(&doc, "C2"), cell(&doc, "C3")), (Value::text("Café"), Value::number(1250.5), Value::number(3.0)));
    let code = |doc: &Document, at: &str| doc.wb().styles.get(doc.sheet().style_id(CellRef::parse(at).unwrap())).num_fmt.as_str().to_string();
    assert_eq!(code(&doc, "C3"), queries::AMOUNT);
    // Insertar es un solo paso.
    assert_eq!(doc.state().undo.len(), 1);
    folder.write("marzo.csv", "Producto;Importe\nAzúcar;7,25\n");
    doc.run("query.refresh", json!({"name": name})).unwrap();
    assert_eq!(cell(&doc, "C4"), Value::number(7.25));
    assert_eq!(code(&doc, "C4"), queries::AMOUNT);
}

#[test]
fn without_titles_the_first_row_is_data() {
    let folder = Folder::new("titulos");
    let path = folder.write("datos.csv", "Producto;Importe\nCafé;2\n");
    let doc = Document::blank("Prueba".into());
    let choice = Choice::new(path, false);
    let look = queries::look(doc.wb(), &choice).unwrap();
    assert!(look.headers && look.arranged.result.rows == 1);
    let look = queries::look(doc.wb(), &Choice { headers: Some(false), ..choice }).unwrap();
    assert!(!look.headers && look.arranged.result.rows == 2);
}

#[test]
fn a_workbook_offers_its_sheets_and_its_source_can_change() {
    let folder = Folder::new("libro");
    let mut other = Document::blank("Otro".into());
    other.enter(0, CellRef::new(0, 0), "Ciudad", false, false).unwrap();
    other.enter(0, CellRef::new(1, 0), "Valencia", false, false).unwrap();
    other.run("home.insertSheet", json!({"name": "Segunda"})).unwrap();
    other.enter(1, CellRef::new(0, 0), "Ciudad", false, false).unwrap();
    other.enter(1, CellRef::new(1, 0), "Alicante", false, false).unwrap();
    let path = folder.0.join("otro.xlsx");
    other.save(&path).unwrap();
    let mut doc = Document::blank("Prueba".into());
    let choice = Choice::new(path, false);
    let look = queries::look(doc.wb(), &choice).unwrap();
    assert_eq!(look.items.iter().filter(|i| i.kind == "sheet").count(), 2);
    let name = insert(&mut doc, &choice);
    assert_eq!(cell(&doc, "A2"), Value::text("Valencia"));

    let saved = doc.wb().queries[0].clone();
    let before = Choice::of(&saved.source, &saved.steps).unwrap();
    assert!(before.headers == Some(true) && saved.steps.iter().any(|s| s.op == StepOp::PromoteHeaders));
    let look = queries::look(doc.wb(), &Choice { item: Some(("Segunda".into(), "sheet".into())), ..before }).unwrap();
    doc.insert_data("query.edit", json!({"name": name, "source": look.source, "steps": look.steps(), "refresh": true}), &look.arranged.amounts).unwrap();
    assert_eq!(cell(&doc, "A2"), Value::text("Alicante"));
    assert_eq!(doc.sheet().tables.len(), 1);
}

#[test]
fn a_saved_workbook_asks_before_it_reads_other_files() {
    let folder = Folder::new("permiso");
    let data = folder.write("datos.csv", "Producto;Importe\nCafé;2\n");
    let mut doc = Document::blank("Prueba".into());
    let name = insert(&mut doc, &Choice::new(data, false));
    let path = folder.0.join("libro.xlsx");
    doc.save(&path).unwrap();
    let mut doc = Document::open(&path, None).unwrap();
    assert!(!doc.state().queries_allowed);
    assert!(doc.run("query.refresh", json!({"name": name})).is_err());
    doc.run("query.allow", json!({})).unwrap();
    doc.run("query.refresh", json!({"name": name})).unwrap();
}

#[test]
fn problems_name_the_file_or_the_column() {
    let folder = Folder::new("fallos");
    let mut doc = Document::blank("Prueba".into());
    let data = folder.write("datos.csv", "Producto;Importe\nCafé;2\n");
    let name = insert(&mut doc, &Choice::new(data.clone(), false));
    std::fs::write(&data, "Producto;Total\nCafé;2\n").unwrap();
    let e = queries::explain(&doc.run("query.refresh", json!({"name": name})).unwrap_err());
    assert!(e.contains("Importe") && !e.contains("wasn't found"), "{e}");
    std::fs::remove_file(&data).unwrap();
    let e = queries::explain(&doc.run("query.refresh", json!({"name": name})).unwrap_err());
    assert!(e.contains("datos.csv") && !e.contains("os error"), "{e}");
    assert!(queries::look(doc.wb(), &Choice::new(folder.0.join("nada"), true)).is_err());
}

#[test]
fn where_the_files_of_another_computer_would_be() {
    assert_eq!(queries::name_of(r"C:\Datos\Ventas\\"), "Ventas");
    assert!(queries::is_file(r"C:\Datos\tiendas.XLSX") && !queries::is_file(r"C:\Datos\Ventas 1.5"));
    // En Windows, lo que se añade lleva sus barras.
    let moved = |other| queries::moved(other, r"C:\Datos\Ventas", "/casa/Docs/ventas").map(|p| p.replace('\\', "/"));
    assert_eq!(moved(r"c:\datos\Tiendas\norte.xlsx").as_deref(), Some("/casa/Docs/Tiendas/norte.xlsx"));
    assert_eq!(moved(r"C:\Datos\Ventas\enero.csv").as_deref(), Some("/casa/Docs/ventas/enero.csv"));
    assert_eq!(moved(r"D:\Otra\cosa.csv"), None);
    // Con otro nombre no se sabe dónde está lo demás.
    assert_eq!(queries::moved(r"C:\Datos\Tiendas", r"C:\Datos\Ventas", "/casa/Docs/2026"), None);
}

/// Como escribe Excel la consulta de una carpeta, con su archivo de muestra.
const MADE_IN_EXCEL: &str = r#"shared #"Sample File" = let Source = Folder.Files("C:\Datos\Ventas"), Navigation1 = Source{0}[Content] in Navigation1;

shared #"Transform File" = let
    Source = (Parameter1) => let
        Source = Csv.Document(Parameter1,[Delimiter=";", Encoding=65001, QuoteStyle=QuoteStyle.None]),
        #"Promoted Headers" = Table.PromoteHeaders(Source, [PromoteAllScalars=true])
    in
        #"Promoted Headers"
in
    Source;

shared Sales = let
    Source = Folder.Files("C:\Datos\Ventas"),
    #"Invoke Custom Function1" = Table.AddColumn(Source, "Transform File", each #"Transform File"([Content])),
    #"Removed Other Columns1" = Table.SelectColumns(#"Invoke Custom Function1", {"Transform File"}),
    #"Expanded Table Column1" = Table.ExpandTableColumn(#"Removed Other Columns1", "Transform File", Table.ColumnNames(#"Transform File"(#"Sample File"))),
    #"Changed Type" = Table.TransformColumnTypes(#"Expanded Table Column1",{{"Region", type text}, {"Amount", type number}})
in
    #"Changed Type";"#;

#[test]
fn a_workbook_made_in_excel_is_updated_from_the_folder_of_this_computer() {
    let folder = Folder::new("excel");
    folder.write("enero.csv", "Region;Amount\nNorte;10,5\n");
    folder.write("febrero.csv", "Region;Amount\nSur;20\nEste;30\n");
    let book = std::env::temp_dir().join(format!("stem-excel-{}.xlsx", std::process::id()));
    std::fs::write(&book, gridcraft_xlsx::testing::power_query_workbook(MADE_IN_EXCEL)).unwrap();
    let mut doc = Document::open(&book, None).unwrap();
    std::fs::remove_file(&book).unwrap();
    assert_eq!(query::places_read(doc.wb(), Some("Sales")), [r"C:\Datos\Ventas"]);
    doc.run("query.allow", json!({})).unwrap();
    let read = |doc: &Document| read_ahead(doc.wb(), query::sources_read(doc.state(), Some("Sales")));
    let why = queries::explain(&read(&doc).unwrap_err());
    assert!(why.contains("Ventas") && !why.contains("Error"), "{why}");

    doc.run("query.relocate", json!({"from": r"C:\Datos\Ventas", "to": folder.0})).unwrap();
    doc.session.query_sources = read(&doc).unwrap();
    // Ya no hace falta leerlos.
    std::fs::remove_dir_all(&folder.0).unwrap();
    doc.run("query.refresh", json!({"name": "Sales"})).unwrap();
    assert_eq!(["A2", "B2", "A4", "B4"].map(|at| cell(&doc, at)), [Value::text("Norte"), Value::number(10.5), Value::text("Este"), Value::number(30.0)]);
}

#[test]
fn what_stem_cannot_repeat_from_excel_is_named() {
    let why = queries::explain("Expression.Error: The M function 'Table.Profile' isn't supported yet.");
    assert!(why.contains("Table.Profile") && !why.contains("Error"), "{why}");
}

#[test]
fn a_workbook_with_an_error_or_a_note_among_its_numbers_keeps_them() {
    let folder = Folder::new("mezcla");
    let mut other = Document::blank("Otro".into());
    for (at, text) in [("A1", "Ventas"), ("B1", "Fecha"), ("A2", "1250,5"), ("B2", "03/02/2026"), ("A3", "#N/A"), ("B3", "pendiente"), ("A4", "10"), ("B4", "04/02/2026")] {
        other.enter(0, CellRef::parse(at).unwrap(), text, false, false).unwrap();
    }
    let path = folder.0.join("otro.xlsx");
    other.save(&path).unwrap();
    let mut doc = Document::blank("Prueba".into());
    insert(&mut doc, &Choice::new(path, false));
    assert_eq!((cell(&doc, "A2"), cell(&doc, "A3"), cell(&doc, "A4")), (Value::number(1250.5), Value::Empty, Value::number(10.0)));
    assert_eq!((cell(&doc, "B2"), cell(&doc, "B3")), (Value::number(46056.0), Value::text("pendiente")));
    assert_eq!(doc.wb().styles.get(doc.sheet().style_id(CellRef::parse("B2").unwrap())).num_fmt.as_str(), "m/d/yyyy");
}

const SALES: &str = "Fecha;Tienda;Producto;Importe\n04/01/2026;Valencia;Café;10,5\n05/01/2026;Madrid;Café;2\n06/01/2026;Valencia;Té;3\n07/02/2026;Valencia;Café;1,5\n";

fn when(column: &str, op: FilterOp, value: Option<&str>) -> Condition {
    Condition { column: column.into(), op, value: value.map(str::to_string) }
}

fn rows(doc: &Document, choice: &Choice, conditions: Vec<Condition>) -> usize {
    let shape = Some(Shape { conditions, ..Shape::default() });
    queries::look(doc.wb(), &Choice { shape, ..choice.clone() }).unwrap().arranged.result.rows
}

#[test]
fn rows_are_chosen_with_values_written_as_in_the_sheet() {
    let folder = Folder::new("filas");
    let choice = Choice::new(folder.write("ventas.csv", SALES), false);
    let doc = Document::blank("Prueba".into());
    let count = |c| rows(&doc, &choice, vec![c]);
    assert_eq!(count(when("Tienda", FilterOp::Equals, Some("Valencia"))), 3);
    // No hace falta acertar con las mayúsculas.
    assert_eq!(count(when("Tienda", FilterOp::Equals, Some("valencia "))), 3);
    assert_eq!(count(when("Importe", FilterOp::GreaterThan, Some("1,5"))), 3);
    assert_eq!(count(when("Fecha", FilterOp::LessThan, Some("1/2/2026"))), 3);
    assert_eq!(count(when("Fecha", FilterOp::Equals, None)), 0);
    // Lo que falta por escribir, o no se entiende, todavía no quita nada.
    assert_eq!(count(when("Importe", FilterOp::Equals, Some(""))), 4);
    assert_eq!(count(when("Importe", FilterOp::Equals, Some("mucho"))), 4);
    assert_eq!(rows(&doc, &choice, vec![when("Tienda", FilterOp::Equals, Some("Valencia")), when("Producto", FilterOp::Equals, Some("Té"))]), 1);
}

/// Lo elegido en la consulta que ya está en el libro.
fn again(doc: &Document) -> Choice {
    let query = &doc.wb().queries[0];
    Choice { gone: query.load.removed.clone(), ..Choice::of(&query.source, &query.steps).unwrap() }
}

fn apply(doc: &mut Document, choice: &Choice) {
    let look = queries::look(doc.wb(), choice).unwrap();
    let name = doc.wb().queries[0].name.clone();
    doc.run("query.allow", json!({})).unwrap();
    doc.insert_data("query.edit", json!({"name": name, "source": look.source, "steps": look.steps(), "refresh": true, "restoreColumns": true}), &look.arranged.amounts).unwrap();
}

#[test]
fn what_was_chosen_is_there_when_the_window_opens_again() {
    let folder = Folder::new("otra-vez");
    let choice = Choice::new(folder.write("ventas.csv", SALES), false);
    let mut doc = Document::blank("Prueba".into());
    let shape = Shape {
        conditions: vec![when("Tienda", FilterOp::Equals, Some("Valencia")), when("Importe", FilterOp::GreaterOrEqual, Some("1,5")), when("Fecha", FilterOp::GreaterThan, Some("03/01/2026"))],
        columns: Some(vec!["Producto".into(), "Importe".into()]),
        group: Some(Group { by: "Producto".into(), totals: vec![("Importe".into(), AggOp::Sum)], count: Some("Filas".into()) }),
    };
    insert(&mut doc, &Choice { shape: Some(shape.clone()), ..choice });
    assert_eq!((cell(&doc, "A2"), cell(&doc, "B2"), cell(&doc, "C2"), cell(&doc, "A3")), (Value::text("Café"), Value::number(12.0), Value::number(2.0), Value::text("Té")));
    assert_eq!(doc.wb().styles.get(doc.sheet().style_id(CellRef::parse("B3").unwrap())).num_fmt.as_str(), queries::AMOUNT);
    let open = again(&doc);
    assert_eq!(queries::look(doc.wb(), &open).unwrap().shape, shape);
    // Al volver a tratar la primera fila como datos, esas columnas ya no existen.
    let look = queries::look(doc.wb(), &Choice { headers: Some(false), steps: None, shape: Some(shape), ..open.clone() }).unwrap();
    assert_eq!((look.shape.clone(), look.arranged.result.rows), (Shape::default(), 5));
    // Y se puede volver a traer todo.
    apply(&mut doc, &Choice { shape: Some(Shape::default()), ..open });
    let table = &doc.sheet().tables[0];
    assert_eq!((table.range.height(), table.columns.len()), (5, 4));
}

#[test]
fn a_column_deleted_from_the_table_can_come_back() {
    let folder = Folder::new("borrada");
    let choice = Choice::new(folder.write("ventas.csv", SALES), false);
    let mut doc = Document::blank("Prueba".into());
    let name = insert(&mut doc, &choice);
    doc.run("home.deleteColumns", json!({"range": "B:B"})).unwrap();
    doc.run("query.allow", json!({})).unwrap();
    doc.run("query.refresh", json!({"name": name})).unwrap();
    let open = again(&doc);
    let look = queries::look(doc.wb(), &open).unwrap();
    assert!(!look.shape.chosen(&look.columns).contains(&"Tienda".to_string()));
    apply(&mut doc, &open);
    assert_eq!(doc.sheet().tables[0].columns.len(), 3);
    let open = again(&doc);
    apply(&mut doc, &Choice { shape: Some(Shape::default()), ..open });
    assert!(doc.sheet().tables[0].columns.iter().any(|c| c.name == "Tienda"));
}

/// En Flatpak, el libro y la carpeta en la que está tienen rutas distintas.
#[test]
fn a_summary_beside_its_data_does_not_read_itself() {
    let (folder, other) = (Folder::new("junto"), Folder::new("enlace"));
    let mut data = Document::blank("Datos".into());
    for (at, text) in [("A1", "Ciudad"), ("B1", "Ventas"), ("A2", "Valencia"), ("B2", "5")] {
        data.enter(0, CellRef::parse(at).unwrap(), text, false, false).unwrap();
    }
    data.save(&folder.0.join("datos.xlsx")).unwrap();
    let choice = Choice::new(folder.0.clone(), true);
    let mut doc = Document::blank("Resumen".into());
    let name = insert(&mut doc, &choice);
    let own = other.0.join("resumen.xlsx");
    doc.save(&own).unwrap();
    std::fs::hard_link(&own, folder.0.join("resumen.xlsx")).unwrap();
    let mut doc = Document::open(&own, None).unwrap();
    doc.run("query.allow", json!({})).unwrap();
    let done = doc.run("query.refresh", json!({"name": name})).unwrap();
    assert_eq!((&done["rows"], queries::look(doc.wb(), &choice).unwrap().extensions), (&json!(1), vec![("xlsx".to_string(), 1)]));
}

/// Una columna nueva en los archivos no cambia lo que suman las fórmulas.
#[test]
fn a_new_column_in_the_files_leaves_the_formulas_on_theirs() {
    let folder = Folder::new("columna");
    folder.write("a.csv", "Ciudad;Ventas\nValencia;5\nAlicante;7\n");
    let choice = Choice::new(folder.0.clone(), true);
    let mut doc = Document::blank("Libro".into());
    let name = insert(&mut doc, &choice);
    let typed = [("D1", "Doble"), ("D2", "=C2*2"), ("D3", "=C3*2"), ("J1", "=SUM(D2:D3)"), ("J2", "=SUM(C2:D3)"), ("J3", "=SUM(D:D)")];
    for (at, text) in typed {
        doc.enter(0, CellRef::parse(at).unwrap(), text, false, false).unwrap();
    }
    let sums = |doc: &Document| ["J1", "J2", "J3"].map(|at| doc.sheet().value(CellRef::parse(at).unwrap()));
    let before = sums(&doc);
    assert_eq!(before, [24.0, 36.0, 24.0].map(Value::Number));
    let book = folder.0.join("libro.xlsx");
    doc.save(&book).unwrap();
    folder.write("a.csv", "Ciudad;Nota;Ventas\nValencia;x;5\nAlicante;y;7\n");
    let mut doc = Document::open(&book, None).unwrap();
    doc.run("query.allow", json!({})).unwrap();
    doc.run("query.refresh", json!({"name": name})).unwrap();
    assert_eq!(sums(&doc), before);
}

/// Un total que se deja fuera lo que no se ha podido leer parecería bueno: la celda queda vacía y se cuenta.
#[test]
fn a_total_with_a_cell_that_cannot_be_read_is_empty() {
    let folder = Folder::new("totales");
    folder.write("a.csv", "Producto;Importe\nCafé;10\nCafé;5\nTé;3\n");
    let mut choice = Choice::new(folder.0.clone(), true);
    choice.shape = Some(Shape {
        group: Some(Group { by: "Producto".into(), totals: vec![("Importe".into(), AggOp::Sum)], count: None }),
        ..Shape::default()
    });
    let mut doc = Document::blank("Libro".into());
    let name = insert(&mut doc, &choice);
    assert_eq!((cell(&doc, "B2"), cell(&doc, "B3")), (Value::Number(15.0), Value::Number(3.0)));
    folder.write("a.csv", "Producto;Importe\nCafé;10\nCafé;pendiente\nTé;3\n");
    let done = doc.run("query.refresh", json!({"name": name})).unwrap();
    assert_eq!(done["errors"], json!(1));
    assert_eq!((cell(&doc, "B2"), cell(&doc, "B3")), (Value::Empty, Value::Number(3.0)));
}
