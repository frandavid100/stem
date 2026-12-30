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
    copy.write(doc.wb(), doc.title(), Some("/casa/Gastos.xlsx".as_ref()), None, &[]).unwrap();
    assert!(recovery::list(&root).is_empty(), "sigue abierto");
    // Soltar el bloqueo sin descartar es lo que pasa si el programa se cierra de golpe.
    drop(copy);
    let records = recovery::list(&root);
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].name, "Gastos.xlsx");
    assert!(!records[0].locked);

    let (back, copy) = recovery::recover(&root, &records[0].id, None).unwrap();
    assert_eq!(back.edit_text(CellRef::new(0, 0)), "abono");
    assert!(back.path.is_none() && back.is_dirty());
    assert_eq!(back.origin.as_deref(), Some("/casa/Gastos.xlsx".as_ref()));
    assert!(recovery::list(&root).is_empty(), "ya la tiene el libro recuperado");
    assert!(recovery::recover(&root, &records[0].id, None).is_err());
    copy.discard();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    copy.write(back.wb(), "x", None, None, &[]).unwrap();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0, "una escritura tardía no la resucita");
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn discarding_leaves_the_others_and_unfinished_ones_are_cleaned() {
    let root = folder("discard");
    for text in ["uno", "dos"] {
        recovery::Copy::new(&root).unwrap().write(book(text).wb(), text, None, None, &[]).unwrap();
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

#[test]
fn the_copy_of_a_protected_book_needs_its_password() {
    let root = folder("locked");
    let mut doc = book("secreto");
    doc.set_password(Some("clave")).unwrap();
    recovery::Copy::new(&root).unwrap().write(doc.wb(), doc.title(), None, doc.password(), &[]).unwrap();
    let records = recovery::list(&root);
    assert!(records[0].locked);
    assert!(recovery::preview(&records[0]).is_none(), "no enseña lo que hay dentro");
    let with = |p| recovery::recover(&root, &records[0].id, p);
    assert!(matches!(with(None), Err(stem::document::OpenError::NeedsPassword)));
    assert!(matches!(with(Some("otra")), Err(stem::document::OpenError::WrongPassword)));
    let (back, copy) = with(Some("clave")).unwrap();
    assert_eq!(back.edit_text(CellRef::new(0, 0)), "secreto");
    assert!(back.password().is_some() && back.is_dirty());
    copy.discard();
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_file_that_did_not_fit_is_not_forgotten() {
    let root = folder("cut");
    let path = std::env::temp_dir().join(format!("stem-cut-{}.csv", std::process::id()));
    for (text, whole) in [("1,2\n".repeat(1_048_580), false), (format!("1{}\n", ",1".repeat(16_390)), false), ("1,2\n".repeat(1_048_576), true)] {
        fs::write(&path, &text).unwrap();
        let mut doc = Document::open(&path, None).unwrap();
        assert_eq!((doc.losses().is_empty(), doc.not_read().is_none()), (whole, whole));
        if whole {
            continue;
        }
        let copy = recovery::Copy::new(&root).unwrap();
        copy.write(&doc.wb().clone(), doc.title(), Some(&path), None, &doc.cut).unwrap();
        drop(copy);
        let (back, copy) = recovery::recover(&root, &recovery::list(&root)[0].id, None).unwrap();
        assert_eq!((back.losses(), back.original()), (doc.losses(), Some(path.as_path())));
        assert!(back.not_read().is_some());
        copy.discard();
        // Quien ha dicho que sí a guardar encima ya no tiene nada más que perder.
        doc.save(&path).unwrap();
        assert!(doc.losses().is_empty() && doc.not_read().is_none());
    }
    fs::remove_file(path).unwrap();
    let _ = fs::remove_dir_all(root);
}
