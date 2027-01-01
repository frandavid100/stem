//! Subtotales de una lista: una fila con el total debajo de cada grupo y otra al final, con sus
//! filas agrupadas. Los rehace o los quita si ya los había.
use crate::{document::Document, t};
use gridcraft_core::{CellRef, RangeRef, addr::col_to_letters};
use gridcraft_engine::{
    EngineError, Session, display,
    outline::{OutlineGroup, groups_with, summary_before},
    selection::current_region,
};
use gridcraft_model::{CalcMode, Sheet, Workbook};
use serde_json::json;
use std::collections::HashSet;

/// Lo que se puede calcular, con el número que le da SUBTOTALES.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Sum = 9,
    Count = 3,
    Average = 1,
    Max = 4,
    Min = 5,
}

impl Function {
    pub const ALL: [Function; 5] = [Function::Sum, Function::Count, Function::Average, Function::Max, Function::Min];

    pub fn name(self) -> String {
        match self {
            Function::Sum => t!("Sum"),
            Function::Count => t!("Count"),
            Function::Average => t!("Average"),
            Function::Max => t!("Maximum"),
            Function::Min => t!("Minimum"),
        }
    }
    fn of(self, name: &str) -> String {
        match self {
            Function::Sum => t!("{name} Total", name = name),
            Function::Count => t!("{name} Count", name = name),
            Function::Average => t!("{name} Average", name = name),
            Function::Max => t!("{name} Maximum", name = name),
            Function::Min => t!("{name} Minimum", name = name),
        }
    }
    fn of_all(self) -> String {
        match self {
            Function::Sum => t!("Grand Total"),
            Function::Count => t!("Grand Count"),
            Function::Average => t!("Grand Average"),
            Function::Max => t!("Grand Maximum"),
            Function::Min => t!("Grand Minimum"),
        }
    }
}

pub struct Column {
    pub index: u32,
    pub name: String,
    /// Tiene números que sumar.
    pub numbers: bool,
}

/// La lista a la que se pondrían: su primera fila son los nombres de las columnas.
pub struct List {
    pub range: RangeRef,
    pub columns: Vec<Column>,
    /// Los que ya tiene, si los tiene.
    pub now: Option<Choice>,
}

/// Lo que se ha elegido.
#[derive(Clone, Debug)]
pub struct Choice {
    pub range: RangeRef,
    pub by: u32,
    pub function: Function,
    pub columns: Vec<u32>,
}

/// Las filas de subtotales: suman, y tienen al lado filas agrupadas. Un SUBTOTALES suelto al pie de
/// una lista con filtro no cuenta.
fn total_rows(sheet: &Sheet, range: RangeRef) -> Vec<u32> {
    let grouped = |row: u32| sheet.rows.get(&row).is_some_and(|r| r.outline > 0);
    let mut rows: Vec<u32> = sheet
        .cells
        .iter_range(range)
        .filter(|(_, c)| c.formula.as_ref().is_some_and(|f| f.text.trim_start_matches(['=', ' ']).to_uppercase().starts_with("SUBTOTAL(")))
        .map(|(c, _)| c.row)
        .collect();
    rows.sort_unstable();
    rows.dedup();
    let near = |row: u32| if sheet.summary_below { row.checked_sub(1) } else { Some(row + 1) };
    rows.retain(|row| near(*row).is_some_and(grouped));
    rows
}

/// La lista entera, si tiene subtotales: una fila de totales con huecos puede separar unas partes
/// de otras.
fn whole(sheet: &Sheet, range: RangeRef) -> RangeRef {
    let grouped = |row: u32| sheet.rows.get(&row).is_some_and(|r| r.outline > 0);
    let (mut from, mut to) = (range.start.row, range.end.row);
    while from > 0 && grouped(from - 1) {
        from -= 1;
    }
    while grouped(to) || grouped(to + 1) {
        to += 1;
    }
    let wide = RangeRef::new(CellRef::new(from, range.start.col), CellRef::new(to, range.end.col));
    let rows = total_rows(sheet, wide);
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else { return range };
    // Encima del primer grupo está la cabecera.
    let mut head = *first;
    while head > from && grouped(head - 1) {
        head -= 1;
    }
    let head = if head == from { from.saturating_sub(1) } else { head - 1 };
    RangeRef::new(CellRef::new(range.start.row.min(head), range.start.col), CellRef::new(range.end.row.max(*last), range.end.col))
}

