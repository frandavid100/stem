//! Las reglas de color de una hoja (el formato condicional): cuáles hay, qué dicen y cómo se ponen, se
//! cambian y se quitan. El motor sabe añadirlas, pero al cambiar una la escribe de nuevo, sin lo que no
//! conoce su orden (el eje de unas barras, los límites de unos iconos), y numera las demás por su sitio
//! en el archivo, que no es su prioridad. Aquí solo cambia lo que se ha elegido.
use crate::{document::Document, formula_text, i18n, local, t};
use gridcraft_core::{CellRef, RangeRef, Value, parse};
use gridcraft_engine::{display, formula};
use gridcraft_model::{CfOperator, CfRule, CfValueKind, Color, CondFormat, DataBarAxis, DataBarDirection, DataBarLook, Fill, Style, Workbook};
use serde_json::json;
use std::sync::Arc;

/// Qué celdas se colorean.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum When {
    Is(CfOperator),
    Contains,
    NotContains,
    Begins,
    Ends,
    Highest,
    Lowest,
    Above,
    Below,
    Repeated,
    NotRepeated,
    Empty,
    NotEmpty,
    Errors,
    NoErrors,
    Dates,
    Formula,
}

/// Las fechas que entiende Excel, contadas desde hoy.
pub const PERIODS: [&str; 10] =
    ["today", "yesterday", "tomorrow", "last7Days", "thisWeek", "lastWeek", "nextWeek", "thisMonth", "lastMonth", "nextMonth"];

pub fn period_names() -> [String; 10] {
    [
        t!("Today"),
        t!("Yesterday"),
        t!("Tomorrow"),
        t!("Last 7 Days"),
        t!("This Week"),
        t!("Last Week"),
        t!("Next Week"),
        t!("This Month"),
        t!("Last Month"),
        t!("Next Month"),
    ]
}

impl When {
    /// Las que se ofrecen. Las otras solo salen en una regla que ya las trae.
    pub const OFFERED: [When; 16] = [
        When::Is(CfOperator::Greater),
        When::Is(CfOperator::GreaterOrEqual),
        When::Is(CfOperator::Less),
        When::Is(CfOperator::LessOrEqual),
        When::Is(CfOperator::Between),
        When::Is(CfOperator::Equal),
        When::Contains,
        When::Dates,
        When::Highest,
        When::Lowest,
        When::Above,
        When::Below,
        When::Repeated,
        When::NotRepeated,
        When::Empty,
        When::Formula,
    ];

    pub fn of(rule: &CfRule) -> Option<When> {
        Some(match rule {
            CfRule::CellIs { op, .. } => When::Is(*op),
            CfRule::Expression { .. } => When::Formula,
            CfRule::ContainsText { .. } => When::Contains,
            CfRule::NotContainsText { .. } => When::NotContains,
            CfRule::BeginsWith { .. } => When::Begins,
            CfRule::EndsWith { .. } => When::Ends,
            CfRule::Blanks { .. } => When::Empty,
            CfRule::NoBlanks { .. } => When::NotEmpty,
            CfRule::Errors { .. } => When::Errors,
            CfRule::NoErrors { .. } => When::NoErrors,
            CfRule::Duplicate { .. } => When::Repeated,
            CfRule::Unique { .. } => When::NotRepeated,
            CfRule::Top10 { bottom, .. } => if *bottom { When::Lowest } else { When::Highest },
            CfRule::AboveAverage { below, .. } => if *below { When::Below } else { When::Above },
            CfRule::TimePeriod { .. } => When::Dates,
            CfRule::ColorScale { .. } | CfRule::DataBar { .. } | CfRule::IconSet { .. } => return None,
        })
    }

