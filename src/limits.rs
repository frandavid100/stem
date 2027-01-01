//! Lo que admite una celda: las listas desplegables y los demás límites («validación de datos» en
//! Excel). Las fórmulas de un límite están escritas para la primera celda de sus rangos.
use crate::{document::Document, formula_text, local, t};
use gridcraft_calc::{Bounded, evaluate_bounded};
use gridcraft_core::{CellError, CellRef, RangeRef, Value, parse};
use gridcraft_engine::{display, formula, formula::adjust::shift_relative};
use gridcraft_model::{CfOperator, ErrorStyle, Sheet, Validation, ValidationKind as Kind, Workbook};

/// Cuántas celdas se miran como mucho: una lista puede ser una columna entera.
const BUDGET: usize = 200_000;
/// Lo que cabe en una lista escrita a mano. Excel da por dañado un libro con una más larga.
const MAX_LITERAL: usize = 255;

/// El orden en que se ofrecen.
pub const KINDS: [Kind; 8] = [Kind::Any, Kind::List, Kind::Whole, Kind::Decimal, Kind::Date, Kind::Time, Kind::TextLength, Kind::Custom];
pub const OPERATORS: [CfOperator; 8] = [
    CfOperator::Between,
    CfOperator::NotBetween,
    CfOperator::Equal,
    CfOperator::NotEqual,
    CfOperator::Greater,
    CfOperator::Less,
    CfOperator::GreaterOrEqual,
    CfOperator::LessOrEqual,
];

pub fn takes_two(op: CfOperator) -> bool {
    matches!(op, CfOperator::Between | CfOperator::NotBetween)
}

/// El límite de una celda.
pub fn at(sheet: &Sheet, cell: CellRef) -> Option<&Validation> {
    sheet.validations.iter().find(|v| v.ranges.iter().any(|r| r.contains(cell)))
}

/// Su límite, si es una lista que se despliega.
pub fn list_at(sheet: &Sheet, cell: CellRef) -> Option<&Validation> {
    at(sheet, cell).filter(|v| v.kind == Kind::List && v.in_cell_dropdown && !v.f1.contains("#REF!"))
}

/// El título y el mensaje que su autor quiso que se vieran al llegar a la celda.
pub fn hint(sheet: &Sheet, cell: CellRef) -> Option<(&str, &str)> {
    let v = at(sheet, cell).filter(|v| v.show_input)?;
    let (title, text) = (v.input_title.trim(), v.input_message.trim());
    (!title.is_empty() || !text.is_empty()).then_some((title, text))
}

/// Uno de los valores de una lista.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub label: String,
    pub value: Value,
    /// El formato de número de la celda de donde sale.
    pub format: Option<String>,
}

pub struct Choices {
    pub list: Vec<Choice>,
    /// Hay más de los que se han mirado.
    pub cut: bool,
    /// Entre las celdas de donde salen hay alguna vacía.
    blank: bool,
}

/// Una fórmula escrita para `first`, leída desde `to`.
fn moved(f: &str, first: CellRef, to: CellRef) -> String {
    let body = f.trim_start_matches('=');
    let (dr, dc) = (i64::from(to.row) - i64::from(first.row), i64::from(to.col) - i64::from(first.col));
    if first == to || f.starts_with('"') {
        return f.to_string();
    }
    let Ok(expr) = formula::parse(body) else { return f.to_string() };
    let (before, after) = (formula::print(&expr), formula::print(&shift_relative(expr.clone(), dr, dc)));
    if before == after { f.to_string() } else { format!("{}{after}", if f.starts_with('=') { "=" } else { "" }) }
}

fn formula_at(v: &Validation, f: &str, cell: CellRef) -> String {
    moved(f, RangeRef::top_left(&v.ranges).unwrap_or(cell), cell)
}

/// Los valores de una lista escrita en el propio límite, `"Sí,No"`.
fn literal(f: &str) -> Option<Vec<String>> {
    let body = f.trim().strip_prefix('"')?;
    let body = body.strip_suffix('"').unwrap_or(body).replace("\"\"", "\"");
    Some(body.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect())
}

