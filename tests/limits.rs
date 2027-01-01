//! Listas desplegables y demás límites de una celda.
use serde_json::json;
use stem::{
    core::{CellRef, RangeRef, Value},
    document::Document,
    limits::{self, Form, Others},
    model::{CfOperator, ErrorStyle, Validation, ValidationKind as Kind},
};

fn cell(a1: &str) -> CellRef {
    CellRef::parse(a1).unwrap()
}
fn book(cells: &[(&str, &str)]) -> Document {
    let mut doc = Document::blank("Prueba".into());
    for (c, text) in cells {
        doc.enter(0, cell(c), text, false, false).unwrap();
    }
    doc
}
fn start(doc: &mut Document, range: &str) -> Validation {
    let range = RangeRef::parse(range).unwrap();
    doc.select(&[range], range.start);
    limits::start(doc.sheet(), &doc.selection().ranges, doc.selection().active)
}
/// Pone un límite como lo haría el diálogo.
fn limit(doc: &mut Document, range: &str, change: impl FnOnce(&mut Form)) -> Result<(), String> {
    let was = start(doc, range);
    let mut form = Form::of(doc.wb(), 0, &was);
    change(&mut form);
    let new = form.read(doc.wb(), 0, &was)?;
    doc.set_limit(&was, new)
}
fn list(doc: &mut Document, range: &str, source: &str) -> Result<(), String> {
    limit(doc, range, |f| (f.kind, f.first) = (Kind::List, source.into()))
}
fn labels(doc: &Document, at: &str) -> Vec<String> {
    let v = limits::list_at(doc.sheet(), cell(at)).unwrap();
    limits::choices(doc.wb(), 0, cell(at), v).list.into_iter().map(|c| c.label).collect()
}
/// Si la celda toma lo escrito.
fn takes(doc: &mut Document, at: &str, text: &str) -> bool {
    doc.enter_within_limits(0, cell(at), text, false, false).unwrap().is_none()
}

#[test]
fn a_written_list_is_chosen_from_and_kept() {
    let mut doc = book(&[]);
    list(&mut doc, "B2:B9", "Sí, No,Quizá").unwrap();
    assert_eq!(doc.sheet().validations[0].f1, "\"Sí,No,Quizá\"");
    assert_eq!(labels(&doc, "B5"), ["Sí", "No", "Quizá"]);
    assert!(limits::list_at(doc.sheet(), cell("C5")).is_none());
    assert!(!takes(&mut doc, "B2", "Nunca"));
    assert!(doc.sheet().value(cell("B2")).is_empty());
    assert!(takes(&mut doc, "B2", "sí"));
    assert_eq!(doc.sheet().value(cell("B2")), Value::text("Sí"));
    let steps = doc.state().undo.len();
    let choice = limits::choices(doc.wb(), 0, cell("B3"), &doc.sheet().validations[0]).list[2].clone();
    doc.choose(cell("B3"), &choice).unwrap();
    assert_eq!((doc.sheet().value(cell("B3")), doc.state().undo.len()), (Value::text("Quizá"), steps + 1));

    let path = std::env::temp_dir().join(format!("stem-limites-{}.xlsx", std::process::id()));
    doc.save(&path).unwrap();
    let back = Document::open(&path, None).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(back.sheet().validations, doc.sheet().validations);
}

#[test]
fn a_list_from_cells_shows_them_as_they_look() {
    let mut doc = book(&[("D2", "1,5"), ("D3", "3/2/2027"), ("D5", "007")]);
    doc.run("cell.set", json!({"cell": "D2", "input": "1.5"})).unwrap();
    doc.run("cell.set", json!({"cell": "D3", "input": "2027-02-03"})).unwrap();
    doc.run("cell.set", json!({"cell": "D5", "input": "'007"})).unwrap();
    list(&mut doc, "A1:A4", "D2:D5").unwrap();
    assert_eq!(doc.sheet().validations[0].f1, "=$D$2:$D$5");
    let v = doc.sheet().validations[0].clone();
    let all = limits::choices(doc.wb(), 0, cell("A4"), &v).list;
    assert_eq!(all.len(), 3);
    assert!(all[1].label.contains("2027"), "{:?}", all[1]);
    for (at, choice) in ["A1", "A2", "A3"].into_iter().zip(&all) {
        doc.choose(cell(at), choice).unwrap();
        assert_eq!(doc.sheet().value(cell(at)), choice.value);
    }
    let style = doc.sheet().style_id(cell("A2"));
    assert_ne!(doc.wb().styles.get(style).num_fmt.as_str(), "General");
    assert!(!takes(&mut doc, "A4", "8") && takes(&mut doc, "A4", "=D2"));
    // El hueco no lo admite todo: no es un nombre.
    assert_eq!(Form::of(doc.wb(), 0, &v).first, "D2:D5");
}

