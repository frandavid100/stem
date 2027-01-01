//! Datos de una carpeta y de otros libros: cómo llegan, cómo se insertan y cómo se actualizan.
use serde_json::json;
use std::path::PathBuf;
use stem::{
    core::{CellRef, Value},
    document::Document,
    model::query::StepOp,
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
    let params = json!({"source": look.source, "steps": look.steps, "sheet": doc.sheet().name, "cell": "A1"});
    let done = doc.insert_data("query.create", params, &look.amounts).unwrap();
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
    assert_eq!((look.rows, look.extensions[0].clone()), (2, ("csv".to_string(), 2)));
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
    assert!(look.headers && look.rows == 1);
    let look = queries::look(doc.wb(), &Choice { headers: Some(false), ..choice }).unwrap();
    assert!(!look.headers && look.rows == 2);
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
    doc.insert_data("query.edit", json!({"name": name, "source": look.source, "steps": look.steps, "refresh": true}), &look.amounts).unwrap();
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