/// Los valores entre los que se elige en `cell`.
pub fn choices(wb: &Workbook, sheet: usize, cell: CellRef, v: &Validation) -> Choices {
    let mut out = Choices { list: Vec::new(), cut: false, blank: false };
    if let Some(items) = literal(&v.f1) {
        out.list = items.into_iter().map(|label| Choice { value: typed(wb, &label), label, format: None }).collect();
        return out;
    }
    let plain = |value: Value| {
        let label = value.display();
        Choice { label: local::value(&value).map_or(label, str::to_string), value, format: None }
    };
    match evaluate_bounded(wb, sheet, cell, &formula_at(v, &v.f1, cell), BUDGET as u64) {
        Bounded::Areas(areas) => {
            let [area] = areas.as_slice() else { return out };
            let Some(sh) = wb.sheet(area.sheet) else { return out };
            let spilled = sh.spill_ranges.values().fold(sh.used_range(), |all, r| Some(all.map_or(*r, |a| a.union(r))));
            let Some(range) = spilled.and_then(|u| u.intersection(&area.range)) else {
                out.blank = true;
                return out;
            };
            out.blank = range.count() < area.range.count();
            for (n, c) in range.iter().enumerate() {
                if n == BUDGET {
                    out.cut = true;
                    break;
                }
                let value = sh.value(c);
                if value.is_empty() {
                    out.blank = true;
                    continue;
                }
                let shown = display::cell_text(wb, sh, c);
                let label = local::shown(shown.trim()).to_string();
                let format = wb.styles.get(sh.style_id(c)).num_fmt.as_str().to_string();
                out.list.push(Choice { label, value, format: Some(format).filter(|f| f != "General") });
            }
        }
        Bounded::Value(Value::Array(a)) => out.list = a.data.iter().filter(|v| !v.is_empty()).take(BUDGET).cloned().map(plain).collect(),
        Bounded::Value(value) if !value.is_empty() && !value.is_error() => out.list = vec![plain(value)],
        Bounded::Value(_) => {}
        Bounded::Exhausted => out.cut = true,
    }
    out
}

/// El valor que da un texto del archivo al escribirlo en una celda.
fn typed(wb: &Workbook, text: &str) -> Value {
    if let Ok(n) = text.parse::<f64>()
        && n.is_finite()
    {
        return Value::Number(n);
    }
    parse::parse_input_in(text, wb.date_system, wb.region).value
}

/// Lo que hay que escribir para que la celda valga `value`.
pub fn input(wb: &Workbook, value: &Value) -> String {
    let text = value.display();
    let stays = !text.starts_with(['=', '\'', '+', '-', '@']) && parse::parse_input(&text, wb.date_system).value == *value;
    if matches!(value, Value::Text(_)) && !stays { format!("'{text}") } else { text }
}

impl Choices {
    /// El de la lista que corresponde a un valor. Las mayúsculas no cuentan.
    pub fn find(&self, value: &Value) -> Option<&Choice> {
        let shown = value.display().trim().to_lowercase();
        self.list.iter().find(|c| c.value == *value).or_else(|| self.list.iter().find(|c| c.value.display().trim().to_lowercase() == shown || c.label.to_lowercase() == shown))
    }
}

/// Las celdas sueltas que nombra un límite. Si alguna está vacía y se admite dejar en blanco, Excel
/// admite cualquier cosa: todavía no hay con qué comparar.
fn waits(wb: &Workbook, sheet: usize, cell: CellRef, v: &Validation) -> bool {
    std::iter::once(&v.f1).chain(&v.f2).any(|f| {
        let f = format!("={}", formula_at(v, f, cell).trim_start_matches('='));
        formula_text::mentions(&f, formula::FormulaLocale::En).iter().any(|m| {
            let sheet = m.sheet.as_ref().map_or(Some(sheet), |name| wb.sheets.iter().position(|s| s.name.eq_ignore_ascii_case(name)));
            m.range.is_single() && sheet.and_then(|s| wb.sheet(s)).is_some_and(|s| s.value(m.range.start).is_empty())
        })
    })
}

