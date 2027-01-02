//! Qué parte de unos datos se trae: algunas filas, algunas columnas, o una fila por cada valor de
//! una de ellas. Se guarda en los últimos pasos de la consulta, y se entiende al abrirla otra vez.
use crate::{
    local,
    queries::{AMOUNT, explain, is_amount},
    t,
};
use gridcraft_core::{Value, number_to_text};
use gridcraft_engine::{
    display,
    query::{EvalCx, QTable, load, steps, types},
};
use gridcraft_model::{
    Workbook,
    query::{AggOp, Aggregation, ColType, FilterCondition, FilterOp, Literal, QueryStep, StepOp},
};

/// Las filas que se enseñan antes de insertar.
const SAMPLE: usize = 50;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    /// Se traen las filas que las cumplen todas.
    pub conditions: Vec<Condition>,
    /// Las que se traen; ninguna lista si son todas.
    pub columns: Option<Vec<String>>,
    pub group: Option<Group>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Condition {
    pub column: String,
    pub op: FilterOp,
    /// Lo que se ha escrito. Sin valor, se compara con una celda vacía.
    pub value: Option<String>,
}

/// Una fila por cada valor de `by`, con lo que se calcula de las demás columnas.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub by: String,
    pub totals: Vec<(String, AggOp)>,
    /// La columna con cuántas filas había de cada uno.
    pub count: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    Date,
    /// Una fecha con su hora.
    Moment,
    Time,
    Logical,
}

/// Una columna de los datos, antes de elegir.
#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub kind: Kind,
    /// Su primer valor, como se verá en la hoja.
    pub example: String,
    code: &'static str,
}

/// Lo que se enseña de unos datos.
pub struct View {
    pub columns: Vec<String>,
    /// Las primeras filas, como se verán en la hoja, y si van a la derecha.
    pub sample: Vec<Vec<(String, bool)>>,
    pub rows: usize,
}

pub struct Arranged {
    /// Los pasos que se añaden a los que ya hubiera.
    pub steps: Vec<QueryStep>,
    /// Con las filas elegidas y todas las columnas.
    pub filtered: View,
    pub result: View,
    /// Las columnas con céntimos, que se enseñan con dos decimales.
    pub amounts: Vec<String>,
}

impl Condition {
    /// Lo que falta por escribir no cuenta todavía.
    pub fn is_ready(&self, columns: &[Column], wb: &Workbook) -> bool {
        columns.iter().find(|c| c.name == self.column).is_some_and(|c| self.literal(c.kind, wb).is_some())
    }

    /// Si se ha escrito algo que no es de la clase de la columna.
    pub fn is_wrong(&self, columns: &[Column], wb: &Workbook) -> bool {
        self.value.as_ref().is_some_and(|v| !v.trim().is_empty()) && !self.is_ready(columns, wb)
    }

    fn literal(&self, kind: Kind, wb: &Workbook) -> Option<Option<Literal>> {
        let Some(text) = &self.value else { return Some(None) };
        let typed = text.trim();
        if typed.is_empty() {
            return None;
        }
        let number = match kind {
            Kind::Text => return Some(Some(Literal::Text(text.clone()))),
            Kind::Logical => {
                let said = local::typed(typed).unwrap_or(typed);
                return [true, false].into_iter().find(|b| said.eq_ignore_ascii_case(&b.to_string())).map(|b| Some(Literal::Bool(b)));
            }
            Kind::Number => types::parse_number(typed, wb.region),
            Kind::Date | Kind::Moment => types::parse_datetime(typed, wb.region, wb.date_system).map(|(n, _)| n),
            Kind::Time => types::parse_time(typed),
        };
        number.map(|n| Some(Literal::Number(n)))
    }
}

impl Shape {
    /// Separa los pasos que se pueden cambiar aquí de los que van antes.
    pub fn split(all: &[QueryStep]) -> (Vec<QueryStep>, Vec<QueryStep>) {
        let mut at = all.len();
        let before = |at: usize| at.checked_sub(1).and_then(|i| all.get(i)).map(|s| &s.op);
        if before(at).is_some_and(|op| group_of(op).is_some()) {
            at -= 1;
        }
        if matches!(before(at), Some(StepOp::ChooseColumns { .. })) {
            at -= 1;
        }
        while before(at).is_some_and(|op| condition_of(op).is_some()) {
            at -= 1;
        }
        (all[..at].to_vec(), all[at..].to_vec())
    }

