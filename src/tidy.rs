//! Poner en orden unos datos: ordenarlos, quitar las filas repetidas y separar un texto en columnas.
//! También llevar el formato de unas celdas a otras.
use crate::document::{Document, explain};
use gridcraft_core::{CellRef, RangeRef, Value, addr::col_to_letters};
use gridcraft_engine::{cmd::data::sort_context, display, selection::current_region_outside_tables};
use serde_json::json;

/// Las celdas que se ordenan o en las que se buscan filas repetidas.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub range: RangeRef,
    /// Las mismas filas enteras, si lo seleccionado deja fuera columnas de al lado con datos: sin
    /// ellas, cada fila acabaría con los datos de otra.
    pub beside: Option<RangeRef>,
    /// La primera fila son los títulos.
    pub header: bool,
}

/// Lo que puede separar las partes de un texto, de lo más claro a lo más dudoso.
pub const SEPARATORS: [&str; 6] = ["\t", ";", "|", ",", "\n", " "];

impl Document {
    /// Los datos sobre los que se trabaja: la tabla, lo seleccionado o lo que rodea a la celda.
    pub fn block(&self) -> Option<Block> {
        let (sheet, selection) = (self.sheet(), self.selection());
        let (active, used) = (selection.active, sheet.used_range()?);
        if let Some(table) = sheet.table_at(active) {
            let data = table.data_range()?;
            return Some(Block { range: RangeRef::new(table.range.start, data.end), beside: None, header: table.header_row });
        }
        let filter = sheet.autofilter.as_ref().map(|f| f.range);
        let around = filter.filter(|f| f.contains(active)).unwrap_or_else(|| current_region_outside_tables(sheet, active));
        let picked = Some(selection.current()).filter(|r| !selection.is_single_cell() && !selection.is_one_merged_cell(sheet) && r.height() > 1);
        let (range, beside) = match picked {
            None => (around, None),
            Some(picked) => {
                let range = picked.intersection(&used)?;
                let all = range.union(&around);
                let wide = RangeRef::new(CellRef::new(range.start.row, all.start.col), CellRef::new(range.end.row, all.end.col));
                (range, Some(wide).filter(|w| around.intersects(&range) && *w != range))
            }
        };
        let any = sheet.cells.iter_range(range).any(|(_, c)| c.has_content());
        any.then(|| Block { range, beside, header: self.has_header(beside.unwrap_or(range)) })
    }

    /// El motor lo supone por el contenido; un filtro o una fila inmovilizada lo dejan claro.
    fn has_header(&self, range: RangeRef) -> bool {
        let (sheet, row) = (self.sheet(), range.start.row);
        range.height() > 1
            && (sheet.autofilter.as_ref().is_some_and(|f| f.range.start.row == row && f.range.intersects(&range))
                || sheet.freeze.is_some_and(|(rows, _)| rows == row + 1)
                || sort_context(&self.session, &json!({"range": range.a1()})).is_ok_and(|(_, _, header)| header))
    }

    /// Cómo se llaman las columnas: por su título, o por su letra si no lo tienen.
    pub fn column_names(&self, range: RangeRef, header: bool) -> Vec<String> {
        let title = |col| {
            let text = display::value_text(self.wb(), self.sheet(), CellRef::new(range.start.row, col));
            Some(text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect::<String>()).filter(|t| header && !t.is_empty())
        };
        (range.start.col..=range.end.col).map(|col| title(col).unwrap_or_else(|| crate::t!("Column {letter}", letter = col_to_letters(col)))).collect()
    }

    /// Ordena las filas por varias columnas; `true` en las que van de mayor a menor.
    pub fn sort(&mut self, range: RangeRef, header: bool, by: &[(u32, bool)]) -> Result<(), String> {
        let keys: Vec<_> = by.iter().map(|(col, down)| json!({"column": col_to_letters(*col), "order": if *down { "desc" } else { "asc" }})).collect();
        self.run("data.sort", json!({"range": range.a1(), "header": header, "keys": keys})).map(|_| ())
    }

    /// Ordena por una columna, sin dejar atrás las de al lado.
    pub(crate) fn sort_by_column(&mut self, col: Option<u32>, down: bool) -> Result<(), String> {
        let Some(block) = self.block() else { return Ok(()) };
        let range = block.beside.unwrap_or(block.range);
        let col = col.unwrap_or(self.selection().active.col).clamp(range.start.col, range.end.col);
        self.sort(range, block.header, &[(col, down)])
    }