/// Si la celda admite el valor que ya tiene puesto. `listed` son los de su lista antes de ponerlo.
pub fn accepts(wb: &Workbook, sheet: usize, cell: CellRef, v: &Validation, listed: Option<&Choices>) -> bool {
    let Some(sh) = wb.sheet(sheet) else { return true };
    if v.kind == Kind::Any || !v.show_error {
        return true;
    }
    let value = sh.value(cell);
    if value.is_empty() {
        return v.allow_blank;
    }
    if let (Kind::List, Some(listed)) = (v.kind, listed) {
        // Un nombre de un rango con huecos lo admite todo, como en Excel.
        let named = wb.name(v.f1.trim_start_matches('='), sheet).is_some();
        // Una lista sin nada, porque su origen ya no está o está vacío, no puede decir que no.
        return listed.cut || listed.list.is_empty() || listed.find(&value).is_some() || named && listed.blank && v.allow_blank;
    }
    if v.allow_blank && waits(wb, sheet, cell, v) {
        return true;
    }
    let eval = |f: &str| gridcraft_calc::evaluate(wb, sheet, cell, &formula_at(v, f, cell));
    let is = match v.kind {
        // Un error es un no, como en Excel, salvo que la fórmula use algo que aquí no existe.
        Kind::Custom => {
            return match eval(&v.f1) {
                Value::Error(CellError::Name | CellError::Ref | CellError::UnavailableFunction | CellError::UnavailableWorkbook) => true,
                is => is.to_bool().unwrap_or(false),
            };
        }
        Kind::TextLength => value.display().chars().count() as f64,
        _ => match value {
            Value::Number(n) if v.kind != Kind::Whole || n.fract() == 0.0 => n,
            _ => return false,
        },
    };
    let Ok(a) = eval(&v.f1).to_number() else { return true };
    let b = v.f2.as_deref().map(|f| eval(f).to_number());
    let within = |b: f64| is >= a.min(b) && is <= a.max(b);
    match (v.op, b) {
        (CfOperator::Between, Some(Ok(b))) => within(b),
        (CfOperator::NotBetween, Some(Ok(b))) => !within(b),
        // Un límite que da error no puede decir que no.
        (CfOperator::Between | CfOperator::NotBetween, _) => true,
        (CfOperator::Equal, _) => is == a,
        (CfOperator::NotEqual, _) => is != a,
        (CfOperator::Greater, _) => is > a,
        (CfOperator::Less, _) => is < a,
        (CfOperator::GreaterOrEqual, _) => is >= a,
        (CfOperator::LessOrEqual, _) => is <= a,
    }
}

/// Lo que se ha querido escribir y la celda no admite.
#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub title: String,
    pub message: String,
    /// Se puede escribir de todas formas.
    pub may: bool,
}

pub fn refusal(wb: &Workbook, sheet: usize, cell: CellRef, v: &Validation) -> Refusal {
    let own = v.error_message.trim();
    let title = v.error_title.trim();
    Refusal {
        title: if title.is_empty() { t!("This Value Is Not Allowed Here") } else { title.to_string() },
        message: if own.is_empty() { describe(wb, sheet, cell, v) } else { own.to_string() },
        may: v.error_style != ErrorStyle::Stop,
    }
}

/// Qué admite la celda, para quien no lo sabe.
fn describe(wb: &Workbook, sheet: usize, cell: CellRef, v: &Validation) -> String {
    let kind = match v.kind {
        Kind::List => return t!("This cell only takes the values in its list."),
        Kind::Custom | Kind::Any => return t!("It does not meet the condition set for this cell."),
        Kind::Whole => t!("a whole number"),
        Kind::Decimal => t!("a number"),
        Kind::Date => t!("a date"),
        Kind::Time => t!("a time"),
        Kind::TextLength => t!("a text with a number of characters"),
    };
    let side = |f: &str| match gridcraft_calc::evaluate(wb, sheet, cell, &formula_at(v, f, cell)) {
        Value::Number(n) => number(wb, v.kind, n),
        other => other.display(),
    };
    let (a, b) = (side(&v.f1), v.f2.as_deref().map(side).unwrap_or_default());
    let limit = match v.op {
        CfOperator::Between => t!("between {a} and {b}", a = a, b = b),
        CfOperator::NotBetween => t!("not between {a} and {b}", a = a, b = b),
        CfOperator::Equal => t!("equal to {a}", a = a),
        CfOperator::NotEqual => t!("different from {a}", a = a),
        CfOperator::Greater => t!("greater than {a}", a = a),
        CfOperator::Less => t!("less than {a}", a = a),
        CfOperator::GreaterOrEqual => t!("greater than or equal to {a}", a = a),
        CfOperator::LessOrEqual => t!("less than or equal to {a}", a = a),
    };
    t!("This cell only takes {kind} {limit}.", kind = kind, limit = limit)
}

/// Un número, una fecha o una hora, como se escriben en la región del libro.
fn number(wb: &Workbook, kind: Kind, n: f64) -> String {
    let code = match kind {
        Kind::Date if n.fract() == 0.0 => "m/d/yyyy",
        Kind::Date => "m/d/yyyy h:mm",
        Kind::Time if ((n * 1440.0).round() - n * 1440.0).abs() < 1e-6 => "h:mm",
        Kind::Time => "h:mm:ss",
        _ => return Value::Number(n).display().replace('.', &wb.region.decimal.to_string()),
    };
    display::format(&Value::Number(n), code, wb).text.trim().to_string()
}