/// El nombre de cada fila en la columna que agrupa, y el mismo sin mayúsculas para compararlo. Una
/// celda vacía sigue en el grupo de encima.
fn names(wb: &Workbook, sheet: &Sheet, range: RangeRef, by: u32) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for row in range.start.row + 1..=range.end.row {
        let text = display::cell_text(wb, sheet, CellRef::new(row, by)).trim().to_string();
        let name = match out.last() {
            Some(last) if text.is_empty() => last.clone(),
            _ if text.is_empty() => (t!("(Blank)"), String::new()),
            _ => (text.clone(), text.to_lowercase()),
        };
        out.push(name);
    }
    out
}

/// Primera y última fila de cada grupo.
fn groups(names: Vec<(String, String)>, first: u32) -> Vec<(u32, u32, String)> {
    let mut out: Vec<(u32, u32, String)> = Vec::new();
    let mut last: Option<String> = None;
    for (row, (name, key)) in (first..).zip(names) {
        match out.last_mut().filter(|_| last.as_ref() == Some(&key)) {
            Some(group) => group.1 = row,
            None => out.push((row, row, name)),
        }
        last = Some(key);
    }
    out
}

/// Si hay que ordenar las filas para que cada nombre salga una sola vez. Con celdas vacías, que
/// heredan el nombre de encima, ordenar las separaría de los suyos.
pub fn scattered(wb: &Workbook, sheet: &Sheet, range: RangeRef, by: u32) -> bool {
    let totals: HashSet<u32> = total_rows(sheet, range).into_iter().collect();
    let (mut seen, mut last) = (HashSet::new(), None);
    let mut repeated = false;
    for row in (range.start.row + 1..=range.end.row).filter(|r| !totals.contains(r)) {
        let key = display::cell_text(wb, sheet, CellRef::new(row, by)).trim().to_lowercase();
        if key.is_empty() {
            return false;
        }
        if last.as_ref() != Some(&key) {
            repeated |= !seen.insert(key.clone());
            last = Some(key);
        }
    }
    repeated
}

/// La lista que rodea la selección. Nada si no hay al menos dos columnas y una fila de datos, o si
/// es una tabla, que ya tiene su fila de totales.
pub fn list(doc: &Document) -> Option<List> {
    let (wb, sheet, selection) = (doc.wb(), doc.sheet(), doc.selection());
    let now = selection.current();
    let range = if now.height() > 1 && now.width() > 1 { now.intersection(&sheet.used_range()?)? } else { current_region(sheet, selection.active) };
    let range = whole(sheet, range);
    if range.height() < 2 || range.width() < 2 || sheet.tables.iter().any(|t| t.range.intersects(&range)) {
        return None;
    }
    let mut numbers = HashSet::new();
    for (c, cell) in sheet.cells.iter_range(range).filter(|(c, _)| c.row > range.start.row) {
        if cell.value.as_f64().is_some() && !cell.value.is_text() {
            numbers.insert(c.col);
        }
    }
    let columns = (range.start.col..=range.end.col)
        .map(|index| {
            let name = display::cell_text(wb, sheet, CellRef::new(range.start.row, index)).trim().to_string();
            let name = if name.is_empty() { t!("Column {name}", name = col_to_letters(index)) } else { name };
            Column { index, name, numbers: numbers.contains(&index) }
        })
        .collect();
    Some(List { range, columns, now: current(sheet, range) })
}

