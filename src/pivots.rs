//! Tablas dinámicas: crearlas a partir de una lista y elegir qué va en filas, columnas, valores y
//! filtros. El cálculo y el dibujo del informe son del motor.
use crate::{document::Document, t};
use gridcraft_core::{CellRef, DateSystem, Value, number_to_text};
use gridcraft_engine::{EngineError, Session, pivot};
use gridcraft_model::{PivotDateGroup, PivotField, PivotFilter, PivotFunc, PivotLayout, PivotTable, PivotValue, PivotWords, Workbook};
use serde_json::json;
use std::collections::{HashMap, HashSet};

/// Las partes de una tabla dinámica, en el orden en que se enseñan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Rows,
    Columns,
    Values,
    Filters,
}

impl Area {
    pub const ALL: [Area; 4] = [Area::Rows, Area::Columns, Area::Values, Area::Filters];

    pub fn name(self) -> String {
        match self {
            Area::Rows => t!("Rows"),
            Area::Columns => t!("Columns"),
            Area::Values => t!("Values"),
            Area::Filters => t!("Filters"),
        }
    }
}

/// Lo que se ofrece calcular; lo demás que traiga un archivo se respeta.
pub const FUNCTIONS: [PivotFunc; 5] = [PivotFunc::Sum, PivotFunc::Count, PivotFunc::Average, PivotFunc::Max, PivotFunc::Min];

pub fn function_name(f: PivotFunc) -> String {
    match f {
        PivotFunc::Sum => t!("Sum"),
        PivotFunc::Count => t!("Count"),
        PivotFunc::Average => t!("Average"),
        PivotFunc::Max => t!("Maximum"),
        PivotFunc::Min => t!("Minimum"),
        PivotFunc::Product => t!("Product"),
        PivotFunc::CountNumbers => t!("Count Numbers"),
        PivotFunc::DistinctCount => t!("Count Different"),
        PivotFunc::StdDev | PivotFunc::StdDevP => t!("Standard Deviation"),
        PivotFunc::Var | PivotFunc::VarP => t!("Variance"),
    }
}

/// Cómo se ofrece juntar las fechas; los días sueltos que traiga un archivo se respetan.
const GROUPS: [PivotDateGroup; 4] = [PivotDateGroup::None, PivotDateGroup::Months, PivotDateGroup::Quarters, PivotDateGroup::Years];

/// El nombre que se pone solo a un valor.
fn caption(f: PivotFunc, field: &str) -> String {
    match f {
        PivotFunc::Sum => t!("Sum of {field}", field = field),
        PivotFunc::Count | PivotFunc::CountNumbers | PivotFunc::DistinctCount => t!("Count of {field}", field = field),
        PivotFunc::Average => t!("Average of {field}", field = field),
        PivotFunc::Max => t!("Maximum of {field}", field = field),
        PivotFunc::Min => t!("Minimum of {field}", field = field),
        f => format!("{} of {field}", pivot::func_caption(f)),
    }
}

/// Una columna de los datos.
#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub numbers: bool,
}