    /// Quita las filas que repiten lo que otra anterior tiene en `columns`. Devuelve cuántas.
    pub fn drop_duplicates(&mut self, range: RangeRef, header: bool, columns: &[u32]) -> Result<u32, String> {
        let columns: Vec<_> = columns.iter().map(|c| col_to_letters(*c)).collect();
        let group = self.session.group_begin("Delete Duplicate Rows").map_err(|e| explain(&e))?;
        let done = match self.session.execute("data.removeDuplicates", json!({"range": range.a1(), "columns": columns, "header": header})) {
            Ok(done) => done["removed"].as_u64().unwrap_or(0) as u32,
            Err(e) => {
                let _ = self.session.group_rollback(group);
                return Err(explain(&e));
            }
        };
        // Una tabla no se queda con filas vacías al final.
        let whole = |t: &gridcraft_model::Table| t.data_range().is_some_and(|d| RangeRef::new(t.range.start, d.end) == range);
        if done > 0 && self.sheet().tables.iter().any(whole) {
            let empty = RangeRef::new(CellRef::new(range.end.row + 1 - done, range.start.col), range.end);
            let _ = self.session.execute("home.deleteCells", json!({"range": empty.a1(), "shift": "up"}));
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        self.forget_after_typing(false);
        Ok(done)
    }

    /// Los textos que se pueden separar en la primera columna seleccionada, con su fila. Las fórmulas,
    /// los números y las fechas se dejan como están.
    pub fn texts(&self) -> Vec<(u32, String)> {
        let sheet = self.sheet();
        let range = self.selection().current();
        let range = RangeRef::new(range.start, CellRef::new(range.end.row, range.start.col));
        let text = |c: &gridcraft_model::Cell| match &c.value {
            Value::Text(t) if c.formula.is_none() && c.py.is_none() => Some(t.to_string()),
            _ => None,
        };
        sheet.cells.iter_range(range).filter_map(|(at, c)| Some((at.row, text(c)?))).collect()
    }

    /// Separa cada texto por `separator`: la primera parte se queda en su celda y las demás van a las de
    /// la derecha. Si allí hay algo, antes se insertan columnas.
    pub fn split_texts(&mut self, separator: &str) -> Result<(), String> {
        let (sheet, col) = (self.sheet_index(), self.selection().current().start.col);
        let rows: Vec<(u32, Vec<String>)> = self.texts().iter().map(|(row, text)| (*row, split(text, separator))).filter(|(_, parts)| parts.len() > 1).collect();
        let (Some(first), Some(last)) = (rows.first().map(|r| r.0), rows.last().map(|r| r.0)) else {
            return Err(crate::t!("The selected texts don’t have that separator"));
        };
        let more = rows.iter().map(|(_, parts)| parts.len() as u32 - 1).max().unwrap_or(0);
        // Una parte que cayera dentro de unas celdas combinadas no se vería.
        let merges: Vec<RangeRef> = self.sheet().merges.iter().filter(|m| m.start.row <= last && m.end.row >= first).copied().collect();
        if merges.iter().any(|m| m.width() > 1 && rows.iter().any(|(row, _)| m.contains(CellRef::new(*row, col)))) {
            return Err(crate::t!("Cannot change part of a merged cell."));
        }
        let covered = |c: u32| merges.iter().any(|m| m.start.col > col && m.start.col <= c && c <= m.end.col);
        let occupied = |c: u32| covered(c) || self.sheet().cells.iter_range(RangeRef::new(CellRef::new(first, c), CellRef::new(last, c))).any(|(_, x)| x.has_content());
        let free = (1..=more).take_while(|i| col + i < gridcraft_core::MAX_COLS && !occupied(col + i)).count() as u32;
        let (before, seen) = (self.selection().clone(), self.session.format_painter.take());
        let group = self.session.group_begin("Split Text into Columns").map_err(|e| explain(&e))?;
        let done = (|| {
            if free < more {
                let new = RangeRef::cols(col + 1 + free, col + more);
                self.session.execute("home.insertColumns", json!({"cols": new.a1()})).map_err(|e| explain(&e))?;
            }
            // Las partes se ven como el texto del que salen.
            let source = RangeRef::new(CellRef::new(first, col), CellRef::new(last, col));
            let target = RangeRef::new(CellRef::new(first, col + 1), CellRef::new(last, col + more));
            self.session.format_painter = Some((self.wb().clone(), sheet, source, true));
            self.session.execute("edit.formatPainter", json!({"apply": target.a1(), "exact": true})).map_err(|e| explain(&e))?;
            // Cada grupo de filas seguidas, de una vez.
            for run in rows.chunk_by(|a, b| a.0 + 1 == b.0) {
                let line = |(_, parts): &(u32, Vec<String>)| parts.iter().map(|p| field(p)).collect::<Vec<_>>().join("\t");
                let text = run.iter().map(line).collect::<Vec<_>>().join("\n");
                self.session.execute("selection.set", json!({"range": CellRef::new(run[0].0, col).a1()})).map_err(|e| explain(&e))?;
                self.paste_text(json!({"text": text}))?;
            }
            Ok(())
        })();
        self.session.format_painter = seen;
        if let Err(e) = done {
            let _ = self.session.group_rollback(group);
            return Err(e);
        }
        if let Some(state) = self.session.active_mut() {
            state.selection = before;
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        self.forget_after_typing(false);
        Ok(())
    }

    /// Toma el formato de lo seleccionado, para dárselo luego a otras celdas.
    pub fn take_format(&mut self) -> Result<(), String> {
        self.run("edit.formatPainter", json!({"sticky": true})).map(|_| ())
    }

    /// Da a lo seleccionado el último formato que se tomó.
    pub(crate) fn paint_format(&mut self) -> Result<(), String> {
        let ranges = self.selection().ranges.clone();
        let group = self.session.group_begin("Copy Formatting").map_err(|e| explain(&e))?;
        for range in ranges {
            if let Err(e) = self.session.execute("edit.formatPainter", json!({"apply": range.a1()})) {
                let _ = self.session.group_rollback(group);
                return Err(explain(&e));
            }
        }
        self.session.group_end(group).map(|_| ()).map_err(|e| explain(&e))
    }
}

/// El separador que tienen más de la mitad de los textos.
pub fn guess_separator(texts: &[(u32, String)]) -> Option<&'static str> {
    SEPARATORS.into_iter().find(|s| texts.iter().filter(|(_, t)| split(t, s).len() > 1).count() * 2 > texts.len())
}

/// Las partes de un texto, sin los espacios de los lados. Lo que va entre comillas no se separa, y
/// varios espacios seguidos cuentan como uno.
pub fn split(text: &str, separator: &str) -> Vec<String> {
    if separator.is_empty() {
        return vec![text.to_string()];
    }
    if separator.trim_matches(' ').is_empty() {
        let parts: Vec<String> = text.split(separator).filter(|p| !p.trim().is_empty()).map(str::to_string).collect();
        return if parts.is_empty() { vec![text.to_string()] } else { parts };
    }
    let (mut parts, mut rest) = (Vec::new(), text);
    loop {
        if let Some((part, after)) = quoted(rest, separator) {
            parts.push(part);
            match after {
                Some(after) => rest = after,
                None => return parts,
            }
        } else if let Some((part, after)) = rest.split_once(separator) {
            parts.push(part.trim().to_string());
            rest = after;
        } else {
            parts.push(rest.trim().to_string());
            return parts;
        }
    }
}

/// Una parte entre comillas y lo que sigue a su separador, si las comillas la ocupan entera.
fn quoted<'a>(text: &'a str, separator: &str) -> Option<(String, Option<&'a str>)> {
    let body = text.trim_start().strip_prefix('"')?;
    let mut at = 0;
    loop {
        at += body[at..].find('"')?;
        if body[at + 1..].starts_with('"') {
            at += 2;
            continue;
        }
        let after = body[at + 1..].trim_start_matches(' ');
        let rest = if after.is_empty() { None } else { Some(after.strip_prefix(separator)?) };
        return Some((body[..at].replace("\"\"", "\""), rest));
    }
}