    pub fn name(self) -> String {
        match self {
            When::Is(CfOperator::Greater) => t!("Greater Than"),
            When::Is(CfOperator::GreaterOrEqual) => t!("Greater Than or Equal To"),
            When::Is(CfOperator::Less) => t!("Less Than"),
            When::Is(CfOperator::LessOrEqual) => t!("Less Than or Equal To"),
            When::Is(CfOperator::Between) => t!("Between"),
            When::Is(CfOperator::NotBetween) => t!("Not Between"),
            When::Is(CfOperator::Equal) => t!("Equal To"),
            When::Is(CfOperator::NotEqual) => t!("Not Equal To"),
            When::Contains => t!("With the Text"),
            When::NotContains => t!("Without the Text"),
            When::Begins => t!("Starting With"),
            When::Ends => t!("Ending With"),
            When::Highest => t!("Highest"),
            When::Lowest => t!("Lowest"),
            When::Above => t!("Above Average"),
            When::Below => t!("Below Average"),
            When::Repeated => t!("Repeated"),
            When::NotRepeated => t!("Not Repeated"),
            When::Empty => t!("Empty"),
            When::NotEmpty => t!("Not Empty"),
            When::Errors => t!("With Errors"),
            When::NoErrors => t!("Without Errors"),
            When::Dates => t!("With the Date"),
            When::Formula => t!("By a Formula"),
        }
    }

    /// Cuántos textos hay que escribir.
    pub fn values(self) -> usize {
        match self {
            When::Is(CfOperator::Between | CfOperator::NotBetween) => 2,
            When::Is(_) | When::Contains | When::NotContains | When::Begins | When::Ends | When::Formula => 1,
            _ => 0,
        }
    }
}

/// Lo que se ha elegido para unas celdas.
#[derive(Clone, PartialEq, Debug)]
pub struct Choice {
    pub when: When,
    pub values: [String; 2],
    /// Cuántas, de las más altas o las más bajas.
    pub count: u32,
    pub period: String,
    pub style: Style,
}

const fn hex(rgb: u32) -> Color {
    Color::Rgb(rgb)
}

/// Relleno y texto, como los que propone Excel.
pub fn styles() -> [(String, Style); 5] {
    let style = |fill: u32, text: u32| {
        let mut style = Style { fill: Fill::solid(hex(fill)), ..Style::default() };
        style.font.color = hex(text);
        style
    };
    [
        (t!("Green"), style(0xC6EFCE, 0x006100)),
        (t!("Yellow"), style(0xFFEB9C, 0x9C5700)),
        (t!("Red"), style(0xFFC7CE, 0x9C0006)),
        (t!("Blue"), style(0xDDEBF7, 0x1F4E78)),
        (t!("Gray"), style(0xE0E0E0, 0x505050)),
    ]
}

/// Del valor más bajo al más alto.
pub fn scales() -> [(String, CfRule); 6] {
    let scale = |colors: &[u32]| {
        let kinds = if colors.len() == 2 { vec![CfValueKind::Min, CfValueKind::Max] } else { vec![CfValueKind::Min, CfValueKind::Percentile(50.0), CfValueKind::Max] };
        CfRule::ColorScale { stops: kinds.into_iter().zip(colors.iter().map(|c| hex(*c))).collect() }
    };
    [
        (t!("From Red to Green"), scale(&[0xF8696B, 0xFFEB84, 0x63BE7B])),
        (t!("From Green to Red"), scale(&[0x63BE7B, 0xFFEB84, 0xF8696B])),
        (t!("From Blue to Red"), scale(&[0x5A8AC6, 0xFFFFFF, 0xF8696B])),
        (t!("From White to Green"), scale(&[0xFFFFFF, 0x63BE7B])),
        (t!("From White to Red"), scale(&[0xFFFFFF, 0xF8696B])),
        (t!("From White to Blue"), scale(&[0xFFFFFF, 0x5A8AC6])),
    ]
}