#[test]
fn a_list_can_depend_on_another_cell() {
    let mut doc = book(&[("D1", "Lugo"), ("D2", "Vigo"), ("E1", "Gijón"), ("A1", "D1:D2"), ("A2", "E1:E1")]);
    doc.run("data.validation", json!({"range": "B1:B2", "type": "list", "formula1": "=INDIRECT(A1)"})).unwrap();
    assert_eq!(labels(&doc, "B1"), ["Lugo", "Vigo"]);
    assert_eq!(labels(&doc, "B2"), ["Gijón"]);
}

#[test]
fn numbers_are_limited_also_when_they_are_calculated() {
    let mut doc = book(&[("C1", "20")]);
    limit(&mut doc, "A1:A3", |f| (f.kind, f.first, f.second) = (Kind::Whole, "1".into(), "10".into())).unwrap();
    assert!(takes(&mut doc, "A1", "10") && takes(&mut doc, "A1", "=C1/2") && takes(&mut doc, "A1", ""));
    assert!(!takes(&mut doc, "A1", "11") && !takes(&mut doc, "A1", "=C1") && !takes(&mut doc, "A1", "hola"));
    assert!(!takes(&mut doc, "A1", "2/4/2027"));
    // Comparado con una celda vacía, todavía no hay límite.
    limit(&mut doc, "B1", |f| (f.kind, f.op, f.first) = (Kind::Decimal, CfOperator::Greater, "E1".into())).unwrap();
    assert_eq!(doc.sheet().validations[1].f1, "$E$1");
    assert!(takes(&mut doc, "B1", "-5"));
    doc.enter(0, cell("E1"), "3", false, false).unwrap();
    assert!(!takes(&mut doc, "B1", "2") && takes(&mut doc, "B1", "4"));
}

#[test]
fn a_formula_is_read_from_each_cell() {
    let mut doc = book(&[("A1", "2"), ("A2", "5")]);
    limit(&mut doc, "B1:B2", |f| (f.kind, f.first) = (Kind::Custom, "=B1>A1".into())).unwrap();
    assert!(takes(&mut doc, "B1", "3") && !takes(&mut doc, "B2", "3") && takes(&mut doc, "B2", "6"));
    // En una parte de sus celdas, la fórmula se escribe para la primera de ellas.
    limit(&mut doc, "B1:B2", |f| f.cells = "B1:B9".into()).unwrap();
    let part = start(&mut doc, "B5:B6");
    assert_eq!((part.f1.as_str(), part.ranges.len()), ("B5>A5", 1));
    // Y con una sola celda se cambia el límite entero.
    assert_eq!(start(&mut doc, "B5").ranges, [RangeRef::parse("B1:B9").unwrap()]);
}

#[test]
fn changing_a_limit_keeps_what_is_not_chosen_here() {
    let mut doc = book(&[]);
    list(&mut doc, "A1:A5", "a,b").unwrap();
    let mut v = doc.sheet().validations[0].clone();
    (v.in_cell_dropdown, v.allow_blank, v.error_style, v.error_title, v.show_input) = (false, false, ErrorStyle::Information, "Ojo".into(), false);
    let was = v.clone();
    doc.set_limit(&was, v.clone()).unwrap();
    assert_eq!(doc.sheet().validations, [v.clone()]);
    limit(&mut doc, "A2", |f| {
        assert_eq!(f.others, Others::Ask);
        (f.cells, f.first) = ("A1:A3".into(), "a; b; c".into());
    })
    .unwrap();
    let expected = Validation { ranges: vec![RangeRef::parse("A1:A3").unwrap()], f1: "\"a,b,c\"".into(), ..v };
    assert_eq!(doc.sheet().validations, [expected]);
    limit(&mut doc, "A2", |f| f.kind = Kind::Any).unwrap();
    assert!(doc.sheet().validations.is_empty());
    doc.run("edit.undo", json!({})).unwrap();
    assert_eq!(doc.sheet().validations.len(), 1);
}

#[test]
fn what_excel_would_not_open_is_not_accepted() {
    let mut doc = book(&[]);
    assert!(list(&mut doc, "A1", &"palabra,".repeat(40)).is_err());
    assert!(list(&mut doc, "A1", "1,5; 2,5").is_err());
    assert!(list(&mut doc, "A1", "=Tabla1[Ciudad]").is_err());
    assert!(list(&mut doc, "A1", "Hoja9!A1:A3").is_err());
    assert!(list(&mut doc, "A1", " , ").is_err());
    assert!(limit(&mut doc, "A1", |f| (f.kind, f.first, f.second) = (Kind::Date, "ayer".into(), "hoy".into())).is_err());
    assert!(limit(&mut doc, "A1", |f| (f.kind, f.first, f.cells) = (Kind::List, "a".into(), "A1:hola".into())).is_err());
    assert!(doc.sheet().validations.is_empty());
}

