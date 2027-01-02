use serde_json::json;
use stem::{
    core::{CellRef, RangeRef},
    document::Document,
    names, protect,
};

fn cell(a1: &str) -> CellRef {
    CellRef::parse(a1).unwrap()
}

fn ranges(text: &str) -> Vec<RangeRef> {
    text.split(',').map(|r| RangeRef::parse(r).unwrap()).collect()
}

fn free(doc: &Document) -> String {
    names::text(&protect::free_cells(doc.wb(), doc.sheet()).unwrap())
}

fn locked(doc: &Document, at: &str) -> bool {
    protect::is_locked(doc.wb(), doc.sheet(), cell(at))
}

#[test]
fn only_the_chosen_cells_change_and_the_file_says_so() {
    let mut doc = Document::blank("Prueba".into());
    doc.enter(0, cell("A1"), "1", false, false).unwrap();
    assert!(!locked(&doc, "A1") && free(&doc).is_empty());
    protect::protect(&mut doc, 0, Some(&ranges("B2:C4,E:E")), "clave").unwrap();
    assert!(locked(&doc, "A1") && !locked(&doc, "C3") && !locked(&doc, "E900"));
    assert_eq!(doc.enter(0, cell("A1"), "2", false, false).unwrap_err(), protect::refusal());
    assert_eq!(doc.run("home.bold", json!({"range": "B2"})).unwrap_err(), protect::refusal());
    doc.enter(0, cell("C3"), "5", false, false).unwrap();
    assert!(protect::protect(&mut doc, 0, None, "").is_err(), "no se cambia la contraseña sin saberla");

    let path = std::env::temp_dir().join(format!("stem-protegida-{}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let mut doc = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(free(&doc), "E:E, B2:C4");
    assert!(locked(&doc, "A1") && protect::has_password(doc.sheet()));
    assert!(protect::unprotect(&mut doc, 0, "otra").is_err() && locked(&doc, "A1"));
    protect::unprotect(&mut doc, 0, "clave").unwrap();
    assert!(!locked(&doc, "A1"));
    // Al protegerla otra vez, lo que se quita de la lista vuelve a quedar fijo.
    protect::protect(&mut doc, 0, Some(&ranges("B2")), "").unwrap();
    assert!(!locked(&doc, "B2") && locked(&doc, "C3") && locked(&doc, "E900"));
}

#[test]
fn protecting_is_undone_at_once() {
    let mut doc = Document::blank("Prueba".into());
    let steps = doc.state().undo.len();
    protect::protect(&mut doc, 0, Some(&ranges("B2:B3")), "").unwrap();
    assert_eq!(doc.state().undo.len(), steps + 1);
    doc.run("edit.undo", json!({})).unwrap();
    assert!(!doc.sheet().is_protected() && free(&doc).is_empty());
}
