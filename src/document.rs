//! Un libro abierto: una sesión del motor, su archivo y lo que se perdería al guardarlo.
use crate::{formula_text, i18n, local};
use gridcraft_core::{CellRef, RangeRef, Region, region};
use gridcraft_engine::{DocState, Selection, Session, Trust, compare::Compare, display, formula::FormulaLocale, io};
use gridcraft_engine::cmd::data::{FilterChoice, filter_choices};
use gridcraft_model::{AutoFilter, Sheet, Workbook};
use serde_json::{Value as Json, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

pub struct Document {
    pub session: Session,
    pub path: Option<PathBuf>,
    /// De dónde venía un libro recuperado: se propone al guardarlo.
    pub origin: Option<PathBuf>,
    /// Se abrió con contraseña, que el motor no sabe volver a poner.
    protected: bool,
    /// Segmentaciones que ya faltan en el archivo guardado.
    lost: Vec<String>,
    title: String,
    recent: Vec<Repeat>,
}

/// Una orden de formato o de estructura, con lo que se eligió.
#[derive(Clone)]
struct Repeat {
    id: String,
    params: Json,
    label: String,
}

const MOST_REPEATS: usize = 20;

/// Lo que tiene sentido hacer otra vez en otras celdas. Lo escrito, no.
const REPEATABLE: [&str; 36] = [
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
    session.set_region_override(region::find(&i18n::region_tag()).unwrap_or_else(region::default_region));
    session
}

impl Document {
    pub fn blank(title: String) -> Document {
        let mut session = new_session();
        session.new_workbook();
        // El motor nombra la primera hoja en inglés; en un libro nuevo no hay nada que deshacer.
        let _ = session.execute("sheet.rename", json!({"sheet": 0, "name": crate::t!("Sheet1")}));
        if let Some(d) = session.active_mut() {
            d.undo.clear();
            d.saved = d.wb.clone();
        }
        Document { session, path: None, origin: None, protected: false, lost: Vec::new(), title, recent: Vec::new() }
    }

    pub fn open(path: &Path, password: Option<&str>) -> Result<Document, OpenError> {
        let bytes = std::fs::read(path).map_err(|e| OpenError::Other(disk_error(&e)))?;
        Self::from_bytes(path, &bytes, password)
    }

    /// Un libro nuevo a partir de otro archivo, que no se toca.
    pub fn from_template(path: &Path, title: String) -> Result<Document, OpenError> {
        let mut doc = Self::open(path, None)?;
        doc.detach(title);
        Ok(doc)
    }

    /// Un libro que se cerró sin guardar: sigue sin estar guardado en ningún sitio.
    pub fn recovered(copy: &Path, title: String, origin: Option<PathBuf>) -> Result<Document, String> {
        let mut doc = Self::open(copy, None).map_err(|e| match e {
            OpenError::Other(e) => e,
            _ => crate::t!("It is damaged or is not a spreadsheet."),
        })?;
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
        let name = path.to_string_lossy().into_owned();
        let mut wb = read(&name, bytes, password)?;
        let mut session = new_session();
        // La región se pone antes de calcular: cambiarla después recalcularía todo y convertiría
        // en #REF! los resultados que vienen de otros libros.
        wb.region = session.region();
        let mut calc = gridcraft_calc::Calc::new();
        calc.recalc_all_with_saved_unavailable(&mut wb);
        let title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut state = DocState::from_saved(wb, Some(name), title.clone(), Trust::FromFile);
        state.calc = calc;
        session.add_document(state);
        Ok(Document { session, path: Some(path.to_path_buf()), origin: None, protected: password.is_some(), lost: Vec::new(), title, recent: Vec::new() })
    }

    /// Otra versión de un libro, para comparar. Se queda como está en su archivo, sin calcular.
    pub fn read_version(path: &Path, password: Option<&str>) -> Result<Workbook, OpenError> {
        let bytes = std::fs::read(path).map_err(|e| OpenError::Other(disk_error(&e)))?;
        read(&path.to_string_lossy(), &bytes, password)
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
        self.state().is_dirty()
    }
    pub fn region(&self) -> &'static Region {
        self.session.region()
    }
    pub fn locale() -> FormulaLocale {
        if i18n::is_spanish() { FormulaLocale::Es } else { FormulaLocale::En }
    }

    pub fn run(&mut self, id: &str, params: Json) -> Result<Json, String> {
        let again = REPEATABLE.contains(&id).then(|| params.clone());
        let before = self.wb().clone();
        let done = self.session.execute(id, params).map_err(|e| explain(&e.to_string()))?;
        if let Some(params) = again.filter(|_| !Arc::ptr_eq(&before, self.wb())) {
            self.remember(id, params);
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
            if let Err(e) = self.session.execute(&step.id, step.params) {
                let _ = self.session.group_rollback(group);
                return Err(explain(&e.to_string()));
            }
        }
        self.session.group_end(group).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn select(&mut self, ranges: &[RangeRef], active: CellRef) {
        let list = ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(",");
        let _ = self.run("selection.set", json!({"range": list, "active": active.a1()}));
    }

    /// Lo que se edita de una celda, en el idioma y la región de quien escribe.
    pub fn edit_text(&self, cell: CellRef) -> String {
        edit_text(self.wb(), self.sheet_index(), cell)
    }

    /// El archivo es de un formato que solo se importa: hay que guardar en otro.
    pub fn import_only(&self) -> bool {
        self.path.as_deref().is_some_and(|p| !saves_as_opened(p))
    }

    /// Al guardar, el archivo se quedaría sin su contraseña.
    pub fn is_protected(&self) -> bool {
        self.protected
    }

    /// Segmentaciones de datos y escalas de tiempo que no se guardarían, porque ha cambiado la
    /// tabla dinámica que filtran. Es lo único que el motor no conserva.
    pub fn losses(&self) -> Vec<String> {
        gridcraft_xlsx::slicers_left_out(self.wb()).into_iter().filter(|name| !self.lost.contains(name)).collect()
    }

    /// Escribe en una celda, o en toda la selección si `fill`. Con `kept`, el texto es el que
    /// había, corregido: sus partes conservan el formato.
    pub fn enter(&mut self, sheet: usize, cell: CellRef, text: &str, fill: bool, kept: bool) -> Result<(), String> {
        let input = formula_text::canonical(text, Self::locale(), self.region(), self.wb(), sheet, cell)
            .map_err(|_| crate::t!("There is a problem with this formula"))?;
        if fill {
            self.run("range.fill", json!({"input": input}))?;
        } else {
            let name = self.wb().sheet(sheet).map(|s| s.name.clone()).unwrap_or_default();
            self.run("cell.set", json!({"cell": cell.a1(), "sheet": name, "input": input, "inPlace": kept}))?;
        }
        Ok(())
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

    /// Escribe el libro. `path` pasa a ser su archivo solo si se ha escrito entero.
    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        let name = path.to_str().ok_or_else(|| crate::t!("The file name is not valid"))?;
        let wb = self.wb().clone();
        let bytes = io::save_file_bytes(&wb, name).map_err(|e| e.to_string())?;
        write(path, &bytes)?;
        self.title = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.path = Some(path.to_path_buf());
        self.origin = None;
        self.protected = false;
        self.lost = gridcraft_xlsx::slicers_left_out(&wb);
        let title = self.title.clone();
        if let Some(d) = self.session.active_mut() {
            d.saved = wb;
            d.path = Some(name.to_string());
            d.title = title;
        }
        Ok(())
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
    let text = display::edit_text(wb, sheet, cell);
    // Más de lo que admite Excel en una celda solo lo tiene un archivo dañado o malicioso.
    if text.len() > 4 * 32767 {
        return text.chars().take(32767).collect();
    }
    formula_text::display(&text, Document::locale(), wb, index)
}

fn read(name: &str, bytes: &[u8], password: Option<&str>) -> Result<Workbook, OpenError> {
    let (wb, _) = io::open_bytes_with_password(name, bytes, password).map_err(|e| {
        let text = e.to_string();
        if text.contains(io::PASSWORD_REQUIRED) {
            OpenError::NeedsPassword
        } else if text.contains(io::WRONG_PASSWORD) {
            OpenError::WrongPassword
        } else {
            eprintln!("{text}");
            OpenError::Other(if text.contains("limit of") || text.contains("larger than") {
                crate::t!("It is too large.")
            } else {
                crate::t!("It is damaged or is not a spreadsheet.")
            })
        }
    })?;
    Ok(wb)
}

/// Un error del motor en el idioma de la interfaz.
fn explain(error: &str) -> String {
    let table = error.strip_prefix("The sheet has a table named ").and_then(|e| e.strip_suffix(", and the open workbook uses that name."));
    match table {
        Some(name) => crate::t!("This sheet has a table named “{name}”, and there is already another one in the workbook.", name = name),
        None => i18n::tr(error),
    }
}

/// Un fallo del disco, para quien no sabe qué es un «os error 13».
fn disk_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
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

/// Sustituye el archivo de una vez, para que un fallo a medias no lo deje roto. En el portal de
/// Flatpak la carpeta puede no admitir archivos nuevos: ahí se escribe sobre el que hay.
fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let temporary = target.with_file_name(format!(
        ".{}.{}.tmp",
        target.file_name().map(|n| n.to_string_lossy()).unwrap_or_default(),
        std::process::id()
    ));
    let replaced = std::fs::write(&temporary, bytes).and_then(|()| {
        if let Ok(meta) = std::fs::metadata(&target) {
            std::fs::set_permissions(&temporary, meta.permissions())?;
        }
        std::fs::File::open(&temporary)?.sync_all()?;
        std::fs::rename(&temporary, &target)
    });
    if replaced.is_ok() {
        return Ok(());
    }
    let _ = std::fs::remove_file(&temporary);
    std::fs::write(path, bytes).map_err(|e| disk_error(&e))
}