/// `STEM_LIMITS=lista cargo test --release --test limits -- --ignored --nocapture`: en cada libro de
/// la lista, lee sus límites, los pasa por el diálogo sin cambiarlos y los guarda.
#[test]
#[ignore = "necesita libros reales"]
fn real_books_keep_their_limits() {
    let list = std::fs::read_to_string(std::env::var("STEM_LIMITS").unwrap()).unwrap();
    let (mut books, mut rules, mut lists, mut empty, mut values, mut refused, mut bad) = (0, 0, 0, 0, 0, 0, 0);
    for path in list.lines() {
        let Ok(mut doc) = Document::open(path.as_ref(), None) else { continue };
        let all = |doc: &Document| {
            let plain = |v: &Validation| {
                // La condición de una lista no significa nada, y no se escribe.
                let op = if matches!(v.kind, Kind::Any | Kind::List | Kind::Custom) { CfOperator::Between } else { v.op };
                Validation { op, ..v.clone() }
            };
            doc.wb().sheets.iter().map(|s| s.validations.iter().map(plain).collect::<Vec<_>>()).collect::<Vec<_>>()
        };
        let before = all(&doc);
        if before.iter().all(Vec::is_empty) {
            continue;
        }
        books += 1;
        for (si, limits) in before.iter().enumerate() {
            let wb = doc.wb().clone();
            let sheet = wb.sheet(si).unwrap();
            for v in limits {
                rules += 1;
                let form = Form::of(&wb, si, v);
                if form.read(&wb, si, v).as_ref() != Ok(v) {
                    println!("FALLO cambia sin tocarlo: {path} {v:?} {:?}", form.read(&wb, si, v));
                    bad += 1;
                }
                // Y lo que se enseña se vuelve a leer igual.
                let blank = Validation { ranges: v.ranges.clone(), ..Default::default() };
                match form.read(&wb, si, &blank) {
                    Ok(n) if n.f1.replace(' ', "") == v.f1.replace(' ', "") && (n.f2 == v.f2 || v.f2.is_none()) => {}
                    other => println!("SE LEE DISTINTO {path} {:?} {:?} {:?} -> {:?}", v.kind, v.f1, v.f2, other.map(|n| (n.f1, n.f2))),
                }
                let at = v.ranges[0].start;
                let start = std::time::Instant::now();
                let listed = (v.kind == Kind::List).then(|| limits::choices(&wb, si, at, v));
                if let Some(l) = &listed {
                    lists += 1;
                    if l.list.is_empty() {
                        empty += 1;
                        println!("LISTA VACÍA {path} {} {:?}", at.a1(), v.f1);
                    }
                }
                let used = sheet.used_range();
                for c in v.ranges.iter().filter_map(|r| used.and_then(|u| r.intersection(&u))).flat_map(|r| r.iter().collect::<Vec<_>>()).take(20) {
                    if sheet.value(c).is_empty() {
                        continue;
                    }
                    values += 1;
                    let listed = listed.as_ref().map(|_| limits::choices(&wb, si, c, v));
                    if !limits::accepts(&wb, si, c, v, listed.as_ref()) {
                        refused += 1;
                        println!("NO ADMITE {path} {} {:?} {:?} {:?} {:?} {:?}", c.a1(), sheet.value(c), v.kind, v.op, v.f1, v.f2);
                        if let Some(l) = listed {
                            println!("   {:?}", l.list.iter().map(|c| c.label.as_str()).take(12).collect::<Vec<_>>());
                        }
                    }
                }
                if start.elapsed().as_millis() > 500 {
                    println!("LENTO {path} {:?} {} ms", v.f1, start.elapsed().as_millis());
                }
            }
        }
        // Cambiar uno, deshacerlo y guardar deja los demás como estaban.
        let si = doc.sheet_index();
        if let Some(v) = before[si].first() {
            if let Err(e) = doc.set_limit(v, Validation { input_title: "x".into(), ..v.clone() }) {
                println!("NO SE CAMBIA {path} {e}");
            } else {
                doc.run("edit.undo", json!({})).unwrap();
            }
        }
        let out = std::env::temp_dir().join(format!("stem-limites-real-{}.xlsx", std::process::id()));
        doc.save(&out).unwrap();
        let after = all(&Document::open(&out, None).unwrap());
        if after != before {
            println!("FALLO al guardar: {path}");
            for (a, b) in before.iter().zip(&after) {
                println!("  {} -> {}", a.len(), b.len());
                for (a, b) in a.iter().zip(b).filter(|(a, b)| a != b).take(2) {
                    println!("  {a:?}\n  {b:?}");
                }
            }
            bad += 1;
        }
        let _ = std::fs::remove_file(out);
    }
    println!("libros {books}, límites {rules}, listas {lists} ({empty} vacías), valores {values} ({refused} no admitidos), fallos {bad}");
    assert_eq!(bad, 0);
}
