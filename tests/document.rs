use stem::{core::CellRef, document::Document, risks::Risk};

fn cell(a1: &str) -> CellRef {
    CellRef::parse(a1).unwrap()
}

#[test]
fn what_is_written_survives_saving_and_opening() {
    let path = std::env::temp_dir().join(format!("stem-prueba-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Prueba".into());
    assert!(!doc.is_dirty());
    doc.enter(0, cell("A1"), "12", false).unwrap();
    doc.enter(0, cell("A2"), "=A1*2", false).unwrap();
    doc.enter(0, cell("A3"), "camión", false).unwrap();
    assert!(doc.is_dirty());
    doc.save(&path).unwrap();
    assert!(!doc.is_dirty());
    let back = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(!back.is_dirty() && back.risks.is_empty());
    assert_eq!(back.sheet().value(cell("A2")).as_f64(), Some(24.0));
    assert_eq!(back.edit_text(cell("A2")), "=A1*2");
    assert_eq!(back.edit_text(cell("A3")), "camión");
}

#[test]
fn a_table_can_be_filtered_and_cleared() {
    let mut doc = Document::blank("Prueba".into());
    for (c, text) in [("A1", "Fruta"), ("B1", "Kilos"), ("A2", "Pera"), ("B2", "3"), ("A3", "Uva"), ("B3", "5")] {
        doc.enter(0, cell(c), text, false).unwrap();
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
    assert!(!doc.risks.contains(&Risk::ImportOnly));
}

#[test]
fn a_workbook_becomes_a_pdf() {
    let mut doc = Document::blank("Prueba".into());
    doc.enter(0, cell("A1"), "Hola", false).unwrap();
    let path = std::env::temp_dir().join(format!("stem-prueba-{}.pdf", std::process::id()));
    doc.run("file.exportPdf", serde_json::json!({"path": path.to_string_lossy(), "sheets": "all"})).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(bytes.starts_with(b"%PDF"));
    // Imprimir entrega el mismo PDF en base64.
    assert!(doc.run("file.print", serde_json::json!({"sheets": "active"})).unwrap()["base64"].is_string());
}