/// Una tabla dinámica tal como va a quedar.
pub struct Plan {
    /// La hoja y el número de la que se cambia; ninguno si es nueva.
    at: Option<(usize, usize)>,
    pub table: PivotTable,
    pub fields: Vec<Field>,
    source: pivot::Source,
    date_system: DateSystem,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// La tabla dinámica en la que está una celda de la hoja que se ve.
pub fn at(doc: &Document, cell: CellRef) -> Option<(usize, usize)> {
    let found = doc.sheet().pivots.iter().position(|p| p.last_range.is_some_and(|r| r.contains(cell)))?;
    Some((doc.sheet_index(), found))
}

impl Plan {
    /// Una nueva, con los datos que hay alrededor de la celda activa. Empieza con algo que ya dice
    /// algo: la primera columna de texto y el último número.
    pub fn new(doc: &Document) -> Result<Self, String> {
        let sheet = doc.sheet();
        let (active, selected) = (doc.selection().active, doc.selection().current());
        let source = match sheet.table_at(active) {
            Some(table) => table.name.clone(),
            None => {
                let range = if selected.is_single() { gridcraft_engine::selection::current_region(sheet, active) } else { sheet.used_range().and_then(|used| selected.intersection(&used)).unwrap_or(selected) };
                if range.start.row == range.end.row {
                    return Err(t!("Choose a cell in a list with a name over each column"));
                }
                pivot::range_text(&sheet.name, range)
            }
        };
        let mut plan = Self::read(doc.wb(), None, PivotTable { source, ..Default::default() }, doc.sheet_index())?;
        // Una fecha o un nombre distinto en cada fila no agrupan nada.
        let words = |i: &usize| !plan.fields[*i].numbers && !plan.source.dates.get(*i).copied().unwrap_or(false);
        let repeated = |i: &usize| pivot::distinct_labels(doc.wb(), &plan.source, *i, PivotDateGroup::None, usize::MAX).len() < plan.source.rows.len();
        let all = 0..plan.fields.len();
        let text = all.clone().filter(words).find(repeated).or_else(|| all.clone().find(words)).or_else(|| all.clone().find(|i| !plan.fields[*i].numbers));
        let number = plan.fields.iter().rposition(|f| f.numbers);
        if let Some(i) = text {
            plan.add(Area::Rows, i);
        }
        if let Some(i) = number.or(text) {
            plan.add(Area::Values, i);
        }
        Ok(plan)
    }

    /// Para cambiar una que ya está.
    pub fn of(doc: &Document, (sheet, index): (usize, usize)) -> Result<Self, String> {
        let table = doc.wb().sheet(sheet).and_then(|s| s.pivots.get(index)).cloned().ok_or_else(|| t!("The pivot table is no longer there"))?;
        if table.not_editable().is_some() {
            return Err(unchangeable(&table));
        }
        Self::read(doc.wb(), Some((sheet, index)), table, sheet)
    }

    fn read(wb: &Workbook, at: Option<(usize, usize)>, table: PivotTable, sheet: usize) -> Result<Self, String> {
        let source = pivot::read_source(wb, &table.source, sheet).map_err(|e| refused(&e))?;
        let numbers = |i: usize| source.numeric.get(i).copied().unwrap_or(false) && !source.dates.get(i).copied().unwrap_or(false);
        let fields = source.headers.iter().enumerate().map(|(i, name)| Field { name: name.clone(), numbers: numbers(i) }).collect();
        let mut plan = Self { at, table, fields, source, date_system: wb.date_system };
        plan.name_numbers(wb);
        Ok(plan)
    }

    /// Un archivo dice los números y las fechas que deja pasar un filtro sin su formato, 43091 en vez
    /// de 22/12/2017. Aquí se llaman como en la lista.
    fn name_numbers(&mut self, wb: &Workbook) {
        for filter in &mut self.table.filters {
            let (Some(column), Some(selected)) = (self.source.col(&filter.source_col), &mut filter.selected) else { continue };
            let plain: HashSet<String> = selected.iter().filter(|s| s.parse::<f64>().is_ok()).cloned().collect();
            if plain.is_empty() {
                continue;
            }
            let format = self.source.formats.get(column).map_or("General", String::as_str);
            let mut names = HashMap::new();
            for value in self.source.rows.iter().filter_map(|row| row.get(column)) {
                if let Value::Number(n) = value {
                    let text = number_to_text(*n);
                    if plain.contains(&text) && !names.contains_key(&text) {
                        let name = pivot::item_label(wb, value, PivotDateGroup::None, format);
                        names.insert(text, name);
                    }
                }
            }
            for item in selected {
                if let Some(name) = names.get(item) {
                    item.clone_from(name);
                }
            }
        }
    }

    pub fn is_new(&self) -> bool {
        self.at.is_none()
    }

    /// Sin nada en filas, columnas ni valores no hay tabla.
    pub fn is_ready(&self) -> bool {
        !(self.table.rows.is_empty() && self.table.columns.is_empty() && self.table.values.is_empty())
    }