/// Lisas, con los negativos hacia el otro lado y en rojo.
pub fn bars() -> [(String, CfRule); 5] {
    let bar = |color: u32| CfRule::DataBar {
        min: CfValueKind::Min,
        max: CfValueKind::Max,
        color: hex(color),
        gradient: false,
        show_value: true,
        look: Some(Box::new(DataBarLook {
            min_length: 0,
            max_length: 100,
            border: None,
            negative: Some(hex(0xFF0000)),
            negative_border: None,
            axis: DataBarAxis::Automatic,
            axis_color: hex(0),
            direction: DataBarDirection::Context,
            auto_min: true,
            auto_max: true,
        })),
    };
    [
        (t!("Blue"), bar(0x638EC6)),
        (t!("Green"), bar(0x63C384)),
        (t!("Orange"), bar(0xFFB628)),
        (t!("Red"), bar(0xFF555A)),
        (t!("Purple"), bar(0x9B6FC4)),
    ]
}

/// Tres puntos: los valores altos en verde, o en rojo si `reverse`.
pub fn dots(reverse: bool) -> CfRule {
    CfRule::IconSet { set: "3TrafficLights1".into(), thresholds: Vec::new(), reverse, show_value: true, icons: Vec::new(), above: Vec::new() }
}

/// `rule` con los colores de `like`. Si son del mismo tipo conserva lo demás: límites, eje, si se ven los números…
pub fn recolored(rule: &CfRule, like: &CfRule) -> CfRule {
    let mut new = rule.clone();
    match (&mut new, like) {
        (CfRule::ColorScale { stops }, CfRule::ColorScale { stops: colors }) if stops.len() == colors.len() => {
            stops.iter_mut().zip(colors).for_each(|(stop, like)| stop.1 = like.1);
        }
        (CfRule::DataBar { color, .. }, CfRule::DataBar { color: like, .. }) => *color = *like,
        (CfRule::IconSet { reverse, icons, .. }, CfRule::IconSet { reverse: like, .. }) => {
            if *reverse != *like {
                *reverse = *like;
                // Los elegidos uno a uno no siguen la dirección del conjunto.
                icons.reverse();
            }
        }
        _ => return like.clone(),
    }
    new
}

/// Cambia el estilo de una regla que lo tiene.
fn with_style(rule: &CfRule, style: &Style) -> CfRule {
    let mut rule = rule.clone();
    match &mut rule {
        CfRule::CellIs { style: s, .. }
        | CfRule::Expression { style: s, .. }
        | CfRule::ContainsText { style: s, .. }
        | CfRule::NotContainsText { style: s, .. }
        | CfRule::BeginsWith { style: s, .. }
        | CfRule::EndsWith { style: s, .. }
        | CfRule::Blanks { style: s }
        | CfRule::NoBlanks { style: s }
        | CfRule::Errors { style: s }
        | CfRule::NoErrors { style: s }
        | CfRule::Duplicate { style: s }
        | CfRule::Unique { style: s }
        | CfRule::Top10 { style: s, .. }
        | CfRule::AboveAverage { style: s, .. }
        | CfRule::TimePeriod { style: s, .. } => **s = style.clone(),
        CfRule::ColorScale { .. } | CfRule::DataBar { .. } | CfRule::IconSet { .. } => {}
    }
    rule
}

/// «B2:B9, D2:D9», escrito por alguien.
pub fn read_ranges(text: &str) -> Result<Vec<RangeRef>, String> {
    let parts = text.split([',', ';', ' ']).map(str::trim).filter(|p| !p.is_empty());
    let ranges: Option<Vec<RangeRef>> = parts.map(|p| RangeRef::parse(&p.replace('$', ""))).collect();
    ranges.filter(|r| !r.is_empty()).ok_or_else(|| t!("Write the cells like this: B2:B9"))
}

pub fn ranges_text(ranges: &[RangeRef]) -> String {
    ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(", ")
}

