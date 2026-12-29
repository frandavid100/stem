//! Las copias de lo no guardado: se escriben, se listan, se recuperan y se borran.
use serde_json::json;
use std::{fs, path::PathBuf};
use stem::{core::CellRef, document::Document, recovery};

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("stem-recovery-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    folder
}

fn book(text: &str) -> Document {
    let mut doc = Document::blank("Gastos.xlsx".into());
    doc.run("cell.set", json!({"cell": "A1", "input": text})).unwrap();
    doc
}

#[test]
fn an_open_book_is_not_offered_and_a_lost_one_is() {
    let root = folder("lost");
    let doc = book("abono");
    let copy = recovery::Copy::new(&root).unwrap();
    copy.write(doc.wb(), doc.title(), Some("/casa/Gastos.xlsx".as_ref())).unwrap();
    assert!(recovery::list(&root).is_empty(), "sigue abierto");
    // Soltar el bloqueo sin descartar es lo que pasa si el programa se cierra de golpe.
    drop(copy);
    let records = recovery::list(&root);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].name, "Gastos.xlsx");

    let (back, copy) = recovery::recover(&root, &records[0].id).unwrap();
    assert_eq!(back.edit_text(CellRef::new(0, 0)), "abono");
    assert!(back.path.is_none() && back.is_dirty());
    assert_eq!(back.origin.as_deref(), Some("/casa/Gastos.xlsx".as_ref()));
    assert!(recovery::list(&root).is_empty(), "ya la tiene el libro recuperado");
    assert!(recovery::recover(&root, &records[0].id).is_err());
    copy.discard();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    copy.write(back.wb(), "x", None).unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0, "una escritura tardía no la resucita");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn discarding_leaves_the_others_and_unfinished_ones_are_cleaned() {
    let root = folder("discard");
    for text in ["uno", "dos"] {
        recovery::Copy::new(&root).unwrap().write(book(text).wb(), text, None).unwrap();
    }
    drop(recovery::Copy::new(&root).unwrap());
    let records = recovery::list(&root);
    assert_eq!(records.len(), 2);
    recovery::discard(&root, &records[0].id);
    assert_eq!(recovery::list(&root), records[1..]);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    assert!(recovery::preview(&records[1]).is_some());
    fs::remove_dir_all(root).unwrap();
}
