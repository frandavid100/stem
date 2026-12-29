//! Buscar en un libro y sustituir. El motor busca en lo que se ve y sustituye en lo que se
//! guardó, así que podría cambiar celdas que nadie ha visto en la lista. Aquí se busca en el mismo
//! texto que se va a cambiar, y solo se cambia lo encontrado.
use crate::{document::{self, Document}, local};
use gridcraft_core::CellRef;
use gridcraft_engine::display;
use gridcraft_model::Workbook;
use posy_ui::search::first;
use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Query {
    pub text: String,
    pub match_case: bool,
    /// La celda entera, no una parte.
    pub whole: bool,
    /// Solo en esta hoja.
    pub sheet: Option<usize>,
    /// Se va a sustituir: se busca en lo que se edita, como la fórmula, y no en lo que se ve.
    pub replacing: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub sheet: usize,
    pub cell: CellRef,
    pub text: String,
    pub range: Range<usize>,
}

pub fn find(wb: &Workbook, query: &Query) -> Vec<Found> {
    let mut found = Vec::new();
    for (i, sheet) in wb.sheets.iter().enumerate().filter(|(i, _)| query.sheet.is_none_or(|only| only == *i)) {
        let start = found.len();
        for (cell, _) in sheet.cells.iter() {
            let text = if query.replacing {
                document::edit_text(wb, i, cell)
            } else {
                local::value(&sheet.value(cell)).map_or_else(|| display::cell_text(wb, sheet, cell), str::to_string)
            };
            if let Some(range) = matching(&text, query) {
                found.push(Found { sheet: i, cell, text, range });
            }
        }
        found[start..].sort_by_key(|f| (f.cell.row, f.cell.col));
    }
    found
}

fn matching(text: &str, query: &Query) -> Option<Range<usize>> {
    first(text, &query.text, query.match_case).filter(|r| !query.whole || *r == (0..text.len()))
}

fn replaced(text: &str, query: &Query, with: &str) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(range) = matching(rest, query) {
        out.push_str(&rest[..range.start]);
        out.push_str(with);
        rest = &rest[range.end..];
    }
    out + rest
}

/// Lo que ha pasado al sustituir.
#[derive(Debug, Default, PartialEq)]
pub struct Replaced {
    pub changed: usize,
    /// Celdas que siguen como estaban, y por qué la primera de ellas.
    pub left: usize,
    pub reason: Option<String>,
}

/// Cambia las celdas encontradas, en un solo paso que se puede deshacer. Las que ya no dicen lo
/// mismo que al buscar se dejan como están.
pub fn replace(doc: &mut Document, query: &Query, found: &[Found], with: &str) -> Replaced {
    let mut done = Replaced::default();
    let Ok(group) = doc.session.group_begin(if found.len() == 1 { "Replace" } else { "Replace All" }) else { return done };
    for f in found {
        if document::edit_text(doc.wb(), f.sheet, f.cell) != f.text {
            continue;
        }
        match doc.enter(f.sheet, f.cell, &replaced(&f.text, query, with), false, true) {
            Ok(()) => done.changed += 1,
            Err(e) => {
                done.left += 1;
                done.reason.get_or_insert(e);
            }
        }
    }
    let _ = doc.session.group_end(group);
    done
}