    /// Lo que hay en una parte, con el nombre que se enseña. Un filtro de una columna que está en
    /// filas o en columnas oculta algunas de ellas y no es un filtro aparte.
    pub fn names(&self, area: Area) -> Vec<String> {
        // Un archivo llama «Years» a los años de una fecha; aquí se dice al lado, en su menú.
        let automatic = |f: &PivotField, name: &str| {
            let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
            f.date_group != PivotDateGroup::None && (same(name, f.date_group.caption()) || name == group_name(f.date_group))
        };
        let on_axis = |f: &PivotField| f.caption.as_ref().filter(|c| !automatic(f, c)).unwrap_or(&f.source_col).clone();
        match area {
            Area::Rows => self.table.rows.iter().map(on_axis).collect(),
            Area::Columns => self.table.columns.iter().map(on_axis).collect(),
            Area::Values => self.table.values.iter().map(|v| v.source_col.clone()).collect(),
            Area::Filters => self.filters().map(|(_, f)| f.caption.as_ref().unwrap_or(&f.source_col).clone()).collect(),
        }
    }

    /// Las columnas de los datos que hay en una parte.
    fn sources(&self, area: Area) -> Vec<&str> {
        match area {
            Area::Rows => self.table.rows.iter().map(|f| f.source_col.as_str()).collect(),
            Area::Columns => self.table.columns.iter().map(|f| f.source_col.as_str()).collect(),
            Area::Values => self.table.values.iter().map(|v| v.source_col.as_str()).collect(),
            Area::Filters => self.filters().map(|(_, f)| f.source_col.as_str()).collect(),
        }
    }

    fn on_axes(&self, name: &str) -> bool {
        self.table.rows.iter().chain(&self.table.columns).any(|f| same(&f.source_col, name))
    }

    /// Los que se ven en el informe. Los de una segmentación de una columna que no está en él no.
    fn filters(&self) -> impl Iterator<Item = (usize, &PivotFilter)> {
        self.table.filters.iter().enumerate().filter(|(_, f)| !f.off_report && !self.on_axes(&f.source_col))
    }

    /// Dónde está en la tabla el filtro que se enseña en ese lugar.
    fn filter_place(&self, index: usize) -> Option<usize> {
        self.filters().nth(index).map(|(i, _)| i)
    }

    /// Las columnas que se pueden añadir a una parte. A los valores, cualquiera y las veces que se
    /// quiera; una fecha agrupada, mientras le queden grupos.
    pub fn offered(&self, area: Area) -> Vec<usize> {
        let names = self.sources(area);
        let again = |name: &str| matches!(area, Area::Rows | Area::Columns) && self.next_group(name).is_some();
        (0..self.fields.len()).map(|i| (i, &self.fields[i].name)).filter(|(_, name)| area == Area::Values || !names.iter().any(|n| same(n, name)) || again(name)).map(|(i, _)| i).collect()
    }

    /// Cómo se junta una columna en las filas y en las columnas del informe.
    fn groups_of(&self, name: &str) -> Vec<PivotDateGroup> {
        self.table.rows.iter().chain(&self.table.columns).filter(|f| same(&f.source_col, name)).map(|f| f.date_group).collect()
    }

    /// Lo que se añade a una fecha que ya está agrupada.
    fn next_group(&self, name: &str) -> Option<PivotDateGroup> {
        let used = self.groups_of(name);
        if used.is_empty() || used.contains(&PivotDateGroup::None) {
            return None;
        }
        [PivotDateGroup::Years, PivotDateGroup::Months, PivotDateGroup::Quarters].into_iter().find(|g| !used.contains(g))
    }

    fn axis(&self, area: Area) -> &[PivotField] {
        match area {
            Area::Rows => &self.table.rows,
            Area::Columns => &self.table.columns,
            _ => &[],
        }
    }

    fn axis_mut(&mut self, area: Area) -> Option<&mut Vec<PivotField>> {
        match area {
            Area::Rows => Some(&mut self.table.rows),
            Area::Columns => Some(&mut self.table.columns),
            _ => None,
        }
    }

    /// Cómo está agrupada una fecha de las filas o de las columnas.
    pub fn date_group(&self, area: Area, index: usize) -> PivotDateGroup {
        self.axis(area).get(index).map(|f| f.date_group).unwrap_or_default()
    }