    /// Lo que se eligió, con los valores escritos como los escribiría quien lo ve.
    pub fn of(own: &[QueryStep], columns: &[Column], wb: &Workbook) -> Shape {
        let mut shape = Shape::default();
        for QueryStep { op, .. } in own {
            if let Some((column, op, value)) = condition_of(op) {
                let code = columns.iter().find(|c| c.name == column).map_or("General", |c| c.code);
                let value = value.map(|v| written(v, code, wb));
                shape.conditions.push(Condition { column: column.into(), op, value });
            } else if let StepOp::ChooseColumns { columns } = op {
                shape.columns = Some(columns.clone());
            } else {
                shape.group = group_of(op);
            }
        }
        shape
    }

    /// Olvida lo que se refiere a columnas que ya no están.
    pub fn keep_to(&mut self, columns: &[Column]) {
        let is = |name: &String| columns.iter().any(|c| c.name == *name);
        self.conditions.retain(|c| is(&c.column));
        if let Some(chosen) = &mut self.columns {
            chosen.retain(is);
        }
        self.columns = self.columns.take().filter(|chosen| !chosen.is_empty());
        self.tidy(columns);
    }

    /// Las columnas borradas de la tabla tampoco vuelven por abrir la ventana.
    pub fn leave_out(&mut self, gone: &[String], columns: &[Column]) {
        let is = |name: &String| gone.iter().any(|g| g.to_lowercase() == name.to_lowercase());
        match &mut self.group {
            Some(group) => {
                group.totals.retain(|(name, _)| !is(name));
                group.count = group.count.take().filter(|name| !is(name));
            }
            None => {
                let left: Vec<String> = self.chosen(columns).into_iter().filter(|name| !is(name)).collect();
                self.choose(left, columns);
            }
        }
    }

    pub fn chosen(&self, columns: &[Column]) -> Vec<String> {
        self.columns.clone().unwrap_or_else(|| columns.iter().map(|c| c.name.clone()).collect())
    }

    pub fn choose(&mut self, chosen: Vec<String>, columns: &[Column]) {
        if chosen.is_empty() {
            return;
        }
        self.columns = columns.iter().any(|c| !chosen.contains(&c.name)).then_some(chosen);
        self.tidy(columns);
    }

    /// Una columna que no se trae tampoco se agrupa ni se suma.
    fn tidy(&mut self, columns: &[Column]) {
        let chosen = self.chosen(columns);
        self.group = self.group.take().filter(|g| chosen.contains(&g.by));
        if let Some(group) = &mut self.group {
            group.totals.retain(|(name, _)| chosen.contains(name));
        }
    }
}

impl Group {
    /// Lo que se suele querer: la suma de todo lo que se puede sumar.
    pub fn new(by: &str, columns: &[Column], chosen: &[String]) -> Group {
        let sums = columns.iter().filter(|c| c.kind == Kind::Number && c.name != by && chosen.contains(&c.name));
        Group { by: by.into(), totals: sums.map(|c| (c.name.clone(), AggOp::Sum)).collect(), count: None }
    }
}

/// Un paso que es una sola condición, como los que se escriben aquí.
fn condition_of(op: &StepOp) -> Option<(&str, FilterOp, Option<&Literal>)> {
    let StepOp::FilterRows { column, values: None, conditions, .. } = op else { return None };
    let [FilterCondition { op, value }] = &conditions[..] else { return None };
    let blank = value.is_none() && matches!(op, FilterOp::Equals | FilterOp::NotEquals);
    let compares = value.is_some() && !matches!(op, FilterOp::IsNull | FilterOp::IsNotNull);
    (blank || compares).then_some((column, *op, value.as_ref()))
}

fn group_of(op: &StepOp) -> Option<Group> {
    let StepOp::GroupBy { keys, aggregations } = op else { return None };
    let [by] = &keys[..] else { return None };
    let mut group = Group { by: by.clone(), totals: Vec::new(), count: None };
    for Aggregation { name, op, column } in aggregations {
        match column {
            None if *op == AggOp::Count && group.count.is_none() => group.count = Some(name.clone()),
            Some(column) if column == name && *op != AggOp::Count => group.totals.push((name.clone(), *op)),
            _ => return None,
        }
    }
    Some(group)
}

fn written(value: &Literal, code: &str, wb: &Workbook) -> String {
    match value {
        Literal::Text(text) => text.clone(),
        Literal::Bool(b) => local::value(&Value::Bool(*b)).map_or_else(|| b.to_string().to_uppercase(), str::to_string),
        Literal::Number(n) if matches!(code, "General" | AMOUNT) || code.contains('%') => number_to_text(*n).replace('.', &wb.region.decimal.to_string()),
        Literal::Number(n) => display::format(&Value::Number(*n), code, wb).text.trim().to_string(),
    }
}

