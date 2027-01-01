//! `STEM_CHECK_TIDY` con `STEM_CHECK_BOOKS`: ordena, quita duplicados y separa textos en las hojas de cada
//! libro. Después de cada cosa tienen que estar las mismas filas, con sus notas, enlaces y formatos; lo de
//! fuera, como estaba; el libro guardado, igual que el que se ve; y al deshacer, el de antes.
use super::check_books::{differences, tell};
use std::{collections::BTreeMap, path::Path};
use stem::{
    core::{CellRef, RangeRef},
    document::Document,
    model::{Cell, Sheet},
    tidy,
};

/// Lo que lleva una celda consigo. De una fórmula no se mira el texto, que cambia al moverse.
fn carried(sheet: &Sheet, at: CellRef, cell: Option<&Cell>) -> String {
    let what = cell.filter(|c| c.has_content()).map(|c| match &c.formula {
        Some(f) => format!("= {} {}", f.array.is_some(), f.dynamic),
        None => format!("{:?}", c.value),
    });
    let spans = cell.and_then(|c| c.rich_text()).map(|r| r.spans().len());
    format!("{what:?} {:?} {spans:?} {:?} {:?} {}", sheet.style_id(at), sheet.comments.get(&at).map(|c| &c.text), sheet.hyperlinks.get(&at).map(|l| &l.target), sheet.cell_pictures.contains_key(&at))
}

/// Las columnas vacías del final no cuentan: se quedan con el formato de su fila.
fn rows(sheet: &Sheet, range: RangeRef) -> BTreeMap<String, i32> {
    let range = sheet.used_range().and_then(|u| range.intersection(&u)).unwrap_or(range);
    let mut found = BTreeMap::new();
    for row in range.start.row..=range.end.row {
        let line = (range.start.col..=range.end.col).map(|col| carried(sheet, CellRef::new(row, col), sheet.cell(CellRef::new(row, col)))).collect::<Vec<_>>();
        *found.entry(line.join(" · ")).or_insert(0) += 1;
    }
    found
}

/// Las celdas que no están en el rango: con su fórmula o, si no la tienen, con su valor.
fn outside(sheet: &Sheet, range: RangeRef) -> BTreeMap<(CellRef, String), i32> {
    let text = |c: &Cell| c.formula.as_ref().map_or_else(|| format!("{:?}", c.value), |f| format!("={}", f.text));
    sheet.cells.iter().filter(|(at, _)| !range.contains(*at)).map(|(at, c)| ((at, format!("{} {:?}", text(c), c.style)), 1)).collect()
}

/// Una línea de cada lado que no está en el otro.
fn lost<K: Ord + std::fmt::Debug>(old: &BTreeMap<K, i32>, new: &BTreeMap<K, i32>) {
    let only = |a: &BTreeMap<K, i32>, b: &BTreeMap<K, i32>| a.iter().find(|(k, n)| b.get(k) != Some(n)).map(|(k, n)| format!("{n} × {k:?}"));
    println!("    antes   {:?}\n    después {:?}", only(old, new), only(new, old));
}

/// Guarda el libro, lo abre y lo compara; después deshace y lo compara con el de antes.
fn settle(doc: &mut Document, what: &str, before: &stem::model::Workbook, had: usize, path: &Path) {
    let (place, now) = (doc.path.clone(), doc.wb().clone());
    let wrong = match doc.save(path).map(|()| Document::open(path, None)) {
        Ok(Ok(again)) => differences(&now, again.wb(), false),
        e => vec![format!("no se guarda o no se abre: {:?}", e.err())],
    };
    let _ = std::fs::remove_file(path);
    doc.path = place;
    tell(&format!("{what}, guardado"), &wrong, &[]);
    let steps = doc.state().undo.len().saturating_sub(had);
    if steps != 1 {
        println!("  FALLO {what}: {steps} pasos para deshacer");
    }
    let _ = doc.run("edit.undo", serde_json::json!({"steps": steps}));
    tell(&format!("{what}, deshacer"), &differences(before, doc.wb(), true), &[]);
}

fn slow(what: &str, name: &str, start: std::time::Instant) {
    let ms = start.elapsed().as_millis();
    if ms > 500 {
        println!("  LENTO {what} {name}: {ms} ms");
    }
}