    /// Cómo se puede agrupar; nada si no es una fecha. No se ofrece lo que ya está en otro sitio.
    pub fn date_groups(&self, area: Area, index: usize) -> Vec<PivotDateGroup> {
        let Some(field) = self.axis(area).get(index) else { return Vec::new() };
        let date = self.source.col(&field.source_col).is_some_and(|c| self.source.dates.get(c).copied().unwrap_or(false));
        if !date && field.date_group == PivotDateGroup::None {
            return Vec::new();
        }
        let used = self.groups_of(&field.source_col);
        let mut groups: Vec<_> = GROUPS.into_iter().filter(|g| *g == field.date_group || !used.contains(g) && (*g != PivotDateGroup::None || used.len() == 1)).collect();
        if !groups.contains(&field.date_group) {
            groups.insert(0, field.date_group);
        }
        groups
    }

    /// Agrupa una fecha. Si hay varios años, los meses y los trimestres van dentro de cada uno: si
    /// no, enero de un año se sumaría con el de otro. Devuelve dónde queda.
    pub fn set_date_group(&mut self, area: Area, index: usize, group: PivotDateGroup) -> usize {
        let Some(field) = self.axis(area).get(index).filter(|f| f.date_group != group) else { return index };
        let (name, before) = (field.source_col.clone(), self.groups_of(&field.source_col));
        let years = matches!(group, PivotDateGroup::Months | PivotDateGroup::Quarters) && before == [PivotDateGroup::None] && self.many_years(&name);
        let Some(list) = self.axis_mut(area) else { return index };
        // Lo que se decía de cada fecha no vale para los meses.
        list[index] = PivotField { source_col: name.clone(), date_group: group, sort: list[index].sort, sort_by: list[index].sort_by.take(), subtotal: list[index].subtotal, ..Default::default() };
        if years {
            list.insert(index, PivotField { source_col: name.clone(), date_group: PivotDateGroup::Years, ..Default::default() });
            self.grown(area);
        }
        self.regrouped(&name, &before);
        index + usize::from(years)
    }

    fn many_years(&self, name: &str) -> bool {
        let Some(column) = self.source.col(name) else { return false };
        let (mut first, mut last) = (f64::MAX, f64::MIN);
        for row in &self.source.rows {
            if let Some(Value::Number(n)) = row.get(column) {
                (first, last) = (first.min(*n), last.max(*n));
            }
        }
        let year = |n: f64| gridcraft_core::date::datetime_from_serial(self.date_system, n).map(|d| d.year);
        first <= last && year(first) != year(last)
    }

    /// Un filtro elige por los nombres que se ven: los de las fechas no sirven para los meses.
    fn regrouped(&mut self, name: &str, before: &[PivotDateGroup]) {
        let now = self.groups_of(name);
        if before.first().copied().unwrap_or_default() == now.first().copied().unwrap_or_default() {
            return;
        }
        if now.is_empty() {
            self.table.filters.iter_mut().filter(|f| same(&f.source_col, name)).for_each(|f| f.selected = None);
        } else {
            self.table.filters.retain(|f| !same(&f.source_col, name));
        }
    }

    /// Con otro número de campos, los valores vuelven a ir al final.
    fn grown(&mut self, area: Area) {
        if (area == Area::Rows) == self.table.values_on_rows {
            self.table.values_position = None;
        }
    }

    /// Otro grupo de una fecha que ya está agrupada: el que falte o, si en la otra parte hay
    /// varios, el mayor de ellos, para ver los años frente a los meses.
    fn add_group(&mut self, area: Area, name: &str) -> bool {
        let other = if area == Area::Rows { Area::Columns } else { Area::Rows };
        let before = self.groups_of(name);
        if before.is_empty() || before.contains(&PivotDateGroup::None) {
            return false;
        }
        let there: Vec<usize> = self.axis(other).iter().enumerate().filter(|(_, f)| same(&f.source_col, name)).map(|(i, _)| i).collect();
        let here = self.axis(area).iter().any(|f| same(&f.source_col, name));
        let largest = there.iter().copied().max_by_key(|i| self.axis(other)[*i].date_group.fineness()).filter(|_| !here && there.len() > 1);
        let field = match (largest, self.next_group(name)) {
            (Some(i), _) => {
                self.grown(other);
                self.axis_mut(other).map(|list| list.remove(i))
            }
            (None, Some(date_group)) => Some(PivotField { source_col: name.to_string(), date_group, ..Default::default() }),
            _ => None,
        };
        let (Some(field), Some(list)) = (field, self.axis_mut(area)) else { return false };
        // Los años, delante de los meses.
        let place = list.iter().position(|f| same(&f.source_col, name) && f.date_group.fineness() < field.date_group.fineness()).unwrap_or(list.len());
        list.insert(place, field);
        self.grown(area);
        self.regrouped(name, &before);
        true
    }

