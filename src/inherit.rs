//! El formato que toma una fórmula de las celdas que usa, como en Excel: el total de unos euros son
//! euros y una fecha más unos días es una fecha.
use gridcraft_core::CellRef;
use gridcraft_engine::formula::{BinOp, Expr, StructItem, UnOp};
use gridcraft_model::{Sheet, Workbook};

/// El formato que le toca a la fórmula de `cell`, si no tiene ya uno.
pub fn format(wb: &Workbook, sheet: usize, cell: CellRef) -> Option<String> {
    let sh = wb.sheet(sheet)?;
    if code(wb, sh, cell).is_some() {
        return None;
    }
    let expr = sh.cell(cell)?.formula.as_ref()?.expr.clone()?;
    of(&expr, wb, sheet, cell)
}

/// El formato de una celda, si no es el general ni el de texto.
fn code(wb: &Workbook, sheet: &Sheet, cell: CellRef) -> Option<String> {
    let code = wb.styles.get(sheet.style_id(cell)).num_fmt.as_str().to_string();
    (code != "General" && code != "@").then_some(code)
}

fn of(expr: &Expr, wb: &Workbook, sheet: usize, cell: CellRef) -> Option<String> {
    let of = |e: &Expr| of(e, wb, sheet, cell);
    match expr {
        Expr::Paren(e) | Expr::Unary(UnOp::Neg | UnOp::Plus | UnOp::At, e) => of(e),
        Expr::Ref(r) => {
            let sh = match r.sheet_name() {
                Some(name) => wb.sheet(wb.sheet_index(name)?)?,
                None => wb.sheet(sheet)?,
            };
            code(wb, sh, r.range().start)
        }
        // La columna de una tabla: en la misma fila o entera.
        Expr::Struct(s) => {
            let own = wb.sheet(sheet)?.table_at(cell);
            let (sh, table) = if s.table.is_empty() {
                (wb.sheet(sheet)?, own?)
            } else {
                wb.sheets.iter().find_map(|sh| Some((&**sh, sh.tables.iter().find(|t| t.name.eq_ignore_ascii_case(&s.table))?)))?
            };
            if s.specifiers.contains(&StructItem::Headers) {
                return None;
            }
            let name = s.col_start.as_ref()?;
            let col = table.columns.iter().position(|c| c.name.eq_ignore_ascii_case(name))? as u32;
            code(wb, sh, CellRef::new(table.range.start.row + 1, table.range.start.col + col))
        }
        Expr::Call(name, args) if matches!(name.as_str(), "SUM" | "AVERAGE" | "MIN" | "MAX" | "SUBTOTAL") => of(args.get(usize::from(name == "SUBTOTAL"))?),
        Expr::Binary(op, a, b) => {
            let (a, b) = (of(a), of(b));
            match op {
                BinOp::Add => a.or(b),
                // Entre dos fechas, u horas, hay un número de días.
                BinOp::Sub if a.as_deref().is_some_and(is_date) && b.as_deref().is_some_and(is_date) => None,
                BinOp::Sub => a.or(b),
                // Dos euros por tres son seis euros, pero el diez por ciento de tres no es un porcentaje.
                BinOp::Mul => a.filter(|f| is_currency(f)).or(b.filter(|f| is_currency(f))),
                BinOp::Div if b.as_deref().is_some_and(is_currency) => None,
                BinOp::Div => a.filter(|f| is_currency(f)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Lo que no va entre comillas ni entre corchetes.
fn bare(format: &str) -> String {
    let mut out = String::new();
    let mut close = None;
    for c in format.chars() {
        match close {
            Some(end) => {
                if c == end {
                    close = None;
                }
            }
            None if c == '"' => close = Some('"'),
            None if c == '[' => close = Some(']'),
            None => out.push(c.to_ascii_lowercase()),
        }
    }
    out
}

fn is_date(format: &str) -> bool {
    let bare = bare(format);
    !bare.contains(['0', '#']) && bare.contains(['y', 'd', 'm'])
}

fn is_currency(format: &str) -> bool {
    format.contains("[$") && !is_date(format) || format.contains(['€', '$', '£', '¥'])
}