/// Qué pasa al escribir otra cosa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Others {
    Reject,
    Ask,
    Allow,
}

/// Un límite como se enseña y se escribe en su diálogo.
#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub cells: String,
    pub kind: Kind,
    pub op: CfOperator,
    /// Los valores de la lista, la fórmula o el primer límite.
    pub first: String,
    pub second: String,
    pub others: Others,
    pub refusal: String,
    pub hint: String,
}

/// El límite que se va a cambiar. Con una sola celda elegida, el suyo entero, con todas sus celdas;
/// con varias, solo el de ellas, a partir del de la celda activa.
pub fn start(sheet: &Sheet, selection: &[RangeRef], active: CellRef) -> Validation {
    let single = selection.len() == 1 && (selection[0].is_single() || sheet.merge_at(active) == Some(selection[0]));
    let Some(v) = at(sheet, active) else { return Validation { ranges: selection.to_vec(), ..Default::default() } };
    let mut v = v.clone();
    if !single && let (Some(from), Some(to)) = (RangeRef::top_left(&v.ranges), RangeRef::top_left(selection)) {
        v.ranges = selection.to_vec();
        v.move_to(from, to);
    }
    v
}

trait Move {
    fn move_to(&mut self, from: CellRef, to: CellRef);
}

impl Move for Validation {
    fn move_to(&mut self, from: CellRef, to: CellRef) {
        self.f1 = moved(&self.f1, from, to);
        self.f2 = self.f2.as_ref().map(|f| moved(f, from, to));
    }
}

fn absolute(r: &RangeRef) -> String {
    let a1 = r.a1();
    let part = |p: &str| {
        let digits = p.find(|c: char| c.is_ascii_digit()).unwrap_or(p.len());
        let (col, row) = p.split_at(digits);
        [col, row].iter().filter(|p| !p.is_empty()).map(|p| format!("${p}")).collect::<String>()
    };
    a1.split(':').map(part).collect::<Vec<_>>().join(":")
}

/// Una fórmula del límite, como se edita: un número, unas celdas fijas sin `$`, o una fórmula.
fn shown(wb: &Workbook, sheet: usize, kind: Kind, f: &str) -> String {
    let body = f.trim().trim_start_matches('=');
    if body.is_empty() {
        return String::new();
    }
    if let (Kind::List, Some(items)) = (kind, literal(f)) {
        return items.join(", ");
    }
    if let Ok(n) = body.parse::<f64>()
        && kind != Kind::Custom
    {
        return number(wb, kind, n);
    }
    let (place, cells) = body.rsplit_once('!').map_or(("", body), |(s, c)| (s, c));
    if let Some(range) = RangeRef::parse(cells).filter(|r| kind != Kind::Custom && absolute(r) == cells) {
        return if place.is_empty() { range.a1() } else { format!("{place}!{}", range.a1()) };
    }
    if kind == Kind::List && wb.name(body, sheet).is_some() {
        return body.to_string();
    }
    formula_text::display(&format!("={body}"), Document::locale(), wb, sheet)
}

/// Unas celdas escritas sin `=`, fijas: en todas las celdas del límite son las mismas.
fn cells(wb: &Workbook, text: &str) -> Option<Result<String, String>> {
    let (place, cells) = text.rsplit_once('!').map_or((None, text), |(s, c)| (Some(s.trim()), c));
    let range = RangeRef::parse(cells.trim())?;
    let Some(place) = place else { return Some(Ok(absolute(&range))) };
    let name = place.strip_prefix('\'').and_then(|p| p.strip_suffix('\'')).map_or(place.to_string(), |p| p.replace("''", "'"));
    Some(match wb.sheets.iter().find(|s| s.name.to_lowercase() == name.to_lowercase()) {
        Some(s) => Ok(format!("{}!{}", gridcraft_core::addr::quote_sheet(&s.name), absolute(&range))),
        None => Err(t!("There is no sheet named “{name}”", name = name)),
    })
}

