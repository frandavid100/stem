//! Los nombres que se ponen a un grupo de celdas: qué celdas son y cómo se escriben en el libro.
use crate::{document::Document, t};
use gridcraft_core::{CellRef, RangeRef, col_to_letters, quote_sheet};
use gridcraft_model::{Sheet, Workbook, workbook::DefinedName};
use serde_json::json;

/// Los que Excel enseña. Los demás son suyos: el área de impresión, los filtros…
pub fn is_shown(name: &DefinedName) -> bool {
    !name.hidden && !name.name.starts_with("_xlnm")
}

/// La hoja y las celdas de un nombre, si solo es eso.
pub fn cells(wb: &Workbook, name: &DefinedName) -> Option<(usize, Vec<RangeRef>)> {
    parse(wb, None, &name.formula)
}

/// Lee «Hoja1!B2:B9,Hoja1!D2», todo de la misma hoja. Sin decir la hoja, es `here`.
pub fn parse(wb: &Workbook, here: Option<usize>, text: &str) -> Option<(usize, Vec<RangeRef>)> {
    let (mut rest, mut found, mut ranges) = (text.trim().trim_start_matches('='), here, Vec::new());
    loop {
        rest = rest.trim_start();
        if let Some((index, after)) = wb.sheets.iter().enumerate().find_map(|(i, s)| Some((i, after_sheet(rest, &s.name)?))) {
            if !ranges.is_empty() && found != Some(index) {
                return None;
            }
            (found, rest) = (Some(index), after);
        }
        let (range, more) = rest.split_once([',', ';']).map_or((rest, None), |(a, b)| (a, Some(b)));
        ranges.push(RangeRef::parse(range)?);
        match more {
            Some(more) => rest = more,
            None => return Some((found?, ranges)),
        }
    }
}

fn after_sheet<'a>(text: &'a str, sheet: &str) -> Option<&'a str> {
    if let Some(quoted) = text.strip_prefix('\'') {
        return quoted.strip_prefix(&sheet.replace('\'', "''"))?.strip_prefix("'!");
    }
    text.strip_prefix(sheet)?.strip_prefix('!')
}

/// Como lo guardan los archivos: con la hoja y sin que dependa de dónde se use.
pub fn formula(sheet: &str, ranges: &[RangeRef]) -> String {
    let cell = |c: CellRef| format!("${}${}", col_to_letters(c.col), c.row + 1);
    let one = |r: &RangeRef| {
        let range = match r {
            r if r.is_full_cols() => format!("${}:${}", col_to_letters(r.start.col), col_to_letters(r.end.col)),
            r if r.is_full_rows() => format!("${}:${}", r.start.row + 1, r.end.row + 1),
            r if r.is_single() => cell(r.start),
            r => format!("{}:{}", cell(r.start), cell(r.end)),
        };
        format!("{}!{range}", quote_sheet(sheet))
    };
    ranges.iter().map(one).collect::<Vec<_>>().join(",")
}

/// Para enseñarlas: «B2:B9, D2».
pub fn text(ranges: &[RangeRef]) -> String {
    ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(", ")
}

/// Unas celdas combinadas son la primera, que es la que tiene el dato.
fn without_merges(sheet: &Sheet, ranges: &[RangeRef]) -> Vec<RangeRef> {
    ranges.iter().map(|r| if sheet.merges.contains(r) { RangeRef::cell(r.start) } else { *r }).collect()
}

/// El nombre de lo que está seleccionado, si es justo eso.
pub fn of_selection(doc: &Document) -> Option<String> {
    let (wb, here, sheet) = (doc.wb(), doc.sheet_index(), doc.sheet());
    if wb.names.is_empty() {
        return None;
    }
    let ranges = without_merges(sheet, &doc.selection().ranges);
    let fits = |n: &&DefinedName| {
        is_shown(n) && n.scope.is_none_or(|s| s == here) && after_sheet(&n.formula, &sheet.name).is_some() && cells(wb, n).is_some_and(|(_, c)| without_merges(sheet, &c) == ranges)
    };
    wb.names.iter().find(fits).map(|n| n.name.clone())
}