    /// Añade una columna al final de una parte; si estaba en otra que no sean los valores, sale de ella.
    pub fn add(&mut self, area: Area, field: usize) {
        let Some(field) = self.fields.get(field).cloned() else { return };
        let name = field.name;
        if area == Area::Values {
            let func = if field.numbers { PivotFunc::Sum } else { PivotFunc::Count };
            let caption = self.free_caption(&caption(func, &name), None);
            self.table.values.push(PivotValue { source_col: name, func, name: caption, ..Default::default() });
            return;
        }
        if area != Area::Filters && self.add_group(area, &name) {
            return;
        }
        let before = self.groups_of(&name);
        // Al cambiar de filas a columnas conserva su orden y lo que tuviera oculto. Una fecha
        // agrupada puede estar varias veces: años, meses…
        let mut kept = Vec::new();
        for (rows, list) in [(true, &mut self.table.rows), (false, &mut self.table.columns)] {
            let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(list).into_iter().partition(|f| same(&f.source_col, &name));
            *list = stay;
            if !gone.is_empty() && rows == self.table.values_on_rows {
                self.table.values_position = None;
            }
            kept.extend(gone);
        }
        if area == Area::Filters {
            match self.table.filters.iter_mut().find(|f| same(&f.source_col, &name)) {
                Some(filter) => filter.off_report = false,
                None => self.table.filters.push(PivotFilter { source_col: name.clone(), ..Default::default() }),
            }
            self.regrouped(&name, &before);
            return;
        }
        self.table.filters.retain(|f| !same(&f.source_col, &name) || f.selected.is_some());
        // Lo que se elegía en el filtro se oculta ahora en las filas o en las columnas.
        self.table.filters.iter_mut().filter(|f| same(&f.source_col, &name)).for_each(|f| f.off_report = false);
        if kept.is_empty() {
            kept.push(PivotField { source_col: name, date_group: PivotDateGroup::None, ..Default::default() });
        }
        if area == Area::Rows { self.table.rows.extend(kept) } else { self.table.columns.extend(kept) }
    }

    pub fn remove(&mut self, area: Area, index: usize) {
        let before = self.axis(area).get(index).map(|f| self.groups_of(&f.source_col)).unwrap_or_default();
        let gone = match area {
            Area::Rows if index < self.table.rows.len() => self.table.rows.remove(index).source_col,
            Area::Columns if index < self.table.columns.len() => self.table.columns.remove(index).source_col,
            Area::Values if index < self.table.values.len() => {
                let value = self.table.values.remove(index);
                for field in self.table.rows.iter_mut().chain(&mut self.table.columns).filter(|f| f.sort_by.as_deref() == Some(&value.name)) {
                    field.sort_by = None;
                }
                return;
            }
            Area::Filters => {
                if let Some(i) = self.filter_place(index) {
                    self.table.filters.remove(i);
                }
                return;
            }
            _ => return,
        };
        self.grown(area);
        if self.on_axes(&gone) {
            self.regrouped(&gone, &before);
        } else {
            self.table.filters.retain(|f| !same(&f.source_col, &gone));
        }
    }

    /// Cambia el orden dentro de una parte.
    pub fn shift(&mut self, area: Area, from: usize, to: usize) {
        fn shift<T>(list: &mut Vec<T>, from: usize, to: usize) {
            if from < list.len() && to < list.len() {
                let item = list.remove(from);
                list.insert(to, item);
            }
        }
        match area {
            Area::Rows => shift(&mut self.table.rows, from, to),
            Area::Columns => shift(&mut self.table.columns, from, to),
            Area::Values => shift(&mut self.table.values, from, to),
            Area::Filters => {
                let places: Vec<usize> = self.filters().map(|(i, _)| i).collect();
                if let (Some(from), Some(to)) = (places.get(from), places.get(to)) {
                    shift(&mut self.table.filters, *from, *to);
                }
            }
        }
    }