pub fn run(mut doc: Document, file: &Path, out: &Path) {
    let path = out.join(format!("{}.orden.xlsx", file.file_stem().unwrap_or_default().to_string_lossy()));
    for index in 0..doc.wb().sheets.len().min(6) {
        if doc.run("sheet.activate", serde_json::json!({"sheet": index})).is_err() || doc.sheet_index() != index {
            continue;
        }
        let Some(used) = doc.sheet().used_range() else { continue };
        // Una celda hacia la mitad de los datos, que suele estar dentro del bloque principal.
        let middle = CellRef::new(used.start.row + used.height().min(60) / 2, used.start.col + used.width().min(12) / 3);
        let Some(at) = doc.sheet().cells.iter_range(RangeRef::new(middle, used.end)).find(|(_, c)| c.has_content()).map(|(at, _)| at) else { continue };
        doc.select(&[RangeRef::cell(at)], at);
        let Some(block) = doc.block().filter(|b| b.range.height() > 2 && b.range.count() < 400_000) else { continue };
        let (range, name) = (block.range, format!("{}!{}", doc.sheet().name, block.range.a1()));
        let last = (range.start.col + 1).min(range.end.col);

        let (before, had) = (doc.wb().clone(), doc.state().undo.len());
        let start = std::time::Instant::now();
        let done = doc.sort(range, block.header, &[(at.col, true), (last, false)]);
        slow("ordenar", &name, start);
        match done {
            Err(e) => println!("  NO SE ORDENA {name}: {e}"),
            Ok(()) if std::sync::Arc::ptr_eq(&before, doc.wb()) || doc.state().undo.len() == had => println!("  YA ESTABA ORDENADA {name}"),
            Ok(()) => {
                println!("  ORDENA {name}");
                let old = &before.sheets[index];
                if rows(old, range) != rows(doc.sheet(), range) {
                    println!("  FALLO ordenar {name}: no están las mismas filas");
                    lost(&rows(old, range), &rows(doc.sheet(), range));
                }
                if outside(old, range) != outside(doc.sheet(), range) {
                    println!("  FALLO ordenar {name}: cambia algo de fuera");
                    lost(&outside(old, range), &outside(doc.sheet(), range));
                }
                settle(&mut doc, "ordenar", &before, had, &path);
            }
        }

        let (before, had) = (doc.wb().clone(), doc.state().undo.len());
        let start = std::time::Instant::now();
        let done = doc.drop_duplicates(range, block.header, &[at.col]);
        slow("duplicados", &name, start);
        match done {
            Err(e) => println!("  NO SE QUITAN DUPLICADOS {name}: {e}"),
            Ok(0) => println!("  SIN DUPLICADOS {name}"),
            Ok(n) => {
                println!("  QUITA {n} de {name}");
                let old = rows(&before.sheets[index], range);
                let kept = RangeRef::new(range.start, CellRef::new(range.end.row - n, range.end.col));
                if rows(doc.sheet(), kept).iter().any(|(row, count)| old.get(row).is_none_or(|had| had < count)) {
                    println!("  FALLO duplicados {name}: una fila no es como era");
                    lost(&old, &rows(doc.sheet(), kept));
                }
                if before.sheets[index].table_at(at).is_none() && outside(&before.sheets[index], range) != outside(doc.sheet(), range) {
                    println!("  FALLO duplicados {name}: cambia algo de fuera");
                    lost(&outside(&before.sheets[index], range), &outside(doc.sheet(), range));
                }
                settle(&mut doc, "duplicados", &before, had, &path);
            }
        }

        // La primera columna con textos que se puedan separar.
        for col in range.start.col..=range.end.col {
            let column = RangeRef::new(CellRef::new(range.start.row + u32::from(block.header), col), CellRef::new(range.end.row, col));
            doc.select(&[column], column.start);
            if doc.selection().current() != column {
                continue; // Con celdas combinadas se seleccionan también otras columnas.
            }
            let texts = doc.texts();
            let Some(separator) = tidy::guess_separator(&texts) else { continue };
            if texts.iter().any(|(_, t)| tidy::split(t, separator).len() > 30) {
                continue;
            }
            let (before, had) = (doc.wb().clone(), doc.state().undo.len());
            let start = std::time::Instant::now();
            let done = doc.split_texts(separator);
            slow("separar", &name, start);
            match done {
                Err(e) => println!("  NO SE SEPARA {name} {}: {e}", column.a1()),
                Ok(()) => {
                    println!("  SEPARA {name} {} por {separator:?}", column.a1());
                    let (old, new) = (&before.sheets[index], doc.sheet());
                    let inserted = new.used_range().map_or(0, |u| u.end.col) as i64 - used.end.col as i64;
                    let values = |s: &Sheet| s.cells.iter().filter(|(at, c)| at.col != col && c.has_content()).count();
                    let more: usize = texts.iter().map(|(_, t)| tidy::split(t, separator)).filter(|p| p.len() > 1).map(|p| p[1..].iter().filter(|p| !p.is_empty()).count()).sum();
                    // Las columnas nuevas de una tabla llevan título.
                    let wide = |s: &Sheet| s.tables.iter().map(|t| t.range.width() as usize).sum::<usize>();
                    let titles = wide(new) - wide(old);
                    if values(new) != values(old) + more + titles {
                        println!("  FALLO separar {name}: había {} celdas y hay {}, con {more} partes ({inserted} columnas)", values(old), values(new));
                    }
                    for (row, text) in &texts {
                        let parts = tidy::split(text, separator);
                        let first = new.value(CellRef::new(*row, col)).as_text().map(str::to_string);
                        if first.is_some_and(|f| f != parts[0] && parts.len() > 1) {
                            println!("  FALLO separar {name}: fila {row}");
                            break;
                        }
                    }
                    settle(&mut doc, "separar", &before, had, &path);
                }
            }
            break;
        }
    }
}
