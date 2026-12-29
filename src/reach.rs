//! Hasta dónde llegan los datos: para rellenar con doble clic y para seleccionar por partes.
use gridcraft_core::{CellRef, RangeRef};
use gridcraft_engine::selection::current_region;
use gridcraft_model::Sheet;

fn filled(sheet: &Sheet, cell: CellRef) -> bool {
    sheet.cell(cell).is_some_and(gridcraft_model::Cell::has_content) || sheet.spill.contains_key(&cell)
}

/// Adónde rellena un doble clic en el tirador: hasta donde llegan los datos de al lado, sin pisar
/// lo que haya debajo. Si justo debajo ya hay datos, se vuelven a rellenar esos, como en Excel.
pub fn fill_down(sheet: &Sheet, source: RangeRef) -> Option<RangeRef> {
    if source.is_full_cols() || source.is_full_rows() {
        return None;
    }
    let (below, cols) = (source.end.row + 1, source.start.col..=source.end.col);
    let used = sheet.used_range()?.end.row;
    let busy = |row: u32| cols.clone().any(|col| filled(sheet, CellRef::new(row, col)));
    let sides = [source.start.col.checked_sub(1), Some(source.end.col + 1).filter(|c| *c < gridcraft_core::MAX_COLS)];
    let beside = sides.into_iter().flatten().find_map(|col| {
        let near = [source.end.row, below].map(|row| CellRef::new(row, col)).into_iter().find(|c| filled(sheet, *c))?;
        Some(current_region(sheet, near).end.row).filter(|end| *end >= below)
    });
    // La fila de totales de una tabla no es un dato más.
    let last = match sheet.table_at(source.start) {
        Some(table) if table.totals_row && table.range.end.row > source.end.row => table.range.end.row - 1,
        _ => used,
    };
    let end = if busy(below) {
        (below..=last).take_while(|row| busy(*row)).last()
    } else {
        (below..=beside?.min(last)).take_while(|row| !busy(*row)).last()
    }?;
    Some(RangeRef::new(source.start, CellRef::new(end, source.end.col)))
}

/// Lo primero que selecciona Ctrl+A: la tabla o los datos que rodean la celda. Nada si no hay
/// más que la celda o ya están seleccionados: entonces va toda la hoja.
pub fn around(sheet: &Sheet, cell: CellRef, selected: &[RangeRef]) -> Option<RangeRef> {
    let region = sheet.table_at(cell).map_or_else(|| current_region(sheet, cell), |t| t.range);
    (!region.is_single() && selected.iter().all(|r| !(r.contains(region.start) && r.contains(region.end)))).then_some(region)
}

/// La dirección de un enlace escrito a mano: una web o un correo.
pub fn address(text: &str) -> Option<String> {
    let text = text.trim();
    if text.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    // «gnome.org», con la terminación en letras, para no confundir «1.200» con una dirección.
    let host = |host: &str| {
        let mut parts = host.rsplit('.');
        parts.next().is_some_and(|end| end.chars().count() >= 2 && end.chars().all(char::is_alphabetic))
            && host.contains('.')
            && parts.all(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_'))
    };
    let lower = text.to_lowercase();
    if ["http://", "https://", "ftp://", "mailto:"].iter().any(|s| lower.strip_prefix(s).is_some_and(|rest| rest.starts_with(char::is_alphanumeric))) {
        return Some(text.to_string());
    }
    if lower.starts_with("www.") && host(text.split(['/', '?', '#', ':']).next()?) && lower.matches('.').count() > 1 {
        return Some(format!("https://{text}"));
    }
    let (who, at) = text.split_once('@')?;
    (!who.is_empty() && who.chars().all(|c| c.is_alphanumeric() || "._%+-'".contains(c)) && host(at)).then(|| format!("mailto:{text}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_become_links_and_other_text_does_not() {
        for (typed, target) in [
            ("https://gnome.org", "https://gnome.org"),
            ("www.gnome.org/apps", "https://www.gnome.org/apps"),
            ("ana@example.com", "mailto:ana@example.com"),
        ] {
            assert_eq!(address(typed).as_deref(), Some(target));
        }
        for typed in ["gnome.org", "www.", "www.x", "https://", "@ana", "ana@casa", "ana@1.200", "a@b@c.com", "ver https://gnome.org", "=A1", "3@2.5"] {
            assert_eq!(address(typed), None, "{typed}");
        }
    }
}