/// Cómo son los subtotales que ya hay, por su última fila: qué calcula, en qué columnas y dónde lleva
/// el nombre.
fn current(sheet: &Sheet, range: RangeRef) -> Option<Choice> {
    let row = *total_rows(sheet, range).last()?;
    let (mut by, mut function, mut columns) = (None, Function::Sum, Vec::new());
    for (at, cell) in sheet.cells.iter_range(RangeRef::new(CellRef::new(row, range.start.col), CellRef::new(row, range.end.col))) {
        let code = cell.formula.as_ref().and_then(|f| {
            let text = f.text.trim_start_matches(['=', ' ']).to_uppercase();
            text.strip_prefix("SUBTOTAL(")?.split(',').next()?.trim().parse::<u8>().ok()
        });
        match code {
            Some(code) => {
                function = Function::ALL.into_iter().find(|f| *f as u8 == code % 100).unwrap_or(function);
                columns.push(at.col);
            }
            None if cell.value.is_text() => by = by.or(Some(at.col)),
            None => {}
        }
    }
    Some(Choice { range, by: by.unwrap_or(range.start.col), function, columns })
}

/// Quita las filas de subtotales y los grupos. Devuelve lo que queda de la lista.
fn clear(s: &mut Session, sheet: usize, range: RangeRef) -> Result<RangeRef, EngineError> {
    let sh = s.active().and_then(|d| d.wb.sheet(sheet)).ok_or(EngineError::NoDocument)?;
    let rows = total_rows(sh, range);
    if rows.is_empty() {
        return Ok(range);
    }
    // Cada clase de total, el general y los de cada columna que agrupa, añadió un nivel. Los grupos que
    // la lista tuviera aparte se quedan.
    let level = |r: u32| sh.rows.get(&r).map_or(0, |l| l.outline);
    let totals: HashSet<u32> = rows.iter().copied().collect();
    let kinds: HashSet<u8> = rows.iter().map(|r| level(*r)).collect();
    let data = (range.start.row + 1..=range.end.row).filter(|r| !totals.contains(r));
    let levels = data.map(level).min().unwrap_or(0).min(kinds.len() as u8).max(1);
    // Lo que se ha cerrado con un subtotal se vuelve a ver; lo oculto por otra causa, no.
    let closed: Vec<OutlineGroup> = groups_with(&sh.rows, summary_before(sh, true))
        .into_iter()
        .filter(|g| g.collapsed && g.has_summary() && totals.contains(&g.summary()) && sh.rows.get(&g.summary()).is_some_and(|l| l.collapsed))
        .collect();
    let mut hidden: Vec<(u32, u32)> = Vec::new();
    for (row, _) in sh.rows.range(range.start.row..=range.end.row).filter(|(r, l)| l.hidden && !closed.iter().any(|g| g.contains(**r))) {
        match hidden.last_mut().filter(|l| l.1 + 1 == *row) {
            Some(last) => last.1 = *row,
            None => hidden.push((*row, *row)),
        }
    }
    let all = RangeRef::rows(range.start.row, range.end.row).a1();
    for _ in 0..levels {
        s.execute("data.ungroup", json!({"sheet": sheet, "rows": all}))?;
    }
    // Todas a la vez: cada orden vuelve a calcular el libro, y una lista larga tiene miles de grupos.
    let all = |list: Vec<(u32, u32)>| list.into_iter().map(|(from, to)| RangeRef::rows(from, to).a1()).collect::<Vec<_>>().join(",");
    if !closed.is_empty() {
        s.execute("home.unhideRows", json!({"sheet": sheet, "rows": all(closed.iter().map(|g| (g.start, g.end)).collect())}))?;
    }
    if !hidden.is_empty() {
        s.execute("home.hideRows", json!({"sheet": sheet, "rows": all(hidden)}))?;
    }
    let list: Vec<String> = rows.iter().map(|r| format!("{0}:{0}", r + 1)).collect();
    s.execute("home.deleteRows", json!({"sheet": sheet, "rows": list.join(",")}))?;
    Ok(RangeRef::new(range.start, CellRef::new(range.end.row - rows.len() as u32, range.end.col)))
}