/// Las comparaciones que tienen sentido en una columna, y si llevan un valor.
pub fn tests(kind: Kind) -> Vec<(FilterOp, bool)> {
    use FilterOp::*;
    let compare: &[FilterOp] = match kind {
        Kind::Text => &[Equals, NotEquals, Contains, NotContains, BeginsWith, EndsWith],
        Kind::Number | Kind::Date => &[Equals, NotEquals, GreaterThan, GreaterOrEqual, LessThan, LessOrEqual],
        // El mismo día a otra hora no es igual.
        Kind::Moment | Kind::Time => &[GreaterOrEqual, LessThan],
        Kind::Logical => &[Equals, NotEquals],
    };
    compare.iter().map(|op| (*op, true)).chain([(Equals, false), (NotEquals, false)]).collect()
}

pub fn test_name(kind: Kind, op: FilterOp, value: bool) -> String {
    let date = matches!(kind, Kind::Date | Kind::Moment | Kind::Time);
    match op {
        FilterOp::Equals if value => t!("Is"),
        FilterOp::NotEquals if value => t!("Is Not"),
        FilterOp::Equals | FilterOp::IsNull => t!("Is Empty"),
        FilterOp::NotEquals | FilterOp::IsNotNull => t!("Is Not Empty"),
        FilterOp::Contains => t!("Contains"),
        FilterOp::NotContains => t!("Does Not Contain"),
        FilterOp::BeginsWith => t!("Begins With"),
        FilterOp::NotBeginsWith => t!("Does Not Begin With"),
        FilterOp::EndsWith => t!("Ends With"),
        FilterOp::NotEndsWith => t!("Does Not End With"),
        FilterOp::GreaterThan if date => t!("Is After"),
        FilterOp::GreaterOrEqual if date => t!("Is On or After"),
        FilterOp::LessThan if date => t!("Is Before"),
        FilterOp::LessOrEqual if date => t!("Is On or Before"),
        FilterOp::GreaterThan => t!("Is Greater Than"),
        FilterOp::GreaterOrEqual => t!("Is Greater Than or Equal To"),
        FilterOp::LessThan => t!("Is Less Than"),
        FilterOp::LessOrEqual => t!("Is Less Than or Equal To"),
    }
}

/// Lo que se puede calcular de una columna al agrupar.
pub fn totals(kind: Kind) -> &'static [AggOp] {
    match kind {
        Kind::Number => &[AggOp::Sum, AggOp::Average, AggOp::Min, AggOp::Max],
        Kind::Date | Kind::Moment | Kind::Time => &[AggOp::Min, AggOp::Max, AggOp::CountDistinct],
        Kind::Text | Kind::Logical => &[AggOp::CountDistinct],
    }
}

pub fn total_name(kind: Kind, op: AggOp) -> String {
    let date = matches!(kind, Kind::Date | Kind::Moment | Kind::Time);
    match op {
        AggOp::Count => t!("Number of Rows"),
        AggOp::CountDistinct => t!("How Many Different Ones"),
        AggOp::Sum => t!("Sum"),
        AggOp::Average => t!("Average"),
        AggOp::Median => t!("Median"),
        AggOp::Min if date => t!("The Earliest"),
        AggOp::Max if date => t!("The Latest"),
        AggOp::Min => t!("Minimum"),
        AggOp::Max => t!("Maximum"),
    }
}

/// El formato con el que se verá cada columna. `known` son las que ya se sabe que tienen céntimos,
/// aunque en las filas que quedan no los haya.
fn codes(table: &QTable, known: &[&str]) -> Vec<&'static str> {
    let code = |(c, t): (usize, &ColType)| {
        let amount = || table.columns.get(c).is_some_and(|name| known.contains(&name.as_str())) || is_amount(table.rows.iter().filter_map(|row| row.get(c)));
        load::type_format(*t).unwrap_or_else(|| if amount() { AMOUNT } else { "General" })
    };
    table.types.iter().enumerate().map(code).collect()
}

fn show(value: &Value, code: &str, wb: &Workbook) -> String {
    match local::value(value) {
        Some(text) => text.to_string(),
        None => display::format(value, code, wb).text.trim().to_string(),
    }
}