/// Una parte como se pega. Lo que era texto no se convierte en fórmula, y los códigos y teléfonos no
/// pierden sus ceros, su signo ni sus últimas cifras.
fn field(part: &str) -> String {
    let digits = part.len() > 1 && part.bytes().all(|b| b.is_ascii_digit());
    let code = digits && (part.starts_with('0') || part.len() > 15);
    let formula = part.starts_with(['=', '+', '@', '\'']) || part.starts_with('-') && !part[1..].trim_start().starts_with(|c: char| c.is_ascii_digit());
    let text = if code || formula { format!("'{part}") } else { part.to_string() };
    if text.contains(['\t', '\n', '\r', '"']) { format!("\"{}\"", text.replace('"', "\"\"")) } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_split_without_breaking_what_is_quoted() {
        assert_eq!(split("Pérez,  Ana", ","), ["Pérez", "Ana"]);
        assert_eq!(split("\"Pérez, Ana\", \"5\"\" ancho\",3", ","), ["Pérez, Ana", "5\" ancho", "3"]);
        assert_eq!(split("tubo 5\", rojo", ","), ["tubo 5\"", "rojo"]);
        assert_eq!(split("  Ana   María ", " "), ["Ana", "María"]);
        assert_eq!(split("  ", " "), ["  "]);
        assert_eq!(split("a - b - c", " - "), ["a", "b", "c"]);
        assert_eq!(split("a,", ","), ["a", ""]);
    }

    #[test]
    fn the_separator_is_the_one_most_texts_have() {
        let of = |t: &[&str]| guess_separator(&t.iter().map(|t| (0, t.to_string())).collect::<Vec<_>>());
        assert_eq!(of(&["Pérez Gil, Ana", "Ruiz, Luis", "Nombre"]), Some(","));
        assert_eq!(of(&["Ana Gil", "Luis Ruiz"]), Some(" "));
        assert_eq!(of(&["Ana", "Luis"]), None);
    }
}