/// Lo contrario de `shown`. El error es el motivo, o nada si todavía falta por escribir.
fn read(wb: &Workbook, sheet: usize, first: CellRef, kind: Kind, text: &str) -> Result<String, String> {
    let text = text.trim();
    let body = text.trim_start_matches('=');
    if body.trim().is_empty() {
        return Err(String::new());
    }
    if text.starts_with('=') || kind == Kind::Custom {
        let f = formula_text::canonical(&format!("={body}"), Document::locale(), wb.region, wb, sheet, first).map_err(|_| t!("There is a problem with this formula"))?;
        // Excel da por dañado un libro con esto en un límite.
        if f.contains('[') {
            return Err(t!("Use cells such as D2:D9 instead of a table or another workbook"));
        }
        let f = f.trim_start_matches('=');
        return Ok(if kind == Kind::List { format!("={f}") } else { f.to_string() });
    }
    if let Some(f) = cells(wb, text) {
        return f.map(|f| if kind == Kind::List { format!("={f}") } else { f });
    }
    if kind == Kind::List {
        if wb.name(text, sheet).is_some() {
            return Ok(format!("={text}"));
        }
        let items: Vec<&str> = text.split(if text.contains(';') { ';' } else { ',' }).map(str::trim).filter(|x| !x.is_empty()).collect();
        if items.is_empty() {
            return Err(String::new());
        }
        if items.iter().any(|x| x.contains(',')) {
            return Err(t!("Values with a comma have to be in cells: write here which ones"));
        }
        let list = items.join(",").replace('"', "\"\"");
        if list.encode_utf16().count() > MAX_LITERAL {
            return Err(t!("The list is too long: put the values in cells and write here which ones"));
        }
        return Ok(format!("\"{list}\""));
    }
    let value = parse::parse_input_in(text, wb.date_system, wb.region).value;
    match value {
        Value::Number(n) => Ok(Value::Number(n).display()),
        _ => Err(match kind {
            Kind::Date => t!("Write a date, or a cell such as D2"),
            Kind::Time => t!("Write a time, or a cell such as D2"),
            _ => t!("Write a number, or a cell such as D2"),
        }),
    }
}

impl Form {
    pub fn of(wb: &Workbook, sheet: usize, v: &Validation) -> Form {
        Form {
            cells: v.ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(", "),
            kind: v.kind,
            op: v.op,
            first: shown(wb, sheet, v.kind, &v.f1),
            second: v.f2.as_deref().map(|f| shown(wb, sheet, v.kind, f)).unwrap_or_default(),
            others: match v.error_style {
                _ if !v.show_error => Others::Allow,
                ErrorStyle::Stop => Others::Reject,
                _ => Others::Ask,
            },
            refusal: v.error_message.clone(),
            hint: v.input_message.clone(),
        }
    }

    /// El límite que resulta. `was` es el que había: lo que no se toca sigue como estaba.
    pub fn read(&self, wb: &Workbook, sheet: usize, was: &Validation) -> Result<Validation, String> {
        let old = Form::of(wb, sheet, was);
        let mut v = was.clone();
        if self.cells != old.cells {
            v.ranges = self
                .cells
                .split([',', ';', ' '])
                .filter(|c| !c.is_empty())
                .map(|c| RangeRef::parse(c).ok_or_else(|| t!("“{cells}” are not cells of this sheet", cells = c)))
                .collect::<Result<_, _>>()?;
        }
        let Some(first) = RangeRef::top_left(&v.ranges) else { return Err(String::new()) };
        if let Some(from) = RangeRef::top_left(&was.ranges) {
            v.move_to(from, first);
        }
        let kept = self.kind == old.kind;
        (v.kind, v.op) = (self.kind, self.op);
        let limited = !matches!(self.kind, Kind::Any | Kind::List | Kind::Custom);
        if self.kind == Kind::Any && kept {
            // No se usan, pero hay archivos que las traen.
        } else if self.kind == Kind::Any {
            (v.f1, v.f2) = (String::new(), None);
        } else if !kept || self.first != old.first {
            v.f1 = read(wb, sheet, first, self.kind, &self.first)?;
        }
        if !limited {
            if !kept {
                v.op = CfOperator::Between;
            }
            v.f2 = v.f2.filter(|_| kept);
        } else if !takes_two(self.op) {
            v.f2 = v.f2.filter(|_| kept && self.op == old.op);
        } else if !kept || self.second != old.second || v.f2.is_none() {
            v.f2 = Some(read(wb, sheet, first, self.kind, &self.second)?);
        }
        if self.others != old.others {
            v.show_error = self.others != Others::Allow;
            v.error_style = if self.others == Others::Ask { ErrorStyle::Warning } else { ErrorStyle::Stop };
        }
        v.error_message = self.refusal.clone();
        if self.hint != old.hint {
            v.input_message = self.hint.clone();
            v.show_input = true;
        }
        Ok(v)
    }
}

/// Un límite que no limita nada ni dice nada es no tener ninguno.
pub fn is_nothing(v: &Validation) -> bool {
    v.kind == Kind::Any && !(v.show_input && !(v.input_title.trim().is_empty() && v.input_message.trim().is_empty()))
}