    fn free_caption(&self, base: &str, except: Option<usize>) -> String {
        let taken = |name: &str| self.table.values.iter().enumerate().any(|(i, v)| Some(i) != except && same(&v.name, name)) || self.fields.iter().any(|f| same(&f.name, name));
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|n| format!("{base}{n}")).find(|n| !taken(n)).unwrap_or_default()
    }

    /// Cambia lo que se calcula con un valor. Su nombre cambia también si era el automático.
    pub fn set_function(&mut self, index: usize, func: PivotFunc) {
        let Some(value) = self.table.values.get(index).cloned() else { return };
        let automatic = [caption(value.func, &value.source_col), format!("{} of {}", pivot::func_caption(value.func), value.source_col)];
        let automatic = automatic.iter().any(|a| value.name.strip_prefix(a.as_str()).is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit())));
        let name = if automatic { self.free_caption(&caption(func, &value.source_col), Some(index)) } else { value.name.clone() };
        for field in self.table.rows.iter_mut().chain(&mut self.table.columns).filter(|f| f.sort_by.as_deref() == Some(&value.name)) {
            field.sort_by = Some(name.clone());
        }
        self.table.values[index] = PivotValue { func, name, ..value };
    }

    /// Lo que hay en la columna de un filtro, cómo se enseña, y si se deja pasar.
    pub fn items(&self, doc: &Document, index: usize) -> Vec<Item> {
        let Some((_, filter)) = self.filters().nth(index) else { return Vec::new() };
        let Some(column) = self.source.col(&filter.source_col) else { return Vec::new() };
        let labels = pivot::distinct_labels(doc.wb(), &self.source, column, PivotDateGroup::None, usize::MAX);
        let on = |label: &str| filter.selected.as_ref().is_none_or(|s| s.iter().any(|x| same(x, label)));
        // Dos números que se ven igual con su formato van juntos: el filtro los elige por lo que se ve.
        let mut seen = HashSet::new();
        labels.into_iter().filter(|label| seen.insert(label.to_ascii_lowercase())).map(|label| Item { on: on(&label), shown: shown(filter, &label), label }).collect()
    }

    /// Lo que un filtro deja pasar; `None`, todo.
    pub fn set_filter(&mut self, index: usize, selected: Option<Vec<String>>) {
        if let Some(i) = self.filter_place(index) {
            self.table.filters[i].selected = selected;
        }
    }

    /// Lo que un filtro deja pasar, como se enseña; `None`, todo.
    pub fn selected(&self, index: usize) -> Option<Vec<String>> {
        let (_, filter) = self.filters().nth(index)?;
        Some(filter.selected.as_ref()?.iter().map(|label| shown(filter, label)).collect())
    }
}

/// Uno de los datos de la columna de un filtro.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// El nombre que le da la tabla.
    pub label: String,
    pub shown: String,
    pub on: bool,
}

fn shown(filter: &PivotFilter, label: &str) -> String {
    match filter.item_captions.iter().find(|(item, _)| same(item, label)) {
        Some((_, own)) => own.clone(),
        None => words().item(label, PivotDateGroup::None).unwrap_or_else(|| label.to_string()),
    }
}

pub fn group_name(group: PivotDateGroup) -> String {
    let [years, quarters, months, days] = words().groups;
    match group {
        PivotDateGroup::Years => years,
        PivotDateGroup::Quarters => quarters,
        PivotDateGroup::Months => months,
        PivotDateGroup::Days => days,
        PivotDateGroup::None => t!("Not Grouped"),
    }
}