/// Las columnas de unos datos, para elegir entre ellas.
pub fn columns(table: &QTable, wb: &Workbook) -> Vec<Column> {
    let of = |(c, code): (usize, &'static str)| {
        let first = table.rows.iter().filter_map(|row| row.get(c)).find(|v| !v.is_empty() && v.as_text() != Some(""));
        let kind = match (table.types.get(c)?, first) {
            (ColType::Text, _) => Kind::Text,
            (ColType::Date, _) => Kind::Date,
            (ColType::DateTime, _) => Kind::Moment,
            (ColType::Time, _) => Kind::Time,
            (ColType::Logical, _) | (ColType::Any, Some(Value::Bool(_))) => Kind::Logical,
            (ColType::Any, None | Some(Value::Text(_) | Value::Error(_) | Value::Array(_) | Value::Empty)) => Kind::Text,
            _ => Kind::Number,
        };
        let example = first.map(|v| show(v, code, wb).replace(['\n', '\r'], " ")).unwrap_or_default();
        Some(Column { name: table.columns.get(c)?.clone(), kind, example, code })
    };
    codes(table, &[]).into_iter().enumerate().filter_map(of).collect()
}

fn view(table: &QTable, codes: &[&str], wb: &Workbook) -> View {
    let cell = |(value, code): (&Value, &&str)| (show(value, code, wb), matches!(value, Value::Number(_)));
    let sample = table.rows.iter().take(SAMPLE).map(|row| row.iter().zip(codes).map(cell).collect()).collect();
    View { columns: table.columns.clone(), sample, rows: table.rows.len() }
}

/// Aplica lo elegido a unos datos ya leídos. Con muchas filas tarda un poco.
pub fn arrange(wb: &Workbook, base: &QTable, columns: &[Column], shape: &Shape) -> Result<Arranged, String> {
    let mut cx = EvalCx::new(wb, Ok(()));
    let mut table = base.clone();
    let mut done: Vec<QueryStep> = Vec::new();
    let mut apply = |table: QTable, op: StepOp| {
        let next = steps::apply(&mut cx, table, &op).map_err(|e| explain(&e));
        done.push(QueryStep { name: String::new(), op });
        next
    };
    for condition in &shape.conditions {
        let at = base.col(&condition.column).map_err(|e| explain(&e))?;
        let Some(column) = columns.get(at) else { continue };
        let Some(mut value) = condition.literal(column.kind, wb) else { continue };
        if let (Some(Literal::Text(text)), FilterOp::Equals | FilterOp::NotEquals) = (&mut value, condition.op) {
            as_in_data(text, base, at);
        }
        let conditions = vec![FilterCondition { op: condition.op, value }];
        table = apply(table, StepOp::FilterRows { column: column.name.clone(), values: None, conditions, or: false })?;
    }
    let mut known: Vec<&str> = columns.iter().filter(|c| c.code == AMOUNT).map(|c| c.name.as_str()).collect();
    let filtered = view(&table, &codes(&table, &known), wb);
    if let Some(chosen) = &shape.columns {
        table = apply(table, StepOp::ChooseColumns { columns: chosen.clone() })?;
    }
    if let Some(Group { by, totals, count }) = &shape.group {
        let each = totals.iter().map(|(name, op)| Aggregation { name: name.clone(), op: *op, column: Some(name.clone()) });
        let all = count.iter().map(|name| Aggregation { name: name.clone(), op: AggOp::Count, column: None });
        table = apply(table, StepOp::GroupBy { keys: vec![by.clone()], aggregations: each.chain(all).collect() })?;
    }
    for (name, op) in shape.group.iter().flat_map(|g| &g.totals) {
        // De una media interesan los céntimos, y de cuántos distintos hay, no.
        match op {
            AggOp::CountDistinct => known.retain(|k| k != name),
            AggOp::Average => known.push(name),
            _ => {}
        }
    }
    let codes = codes(&table, &known);
    let result = view(&table, &codes, wb);
    let amounts = table.columns.into_iter().zip(&codes).filter(|(_, code)| **code == AMOUNT).map(|(name, _)| name).collect();
    Ok(Arranged { steps: done, filtered, result, amounts })
}

/// Quien escribe «valencia» busca «Valencia», que para el motor es otra.
fn as_in_data(text: &mut String, base: &QTable, at: usize) {
    let lower = text.trim().to_lowercase();
    let mut other = None;
    for value in base.rows.iter().filter_map(|row| row.get(at)?.as_text()) {
        if value == text {
            return;
        }
        if other.is_none() && value.to_lowercase() == lower {
            other = Some(value.to_string());
        }
    }
    if let Some(other) = other {
        *text = other;
    }
}
