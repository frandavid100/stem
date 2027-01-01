//! Proteger una hoja: que sus celdas no cambien sin querer, menos las que se digan. No cifra nada.
use crate::{document::Document, names, t};
use gridcraft_core::{CellRef, RangeRef};
use gridcraft_model::{Sheet, Workbook};
use serde_json::json;
use std::collections::BTreeMap;

/// Con más grupos de celdas libres, no se pueden enseñar en un campo: se dejan como están.
const MOST: usize = 30;

/// Esa celda no se puede cambiar.
pub fn is_locked(wb: &Workbook, sheet: &Sheet, cell: CellRef) -> bool {
    let free = |sheet: &Sheet| sheet.edit_ranges.iter().any(|r| r.password.is_none() && r.security_descriptor.is_none() && r.contains(cell));
    sheet.is_protected() && wb.styles.get(sheet.style_id(cell)).protection.locked && !free(sheet)
}

/// Lo que dice Stem cuando algo no se puede hacer por eso. Quien lo enseña ofrece quitar la protección.
pub fn refusal() -> String {
    t!("This sheet is protected")
}

/// Las celdas que se podrían cambiar con la hoja protegida, en los grupos más grandes que salgan, o
/// `None` si son demasiados.
pub fn free_cells(wb: &Workbook, sheet: &Sheet) -> Option<Vec<RangeRef>> {
    let is_free = |style| !wb.styles.get(style).protection.locked;
    let lines = |lines: &BTreeMap<u32, _>, style: fn(&gridcraft_model::LineInfo) -> Option<gridcraft_model::StyleId>| {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for (&line, info) in lines {
            if style(info).is_some_and(is_free) {
                match runs.last_mut() {
                    Some(last) if last.1 + 1 == line => last.1 = line,
                    _ => runs.push((line, line)),
                }
            }
        }
        runs
    };
    let mut whole: Vec<RangeRef> = lines(&sheet.cols, |i| i.style).into_iter().map(|(a, b)| RangeRef::cols(a, b)).collect();
    whole.extend(lines(&sheet.rows, |i| i.style).into_iter().map(|(a, b)| RangeRef::rows(a, b)));
    let mut cells: Vec<CellRef> = sheet.cells.iter().filter(|(c, cell)| is_free(cell.style) && !whole.iter().any(|w| w.contains(*c))).map(|(c, _)| c).collect();
    cells.sort_by_key(|c| (c.col, c.row));
    // Primero tiras de arriba abajo; después se juntan las iguales de columnas vecinas.
    let mut strips: Vec<RangeRef> = Vec::new();
    for c in cells {
        match strips.last_mut() {
            Some(last) if last.end.col == c.col && last.end.row + 1 == c.row => last.end.row = c.row,
            _ => strips.push(RangeRef::cell(c)),
        }
    }
    let mut blocks: Vec<RangeRef> = Vec::new();
    let mut open: BTreeMap<(u32, u32), usize> = BTreeMap::new();
    for strip in strips {
        let rows = (strip.start.row, strip.end.row);
        match open.get(&rows).copied().filter(|&i| blocks[i].end.col + 1 == strip.start.col) {
            Some(i) => blocks[i].end.col = strip.end.col,
            None => {
                open.insert(rows, blocks.len());
                blocks.push(strip);
            }
        }
    }
    whole.append(&mut blocks);
    (whole.len() <= MOST).then_some(whole)
}

/// Protege la hoja. `free` son las celdas que se podrán cambiar, o `None` para dejarlas como están.
pub fn protect(doc: &mut Document, sheet: usize, free: Option<&[RangeRef]>, password: &str) -> Result<(), String> {
    let wb = doc.wb().clone();
    let before = wb.sheet(sheet).and_then(|s| free_cells(&wb, s)).unwrap_or_default();
    doc.as_one_step("Protect Sheet", |doc| {
        if let Some(free) = free.filter(|f| *f != before) {
            for (ranges, locked) in [(before.as_slice(), true), (free, false)] {
                if !ranges.is_empty() {
                    doc.run("home.formatCells", json!({"sheet": sheet, "range": names::text(ranges).replace(' ', ""), "style": {"protection": {"locked": locked}}}))?;
                }
            }
        }
        doc.run("review.protectSheet", json!({"sheet": sheet, "password": password})).map(|_| ())
    })
}

pub fn has_password(sheet: &Sheet) -> bool {
    sheet.protection.as_ref().is_some_and(|p| p.password.is_some() || p.legacy_password_hash.is_some())
}

pub fn unprotect(doc: &mut Document, sheet: usize, password: &str) -> Result<(), String> {
    doc.run("review.unprotectSheet", json!({"sheet": sheet, "password": password})).map(|_| ())
}
