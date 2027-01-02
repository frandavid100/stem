//! Un libro abierto: una sesión del motor, su archivo y lo que se perdería al guardarlo.
use crate::{formula_text, i18n, inherit, limits::{self, Choice, Refusal}, live::{self, Live}, local, memory, paste, printing::{self, What}, reach, recovery};
use posy_disk as disk;
use gridcraft_core::{CellRef, RangeRef, Region, Value, letters_to_col, parse, region};
use gridcraft_engine::{DocState, EngineError, Selection, Session, Trust, compare::Compare, display, formula::FormulaLocale, io};
use gridcraft_engine::cmd::data::{FilterChoice, filter_choices};
use gridcraft_model::{AutoFilter, CalcMode, Chart, Color, LineDash, Sheet, Trendline, TrendlineKind, Validation, ValidationKind, Visibility, Workbook};
use serde_json::{Value as Json, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct Document {
    pub session: Live,
    pub path: Option<PathBuf>,
    /// De dónde venía un libro recuperado: se propone al guardarlo.
    pub origin: Option<PathBuf>,
    /// La contraseña con la que se abrió: se vuelve a poner al guardar.
    password: Option<io::Password>,
    /// Lo que no se pudo leer al abrirlo, ya traducido.
    pub unread: Vec<String>,
    /// Lo que no cabía en una hoja al abrir un archivo de texto, si todavía falta en el archivo.
    pub cut: Vec<String>,
    /// Se ha puesto o quitado la contraseña y aún no se ha guardado.
    relocked: bool,
    /// Segmentaciones que ya faltan en el archivo guardado.
    lost: Vec<String>,
    title: String,
    recent: Vec<Repeat>,
    /// El cálculo manual que trae el archivo. Aquí se calcula siempre.
    mode: Option<CalcMode>,
    /// La copia de lo que no se pudo guardar y dejó el archivo estropeado.
    rescue: Option<recovery::Copy>,
}

/// Una orden de formato o de estructura, con lo que se eligió.
#[derive(Clone)]
struct Repeat {
    id: String,
    params: Json,
    label: String,
}

const MOST_REPEATS: usize = 20;

/// Toma el formato de unas celdas o, con `apply`, se lo da a las seleccionadas.
const PAINTER: &str = "edit.formatPainter";

/// Lo que tiene sentido hacer otra vez en otras celdas. Lo escrito, no.
const REPEATABLE: [&str; 37] = [
    PAINTER,
    "home.bold",
    "home.italic",
    "home.underline",
    "home.strikethrough",
    "home.fontName",
    "home.fontSize",
    "home.fontColor",
    "home.fillColor",
    "home.borders",
    "home.numberFormat",
    "home.increaseDecimal",
    "home.decreaseDecimal",
    "home.alignLeft",
    "home.alignCenter",
    "home.alignRight",
    "home.alignTop",
    "home.alignMiddle",
    "home.alignBottom",
    "home.increaseIndent",
    "home.decreaseIndent",
    "home.wrapText",
    "home.mergeCenter",
    "home.unmergeCells",
    "home.insertRows",
    "home.insertColumns",
    "home.insertCells",
    "home.deleteRows",
    "home.deleteColumns",
    "home.deleteCells",
    "home.hideRows",
    "home.hideColumns",
    "home.autofitRowHeight",
    "home.autofitColumnWidth",
    "edit.clearFormats",
    "edit.clearContents",
    "edit.clearAll",
];

#[derive(Debug)]
pub enum OpenError {
    NeedsPassword,
    WrongPassword,
    Other(String),
}

fn new_session() -> Session {
    let mut session = Session::new();
    session.set_region_override(app_region());
    session
}

/// Lo que los gráficos llaman a las series y a las líneas de tendencia sin nombre, en el idioma de la aplicación.
fn chart_words(wb: &mut Workbook) {
    use crate::t;
    wb.unnamed_series = t!("Series").into();
    wb.trendline_names =
        [t!("Linear"), t!("Exponential"), t!("Logarithmic"), t!("Polynomial"), t!("Power"), t!("Moving Average of {}")].map(Into::into);
}

/// Sin decirle nada, el motor pone todas las hojas en papel Carta.
fn usual_paper(wb: &mut Workbook) {
    for i in 0..wb.sheets.len() {
        if let Some(sheet) = wb.sheet_mut(i) {
            sheet.print.paper = printing::usual_paper().into();
        }
    }
}

impl Document {
    pub fn blank(title: String) -> Document {
        let mut session = new_session();
        session.new_workbook();
        // El motor nombra la primera hoja en inglés; en un libro nuevo no hay nada que deshacer.
        let _ = session.execute("sheet.rename", json!({"sheet": 0, "name": crate::t!("Sheet1")}));
        if let Some(d) = session.active_mut() {
            let wb = Arc::make_mut(&mut d.wb);
            chart_words(wb);
            wb.pivot_words = crate::pivots::words();
            usual_paper(wb);
            d.undo.clear();
            d.saved = d.wb.clone();
        }
        Document { session: session.into(), path: None, origin: None, password: None, relocked: false, lost: Vec::new(), unread: Vec::new(), cut: Vec::new(), title, recent: Vec::new(), mode: None, rescue: None }
    }

    pub fn open(path: &Path, password: Option<&str>) -> Result<Document, OpenError> {
        let mut doc = Self::open_soon(path, password)?;
        doc.session.settle();
        Ok(doc)
    }

    /// Como `open`, pero un libro con muchas fórmulas se puede enseñar ya, mientras se calcula.
    pub fn open_soon(path: &Path, password: Option<&str>) -> Result<Document, OpenError> {
        Self::read(path, Some(path), password)
    }

    /// `source` es el archivo que las fórmulas dicen que es este libro, `CELDA("nombrearchivo")`.
    fn read(path: &Path, source: Option<&Path>, password: Option<&str>) -> Result<Document, OpenError> {
        let bytes = std::fs::read(path).map_err(|e| OpenError::Other(disk_error(&e)))?;
        Self::load(path, source, &bytes, password)
    }

    /// Un libro nuevo a partir de otro archivo, que no se toca.
    pub fn from_template(path: &Path, title: String) -> Result<Document, OpenError> {
        let mut doc = Self::read(path, None, None)?;
        doc.detach(title);
        Ok(doc)
    }

    /// Un libro que se cerró sin guardar: sigue sin estar guardado en ningún sitio.
    pub fn recovered(copy: &Path, title: String, origin: Option<PathBuf>, password: Option<&str>) -> Result<Document, OpenError> {
        let mut doc = Self::read(copy, origin.as_deref(), password)?;
        doc.detach(title);
        doc.origin = origin;
        if let Some(state) = doc.session.active_mut() {
            state.saved = Arc::new((*state.wb).clone());
        }
        Ok(doc)
    }

    fn detach(&mut self, title: String) {
        self.path = None;
        if let Some(state) = self.session.active_mut() {
            state.path = None;
            state.title = title.clone();
        }
        self.title = title;
    }

    pub fn from_bytes(path: &Path, bytes: &[u8], password: Option<&str>) -> Result<Document, OpenError> {
        let mut doc = Self::load(path, Some(path), bytes, password)?;
        doc.session.settle();
        Ok(doc)
    }

    fn load(path: &Path, source: Option<&Path>, bytes: &[u8], password: Option<&str>) -> Result<Document, OpenError> {
        let name = path.to_string_lossy().into_owned();
        let (mut wb, warnings) = read(&name, bytes, password)?;
        chart_words(&mut wb);
        wb.pivot_words = crate::pivots::words();
        // Estos no dicen en qué papel van.
        if matches!(io::FileKind::from_path(&name), Some(io::FileKind::Csv | io::FileKind::Tsv)) {
            usual_paper(&mut wb);
        }
        let mut session = new_session();
        let mut calc = gridcraft_calc::Calc::new();
        wb.source_path = source.and_then(|p| io::source_path(p.to_str()?));
        // Con el cálculo manual, lo que depende de una celda corregida se quedaría como estaba.
        let mode = (wb.calc.mode == CalcMode::Manual).then(|| std::mem::take(&mut wb.calc.mode));
        let soon = live::has_results(&wb);
        if !soon {
            calc.recalc_opened(&mut wb);
        }
        let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let state = DocState::opened(wb, calc, Some(name), title.clone(), Trust::FromFile);
        session.add_document(state);
        let session = if soon { Live::calculating(session) } else { session.into() };
        Ok(Document { session, path: Some(path.to_path_buf()), origin: None, password: password.and_then(|p| io::Password::new(p).ok()), relocked: false, lost: Vec::new(), unread: unread(&warnings), cut: cut(&warnings), title, recent: Vec::new(), mode, rescue: None })
    }

    /// Los formatos de datos no guardan el ancho de las columnas: se ensanchan las que enseñarían
    /// «####». No cuenta como un cambio. Basta con mirar el principio de cada columna.
    pub fn fit_imported(&mut self) {
        let extension = self.path.as_deref().and_then(|p| p.extension()?.to_str()).unwrap_or_default().to_lowercase();
        if !["csv", "tsv", "txt", "xlsb"].contains(&extension.as_str()) {
            return;
        }
        let mut formats: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for sheet in &self.wb().sheets {
            let mut looked: BTreeMap<u32, usize> = BTreeMap::new();
            for (cell, content) in sheet.cells.iter() {
                let code = self.wb().styles.get(content.style).num_fmt.as_str();
                if code == "General" || !matches!(content.value, Value::Number(_)) {
                    continue;
                }
                let count = looked.entry(cell.col).or_default();
                *count += 1;
                if *count <= 200 {
                    formats.entry((sheet.name.clone(), code.to_string())).or_default().push(cell.a1());
                }
            }
        }
        for ((sheet, code), cells) in formats {
            let _ = self.session.execute("home.numberFormat", json!({"sheet": sheet, "range": cells.join(","), "code": code}));
        }
        if let Some(state) = self.session.active_mut() {
            state.undo.clear();
            state.saved = state.wb.clone();
        }
    }

    /// Al recargar el archivo se sigue viendo la misma hoja y la misma celda, si todavía están.
    pub fn resume(&mut self, before: &Document) {
        let name = &before.sheet().name;
        let Some(sheet) = self.wb().sheets.iter().position(|s| s.name == *name) else { return };
        if sheet != self.sheet_index() && self.session.execute("sheet.activate", json!({"sheet": sheet})).is_err() {
            return;
        }
        if let Some(state) = self.session.active_mut() {
            state.selection = before.selection().clone();
            state.undo.clear();
            state.saved = state.wb.clone();
        }
    }

    /// Otra versión de un libro, para comparar. Se queda como está en su archivo, sin calcular.
    pub fn read_version(path: &Path, password: Option<&str>) -> Result<Workbook, OpenError> {
        let bytes = std::fs::read(path).map_err(|e| OpenError::Other(disk_error(&e)))?;
        read(&path.to_string_lossy(), &bytes, password).map(|(wb, _)| wb)
    }

    pub fn compare_with(&mut self, name: String, mut version: Workbook) {
        // Las dos se enseñan con la misma región.
        version.region = self.region();
        if let Some(state) = self.session.active_mut() {
            state.compare = Some(Compare::new(name, version));
        }
    }

    pub fn state(&self) -> &DocState {
        self.session.active().expect("cada documento tiene su libro")
    }
    pub fn wb(&self) -> &Arc<Workbook> {
        &self.state().wb
    }
    pub fn sheet_index(&self) -> usize {
        self.wb().active_sheet()
    }
    /// La nota de una celda de esta hoja, para escribirla: vacía si no tiene. `None` si lo que tiene es un
    /// comentario, porque el motor pondría la nota en su lugar y se perderían sus respuestas.
    pub fn note(&self, at: CellRef) -> Option<String> {
        match self.sheet().comments.get(&at) {
            Some(comment) if comment.threaded => None,
            comment => Some(comment.map(|c| c.text.clone()).unwrap_or_default()),
        }
    }

    pub fn sheet(&self) -> &Sheet {
        self.wb().active().expect("un libro tiene al menos una hoja")
    }
    pub fn selection(&self) -> &Selection {
        &self.state().selection
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn is_dirty(&self) -> bool {
        self.relocked || self.state().is_dirty()
    }
    pub fn region(&self) -> &'static Region {
        self.session.region()
    }
    pub fn locale() -> FormulaLocale {
        if i18n::is_spanish() { FormulaLocale::Es } else { FormulaLocale::En }
    }

    /// «Hoja N» con el primer número libre.
    pub fn new_sheet_name(&self) -> String {
        (1..).map(|n| crate::t!("Sheet{n}", n = n)).find(|name| !self.wb().sheets.iter().any(|s| s.name.eq_ignore_ascii_case(name))).unwrap_or_default()
    }

    pub fn run(&mut self, id: &str, params: Json) -> Result<Json, String> {
        let again = REPEATABLE.contains(&id).then(|| params.clone());
        let before = self.wb().clone();
        let (sheet, steps) = (self.sheet_index(), self.state().undo.len());
        let done = match id {
            "formulas.autoSum" => self.auto_sum(params)?,
            "data.sortAscending" | "data.sortDescending" => {
                let col = params["column"].as_str().and_then(letters_to_col);
                self.sort_by_column(col, id == "data.sortDescending")?;
                return Ok(Json::Null);
            }
            PAINTER if params.get("apply").is_some() => {
                self.paint_format()?;
                Json::Null
            }
            "chart.trendline" => self.trendline(&params)?,
            "home.insertSheet" => {
                // En el mismo papel que la hoja en la que se estaba.
                let paper = Some(self.sheet().print.paper.clone()).filter(|p| !p.is_empty()).unwrap_or_else(|| printing::usual_paper().into());
                let insert = |s: &mut Session| {
                    let done = s.execute(id, params)?;
                    s.execute("pageLayout.size", json!({"paper": paper}))?;
                    Ok(done)
                };
                self.session.grouped("Insert Sheet", insert).map_err(|e| explain(&e))?
            }
            "edit.paste" if self.is_foreign(&params) => self.paste_text(params)?,
            _ => self.session.execute(id, params).map_err(|e| explain(&e))?,
        };
        if id == "insert.recommendedCharts" {
            self.name_new_chart();
        }
        if id == "sheet.hide" {
            self.go_near(sheet);
        }
        if let Some(params) = again.filter(|_| !Arc::ptr_eq(&before, self.wb())) {
            self.remember(id, params);
        } else if self.state().undo.len() > steps && !REPEATABLE.contains(&id) {
            self.forget_after_typing(matches!(id, "cell.set" | "range.fill"));
        }
        Ok(done)
    }

    /// Varios comandos en un solo paso que deshacer.
    pub(crate) fn grouped(&mut self, label: &str, work: impl FnOnce(&mut Session) -> Result<(), EngineError>) -> Result<(), String> {
        self.session.grouped(label, work).map_err(|e| explain(&e))?;
        self.forget_after_typing(false);
        Ok(())
    }

    /// Inserta los datos de otros archivos, o cambia de dónde salen, con los importes con céntimos.
    pub fn insert_data(&mut self, id: &str, params: Json, amounts: &[String]) -> Result<Json, String> {
        let old: Vec<String> = params["name"].as_str().and_then(|name| self.loaded(name)).map(|t| t.columns.iter().map(|c| c.name.clone()).collect()).unwrap_or_default();
        let group = self.session.group_begin(if id == "query.create" { "Create Query" } else { "Edit Query" }).map_err(|e| explain(&e))?;
        let done = match self.session.execute(id, params) {
            Ok(done) => done,
            Err(e) => {
                let _ = self.session.group_rollback(group);
                return Err(explain(&e));
            }
        };
        let columns: Vec<String> = done["query"]
            .as_str()
            .and_then(|name| self.loaded(name))
            .filter(|t| t.range.height() > 1)
            .map(|t| {
                // Una columna que ya estaba tiene el formato que le haya puesto quien la usa.
                let new = t.columns.iter().enumerate().filter(|(_, c)| amounts.contains(&c.name) && !old.contains(&c.name));
                new.map(|(i, _)| {
                    let col = t.range.start.col + i as u32;
                    RangeRef::new(CellRef::new(t.range.start.row + 1, col), CellRef::new(t.range.end.row, col)).a1()
                })
                .collect()
            })
            .unwrap_or_default();
        if !columns.is_empty() {
            let _ = self.session.execute("home.numberFormat", json!({"sheet": done["sheet"], "range": columns.join(","), "code": crate::queries::AMOUNT}));
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        self.forget_after_typing(false);
        Ok(done)
    }

    /// La tabla en la que están los datos de una consulta.
    fn loaded(&self, query: &str) -> Option<&gridcraft_model::Table> {
        let wb = self.wb();
        let table = wb.queries.iter().find(|q| q.name == query)?.load.table.as_deref()?;
        let (sheet, index) = wb.table(table)?;
        wb.sheet(sheet)?.tables.get(index)
    }

    /// El texto que se va a pegar no es lo último que se copió aquí.
    fn is_foreign(&self, params: &Json) -> bool {
        let trim = |t: &str| t.trim_end_matches(['\r', '\n']).to_string();
        params["text"].as_str().is_some_and(|t| self.session.clipboard.as_ref().is_none_or(|c| trim(&c.text) != trim(t)))
    }

    /// Pega texto de otra aplicación como si se escribiera.
    pub(crate) fn paste_text(&mut self, mut params: Json) -> Result<Json, String> {
        let text = params["text"].as_str().unwrap_or_default().to_string();
        let cells = paste::Cells::read(&text);
        let (sheet, start) = (self.sheet_index(), self.selection().current().start);
        let at = |r: usize, c: usize| start.offset(r as i64, c as i64);
        params["text"] = cells
            .rewrite(|r, c, field| formula_text::canonical(field, Self::locale(), self.region(), self.wb(), sheet, at(r, c)?).ok())
            .into();
        let group = self.session.group_begin("Paste").map_err(|e| explain(&e))?;
        let done = match self.session.execute("edit.paste", params) {
            Ok(done) => done,
            Err(e) => {
                let _ = self.session.group_rollback(group);
                return Err(explain(&e));
            }
        };
        // Como al escribir: el euro es un formato, y las fechas ensanchan su columna.
        let mut formats: BTreeMap<String, Vec<RangeRef>> = BTreeMap::new();
        for col in 0..cells.rows.iter().map(Vec::len).max().unwrap_or(0) {
            for (r, row) in cells.rows.iter().enumerate() {
                let (Some(field), Some(cell)) = (row.get(col), at(r, col)) else { continue };
                if !matches!(self.sheet().value_ref(cell), Some(Value::Number(_))) {
                    continue;
                }
                let is = self.number_format(sheet, cell);
                let Some(code) = (if is == "General" { self.typed_currency(field).map(str::to_string) } else { Some(is) }) else { continue };
                let ranges = formats.entry(code).or_default();
                match ranges.last_mut().filter(|l| l.end.col == cell.col && l.end.row + 1 == cell.row) {
                    Some(last) => last.end = cell,
                    None => ranges.push(RangeRef::cell(cell)),
                }
            }
        }
        for (code, ranges) in formats {
            let range = ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(",");
            let _ = self.session.execute("home.numberFormat", json!({"range": range, "code": code}));
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        Ok(done)
    }

    /// El formato que le toca a una fórmula. Unos euros sin céntimos no se los quitan al total.
    fn inherited(&self, sheet: usize, cell: CellRef) -> Option<String> {
        let code = inherit::format(self.wb(), sheet, cell)?;
        let cents = self.wb().sheet(sheet)?.value(cell).as_f64().is_some_and(|n| (n - n.round()).abs() > 1e-9);
        let region = self.region();
        Some(if cents && code == region.currency_format_int { region.currency_format.to_string() } else { code })
    }

    /// El formato de una cantidad escrita con la moneda de la región.
    fn typed_currency(&self, text: &str) -> Option<&'static str> {
        let region = self.region();
        parse::parse_input_in(text, self.wb().date_system, region).format.filter(|f| [region.currency_format, region.currency_format_int].contains(f))
    }

    /// Los totales toman el formato de lo que suman, en el mismo paso.
    fn auto_sum(&mut self, params: Json) -> Result<Json, String> {
        let (sheet, selection) = (self.sheet_index(), self.selection().current());
        // Pueden caer en la fila o la columna siguiente.
        let around = RangeRef::new(selection.start, CellRef::new(selection.end.row + 1, selection.end.col + 1));
        let had: Vec<CellRef> = self.sheet().cells.iter_range(around).filter(|(_, c)| c.formula.is_some()).map(|(c, _)| c).collect();
        let group = self.session.group_begin("AutoSum").map_err(|e| explain(&e))?;
        let done = match self.session.execute("formulas.autoSum", params) {
            Ok(done) => done,
            Err(e) => {
                let _ = self.session.group_rollback(group);
                return Err(explain(&e));
            }
        };
        let new: Vec<CellRef> = self.sheet().cells.iter_range(around).filter(|(c, x)| x.formula.is_some() && !had.contains(c)).map(|(c, _)| c).collect();
        for cell in new {
            if let Some(code) = self.inherited(sheet, cell) {
                let _ = self.session.execute("home.numberFormat", json!({"range": cell.a1(), "code": code}));
            }
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        Ok(done)
    }

    /// Oculta la hoja que se veía, se pasa a la siguiente, o a la anterior si era la última; el motor
    /// va a la primera del libro.
    fn go_near(&mut self, sheet: usize) {
        if self.sheet_index() == sheet {
            return;
        }
        let shown = |i: &usize| self.wb().sheets.get(*i).is_some_and(|s| s.visibility == Visibility::Visible);
        let near = (sheet + 1..self.wb().sheets.len()).find(shown).or_else(|| (0..sheet).rev().find(shown));
        if let Some(near) = near {
            let _ = self.session.execute("sheet.activate", json!({"sheet": near}));
        }
    }

    /// El título que el motor pone a un gráfico nuevo, en el idioma de la aplicación.
    fn name_new_chart(&mut self) {
        let index = self.sheet_index();
        let Some(state) = self.session.active_mut() else { return };
        if let Some(chart) = Arc::make_mut(&mut state.wb).sheet_mut(index).and_then(|s| s.charts.last_mut())
            && chart.title.as_deref() == Some("Chart Title")
        {
            chart.title = Some(i18n::tr("Chart Title"));
        }
    }

    /// Pone, cambia o quita (`on: false`) la línea de tendencia de una serie, o de todas. El motor solo
    /// sabe añadir otra: aquí la nueva ocupa el sitio de la primera y conserva lo que esta traía de su
    /// archivo y no se elige en Stem, como el color o la previsión.
    fn trendline(&mut self, params: &Json) -> Result<Json, String> {
        let index = self.sheet_index();
        let at = |sheet: &Sheet| params["chart"].as_u64().and_then(|id| sheet.charts.iter().position(|c| u64::from(c.id) == id));
        let chart = at(self.sheet());
        let before: Vec<Vec<Trendline>> = chart.map(|c| self.sheet().charts[c].series.iter().map(|s| s.trendlines.clone()).collect()).unwrap_or_default();
        let mut params = params.clone();
        params["element"] = "trendline".into();
        let done = self.session.execute("chart.addElement", params).map_err(|e| explain(&e))?;
        let (Some(chart), Some(state)) = (chart, self.session.active_mut()) else { return Ok(done) };
        let Some(chart) = Arc::make_mut(&mut state.wb).sheet_mut(index).and_then(|s| s.charts.get_mut(chart)) else { return Ok(done) };
        for (i, (series, old)) in chart.series.iter_mut().zip(before).enumerate() {
            if series.trendlines.len() <= old.len() {
                continue;
            }
            let Some(new) = series.trendlines.pop() else { continue };
            let color = series.color.unwrap_or(Color::Theme(4 + (i % 6) as u8, 0));
            let line = match old.first() {
                Some(old) => Trendline {
                    name: old.name.clone().filter(|_| old.kind == new.kind),
                    intercept: old.intercept.filter(|_| matches!(new.kind, TrendlineKind::Linear | TrendlineKind::Exponential | TrendlineKind::Polynomial(_))),
                    kind: new.kind,
                    display_equation: new.display_equation,
                    display_r_squared: new.display_r_squared,
                    ..old.clone()
                },
                // Como las que pone Excel: de puntos y del color de la serie.
                None => Trendline { color: Some(color), width: Some(1.5), dash: Some(LineDash::SysDot), ..new },
            };
            match series.trendlines.first_mut() {
                Some(first) => *first = line,
                None => series.trendlines.push(line),
            }
        }
        Ok(done)
    }

    fn remember(&mut self, id: &str, params: Json) {
        let label = self.state().undo.last().map(|step| i18n::tr(&step.label)).unwrap_or_default();
        // Al elegir un tamaño o un color se prueban varios: solo cuenta el último.
        let tried = id != "home.borders" && params.as_object().is_some_and(|p| !p.is_empty());
        if tried && self.recent.last().is_some_and(|r| r.id == id) {
            self.recent.pop();
        }
        if self.recent.len() == MOST_REPEATS {
            self.recent.remove(0);
        }
        self.recent.push(Repeat { id: id.to_string(), params, label });
    }

    /// Lo que se puede repetir en otras celdas, lo último primero.
    pub fn repeatable(&self) -> Vec<String> {
        self.recent.iter().rev().map(|r| r.label.clone()).collect()
    }

    /// Repite lo último, o las últimas `count` órdenes en su orden, como un solo paso.
    pub fn repeat(&mut self, count: usize) -> Result<(), String> {
        let list = self.recent[self.recent.len().saturating_sub(count)..].to_vec();
        let Some(last) = list.last() else { return Ok(()) };
        let label = if list.len() == 1 { last.label.clone() } else { crate::t!("Repeat") };
        let group = self.session.group_begin(&label).map_err(|e| e.to_string())?;
        for step in list {
            let done = if step.id == PAINTER { self.paint_format() } else { self.session.execute(&step.id, step.params).map(|_| ()).map_err(|e| explain(&e)) };
            if let Err(e) = done {
                let _ = self.session.group_rollback(group);
                return Err(e);
            }
        }
        self.session.group_end(group).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn select(&mut self, ranges: &[RangeRef], active: CellRef) {
        let list = ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(",");
        let _ = self.run("selection.set", json!({"range": list, "active": active.a1()}));
    }

    /// Varias órdenes que se deshacen juntas. Si una falla, no queda nada hecho.
    pub(crate) fn as_one_step<T>(&mut self, label: &str, run: impl FnOnce(&mut Document) -> Result<T, String>) -> Result<T, String> {
        let group = self.session.group_begin(label).map_err(|e| explain(&e))?;
        let done = run(self);
        let end = if done.is_ok() { self.session.group_end(group).map(|_| ()) } else { self.session.group_rollback(group) };
        end.map_err(|e| explain(&e))?;
        done
    }

    /// Hace algo como si la celda activa fuera A1, y vuelve a lo que estaba seleccionado.
    pub(crate) fn from_first_cell<T>(&mut self, run: impl FnOnce(&mut Document) -> T) -> T {
        let before = self.session.active_mut().map(|s| std::mem::replace(&mut s.selection, Selection::at(CellRef::default())));
        let done = run(self);
        if let (Some(state), Some(before)) = (self.session.active_mut(), before) {
            state.selection = before;
        }
        done
    }

    /// Lo que se edita de una celda, en el idioma y la región de quien escribe.
    pub fn edit_text(&self, cell: CellRef) -> String {
        edit_text(self.wb(), self.sheet_index(), cell)
    }

    /// El archivo es de un formato que solo se importa: hay que guardar en otro.
    pub fn import_only(&self) -> bool {
        self.path.as_deref().is_some_and(|p| !saves_as_opened(p))
    }

    /// Qué no lee el motor de los libros de este formato, si no lo lee todo.
    pub fn not_read(&self) -> Option<String> {
        if !self.cut.is_empty() {
            return Some(self.loss_reason());
        }
        let extension = self.path.as_deref()?.extension()?.to_str()?.to_lowercase();
        match extension.as_str() {
            "ods" | "ots" | "xls" | "xlt" if self.unread.is_empty() => None,
            "ods" | "ots" => Some(crate::t!("Some parts of this OpenDocument workbook could not be read.")),
            "xls" | "xlt" => Some(crate::t!("Some parts of this .xls workbook could not be read.")),
            "xlsb" => Some(crate::t!("Only the data and formulas of .xlsb workbooks can be read. Formats, charts and images are missing.")),
            _ => None,
        }
    }

    /// El archivo tiene contraseña.
    pub fn password(&self) -> Option<&io::Password> {
        self.password.as_ref()
    }

    /// Pone, cambia o quita la contraseña. El archivo no cambia hasta que se guarda.
    pub fn set_password(&mut self, password: Option<&str>) -> Result<(), String> {
        self.password = match password {
            Some(p) => Some(io::Password::new(p).map_err(|_| crate::t!("The password can have at most 255 characters"))?),
            None => None,
        };
        self.relocked = true;
        Ok(())
    }

    /// Mueve las celdas de `from` a donde empieza `to`. Devuelve falso, sin mover nada, si allí ya
    /// hay datos y no se ha dicho que se reemplacen.
    pub fn move_cells(&mut self, from: RangeRef, to: CellRef, overwrite: bool) -> Result<bool, String> {
        let params = json!({"range": from.a1(), "to": to.a1(), "overwrite": overwrite});
        match self.session.execute("range.move", params) {
            Err(EngineError::Confirm(_)) => Ok(false),
            Err(e) => Err(explain(&e)),
            Ok(_) => {
                self.forget_after_typing(false);
                Ok(true)
            }
        }
    }

    /// Qué se perdería al guardar encima del original: lo que no cabía al abrirlo, o las
    /// segmentaciones de datos y escalas de tiempo cuya tabla dinámica ha cambiado. Es lo único
    /// que no se conserva.
    pub fn losses(&self) -> Vec<String> {
        if !self.cut.is_empty() {
            return self.cut.clone();
        }
        gridcraft_xlsx::slicers_left_out(self.wb()).into_iter().filter(|name| !self.lost.contains(name)).collect()
    }

    /// Por qué se perdería lo que dice `losses`.
    pub fn loss_reason(&self) -> String {
        if self.cut.is_empty() {
            crate::t!("These slicers filter a pivot table or a table that has changed or is gone.")
        } else {
            crate::t!("This file has more data than a sheet can hold. What does not fit is missing here.")
        }
    }

    /// El archivo del que sale el libro, aunque sea por una copia de recuperación.
    pub fn original(&self) -> Option<&Path> {
        self.path.as_deref().or(self.origin.as_deref())
    }

    /// Escribe en una celda, o en toda la selección si `fill`. Con `kept`, el texto es el que
    /// había, corregido: sus partes conservan el formato.
    pub fn enter(&mut self, sheet: usize, cell: CellRef, text: &str, fill: bool, kept: bool) -> Result<(), String> {
        let input = formula_text::canonical(text, Self::locale(), self.region(), self.wb(), sheet, cell)
            .map_err(|_| crate::t!("There is a problem with this formula"))?;
        let currency = self.typed_currency(text);
        let was = self.number_format(sheet, cell);
        let name = self.wb().sheet(sheet).map(|s| s.name.clone()).unwrap_or_default();
        let target = if fill { self.selection().ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(",") } else { cell.a1() };
        let group = self.session.group_begin(if fill { "Fill Range With Input" } else { "Enter Cell" }).map_err(|e| explain(&e))?;
        let done = if fill {
            self.run("range.fill", json!({"input": input}))
        } else {
            self.run("cell.set", json!({"cell": cell.a1(), "sheet": name, "input": input, "inPlace": kept}))
        };
        if let Err(e) = done {
            let _ = self.session.group_rollback(group);
            return Err(e);
        }
        // Al escribir «10 €» el motor solo entiende el número. Y poner a la celda el formato que ya
        // tiene ensancha su columna, si nadie la ha medido a mano, para que no se vea «####».
        let is = self.number_format(sheet, cell);
        let format = currency.map(str::to_string).or_else(|| self.inherited(sheet, cell)).filter(|_| was == "General" && is == "General").or_else(|| (is != "General" && (!fill || is != was)).then_some(is));
        let number = self.wb().sheet(sheet).is_some_and(|s| matches!(s.value_ref(cell), Some(Value::Number(_))));
        if let Some(code) = format.filter(|_| number) {
            let _ = self.session.execute("home.numberFormat", json!({"range": target, "sheet": name, "code": code}));
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        // El enlace es otro paso: deshacer una vez deja la dirección como texto.
        let linked = self.wb().sheet(sheet).is_some_and(|s| s.hyperlinks.contains_key(&cell));
        if let Some(target) = reach::address(text).filter(|_| !fill && !linked) {
            let _ = self.session.execute("insert.link", json!({"cell": cell.a1(), "sheet": name, "target": target}));
        }
        self.forget_after_typing(true);
        Ok(())
    }

    /// Como `enter` con `kept` en muchas celdas, en un solo paso y calculando una vez: una por una, cien
    /// mil celdas tardan un cuarto de minuto. Lo escrito aquí no se convierte en enlaces. Devuelve las
    /// que han cambiado, las que no y por qué la primera de ellas.
    pub(crate) fn enter_all(&mut self, label: &str, cells: Vec<(usize, CellRef, String)>) -> (usize, usize, Option<String>) {
        let Ok(group) = self.session.group_begin(label) else { return (0, cells.len(), None) };
        let (total, mut left, mut reason) = (cells.len(), 0, None);
        if let [(sheet, cell, text)] = &cells[..] {
            if let Err(e) = self.enter(*sheet, *cell, text, false, true) {
                (left, reason) = (1, Some(e));
            }
        } else {
            let mut sheets: BTreeMap<usize, Vec<(CellRef, String)>> = BTreeMap::new();
            for (sheet, cell, text) in cells {
                sheets.entry(sheet).or_default().push((cell, text));
            }
            for (sheet, cells) in sheets {
                let (no, why) = self.enter_in_sheet(sheet, &cells);
                left += no;
                reason = reason.or(why);
            }
        }
        let _ = self.session.group_end(group);
        (total - left, left, reason)
    }

    fn enter_in_sheet(&mut self, sheet: usize, cells: &[(CellRef, String)]) -> (usize, Option<String>) {
        let name = self.wb().sheet(sheet).map(|s| s.name.clone()).unwrap_or_default();
        let (mut left, mut reason) = (std::collections::HashSet::new(), None);
        let mut inputs = Vec::with_capacity(cells.len());
        // El formato que había, y el de la moneda escrita, si la hay.
        let mut formats = Vec::with_capacity(cells.len());
        for (cell, text) in cells {
            match formula_text::canonical(text, Self::locale(), self.region(), self.wb(), sheet, *cell) {
                Ok(input) => {
                    inputs.push(json!([cell.a1(), input]));
                    formats.push((*cell, self.number_format(sheet, *cell) == "General", self.typed_currency(text)));
                }
                Err(_) => {
                    left.insert(cell.a1());
                    reason.get_or_insert_with(|| crate::t!("There is a problem with this formula"));
                }
            }
        }
        match self.session.execute("cells.set", json!({"sheet": name, "cells": inputs, "inPlace": true})) {
            Ok(done) => {
                for refused in done["refused"].as_array().into_iter().flatten() {
                    left.extend(refused[0].as_str().map(str::to_string));
                    if let Some(why) = refused[1].as_str() {
                        reason.get_or_insert_with(|| explain(&EngineError::Other(why.into())));
                    }
                }
            }
            Err(e) => return (cells.len(), Some(reason.unwrap_or_else(|| explain(&e)))),
        }
        let mut codes: BTreeMap<String, Vec<CellRef>> = BTreeMap::new();
        for (cell, plain, currency) in formats {
            if !self.wb().sheet(sheet).is_some_and(|s| matches!(s.value_ref(cell), Some(Value::Number(_)))) || left.contains(&cell.a1()) {
                continue;
            }
            let is = self.number_format(sheet, cell);
            let code = if is != "General" { Some(is) } else if plain { currency.map(str::to_string).or_else(|| self.inherited(sheet, cell)) } else { None };
            if let Some(code) = code {
                codes.entry(code).or_default().push(cell);
            }
        }
        for (code, mut cells) in codes {
            cells.sort_by_key(|c| (c.col, c.row));
            let mut areas: Vec<RangeRef> = Vec::new();
            for cell in cells {
                match areas.last_mut() {
                    Some(last) if last.end.col == cell.col && last.end.row + 1 == cell.row => last.end = cell,
                    _ => areas.push(RangeRef::new(cell, cell)),
                }
            }
            let range = areas.iter().map(RangeRef::a1).collect::<Vec<_>>().join(",");
            let _ = self.session.execute("home.numberFormat", json!({"range": range, "sheet": name, "code": code}));
        }
        self.forget_after_typing(true);
        (left.len(), reason)
    }

    /// Varias cosas como un solo paso, o ninguna si una falla.
    pub(crate) fn step(&mut self, label: &str, work: impl FnOnce(&mut Self) -> Result<(), EngineError>) -> Result<(), String> {
        let group = self.session.group_begin(label).map_err(|e| explain(&e))?;
        if let Err(e) = work(self) {
            let _ = self.session.group_rollback(group);
            return Err(explain(&e));
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        self.forget_after_typing(false);
        Ok(())
    }

    /// Como `enter`, pero la celda solo lo toma si su límite lo admite. Se comprueba ya escrito y
    /// calculado, para que valga también con fórmulas; si no se admite, todo queda como estaba.
    pub fn enter_within_limits(&mut self, sheet: usize, cell: CellRef, text: &str, fill: bool, kept: bool) -> Result<Option<Refusal>, String> {
        let limit = self.wb().sheet(sheet).and_then(|s| limits::at(s, cell)).filter(|v| v.show_error && v.kind != ValidationKind::Any).cloned();
        let Some(limit) = limit else { return self.enter(sheet, cell, text, fill, kept).map(|()| None) };
        // La lista es la de antes de escribir: puede depender de esta misma celda.
        let listed = (limit.kind == ValidationKind::List).then(|| limits::choices(self.wb(), sheet, cell, &limit));
        let group = self.session.group_begin(if fill { "Fill Range With Input" } else { "Enter Cell" }).map_err(|e| explain(&e))?;
        if let Err(e) = self.enter(sheet, cell, text, fill, kept) {
            let _ = self.session.group_rollback(group);
            return Err(e);
        }
        if !limits::accepts(self.wb(), sheet, cell, &limit, listed.as_ref()) {
            self.session.group_rollback(group).map_err(|e| explain(&e))?;
            return Ok(Some(limits::refusal(self.wb(), sheet, cell, &limit)));
        }
        // «sí» es «Sí» si así está en la lista: Excel distingue las mayúsculas.
        if let Some(Value::Text(is)) = self.wb().sheet(sheet).filter(|s| !fill && s.cell(cell).is_some_and(|c| c.formula.is_none())).map(|s| s.value(cell))
            && let Some(choice) = listed.as_ref().and_then(|l| l.find(&Value::Text(is.clone())))
            && matches!(&choice.value, Value::Text(t) if *t != is)
        {
            let name = self.wb().sheet(sheet).map(|s| s.name.clone()).unwrap_or_default();
            let params = json!({"cell": cell.a1(), "sheet": name, "input": limits::input(self.wb(), &choice.value)});
            let _ = self.session.execute("cell.set", params);
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        Ok(None)
    }

    /// Pone en la celda un valor de su lista, con el formato de donde sale si ella no tiene uno.
    pub fn choose(&mut self, cell: CellRef, choice: &Choice) -> Result<(), String> {
        let sheet = self.sheet_index();
        let input = limits::input(self.wb(), &choice.value);
        let group = self.session.group_begin("Enter Cell").map_err(|e| explain(&e))?;
        if let Err(e) = self.session.execute("cell.set", json!({"cell": cell.a1(), "input": input})) {
            let _ = self.session.group_rollback(group);
            return Err(explain(&e));
        }
        if let Some(code) = choice.format.as_ref().filter(|_| matches!(choice.value, Value::Number(_)) && self.number_format(sheet, cell) == "General") {
            let _ = self.session.execute("home.numberFormat", json!({"range": cell.a1(), "code": code}));
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        self.forget_after_typing(true);
        Ok(())
    }

    /// Cambia el límite `was` por `new`, o lo quita si ya no limita nada. El motor pone los rangos y
    /// quita lo que hubiera en ellos; lo demás se copia tal cual, con lo que no se elige en Stem.
    pub fn set_limit(&mut self, was: &Validation, new: Validation) -> Result<(), String> {
        let list = |ranges: &[RangeRef]| ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(",");
        let index = self.sheet_index();
        let group = self.session.group_begin("Data Validation").map_err(|e| explain(&e))?;
        let mut done = self.session.execute("data.validation", json!({"range": list(&was.ranges), "clear": true}));
        if done.is_ok() && !limits::is_nothing(&new) {
            done = self.session.execute("data.validation", json!({"range": list(&new.ranges), "type": "any"}));
            if done.is_ok()
                && let Some(state) = self.session.active_mut()
                && let Some(last) = Arc::make_mut(&mut state.wb).sheet_mut(index).and_then(|s| s.validations.last_mut())
            {
                *last = new;
            }
        } else if done.is_ok() {
            done = self.session.execute("data.validation", json!({"range": list(&new.ranges), "clear": true}));
        }
        if let Err(e) = done {
            let _ = self.session.group_rollback(group);
            return Err(explain(&e));
        }
        self.session.group_end(group).map_err(|e| explain(&e))?;
        self.forget_after_typing(false);
        Ok(())
    }

    /// Varias órdenes seguidas que se deshacen de una vez. La primera que dé un `id` de forma lo pone en
    /// las siguientes; su respuesta es la que se devuelve.
    pub(crate) fn in_one_step(&mut self, label: &str, steps: Vec<(&str, Json)>) -> Result<Json, String> {
        let run = |s: &mut Session| {
            let mut first = Json::Null;
            for (i, (id, mut params)) in steps.into_iter().enumerate() {
                if let Some(shape) = first.get("shape") {
                    params["id"] = shape.clone();
                }
                let done = s.execute(id, params)?;
                if i == 0 {
                    first = done;
                }
            }
            Ok(first)
        };
        let done = self.session.grouped(label, run).map_err(|e| explain(&e))?;
        self.forget_after_typing(false);
        Ok(done)
    }

    fn number_format(&self, sheet: usize, cell: CellRef) -> String {
        self.wb().sheet(sheet).map(|s| self.wb().styles.get(s.style_id(cell)).num_fmt.as_str().to_string()).unwrap_or_default()
    }

    /// F4 repite lo último que se hizo. Después de pegar o de insertar un gráfico, repetir algo de
    /// antes sorprendería; después de escribir solo se siguen repitiendo los formatos.
    pub(crate) fn forget_after_typing(&mut self, typed: bool) {
        self.recent.retain(|r| typed && (r.id == PAINTER || r.id.starts_with("home.")) && !r.id.contains("delete") && !r.id.contains("insert"));
        self.forget_format(false);
    }

    /// El formato tomado retiene el libro de entonces: se suelta si ya no se va a usar. Con `cancelled`
    /// tampoco se puede repetir.
    pub fn forget_format(&mut self, cancelled: bool) {
        self.recent.retain(|r| !cancelled || r.id != PAINTER);
        if !self.recent.iter().any(|r| r.id == PAINTER) {
            self.session.format_painter = None;
        }
    }

    /// Rellena arrastrando. Las series de días y meses del motor están en inglés: se le dan las otras.
    pub fn auto_fill(&mut self, source: RangeRef, target: RangeRef) -> Result<Json, String> {
        let first = self.sheet().value(source.start);
        let capital = first.as_text().and_then(|t| t.chars().next()).is_some_and(char::is_uppercase);
        let lists = local::lists(capital);
        if let Some(state) = self.session.active_mut()
            && state.wb.custom_lists != lists
        {
            // No es un cambio del libro, que no guarda las series.
            let saved = !state.is_dirty();
            Arc::make_mut(&mut state.wb).custom_lists = lists;
            if saved {
                state.saved = state.wb.clone();
            }
        }
        self.run("edit.autoFill", json!({"source": source.a1(), "target": target.a1()}))
    }

    /// El motor solo filtra con el filtro de la hoja, que es uno. Una tabla guarda el suyo aparte:
    /// antes de usarlo hay que ponerlo como filtro de la hoja. Devuelve cuál, si hace falta.
    fn table_filter(&self, cell: CellRef) -> Result<Option<AutoFilter>, String> {
        let sheet = self.sheet();
        if sheet.autofilter.as_ref().is_some_and(|f| f.range.contains(cell)) {
            return Ok(None);
        }
        let Some(table) = sheet.table_at(cell) else { return Ok(None) };
        if sheet.autofilter.as_ref().is_some_and(|f| !sheet.tables.iter().any(|t| t.range.start.row == f.range.start.row && t.range.intersects(&f.range))) {
            return Err(crate::t!("Remove the other filter in this sheet first"));
        }
        let mut range = table.range;
        if table.totals_row && range.end.row > range.start.row {
            range.end.row -= 1;
        }
        Ok(Some(AutoFilter { range, criteria: table.filter.clone() }))
    }

    /// Los valores entre los que se puede filtrar una columna.
    pub fn filter_choices(&self, cell: CellRef) -> Result<Vec<FilterChoice>, String> {
        let index = self.sheet_index();
        let Some(filter) = self.table_filter(cell)? else { return Ok(filter_choices(self.wb(), index, cell.col)) };
        let mut wb = (**self.wb()).clone();
        if let Some(sheet) = wb.sheet_mut(index) {
            sheet.autofilter = Some(filter);
        }
        Ok(filter_choices(&wb, index, cell.col))
    }

    pub fn filter(&mut self, cell: CellRef, params: Json) -> Result<Json, String> {
        let index = self.sheet_index();
        if let Some(filter) = self.table_filter(cell)?
            && let Some(state) = self.session.active_mut()
            && let Some(sheet) = Arc::make_mut(&mut state.wb).sheet_mut(index)
        {
            if let Some(old) = sheet.autofilter.replace(filter)
                && let Some(table) = sheet.tables.iter_mut().find(|t| t.range.start.row == old.range.start.row && t.range.intersects(&old.range))
            {
                table.filter = old.criteria;
            }
        }
        self.run("data.filterBy", params)
    }

    /// El libro como está ahora, para imprimirlo o hacer un PDF aparte.
    pub fn to_print(&self, what: What) -> printing::Job {
        let path = self.path.as_deref().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        printing::Job { wb: self.wb().clone(), title: self.title.clone(), path, what }
    }

    /// El libro como se escribe en un archivo, que conserva su cálculo manual aunque aquí se
    /// calcule siempre.
    pub fn to_write(&self) -> Arc<Workbook> {
        let mut wb = self.wb().clone();
        if let Some(mode) = self.mode {
            Arc::make_mut(&mut wb).calc.mode = mode;
        }
        wb
    }

    /// Escribe el libro. `path` pasa a ser su archivo solo si se ha escrito entero.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let saved = self.start_saving(path)?.write(&recovery::root(), false);
        self.saved(saved)
    }

    /// El libro como está ahora, para escribirlo en otro hilo: una carpeta de red puede tardar. Al
    /// acabar hay que llamar a `saved`, aunque haya fallado.
    pub fn start_saving(&mut self, path: &Path) -> Result<Saving, String> {
        let name = path.to_str().ok_or_else(|| crate::t!("The file name is not valid"))?.to_string();
        self.session.settle();
        let wb = self.to_write();
        if !memory::can_save(&wb) {
            return Err(crate::t!("There is not enough free memory to save it. Your changes are still here: close other apps or workbooks and try again."));
        }
        // Los formatos de texto no admiten contraseña.
        let password = self.password.clone().filter(|_| io::FileKind::from_path(&name) == Some(io::FileKind::Xlsx));
        Ok(Saving { path: path.to_path_buf(), name, wb, shown: self.wb().clone(), password, secret: self.password.clone(), cut: self.cut.clone() })
    }

    /// Anota lo que se ha escrito. Lo que se haya cambiado mientras tanto sigue sin guardar.
    pub fn saved(&mut self, written: Written) -> Result<(), String> {
        let Written { saving, result, copy } = written;
        if copy.is_some() || result.is_ok() {
            // La de un intento anterior ya no hace falta.
            if let Some(old) = std::mem::replace(&mut self.rescue, copy) {
                old.discard();
            }
        }
        let lost = result?;
        let Saving { path, name, wb, mut shown, password, .. } = saving;
        drop(wb);
        self.title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.path = Some(path);
        self.origin = None;
        self.password = password;
        self.relocked = false;
        self.lost = lost;
        self.cut.clear();
        let title = self.title.clone();
        if let Some(d) = self.session.active_mut() {
            // Como el motor: antes de anotar lo guardado, para que el libro no conste como cambiado.
            let source = io::source_path(&name);
            let same = Arc::ptr_eq(&d.wb, &shown);
            if d.wb.source_path != source {
                if same {
                    shown = Arc::default();
                } else {
                    Arc::make_mut(&mut shown).source_path = source.clone();
                }
                Arc::make_mut(&mut d.wb).source_path = source;
            }
            d.saved = if same { d.wb.clone() } else { shown };
            d.path = Some(name);
            d.title = title;
        }
        Ok(())
    }
}

/// Un libro que se va a escribir.
pub struct Saving {
    path: PathBuf,
    name: String,
    wb: Arc<Workbook>,
    /// El que se veía en la ventana, para saber si ha cambiado desde entonces.
    shown: Arc<Workbook>,
    password: Option<io::Password>,
    /// La del libro, para la copia: un CSV no la admite, pero la copia lleva el libro entero.
    secret: Option<io::Password>,
    cut: Vec<String>,
}

/// Lo que ha pasado al escribirlo: las segmentaciones que se han quedado fuera, o por qué no se ha
/// podido; y la copia, si el archivo ha quedado a medias.
pub struct Written {
    saving: Saving,
    result: Result<Vec<String>, String>,
    copy: Option<recovery::Copy>,
}

impl Saving {
    /// `copied`: este libro ya tiene su copia de recuperación en `recovery`.
    pub fn write(self, recovery: &Path, copied: bool) -> Written {
        let mut copy = None;
        let result = self.try_write(recovery, copied, &mut copy);
        Written { saving: self, result, copy }
    }

    fn try_write(&self, recovery: &Path, copied: bool, copy: &mut Option<recovery::Copy>) -> Result<Vec<String>, String> {
        let mut bytes = io::save_file_bytes(&self.wb, &self.name).map_err(|e| e.to_string())?;
        if let Some(password) = &self.password {
            bytes = io::encrypt(&bytes, password).map_err(|e| e.to_string())?;
        }
        // Si se corta la luz mientras se escribe dentro del propio archivo, aquí queda el libro.
        let result = disk::write_or(&self.path, &bytes, || {
            if !copied {
                *copy = self.copy(recovery);
            }
        });
        // Con el archivo estropeado, la copia se queda aunque el libro se cierre sin guardar.
        if result.as_ref().is_err_and(disk::is_damaged) {
            *copy = copy.take().or_else(|| self.copy(recovery));
        } else if let Some(copy) = copy.take() {
            copy.discard();
        }
        result.map(|()| gridcraft_xlsx::slicers_left_out(&self.wb)).map_err(|e| disk_error(&e))
    }

    fn copy(&self, recovery: &Path) -> Option<recovery::Copy> {
        let copy = recovery::Copy::new(recovery).ok()?;
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        if copy.write(&self.wb, &name, Some(&self.path), self.secret.as_ref(), &self.cut).is_ok() {
            return Some(copy);
        }
        copy.discard();
        None
    }
}

pub(crate) fn edit_text(wb: &Workbook, index: usize, cell: CellRef) -> String {
    let Some(sheet) = wb.sheet(index) else { return String::new() };
    if display::formula_hidden(wb, sheet, cell) {
        return String::new();
    }
    if sheet.cell(cell).is_some_and(|c| c.formula.is_none())
        && let Some(text) = local::value(&sheet.value(cell))
    {
        return text.to_string();
    }
    if let Some(text) = percent_text(wb, sheet, cell) {
        return text;
    }
    let text = display::edit_text(wb, sheet, cell);
    // Más de lo que admite Excel en una celda solo lo tiene un archivo dañado o malicioso.
    if text.len() > 4 * 32767 {
        return text.chars().take(32767).collect();
    }
    formula_text::display(&text, Document::locale(), wb, index)
}

/// Un porcentaje se edita con su signo, como en Excel: un 150 % que se leyera «1.5» pasaría a ser un
/// 1,6 % al corregirlo a «1.6». Si así no se leyera el mismo número, se queda como está.
fn percent_text(wb: &Workbook, sheet: &Sheet, cell: CellRef) -> Option<String> {
    let content = sheet.cell(cell).filter(|c| c.formula.is_none() && c.py.is_none())?;
    let Value::Number(n) = content.value else { return None };
    if !display::number_format(wb.styles.get(content.style).num_fmt.as_str()).is_percent() {
        return None;
    }
    let percent = format!("{:.14e}", n * 100.0).parse::<f64>().ok()?;
    let text = format!("{}%", Value::Number(percent).display()).replace('.', &wb.region.decimal.to_string());
    let back = parse::parse_input_in(&text, wb.date_system, wb.region).value.as_f64()?;
    ((back - n).abs() <= n.abs() * 1e-14).then_some(text)
}

fn app_region() -> &'static Region {
    static FOUND: std::sync::OnceLock<&Region> = std::sync::OnceLock::new();
    FOUND.get_or_init(|| region::find(&i18n::region_tag()).unwrap_or_else(region::default_region))
}

/// Mira la región y el idioma. Hay que llamarla antes de leer un libro mientras GTK arranca: GTK
/// cambia el entorno, y otro hilo no puede leerlo a la vez.
pub fn know_region() {
    app_region();
    i18n::is_spanish();
}

fn read(name: &str, bytes: &[u8], password: Option<&str>) -> Result<(Workbook, Vec<String>), OpenError> {
    if !memory::can_open(bytes) {
        return Err(OpenError::Other(crate::t!("There is not enough free memory to open it.")));
    }
    io::open_bytes_in(name, bytes, password, false, app_region()).map_err(|e| {
        let text = e.to_string();
        if text.contains(io::PASSWORD_REQUIRED) {
            OpenError::NeedsPassword
        } else if text.contains(io::WRONG_PASSWORD) {
            OpenError::WrongPassword
        } else {
            eprintln!("{text}");
            OpenError::Other(if text.contains("limit of") || text.contains("larger than") {
                crate::t!("It is too large.")
            } else if text.contains("BIFF5") {
                crate::t!("It was saved in the Excel 95 format, which is not supported.")
            } else if text.contains("has no worksheets") {
                crate::t!("It has no cell sheets.")
            } else {
                crate::t!("It is damaged or is not a spreadsheet.")
            })
        }
    })
}

/// Lo que no se ha podido leer, según los avisos del motor.
fn unread(warnings: &[String]) -> Vec<String> {
    name_parts(io::LeftOut::counts(warnings))
}

/// Lo que un archivo de texto tiene de más para una hoja: guardar encima lo borraría.
fn cut(warnings: &[String]) -> Vec<String> {
    use io::LeftOut::{Columns, LongTexts, Rows};
    let mut counts = io::LeftOut::counts(warnings);
    counts.retain(|what, _| matches!(what, Rows | Columns | LongTexts));
    name_parts(counts)
}

fn name_parts(mut counts: BTreeMap<io::LeftOut, u32>) -> Vec<String> {
    use io::LeftOut;
    // Para quien abre el archivo es lo mismo: una fórmula que ya no se recalcula.
    if let Some(pivots) = counts.remove(&LeftOut::PivotFormulas) {
        *counts.entry(LeftOut::Formulas).or_default() += pivots;
    }
    let name = |(what, n): (LeftOut, u32)| {
        Some(match what {
            LeftOut::Formulas => crate::t!("Formulas replaced with their last result: {n}", n = n),
            LeftOut::Names => crate::t!("Defined names left out: {n}", n = n),
            LeftOut::Values => crate::t!("Values kept as text: {n}", n = n),
            LeftOut::Formats => crate::t!("Areas without their formatting: {n}", n = n),
            LeftOut::Links => crate::t!("Links: {n}", n = n),
            LeftOut::PrintRanges => crate::t!("Print areas: {n}", n = n),
            LeftOut::ConditionalFormats => crate::t!("Conditional formats: {n}", n = n),
            LeftOut::Validations => crate::t!("Data validations: {n}", n = n),
            LeftOut::Filters => crate::t!("Filters: {n}", n = n),
            LeftOut::Passwords => crate::t!("Protections left without their password: {n}", n = n),
            LeftOut::PivotTables => crate::t!("Pivot tables: {n}", n = n),
            LeftOut::Charts => crate::t!("Charts: {n}", n = n),
            LeftOut::Images => crate::t!("Images: {n}", n = n),
            LeftOut::Shapes => crate::t!("Shapes: {n}", n = n),
            LeftOut::Controls => crate::t!("Form controls: {n}", n = n),
            LeftOut::Objects => crate::t!("Embedded objects: {n}", n = n),
            LeftOut::Sparklines => crate::t!("Sparklines: {n}", n = n),
            LeftOut::Rows => crate::t!("Rows that do not fit: {n}", n = n),
            LeftOut::Columns => crate::t!("Rows with columns that do not fit: {n}", n = n),
            LeftOut::LongTexts => crate::t!("Texts cut for being too long: {n}", n = n),
            _ => return None,
        })
    };
    counts.into_iter().filter_map(name).collect()
}

/// Un error del motor en el idioma de la interfaz.
pub(crate) fn explain(error: &EngineError) -> String {
    let error = match error {
        // Sin la orden y su nombre en inglés, que no dicen nada a quien usa la aplicación.
        EngineError::Disabled(_, why) => why,
        EngineError::BadParams { msg, .. } => msg,
        e => &e.to_string(),
    };
    // Lo mismo con muchas palabras, y a veces con el sitio de sus menús donde se quita.
    if error.contains("protected sheet") || error.ends_with("(Review › Allow Edit Ranges).") {
        return crate::protect::refusal();
    }
    let table = error.strip_prefix("The sheet has a table named ").and_then(|e| e.strip_suffix(", and the open workbook uses that name."));
    match table {
        Some(name) => crate::t!("This sheet has a table named “{name}”, and there is already another one in the workbook.", name = name),
        None => i18n::tr(error),
    }
}

/// Escribe un PDF, entero o nada.
pub fn write_pdf(path: &Path, bytes: &[u8]) -> Result<(), String> {
    disk::write(path, bytes).map_err(|e| disk_error(&e))
}

/// Un fallo del disco, para quien no sabe qué es un «os error 13».
pub(crate) fn disk_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    if disk::is_damaged(e) {
        return crate::t!("The file was only partly written and may be damaged. Your changes are still here: save them somewhere else.");
    }
    if disk::is_broken(e) {
        return crate::t!("It could not be written completely. The disk or the network folder may be full or disconnected.");
    }
    match e.kind() {
        NotFound => crate::t!("The file or its folder no longer exists."),
        PermissionDenied | ReadOnlyFilesystem => crate::t!("You do not have permission for this file or its folder."),
        StorageFull | QuotaExceeded => crate::t!("There is no space left on the disk."),
        _ => e.to_string(),
    }
}

fn saves_as_opened(path: &Path) -> bool {
    use io::FileKind::*;
    matches!(path.to_str().and_then(io::FileKind::from_path), Some(Xlsx | Csv | Tsv))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Se puede seguir escribiendo mientras se guarda: eso queda sin guardar.
    #[test]
    fn what_changes_while_saving_is_still_unsaved() {
        let path = std::env::temp_dir().join(format!("stem-mientras-{}.xlsx", std::process::id()));
        let root = std::env::temp_dir();
        let cell = CellRef::parse("A1").unwrap();
        let mut doc = Document::blank("a".into());
        doc.enter(0, cell, "1", false, false).unwrap();
        let saving = doc.start_saving(&path).unwrap();
        doc.enter(0, cell, "2", false, false).unwrap();
        doc.saved(saving.write(&root, false)).unwrap();
        assert!(doc.is_dirty());
        assert_eq!(Document::open(&path, None).unwrap().wb().sheets[0].value(cell), Value::Number(1.0));
        doc.save(&path).unwrap();
        assert!(!doc.is_dirty());
        assert_eq!(Document::open(&path, None).unwrap().wb().sheets[0].value(cell), Value::Number(2.0));
        std::fs::remove_file(path).unwrap();
    }

    /// Con dos nombres se escribe sobre el propio archivo. Un corte ahí deja una copia que recuperar.
    #[test]
    fn overwriting_keeps_a_copy_only_while_it_lasts() {
        let folder = std::env::temp_dir().join(format!("stem-encima-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let (path, other, root) = (folder.join("a.xlsx"), folder.join("b.xlsx"), folder.join("copias"));
        let mut doc = Document::blank("a".into());
        let mut save = || {
            let written = doc.start_saving(&path).unwrap().write(&root, false);
            doc.saved(written).unwrap();
        };
        save();
        assert!(!root.exists(), "al sustituirlo no hace falta");
        std::fs::hard_link(&path, &other).unwrap();
        save();
        assert!(root.exists());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), std::fs::read(&other).unwrap());
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// La copia que se hace al escribir encima lleva la contraseña que tiene el libro en ese momento.
    #[test]
    fn the_copy_made_while_saving_has_the_password_of_the_book() {
        let root = std::env::temp_dir().join(format!("stem-copia-cifrada-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut doc = Document::blank("a".into());
        let opens = |doc: &mut Document, name: &str, password: Option<&str>| {
            let copy = doc.start_saving(&root.join(name)).unwrap().copy(&root.join("copias")).unwrap();
            let open = |password| Document::recovered(&copy.file(), name.into(), None, password).is_ok();
            assert_eq!(open(None), password.is_none(), "{name} {password:?}");
            assert!(open(password), "{name} {password:?}");
            copy.discard();
        };
        opens(&mut doc, "a.xlsx", None);
        doc.set_password(Some("una")).unwrap();
        opens(&mut doc, "a.xlsx", Some("una"));
        opens(&mut doc, "a.csv", Some("una"));
        doc.set_password(Some("otra")).unwrap();
        opens(&mut doc, "a.xlsx", Some("otra"));
        doc.set_password(None).unwrap();
        opens(&mut doc, "a.xlsx", None);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn what_the_engine_could_not_read_is_counted() {
        let warnings = [
            "3 formulas use syntax GridCraft can't read; their saved results were kept as values.",
            "2 GETPIVOTDATA formulas ask PivotTables, which are not imported; their saved results were kept as values.",
            "1 images were not imported.",
        ];
        let parts = unread(&warnings.map(String::from));
        assert_eq!(parts.len(), 2);
        assert!(parts[0].ends_with('5') && parts[1].ends_with('1'));
    }

    #[test]
    fn a_book_read_whole_has_nothing_to_tell() {
        assert!(unread(&["Imported from an OpenDocument (.ods) spreadsheet.".to_string()]).is_empty());
    }
}

/// Las series de un gráfico que admiten barras de error.
pub fn error_series(chart: &Chart) -> Vec<usize> {
    chart.series_kinds().into_iter().enumerate().filter(|(_, k)| gridcraft_chart::supports_error_bars(*k)).map(|(i, _)| i).collect()
}

/// Las series de un gráfico que admiten línea de tendencia.
pub fn trend_series(chart: &Chart) -> Vec<usize> {
    let kinds = chart.series_kinds();
    (0..chart.series.len()).filter(|i| kinds.get(*i).is_some_and(|k| gridcraft_chart::supports_trendline(*k))).collect()
}