/// El número de una comparación, con el formato de las celdas que se comparan si así se lee igual.
fn number_text(wb: &Workbook, n: f64, code: &str) -> String {
    let plain = Value::Number(n).display().replace('.', &wb.region.decimal.to_string());
    let format = display::number_format(code);
    let shown = if format.is_percent() {
        format!("{:.14e}", n * 100.0).parse::<f64>().map(|p| format!("{}%", Value::Number(p).display()).replace('.', &wb.region.decimal.to_string())).ok()
    } else if format.is_date() {
        Some(display::format(&Value::Number(n), code, wb).text.trim().to_string())
    } else {
        None
    };
    let same = |text: &String| parse::parse_input_in(text, wb.date_system, wb.region).value.as_f64().is_some_and(|m| (m - n).abs() <= n.abs() * 1e-14);
    shown.filter(same).unwrap_or(plain)
}

/// Mueve una fórmula escrita para una celda a otra, como al copiarla.
fn shifted(body: &str, from: CellRef, to: CellRef) -> String {
    if from == to {
        return body.to_string();
    }
    let (dr, dc) = (i64::from(to.row) - i64::from(from.row), i64::from(to.col) - i64::from(from.col));
    formula::parse(body).map_or_else(|_| body.to_string(), |e| formula::print(&formula::adjust::shift_relative(e, dr, dc)))
}

impl Document {
    /// Las reglas de la hoja, primero la que manda, cada una con su sitio en el libro.
    pub fn rules(&self) -> Vec<(usize, &CondFormat)> {
        let mut list: Vec<_> = self.sheet().cond_formats.iter().enumerate().filter(|(_, r)| !r.ranges.is_empty()).collect();
        list.sort_by_key(|(_, r)| r.priority);
        list
    }

    /// El formato de la primera celda con un número de las que mira una regla.
    fn compared_format(&self, ranges: &[RangeRef]) -> String {
        let sheet = self.sheet();
        let first = ranges.iter().flat_map(|r| sheet.cells.iter_range(*r).take(200)).find(|(_, c)| matches!(c.value, Value::Number(_)));
        first.map(|(_, c)| self.wb().styles.get(c.style).num_fmt.as_str().to_string()).unwrap_or_default()
    }

    /// Lo que compara una regla, como se escribiría en una celda.
    fn compared_text(&self, body: &str, ranges: &[RangeRef]) -> String {
        let body = body.strip_prefix('=').unwrap_or(body).trim();
        if let Ok(n) = body.parse::<f64>() {
            return number_text(self.wb(), n, &self.compared_format(ranges));
        }
        let text = body.strip_prefix('"').and_then(|b| b.strip_suffix('"')).filter(|b| !b.replace("\"\"", "").contains('"'));
        if let Some(text) = text {
            return text.replace("\"\"", "\"");
        }
        if matches!(body, "TRUE" | "FALSE") {
            return local::shown(body).to_string();
        }
        self.formula_shown(body)
    }

    fn formula_shown(&self, body: &str) -> String {
        formula_text::display(&format!("={}", body.trim_start_matches('=')), Self::locale(), self.wb(), self.sheet_index())
    }

    /// Lo que se elige en una regla para unas celdas; ninguna cosa en las escalas, las barras y los puntos.
    pub fn rule_choice(&self, rule: &CondFormat) -> Option<Choice> {
        let when = When::of(&rule.rule)?;
        let (mut values, mut count, mut in_period) = ([String::new(), String::new()], 10, PERIODS[0].to_string());
        match &rule.rule {
            CfRule::CellIs { a, b, .. } => {
                values[0] = self.compared_text(a, &rule.ranges);
                values[1] = b.as_ref().map(|b| self.compared_text(b, &rule.ranges)).unwrap_or_default();
            }
            CfRule::Expression { formula, .. } => values[0] = self.formula_shown(formula),
            CfRule::ContainsText { text, .. } | CfRule::NotContainsText { text, .. } | CfRule::BeginsWith { text, .. } | CfRule::EndsWith { text, .. } => {
                values[0] = text.clone();
            }
            CfRule::Top10 { rank, .. } => count = *rank,
            CfRule::TimePeriod { period, .. } => in_period = period.clone(),
            _ => {}
        }
        Some(Choice { when, values, count, period: in_period, style: rule.rule.style().cloned().unwrap_or_default() })
    }