/// Lo que el motor escribe por su cuenta en los informes, en el idioma de la aplicación.
pub(crate) fn words() -> PivotWords {
    PivotWords {
        all: t!("(All)"),
        multiple_items: t!("(Multiple Items)"),
        blank: t!("(blank)"),
        row_labels: t!("Row Labels"),
        column_labels: t!("Column Labels"),
        values: t!("Values"),
        grand_total: t!("Grand Total"),
        total: t!("Total"),
        item_total: t!("{} Total"),
        value_total: t!("Total {}"),
        groups: [t!("Years"), t!("Quarters"), t!("Months"), t!("Days")],
        quarters: [t!("Qtr1"), t!("Qtr2"), t!("Qtr3"), t!("Qtr4")],
        months: [
            t!("Jan"), t!("Feb"), t!("Mar"), t!("Apr"), t!("May"), t!("Jun"),
            t!("Jul"), t!("Aug"), t!("Sep"), t!("Oct"), t!("Nov"), t!("Dec"),
        ],
    }
}

/// Por qué no se puede cambiar: lo agrupado se actualiza, pero no se sabe escribir de otra forma.
fn unchangeable(table: &PivotTable) -> String {
    if table.not_modelled.is_some() { beyond() } else { with_groups() }
}

fn with_groups() -> String {
    t!("This pivot table has groups of items. Stem can refresh it, but not change it yet")
}

/// Una tabla de un archivo que usa algo que aquí no se sabe calcular.
fn beyond() -> String {
    t!("This pivot table uses options that Stem cannot calculate yet, so it stays as it is")
}

impl Document {
    /// Crea la tabla dinámica en una hoja nueva, o cambia la que había, en un paso que deshacer.
    pub fn put_pivot(&mut self, plan: &Plan) -> Result<(), String> {
        let wanted = plan.table.clone();
        let paper = self.sheet().print.paper.clone();
        let name = self.new_sheet_name();
        let label = if plan.is_new() { "Insert Pivot Table" } else { "Change Pivot Table" };
        let filters = plan.filters().count() as u32;
        let alone = plan.at.is_none_or(|(sheet, index)| {
            let sheet = self.wb().sheet(sheet);
            let top = sheet.and_then(|s| s.pivots.get(index)?.last_range).map(|r| r.start.row);
            sheet.and_then(|s| s.used_range()).map(|r| r.start.row) >= top
        });
        self.grouped(label, |s| {
            let (sheet, index) = match plan.at {
                Some(at) => at,
                None => {
                    // Delante de la de los datos, como en Excel, y en el mismo papel.
                    let here = s.doc()?.wb.active_sheet();
                    s.execute("home.insertSheet", json!({"before": here, "name": name}))?;
                    s.execute("pageLayout.size", json!({"paper": paper}))?;
                    s.execute("insert.pivotTable", json!({"source": wanted.source, "destination": format!("{}!A3", pivot::quote_sheet(&name))}))?;
                    (s.doc()?.wb.active_sheet(), 0)
                }
            };
            let doc = s.doc_mut()?;
            let wb = std::sync::Arc::make_mut(&mut doc.wb);
            let slot = wb.sheet_mut(sheet).and_then(|s| s.pivots.get_mut(index)).ok_or_else(|| EngineError::Other(t!("The pivot table is no longer there")))?;
            let (id, name, mut anchor, last_range) = (slot.id, slot.name.clone(), slot.anchor, slot.last_range);
            // Los filtros van encima: si arriba no hay nada, empiezan en la primera fila.
            if alone {
                anchor.row = anchor.row.max(filters + 1);
            }
            // Lo que dice el archivo de la fila «Valores» solo vale para los valores y columnas que traía.
            let values_row = wanted.values_row.filter(|_| slot.values == wanted.values && slot.columns == wanted.columns);
            *slot = PivotTable { id, name, anchor, last_range, values_row, ..wanted };
            s.execute("pivot.refresh", json!({"pivot": id})).map(|_| ())
        })
        .map_err(|e| refused(&e))
    }

    /// Vuelve a calcular una tabla dinámica con los datos de ahora.
    pub fn refresh_pivot(&mut self, at: (usize, usize)) -> Result<(), String> {
        self.on_pivot("Refresh Pivot Table", at, |s, id| s.execute("pivot.refresh", json!({"pivot": id})).map(|_| ()))
    }

    /// Quita la tabla dinámica; los datos siguen donde estaban.
    pub fn delete_pivot(&mut self, at: (usize, usize)) -> Result<(), String> {
        self.on_pivot("Delete Pivot Table", at, |s, id| s.execute("pivot.delete", json!({"pivot": id})).map(|_| ()))
    }

