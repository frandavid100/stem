//! Lo que se pone desde la barra llega al archivo y vuelve igual.
use serde_json::json;
use stem::{document::Document, model::VertAlign};

#[test]
fn hand_written_formats_turned_text_and_scripts_are_kept() {
    let path = std::env::temp_dir().join(format!("stem-formatos-{}.xlsx", std::process::id()));
    let mut doc = Document::blank("Prueba".into());
    let code = stem::numbers::typed("0.0 kg;[Red]-0.0 kg", doc.region()).unwrap();
    for (id, params) in [
        ("range.setValues", json!({"range": "A1:C1", "values": [[2.5, "Norte", "H2O"]]})),
        ("home.numberFormat", json!({"range": "A1", "code": code})),
        ("home.orientation", json!({"range": "B1", "angle": 45})),
        ("home.subscript", json!({"range": "C1", "on": true})),
    ] {
        doc.run(id, params).unwrap();
    }
    doc.save(&path).unwrap();
    let back = Document::open(&path, None).unwrap();
    let style = |cell: &str| back.wb().styles.get(back.sheet().style_id(stem::core::CellRef::parse(cell).unwrap())).clone();
    assert_eq!(style("A1").num_fmt.as_str(), "0.0 \"kg\";[Red]-0.0 \"kg\"");
    assert_eq!(style("B1").align.rotation, 45);
    assert_eq!(style("C1").font.vert, VertAlign::Subscript);
    let _ = std::fs::remove_file(path);
}
