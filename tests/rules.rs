//! `STEM_RULES=lista.txt cargo test --test rules`: con libros reales, cambiar una regla de color no toca
//! las demás ni lo suyo que no se ha elegido, tampoco al guardar.
use stem::{
    core::RangeRef,
    document::Document,
    model::{CfRule, CondFormat, Workbook},
    rules,
};
use std::{path::Path, sync::atomic::{AtomicUsize, Ordering}};

fn all(wb: &Workbook) -> Vec<Vec<CondFormat>> {
    wb.sheets
        .iter()
        .map(|s| {
            let mut list = s.cond_formats.clone();
            list.sort_by_key(|r| r.priority);
            // Al guardar se numeran de nuevo, en el mismo orden.
            list.iter_mut().zip(1..).for_each(|(r, n)| r.priority = n);
            list
        })
        .collect()
}

/// Lo que dice el archivo después de guardarlo.
fn saved(doc: &Document) -> Vec<Vec<CondFormat>> {
    let bytes = stem::engine::io::save_file_bytes(doc.wb(), "libro.xlsx").unwrap();
    let back = Document::from_bytes(Path::new("libro.xlsx"), &bytes, None).unwrap();
    all(back.wb())
}

fn check(file: &str) -> Result<usize, String> {
    let mut doc = Document::open(Path::new(file), None).map_err(|e| format!("no se abre: {e:?}"))?;
    let sheets: Vec<usize> = doc.wb().sheets.iter().enumerate().filter(|(_, s)| !s.cond_formats.is_empty()).map(|(i, _)| i).collect();
    let mut seen = 0;
    let mut wrong = Vec::new();
    for &sheet in &sheets {
        if doc.run("sheet.activate", serde_json::json!({"sheet": sheet})).is_err() {
            continue;
        }
        let rules: Vec<(usize, CondFormat)> = doc.rules().into_iter().map(|(i, r)| (i, r.clone())).take(300).collect();
        for (_, rule) in &rules {
            seen += 1;
            doc.describe_rule(rule);
            let Some(choice) = doc.rule_choice(rule) else { continue };
            let at = RangeRef::top_left(&rule.ranges).unwrap();
            match doc.rule_of(&choice, at, &rule.ranges, Some(rule)) {
                Ok(new) if new == rule.rule => {}
                other => wrong.push(format!("sin tocarla cambia: {:?} -> {other:?}", rule.rule)),
            }
            // Escrito de nuevo lo que se enseña, dice lo mismo.
            if let (CfRule::CellIs { a, .. }, Ok(CfRule::CellIs { a: again, .. })) = (&rule.rule, doc.rule_of(&choice, at, &rule.ranges, None)) {
                let plain = |t: &str| t.trim_start_matches('=').replace(' ', "").to_uppercase();
                let number = |t: &str| t.trim().parse::<f64>().ok();
                let same = plain(a) == plain(&again) || number(a).zip(number(&again)).is_some_and(|(a, b)| (a - b).abs() <= a.abs() * 1e-12);
                if !same {
                    wrong.push(format!("escrita de nuevo cambia: {a} «{}» -> {again}", choice.values[0]));
                }
            }
        }
    }
    let Some(&sheet) = sheets.first() else { return Ok(0) };
    if doc.run("sheet.activate", serde_json::json!({"sheet": sheet})).is_err() || doc.sheet_index() != sheet {
        return Ok(seen);
    }
    let before = saved(&doc);
    let (index, rule) = doc.rules().into_iter().nth(doc.rules().len() / 2).map(|(i, r)| (i, r.clone())).ok_or("sin reglas")?;
    let place = doc.rules().iter().position(|(i, _)| *i == index).unwrap();
    let like = |r: &CfRule| match r {
        CfRule::DataBar { .. } => rules::bars()[3].1.clone(),
        CfRule::ColorScale { stops } => if stops.len() == 2 { rules::scales()[5].1.clone() } else { rules::scales()[2].1.clone() },
        _ => rules::dots(true),
    };
    let new = match doc.rule_choice(&rule) {
        Some(mut choice) => {
            choice.style = rules::styles()[3].1.clone();
            doc.rule_of(&choice, RangeRef::top_left(&rule.ranges).unwrap(), &rule.ranges, Some(&rule))?
        }
        None => rules::recolored(&rule.rule, &like(&rule.rule)),
    };
    match doc.change_rule(index, rule.ranges.clone(), new.clone()) {
        Ok(()) => {
            let after = saved(&doc);
            let mut expected = before.clone();
            if expected[sheet].len() != after[sheet].len() {
                wrong.push(format!("{} reglas y quedan {}", expected[sheet].len(), after[sheet].len()));
            } else {
                expected[sheet][place] = after[sheet][place].clone();
                if expected != after {
                    wrong.push("cambian otras reglas".into());
                }
                let old = &before[sheet][place];
                let now = &after[sheet][place];
                if old.ranges != now.ranges || old.stop_if_true != now.stop_if_true || doc.rule_choice(old).map(|c| (c.when, c.values)) != doc.rule_choice(now).map(|c| (c.when, c.values)) {
                    wrong.push(format!("la cambiada pierde algo: {old:?} -> {now:?}"));
                }
            }
            doc.run("edit.undo", serde_json::json!({}))?;
            doc.remove_rule(index)?;
            let mut expected = before.clone();
            expected[sheet].remove(place);
            expected[sheet].iter_mut().zip(1..).for_each(|(r, n)| r.priority = n);
            if saved(&doc) != expected {
                wrong.push("al quitarla cambian otras".into());
            }
        }
        // Una hoja protegida no se deja.
        Err(e) if doc.sheet().protection.is_some() => drop(e),
        Err(e) => wrong.push(e),
    }
    wrong.truncate(3);
    if wrong.is_empty() { Ok(seen) } else { Err(wrong.join("\n    ")) }
}

#[test]
fn real_books_keep_their_other_rules() {
    let Ok(list) = std::env::var("STEM_RULES") else { return };
    let files: Vec<String> = std::fs::read_to_string(list).unwrap().lines().map(String::from).collect();
    let (next, seen, bad) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    match std::panic::catch_unwind(|| check(file)) {
                        Ok(Ok(n)) => drop(seen.fetch_add(n, Ordering::Relaxed)),
                        Ok(Err(e)) => println!("{file}\n    {e}", e = { bad.fetch_add(1, Ordering::Relaxed); e }),
                        Err(_) => println!("{file} SE CIERRA {}", bad.fetch_add(1, Ordering::Relaxed)),
                    }
                }
            });
        }
    });
    println!("{} libros, {} reglas, {} con fallos", files.len(), seen.into_inner(), bad.load(Ordering::Relaxed));
    assert_eq!(bad.into_inner(), 0);
}
