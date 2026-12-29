//! En su propio proceso, porque cambia el idioma de toda la aplicación.
use stem::{core::CellRef, document::Document};

fn cell(a1: &str) -> CellRef {
    CellRef::parse(a1).unwrap()
}

#[test]
fn a_spanish_csv_comes_and_goes_as_it_was() {
    let path = std::env::temp_dir().join(format!("stem-csv-{}.csv", std::process::id()));
    std::fs::write(&path, b"Nombre;Fecha;Importe\r\nJos\xe9;05/01/2027;1.234,50\r\nAna;06/01/2027;12,5\r\n").unwrap();
    unsafe { std::env::set_var("LC_ALL", "es_ES.UTF-8") };
    let mut doc = Document::open(&path, None).unwrap();
    assert_eq!(doc.region().tag, "es-ES");
    assert_eq!(doc.sheet().value(cell("B2")).as_f64(), Some(46392.0));
    assert_eq!(doc.sheet().value(cell("C2")).as_f64(), Some(1234.5));
    doc.enter(0, cell("C3"), "13,5", false, false).unwrap();
    doc.save(&path).unwrap();
    let saved = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(String::from_utf8_lossy(&saved), String::from_utf8_lossy(b"Nombre;Fecha;Importe\r\nJos\xe9;05/01/2027;1.234,50\r\nAna;06/01/2027;13,5\r\n"));
}