fn put(s: &mut Session, sheet: usize, choice: &Choice) -> Result<(), EngineError> {
    let range = clear(s, sheet, choice.range)?;
    let doc = s.active().ok_or(EngineError::NoDocument)?;
    let sh = doc.wb.sheet(sheet).ok_or(EngineError::NoDocument)?;
    let below = sh.summary_below;
    if scattered(&doc.wb, sh, range, choice.by) {
        s.execute("data.sort", json!({"sheet": sheet, "range": range.a1(), "header": true, "keys": [{"column": col_to_letters(choice.by), "order": "asc"}]}))?;
    }
    if !below {
        s.execute("data.outlineSettings", json!({"sheet": sheet, "summaryBelow": true}))?;
    }
    let doc = s.active().ok_or(EngineError::NoDocument)?;
    let sh = doc.wb.sheet(sheet).ok_or(EngineError::NoDocument)?;
    let first = range.start.row + 1;
    let format = |col: u32| doc.wb.styles.get(sh.style_id(CellRef::new(first, col))).num_fmt.as_str().to_string();
    let formats: Vec<(u32, String)> = choice.columns.iter().map(|c| (*c, format(*c))).filter(|(_, f)| f != "General" && f != "@").collect();
    let groups = groups(names(&doc.wb, sh, range, choice.by), first);
    // Todas las filas a la vez, contadas antes de insertarlas: de una en una, una lista larga tarda
    // minutos. Detrás del último grupo van dos: la suya y la del total.
    let rows = |a: u32, b: u32| RangeRef::rows(a, b).a1();
    let places: Vec<String> = groups.iter().map(|(_, to, _)| rows(to + 1, to + 1 + u32::from(*to == range.end.row))).collect();
    s.execute("home.insertRows", json!({"sheet": sheet, "rows": places.join(",")}))?;
    let mut totals: Vec<(u32, u32, String)> = (0..).zip(&groups).map(|(i, (from, to, name))| (from + i, to + i + 1, choice.function.of(name))).collect();
    let end = range.end.row + groups.len() as u32 + 1;
    totals.push((first, end, choice.function.of_all()));
    let across = |from: u32, to: u32| {
        let cells: Vec<String> = totals.iter().map(|(_, row, _)| RangeRef::new(CellRef::new(*row, from), CellRef::new(*row, to)).a1()).collect();
        cells.join(",")
    };
    s.execute("home.bold", json!({"sheet": sheet, "range": across(range.start.col, range.end.col), "on": true}))?;
    // El total de unos euros son euros, pero cuántos hay no.
    for (col, code) in formats.iter().filter(|_| choice.function != Function::Count) {
        s.execute("home.numberFormat", json!({"sheet": sheet, "range": across(*col, *col), "code": code}))?;
    }
    // El libro se calcula una vez al final, no con cada total.
    let mode = s.active().map(|d| d.wb.calc.mode);
    s.execute("formulas.calculationOptions", json!({"mode": "manual"}))?;
    for (from, row, label) in &totals {
        // Un nombre como «-20 %» no es una fórmula.
        let label = if label.starts_with(['=', '+', '-', '@', '\'']) { format!("'{label}") } else { label.clone() };
        s.execute("cell.set", json!({"sheet": sheet, "cell": CellRef::new(*row, choice.by).a1(), "input": label}))?;
        for col in &choice.columns {
            let over = RangeRef::new(CellRef::new(*from, *col), CellRef::new(row - 1, *col)).a1();
            s.execute("cell.set", json!({"sheet": sheet, "cell": CellRef::new(*row, *col).a1(), "input": format!("=SUBTOTAL({},{over})", choice.function as u8)}))?;
        }
    }
    s.execute("formulas.calculationOptions", json!({"mode": match mode {
        Some(CalcMode::Manual) => "manual",
        Some(CalcMode::AutomaticExceptTables) => "automaticExceptTables",
        _ => "automatic",
    }}))?;
    let areas: Vec<String> = totals.iter().map(|(from, row, _)| rows(*from, row - 1)).collect();
    s.execute("data.group", json!({"sheet": sheet, "rows": areas.join(",")}))?;
    Ok(())
}

impl Document {
    /// Pone los subtotales, en lugar de los que hubiera.
    pub fn put_subtotals(&mut self, choice: &Choice) -> Result<(), String> {
        let sheet = self.sheet_index();
        self.grouped("Subtotal", |s| put(s, sheet, choice))
    }

    pub fn remove_subtotals(&mut self, range: RangeRef) -> Result<(), String> {
        let sheet = self.sheet_index();
        self.grouped("Remove Subtotals", |s| clear(s, sheet, range).map(|_| ()))
    }
}