    /// Una regla en una línea.
    pub fn describe_rule(&self, rule: &CondFormat) -> String {
        let Some(Choice { when, values: [a, b], count, period, .. }) = self.rule_choice(rule) else {
            return match rule.rule {
                CfRule::ColorScale { .. } => t!("Color Scale"),
                CfRule::DataBar { .. } => t!("Bars"),
                _ => t!("Dots"),
            };
        };
        match when {
            When::Is(CfOperator::Between) => t!("Between {a} and {b}", a = a, b = b),
            When::Is(CfOperator::NotBetween) => t!("Not between {a} and {b}", a = a, b = b),
            When::Highest | When::Lowest => {
                let percent = matches!(rule.rule, CfRule::Top10 { percent: true, .. });
                let count = if percent { format!("{count} %") } else { count.to_string() };
                if when == When::Highest { t!("The {n} highest", n = count) } else { t!("The {n} lowest", n = count) }
            }
            When::Dates => match PERIODS.iter().position(|p| *p == period) {
                Some(i) => format!("{}: {}", t!("Date"), period_names()[i]),
                None => when.name(),
            },
            When::Formula => a,
            _ if when.values() == 1 => format!("{} {a}", when.name()),
            _ => when.name(),
        }
    }

    /// Lo escrito para comparar, como lo guarda una regla.
    fn compared(&self, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err(t!("Write a value to compare with"));
        }
        if text.starts_with('=') {
            return self.rule_formula(text);
        }
        if let Some(value) = local::typed(text).filter(|_| i18n::is_spanish()) {
            return Ok(value.to_string());
        }
        Ok(match parse::parse_input_in(text, self.wb().date_system, self.wb().region).value {
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => if b { "TRUE" } else { "FALSE" }.to_string(),
            _ => format!("\"{}\"", text.replace('"', "\"\"")),
        })
    }

    fn rule_formula(&self, text: &str) -> Result<String, String> {
        let text = text.trim();
        let wrong = || t!("There is a problem with this formula");
        let text = format!("={}", text.trim_start_matches('='));
        // Como si se escribiera en la última celda: en una de texto no se leería como fórmula.
        let read = formula_text::canonical(&text, Self::locale(), self.region(), self.wb(), self.sheet_index(), RangeRef::all().end).map_err(|_| wrong())?;
        let body = read.strip_prefix('=').filter(|b| !b.trim().is_empty()).ok_or_else(wrong)?;
        Ok(body.to_string())
    }

    /// La regla elegida para `ranges`. `old` es la que había: lo que no se ha tocado se queda como estaba.
    /// Las fórmulas están escritas para `at`, la primera celda que tenía la regla al empezar.
    pub fn rule_of(&self, choice: &Choice, at: CellRef, ranges: &[RangeRef], old: Option<&CondFormat>) -> Result<CfRule, String> {
        let to = RangeRef::top_left(ranges).unwrap_or(at);
        let old = old.map(|o| (&o.rule, self.rule_choice(o)));
        let was = old.as_ref().and_then(|(rule, choice)| Some((*rule, choice.as_ref()?)));
        let style = Box::new(choice.style.clone());
        // Lo que ya decía, tal como está en el archivo.
        let same = was.filter(|(_, c)| (c.when, &c.values, c.count, &c.period) == (choice.when, &choice.values, choice.count, &choice.period));
        if let Some((rule, _)) = same {
            let mut rule = with_style(rule, &style);
            if at != to {
                rule.relative_formulas_mut().into_iter().for_each(|f| *f = shifted(f.trim_start_matches('='), at, to));
            }
            return Ok(rule);
        }
        let text = || match choice.values[0].as_str() {
            "" => Err(t!("Write the text to look for")),
            text => Ok(text.to_string()),
        };
        let value = |i: usize| -> Result<String, String> {
            let kept = was.filter(|(_, c)| c.values[i] == choice.values[i]).and_then(|(rule, _)| match rule {
                CfRule::CellIs { a, b, .. } => if i == 0 { Some(a.clone()) } else { b.clone() },
                _ => None,
            });
            let body = kept.map_or_else(|| self.compared(&choice.values[i]), |k| Ok(k.trim_start_matches('=').to_string()))?;
            Ok(shifted(&body, at, to))
        };
        Ok(match choice.when {
            When::Is(op) => CfRule::CellIs { op, a: value(0)?, b: if choice.when.values() == 2 { Some(value(1)?) } else { None }, style },
            When::Contains => CfRule::ContainsText { text: text()?, style },
            When::NotContains => CfRule::NotContainsText { text: text()?, style },
            When::Begins => CfRule::BeginsWith { text: text()?, style },
            When::Ends => CfRule::EndsWith { text: text()?, style },
            When::Highest | When::Lowest => {
                let percent = matches!(was, Some((CfRule::Top10 { percent: true, .. }, _)));
                CfRule::Top10 { bottom: choice.when == When::Lowest, percent, rank: choice.count.max(1), style }
            }
            When::Above | When::Below => CfRule::AboveAverage { below: choice.when == When::Below, equal: false, std_dev: 0, style },
            When::Repeated => CfRule::Duplicate { style },
            When::NotRepeated => CfRule::Unique { style },
            When::Empty => CfRule::Blanks { style },
            When::NotEmpty => CfRule::NoBlanks { style },
            When::Errors => CfRule::Errors { style },
            When::NoErrors => CfRule::NoErrors { style },
            When::Dates => CfRule::TimePeriod { period: choice.period.clone(), style },
            When::Formula => CfRule::Expression { formula: shifted(&self.rule_formula(&choice.values[0])?, at, to), style },
        })
    }

    /// Una regla nueva manda sobre las que había, como en Excel.
    pub fn add_rule(&mut self, ranges: Vec<RangeRef>, rule: CfRule) -> Result<(), String> {
        let mut list = self.sheet().cond_formats.clone();
        list.iter_mut().for_each(|r| r.priority = r.priority.saturating_add(1));
        list.insert(0, CondFormat { ranges, rule, priority: 1, stop_if_true: false });
        self.set_rules(list)
    }

    pub fn change_rule(&mut self, index: usize, ranges: Vec<RangeRef>, rule: CfRule) -> Result<(), String> {
        let mut list = self.sheet().cond_formats.clone();
        let Some(old) = list.get_mut(index) else { return Ok(()) };
        if old.ranges == ranges && old.rule == rule {
            return Ok(());
        }
        (old.ranges, old.rule) = (ranges, rule);
        self.set_rules(list)
    }

    pub fn remove_rule(&mut self, index: usize) -> Result<(), String> {
        let mut list = self.sheet().cond_formats.clone();
        if index < list.len() {
            list.remove(index);
        }
        self.set_rules(list)
    }

    /// Un solo paso que se puede deshacer. La orden del motor comprueba si la hoja está protegida y anota
    /// el paso; las reglas que deja se cambian después por las de verdad.
    fn set_rules(&mut self, list: Vec<CondFormat>) -> Result<(), String> {
        let index = self.sheet_index();
        let cell = self.selection().active.a1();
        self.step("Color Rules", |doc| {
            doc.session.execute("home.conditionalFormat", json!({"range": cell, "rule": {"type": "noBlanks"}}))?;
            if let Some(sheet) = doc.session.active_mut().and_then(|state| Arc::make_mut(&mut state.wb).sheet_mut(index)) {
                sheet.cond_formats = list;
            }
            Ok(())
        })
    }
}
