//! Insertar formas y cambiarlas sin perder lo que trae su archivo.
use gridcraft_xlsx::{ShapeText, figure, shape_text};
use serde_json::json;
use stem::{
    document::Document,
    model::{Shape, ShapeKind},
    shapes::{self, Look},
};

fn saved(doc: &mut Document, name: &str) -> Document {
    let path = std::env::temp_dir().join(format!("stem-formas-{}-{name}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let again = Document::open(&path, None).ok().unwrap();
    let _ = std::fs::remove_file(path);
    again
}

fn shape(doc: &Document, id: u32) -> Shape {
    shapes::find(doc, id).unwrap().clone()
}

#[test]
fn what_is_inserted_is_written_in_and_saved() {
    let mut doc = Document::blank("Prueba".into());
    for kind in shapes::KINDS.into_iter().chain(["textBox"]) {
        let steps = doc.state().undo.len();
        let id = doc.insert_shape(kind).unwrap();
        assert_eq!(doc.state().undo.len(), steps + 1);
        let inside = !matches!(kind, "line" | "arrow");
        assert_eq!(shapes::has_inside(&shape(&doc, id)), inside, "{kind}");
        assert_eq!(shapes::slope(&shape(&doc, id), figure(&shape(&doc, id)).as_deref()), (!inside).then_some(true), "{kind}");
        if inside {
            // Lo que se escriba en una forma de color será blanco.
            let white = shapes::style(&shape(&doc, id)).font.color.resolve(&doc.wb().theme) == Some([255; 3]);
            assert_eq!(white, kind != "textBox");
            doc.run("shape.edit", json!({"id": id, "text": "Hola\nmundo"})).unwrap();
            let bold = shapes::same_for_shape(&shape(&doc, id), "home.bold", &json!({})).unwrap();
            doc.run("shape.edit", bold).unwrap();
            assert!(shapes::style(&shape(&doc, id)).font.bold);
        }
    }
    let again = saved(&mut doc, "nuevas");
    let (old, new) = (&doc.sheet().shapes, &again.sheet().shapes);
    assert_eq!(old.len(), new.len());
    for (a, b) in old.iter().zip(new) {
        assert_eq!((a.kind, &a.text, a.line.resolve(&doc.wb().theme), a.fill.resolve(&doc.wb().theme)), (b.kind, &b.text, b.line.resolve(&doc.wb().theme), b.fill.resolve(&doc.wb().theme)));
        assert_eq!(shapes::style(a).font, shapes::style(b).font);
        assert_eq!(figure(a), figure(b));
    }
}

#[test]
fn options_change_only_what_was_touched() {
    let mut doc = Document::blank("Prueba".into());
    let id = doc.insert_shape("ellipse").unwrap();
    let old = shapes::look(&doc, &shape(&doc, id));
    let steps = doc.state().undo.len();
    doc.set_shape_look(id, &old, &old.clone()).unwrap();
    assert_eq!(doc.state().undo.len(), steps);
    let new = Look { fill: None, line: Some([1, 2, 3]), thickness: 4.0, width: 50.0, rotation: 30.0, ..old.clone() };
    doc.set_shape_look(id, &old, &new).unwrap();
    assert_eq!(doc.state().undo.len(), steps + 1);
    assert_eq!(shapes::look(&doc, &shape(&doc, id)), new);
    let again = saved(&mut doc, "opciones");
    assert_eq!(shapes::look(&again, &again.sheet().shapes[0]), new);
}

#[test]
fn a_line_turns_over_when_an_end_crosses_the_other() {
    let mut doc = Document::blank("Prueba".into());
    let id = doc.insert_shape("arrow").unwrap();
    let slope = |doc: &Document| shapes::slope(&shape(doc, id), figure(&shape(doc, id)).as_deref());
    doc.move_line(id, json!({"at": "C3", "width": 100, "height": 50}), (true, false)).unwrap();
    assert_eq!(slope(&doc), Some(false));
    doc.move_line(id, json!({"width": 80}), (false, true)).unwrap();
    assert_eq!(slope(&doc), Some(true));
    assert_eq!(shape(&doc, id).kind, ShapeKind::Arrow);
}

/// Cada letra con su formato.
fn letters(text: &ShapeText) -> Vec<String> {
    let mut all = Vec::new();
    for p in &text.paragraphs {
        let bullet = p.bullet.as_ref().map(|b| b.text.clone());
        for r in &p.runs {
            all.extend(r.text.chars().map(|c| format!("{c} {:?} {:?} {} {} {} {} {:?} {:?}", bullet, p.align, r.size, r.bold, r.italic, r.underline, r.color, r.font)));
        }
        all.push(format!("¶ {bullet:?} {:?} {} {}", p.align, p.margin, p.indent));
    }
    all
}

/// `STEM_SHAPES=lista cargo test --release --test shapes -- --ignored --nocapture`: en cada libro de
/// la lista, mete una letra en el texto de cada forma, le da la vuelta a las líneas, guarda y compara.
#[test]
#[ignore = "necesita libros reales"]
fn real_books_keep_their_shapes() {
    let list = std::fs::read_to_string(std::env::var("STEM_SHAPES").unwrap()).unwrap();
    let (mut books, mut texts, mut lines, mut others, mut bad) = (0, 0, 0, 0, 0);
    for path in list.lines() {
        let Ok(mut doc) = Document::open(path.as_ref(), None) else { continue };
        books += 1;
        let mut fail = |what: &str, s: &Shape| {
            println!("FALLO {what}: {path} {} {:?} {:?}", s.id, s.kind, s.text.chars().take(60).collect::<String>());
            bad += 1;
        };
        let sheets = doc.wb().sheets.len();
        for si in 0..sheets {
            if doc.wb().sheets[si].shapes.is_empty() || doc.wb().sheets[si].is_protected() || doc.run("sheet.activate", json!({"sheet": si})).is_err() || doc.sheet_index() != si {
                continue;
            }
            for before in doc.sheet().shapes.clone() {
                let id = before.id;
                if !shapes::can_change(&before) {
                    others += 1;
                    continue;
                }
                if !shapes::has_inside(&before) {
                    lines += 1;
                    if doc.move_line(id, json!({}), (true, false)).is_err() {
                        fail("la línea no se gira", &before);
                    }
                    let now = shape(&doc, id);
                    if (now.line, now.fill, &now.format, now.anchor) != (before.line, before.fill, &before.format, before.anchor) {
                        fail("la línea cambia al girarla", &before);
                    }
                    continue;
                }
                texts += 1;
                let old: Vec<char> = before.text.chars().collect();
                let at = old.len() / 2;
                let text: String = old[..at].iter().chain(&['ж']).chain(&old[at..]).collect();
                if let Err(e) = doc.run("shape.edit", json!({"id": id, "text": text})) {
                    fail(&format!("no se escribe ({e})"), &before);
                    continue;
                }
                let now = shape(&doc, id);
                if now.text != text {
                    fail("el texto no es el escrito", &now);
                }
                if let Some(was) = shape_text(&before) {
                    let mut is = shape_text(&now).map(|t| letters(&t)).unwrap_or_default();
                    if let Some(i) = is.iter().position(|l| l.to_lowercase().starts_with('ж')) {
                        is.remove(i);
                    }
                    if is != letters(&was) {
                        fail("cambian los formatos del texto", &before);
                    }
                }
                let plain = |s: &Shape| (figure(s), s.fill, s.line, s.anchor, s.rotation, s.format.no_fill, s.format.no_line, s.format.line_width_pt);
                if plain(&now) != plain(&before) {
                    fail("cambia el aspecto", &before);
                }
            }
        }
        let again = saved(&mut doc, &std::path::Path::new(path).file_stem().unwrap().to_string_lossy());
        for (a, b) in doc.wb().sheets.iter().zip(&again.wb().sheets) {
            if a.shapes.len() != b.shapes.len() {
                println!("FALLO distinto número de formas: {path} {} {} {}", a.name, a.shapes.len(), b.shapes.len());
                bad += 1;
                continue;
            }
            for (a, b) in a.shapes.iter().zip(&b.shapes) {
                let theme = &doc.wb().theme;
                let all = |s: &Shape| (s.text.clone(), shape_text(s), s.kind, s.fill, s.line.resolve(theme), s.rotation, s.format.clone());
                if all(a) != all(b) {
                    println!("FALLO cambia al guardar: {path} {} {:?}\n  {:?}\n  {:?}", a.id, a.text.chars().take(40).collect::<String>(), all(a), all(b));
                    bad += 1;
                }
            }
        }
    }
    println!("libros {books}, con texto o sitio para él {texts}, líneas {lines}, otras {others}, fallos {bad}");
    assert_eq!(bad, 0);
}