    /// Ordena sus filas, o sus columnas si no tiene filas, por el valor de la columna en la que
    /// está la celda activa; en los nombres, por ellos.
    pub fn sort_pivot(&mut self, at: (usize, usize), descending: bool) -> Result<(), String> {
        let Some(table) = self.wb().sheet(at.0).and_then(|s| s.pivots.get(at.1)) else { return Ok(()) };
        let by = value_under(table, self.selection().active).map(|v| table.values[v].name.clone());
        let fields: Vec<String> = if table.rows.is_empty() { &table.columns } else { &table.rows }.iter().map(|f| f.source_col.clone()).collect();
        self.on_pivot("Sort", at, |s, id| {
            for field in fields {
                s.execute("pivot.sort", json!({"pivot": id, "field": field, "order": if descending { "desc" } else { "asc" }, "by": by}))?;
            }
            // El motor solo cambia el primero de los grupos de una fecha.
            let doc = s.doc_mut()?;
            let table = std::sync::Arc::make_mut(&mut doc.wb).sheet_mut(at.0).and_then(|s| s.pivots.get_mut(at.1));
            let Some(list) = table.map(|t| if t.rows.is_empty() { &mut t.columns } else { &mut t.rows }) else { return Ok(()) };
            let mut again = false;
            for i in 1..list.len() {
                if let Some(first) = list[..i].iter().find(|f| same(&f.source_col, &list[i].source_col)) {
                    let (sort, sort_by) = (first.sort, first.sort_by.clone());
                    list[i].sort = sort;
                    list[i].sort_by = sort_by;
                    list[i].sort_scope.clear();
                    again = true;
                }
            }
            if again {
                s.execute("pivot.refresh", json!({"pivot": id}))?;
            }
            Ok(())
        })
    }

    fn on_pivot(&mut self, label: &str, (sheet, index): (usize, usize), change: impl FnOnce(&mut Session, u32) -> Result<(), EngineError>) -> Result<(), String> {
        let id = self.wb().sheet(sheet).and_then(|s| s.pivots.get(index)).map(|p| p.id).ok_or_else(|| t!("The pivot table is no longer there"))?;
        self.grouped(label, |s| change(s, id)).map_err(|e| refused(&e))
    }
}

/// El valor que hay en la columna de una celda del informe; ninguno en los nombres.
fn value_under(table: &PivotTable, cell: CellRef) -> Option<usize> {
    let range = table.last_range?;
    let names = match table.layout {
        PivotLayout::Compact => 1,
        _ => table.rows.len().max(1),
    } as u32;
    let column = cell.col.checked_sub(range.start.col + names)? as usize;
    match table.values.len() {
        0 => None,
        count if table.values_on_rows || count == 1 => (count == 1).then_some(0),
        count => Some(column % count),
    }
}

/// Los avisos del motor, con las palabras de la aplicación. Cuando pregunta si se sustituye lo que
/// estorba, aquí no se pisa nada.
fn refused(error: &str) -> String {
    if let Some((cell, _)) = error.strip_prefix("There's already data in ").and_then(|rest| rest.split_once(". Do you want")) {
        return t!("The pivot table does not fit: there is something in {cell}", cell = cell);
    }
    let says = |starts: &[&str]| starts.iter().any(|s| error.starts_with(s));
    if says(&["This PivotTable can't be refreshed here"]) {
        beyond()
    } else if says(&["This PivotTable can't be changed here"]) {
        with_groups()
    } else if says(&["The PivotTable field name is not valid", "The table needs a header row"]) {
        t!("Every column of the list needs a name in its first row")
    } else if says(&["The reference isn't valid"]) {
        t!("The data of this pivot table is no longer there")
    } else if says(&["The source range is too large"]) {
        t!("There is too much data for a pivot table")
    } else if says(&["A PivotTable report cannot overlap", "The PivotTable report can't overlap"]) {
        t!("The pivot table does not fit: there is another table in the way")
    } else if says(&["The PivotTable report will not fit", "The PivotTable report is too large", "A PivotTable can have at most", "A PivotTable report can have at most"]) {
        t!("The pivot table would be too large")
    } else {
        crate::i18n::tr(error)
    }
}