/// Los nombres y las tablas que empiezan así, para completar una fórmula.
pub fn starting_with(doc: &Document, prefix: &str) -> Vec<String> {
    let prefix = prefix.to_lowercase();
    let wb = doc.wb();
    let names = wb.names.iter().filter(|n| is_shown(n) && n.scope.is_none_or(|s| s == doc.sheet_index())).map(|n| &n.name);
    let tables = wb.sheets.iter().flat_map(|s| s.tables.iter().map(|t| &t.name));
    let mut found: Vec<String> = names.chain(tables).filter(|n| n.to_lowercase().starts_with(&prefix)).cloned().collect();
    found.sort();
    found.dedup();
    found.truncate(5);
    found
}

/// Lo tecleado parece un nombre y no unas celdas mal escritas.
pub fn looks_like_name(text: &str) -> bool {
    text.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_') && !text.contains(['!', ':', '$', ',', ';', '\''])
}

/// Ese nombre se le puede dar al del lugar `index`: está bien escrito y no lo tiene otro.
pub fn can_be(wb: &Workbook, index: usize, name: &str) -> bool {
    let Some(old) = wb.names.get(index) else { return false };
    let letters = name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?'));
    let taken = |(i, n): (usize, &DefinedName)| i != index && n.scope == old.scope && n.name.to_lowercase() == name.to_lowercase();
    letters && name.starts_with(|c: char| c.is_alphabetic() || matches!(c, '_' | '\\')) && CellRef::parse(name).is_none() && !wb.names.iter().enumerate().any(taken)
}

/// Pone el nombre a lo seleccionado y devuelve sus celdas, para decirlo.
pub fn name_selection(doc: &mut Document, name: &str) -> Result<String, String> {
    if name.contains(char::is_whitespace) {
        return Err(t!("Names can't have spaces"));
    }
    // El motor lo cambiaría sin avisar.
    if doc.wb().name(name, doc.sheet_index()).is_some() {
        return Err(t!("“{name}” already exists, and it isn't a group of cells", name = name));
    }
    let ranges = without_merges(doc.sheet(), &doc.selection().ranges);
    let refers = formula(&doc.sheet().name, &ranges);
    doc.run("formulas.defineName", json!({"name": name, "refersTo": refers}))?;
    Ok(text(&ranges))
}

/// Cambia un nombre, sus celdas o las dos cosas. Las fórmulas que lo usan siguen a lo nuevo.
/// Sin `cells`, lo que significa se queda como está.
pub fn change(doc: &mut Document, index: usize, name: &str, cells: Option<&str>) -> Result<(), String> {
    let wb = doc.wb().clone();
    let old = wb.names.get(index).ok_or_else(|| t!("That name no longer exists"))?;
    if name.contains(char::is_whitespace) {
        return Err(t!("Names can't have spaces"));
    }
    let refers = match cells {
        None => old.formula.clone(),
        Some(text) => {
            let here = self::cells(&wb, old).map(|c| c.0);
            let (sheet, ranges) = parse(&wb, here, text).ok_or_else(|| t!("Write cells such as B2:B9"))?;
            formula(&wb.sheets[sheet].name, &ranges)
        }
    };
    let scope = old.scope.and_then(|i| wb.sheet(i)).map_or("Workbook", |s| &s.name);
    let params = json!({"name": name, "oldName": old.name, "scope": scope, "oldScope": scope, "refersTo": refers, "comment": old.comment});
    // El motor lee lo que no lleva $ desde la celda activa; en el libro está contado desde A1.
    doc.from_first_cell(|doc| doc.run("formulas.defineName", params)).map(|_| ())
}

pub fn delete(doc: &mut Document, index: usize) -> Result<(), String> {
    let wb = doc.wb().clone();
    let old = wb.names.get(index).ok_or_else(|| t!("That name no longer exists"))?;
    let scope = old.scope.and_then(|i| wb.sheet(i)).map_or("Workbook", |s| &s.name);
    doc.run("formulas.deleteName", json!({"name": old.name, "scope": scope})).map(|_| ())
}
