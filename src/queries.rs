//! Datos que llegan de otros archivos: qué hay en una carpeta o en un libro, cómo se leen y los
//! fallos del motor, explicados. Nada de esto toca el libro: se puede hacer en otro hilo.
use crate::t;
use gridcraft_core::{DateSystem, Region, Value};
use gridcraft_engine::{
    display,
    query::{EvalCx, NavItem, QTable, ReadAhead, load, sources, steps},
};
use gridcraft_model::{
    Workbook,
    query::{QuerySource, QueryStep, Rename, StepOp, WorkbookItemKind},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Los archivos que se pueden leer como datos, del más corriente al menos.
pub const TEXT: [&str; 3] = ["csv", "tsv", "txt"];
pub const BOOKS: [&str; 5] = ["xlsx", "xlsm", "xlsb", "xls", "ods"];

/// La columna que pone el motor con el nombre de cada archivo de una carpeta.
const FILE_COLUMN: &str = "Source.Name";
const MOST_FILES: usize = 10_000;
/// Las filas que se enseñan antes de insertar.
const SAMPLE: usize = 50;

/// Lo que se ha elegido.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub path: PathBuf,
    pub folder: bool,
    /// En una carpeta, qué archivos; sin elegir, los que más hay.
    pub extension: Option<String>,
    /// La hoja, tabla o nombre de un libro; en una carpeta, la hoja de todos. Sin elegir, la primera.
    pub item: Option<(String, String)>,
    /// Si la primera fila son los títulos; sin elegir, lo que parezca.
    pub headers: Option<bool>,
    /// Los pasos de una consulta que ya existe, mientras no se cambie cómo se lee.
    pub steps: Option<Vec<QueryStep>>,
}

impl Choice {
    pub fn new(path: PathBuf, folder: bool) -> Choice {
        Choice { path, folder, extension: None, item: None, headers: None, steps: None }
    }

    /// Lo que eligió quien hizo una consulta; ninguno si no viene de un archivo.
    pub fn of(source: &QuerySource, steps: &[QueryStep]) -> Option<Choice> {
        let promoted = steps.iter().any(|s| s.op == StepOp::PromoteHeaders);
        let choice = |path: &str, folder| Choice { steps: Some(steps.to_vec()), headers: Some(promoted), ..Choice::new(path.into(), folder) };
        match source {
            QuerySource::Csv { path, .. } => Some(choice(path, false)),
            QuerySource::Workbook { path, item, item_kind } => Some(Choice { item: Some((item.clone(), kind_name(*item_kind).into())), ..choice(path, false) }),
            QuerySource::Folder { path, extension, headers, sheet, .. } => Some(Choice {
                extension: Some(extension.clone().unwrap_or_else(|| TEXT[0].into())),
                item: sheet.clone().map(|s| (s, "sheet".into())),
                headers: Some(*headers),
                ..choice(path, true)
            }),
            _ => None,
        }
    }
}

fn kind_name(kind: WorkbookItemKind) -> &'static str {
    match kind {
        WorkbookItemKind::Sheet => "sheet",
        WorkbookItemKind::Table => "table",
        WorkbookItemKind::DefinedName => "definedName",
    }
}

/// Lo leído, listo para enseñarlo e insertarlo.
pub struct Look {
    pub source: QuerySource,
    pub steps: Vec<QueryStep>,
    /// Para no leer los archivos otra vez al insertar.
    pub read: ReadAhead,
    /// Las clases de archivo que hay en la carpeta, con cuántos de cada una.
    pub extensions: Vec<(String, usize)>,
    pub items: Vec<NavItem>,
    pub headers: bool,
    pub columns: Vec<String>,
    /// Las primeras filas, como se verán en la hoja, y si van a la derecha.
    pub sample: Vec<Vec<(String, bool)>>,
    pub rows: usize,
    /// Las columnas con céntimos, que se enseñan con dos decimales.
    pub amounts: Vec<String>,
}

/// El nombre de un archivo o de una carpeta, también de los de Windows.
pub fn name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).find(|part| !part.is_empty()).unwrap_or(path)
}

/// Si una ruta es la de un archivo de los que se leen y no la de una carpeta.
pub fn is_file(path: &str) -> bool {
    name_of(path).rsplit_once('.').is_some_and(|(_, e)| TEXT.iter().chain(&BOOKS).any(|known| e.eq_ignore_ascii_case(known)))
}

/// Dónde estaría `other` si lo que lo rodea se movió con `from`, que ahora está en `to`.
pub fn moved(other: &str, from: &str, to: &str) -> Option<String> {
    let parts = |path: &str| path.split(['/', '\\']).filter(|part| !part.is_empty()).map(str::to_string).collect::<Vec<_>>();
    let (other, from) = (parts(other), parts(from));
    let same = other.iter().zip(&from).take_while(|(a, b)| a.to_lowercase() == b.to_lowercase()).count();
    if same == 0 {
        return None;
    }
    let mut at = PathBuf::from(to);
    // Sube desde lo elegido hasta lo que comparten, que se tiene que seguir llamando igual.
    for part in from[same..].iter().rev() {
        if at.file_name()?.to_str()?.to_lowercase() != part.to_lowercase() {
            return None;
        }
        at.pop();
    }
    at.extend(&other[same..]);
    at.to_str().map(str::to_string)
}

fn extension(path: &Path) -> String {
    path.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase()
}

/// Cuántos archivos de datos hay en una carpeta y en las de dentro, de cada clase, y el primero de
/// los libros. Como el motor, sin los ocultos ni los que dejan los programas junto a uno abierto.
fn look_around(folder: &Path, own: Option<&Path>) -> Result<(Vec<(String, usize)>, Vec<PathBuf>), String> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut folders = vec![folder.to_path_buf()];
    let mut first = true;
    while let Some(at) = folders.pop() {
        let entries = match std::fs::read_dir(&at) {
            Ok(entries) => entries,
            Err(e) if first => return Err(crate::document::disk_error(&e)),
            Err(_) => continue,
        };
        first = false;
        for entry in entries.flatten() {
            let (path, Ok(kind)) = (entry.path(), entry.file_type()) else { continue };
            if entry.file_name().to_string_lossy().starts_with(['.', '~']) || own == Some(&*path) {
                continue;
            }
            if kind.is_dir() {
                folders.push(path);
            } else if TEXT.iter().chain(&BOOKS).any(|e| extension(&path) == *e) {
                found.push(path);
            }
            if found.len() > MOST_FILES {
                return Err(t!("This folder has too many files."));
            }
        }
    }
    found.sort();
    let mut kinds: Vec<(String, usize)> = TEXT.iter().chain(&BOOKS).map(|e| (e.to_string(), found.iter().filter(|p| extension(p) == *e).count())).filter(|(_, n)| *n > 0).collect();
    kinds.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    Ok((kinds, found))
}

/// Lee lo elegido y prepara la muestra. Tarda lo que tarden los archivos.
pub fn look(wb: &Workbook, choice: &Choice) -> Result<Look, String> {
    let path = choice.path.to_str().ok_or_else(|| t!("Stem can’t use this name."))?.to_string();
    let mut cx = EvalCx::new(wb, Ok(()));
    let said = |e: String| explain(&e);
    let (mut extensions, mut items) = (Vec::new(), Vec::new());
    let book = |path: &str| QuerySource::Workbook { path: path.into(), item: String::new(), item_kind: WorkbookItemKind::Sheet };
    let mut source = if choice.folder {
        let (kinds, files) = look_around(&choice.path, wb.source_path.as_deref())?;
        let chosen = choice.extension.clone().or_else(|| kinds.first().map(|(e, _)| e.clone())).ok_or_else(|| t!("There are no CSV files or workbooks in this folder."))?;
        extensions = kinds;
        let books = BOOKS.contains(&chosen.as_str());
        if books && let Some(first) = files.iter().find(|p| extension(p) == chosen).and_then(|p| p.to_str()) {
            items = sources::items(&mut cx, &book(first)).map_err(said)?;
            items.retain(|i| i.kind == "sheet");
        }
        let sheet = choice.item.clone().filter(|_| books).map(|(name, _)| name);
        QuerySource::Folder { path, extension: Some(chosen), headers: choice.headers.unwrap_or(true), delimiter: None, encoding: None, sheet }
    } else if BOOKS.contains(&extension(&choice.path).as_str()) {
        items = sources::items(&mut cx, &book(&path)).map_err(said)?;
        items.sort_by_key(|i| i.kind != "sheet");
        let (item, kind) = choice.item.clone().or_else(|| items.first().map(|i| (i.name.clone(), i.kind.clone()))).ok_or_else(|| t!("This workbook has no data."))?;
        let item_kind = [WorkbookItemKind::Table, WorkbookItemKind::DefinedName].into_iter().find(|k| kind_name(*k) == kind).unwrap_or_default();
        QuerySource::Workbook { path, item, item_kind }
    } else {
        QuerySource::Csv { path, delimiter: None, encoding: None }
    };
    let raw = Arc::new(sources::table(&mut cx, &source).map_err(said)?);
    let guessed = first_steps(&source, &raw, choice.headers, wb.region, wb.date_system);
    let headers = match &mut source {
        QuerySource::Folder { headers, .. } => *headers,
        _ => guessed.iter().any(|s| s.op == StepOp::PromoteHeaders),
    };
    let steps = choice.steps.clone().unwrap_or(guessed);
    let mut table = (*raw).clone();
    for step in &steps {
        table = steps::apply(&mut cx, table, &step.op).map_err(said)?;
    }
    let amounts: Vec<bool> = (0..table.columns.len()).map(|c| is_amount(table.rows.iter().filter_map(|row| row.get(c)))).collect();
    let sample = sample(&table, &amounts, wb);
    let amounts = table.columns.iter().zip(&amounts).filter(|(_, is)| **is).map(|(name, _)| name.clone()).collect();
    Ok(Look { read: vec![(source.clone(), raw)], source, steps, extensions, items, headers, rows: table.rows.len(), columns: table.columns, sample, amounts })
}

/// Los pasos con los que empieza una consulta: los títulos, los tipos de cada columna y, en una
/// carpeta, un nombre que se entienda para la columna de los archivos.
fn first_steps(source: &QuerySource, raw: &QTable, headers: Option<bool>, region: &Region, dates: DateSystem) -> Vec<QueryStep> {
    let mut steps = sources::auto_steps(source, raw, region, dates);
    let raw_rows = matches!(source, QuerySource::Csv { .. } | QuerySource::Workbook { item_kind: WorkbookItemKind::Sheet | WorkbookItemKind::DefinedName, .. });
    let promoted = steps.iter().any(|s| s.op == StepOp::PromoteHeaders);
    if let Some(wanted) = headers.filter(|wanted| raw_rows && *wanted != promoted) {
        // Como una tabla que ya tiene sus títulos, para que solo mire los tipos.
        let named = QuerySource::CurrentWorkbook { name: String::new() };
        steps = if wanted {
            let titles = QueryStep { name: "Promoted Headers".into(), op: StepOp::PromoteHeaders };
            let empty = Workbook::new();
            match steps::apply(&mut EvalCx::new(&empty, Ok(())), raw.clone(), &titles.op) {
                Ok(table) => std::iter::once(titles).chain(sources::auto_steps(&named, &table, region, dates)).collect(),
                Err(_) => steps,
            }
        } else {
            sources::auto_steps(&named, raw, region, dates)
        };
    }
    // Los nombres que pone el motor están en inglés.
    let titled = steps.iter().any(|s| s.op == StepOp::PromoteHeaders);
    let name = |from: &String| {
        let to = match from.strip_prefix("Column").filter(|n| !titled && n.bytes().all(|b| b.is_ascii_digit())) {
            Some(n) => t!("Column{n}", n = n),
            None if from == FILE_COLUMN && matches!(source, QuerySource::Folder { .. }) => t!("File"),
            None => return None,
        };
        (to != *from && !raw.columns.contains(&to)).then(|| Rename { from: from.clone(), to })
    };
    let renames: Vec<Rename> = raw.columns.iter().filter_map(name).collect();
    if !renames.is_empty() {
        steps.push(QueryStep { name: "Renamed Columns".into(), op: StepOp::RenameColumns { renames } });
    }
    steps
}

pub const AMOUNT: &str = "#,##0.00";

/// Números con céntimos y nunca con más: «275,9» se lee mejor como «275,90».
fn is_amount<'a>(values: impl Iterator<Item = &'a Value>) -> bool {
    let mut cents = false;
    for value in values {
        match value {
            Value::Number(n) if ((n * 100.0).round() / 100.0 - n).abs() > n.abs() * 1e-12 => return false,
            Value::Number(n) => cents |= n.fract() != 0.0,
            Value::Empty => {}
            _ => return false,
        }
    }
    cents
}

fn sample(table: &QTable, amounts: &[bool], wb: &Workbook) -> Vec<Vec<(String, bool)>> {
    let codes: Vec<&str> = table.types.iter().zip(amounts).map(|(t, amount)| load::type_format(*t).unwrap_or(if *amount { AMOUNT } else { "General" })).collect();
    let show = |(value, code): (&Value, &&str)| {
        let text = match crate::local::value(value) {
            Some(text) => text.to_string(),
            None => display::format(value, code, wb).text.trim().to_string(),
        };
        (text, matches!(value, Value::Number(_)))
    };
    table.rows.iter().take(SAMPLE).map(|row| row.iter().zip(&codes).map(show).collect()).collect()
}

/// Un fallo del motor al leer o colocar los datos, para quien no conoce sus nombres.
pub fn explain(error: &str) -> String {
    // Las consultas de Excel dicen antes la clase de fallo, que no ayuda a nadie.
    let step = ["Expression.Error: ", "DataFormat.Error: ", "DataSource.Error: "].iter().find_map(|kind| error.strip_prefix(kind));
    let error = step.unwrap_or(error);
    let between = |start: &str, end: &str| error.split_once(start).and_then(|(_, rest)| rest.split_once(end)).map(|(name, _)| name.to_string());
    let file = || {
        name_of(error.split(": ").next().unwrap_or_default()).to_string()
    };
    if let Some(name) = between("The M function '", "'").or_else(|| between("The name '", "' wasn't recognized")) {
        t!("This data was prepared in Excel with something Stem cannot do yet: {name}", name = name)
    } else if let Some(name) = between("The key didn't match any rows in the table. Key: [Item=\"", "\"") {
        t!("“{name}” is not in the workbook.", name = name)
    } else if let Some(name) = between("The column '", "' of the table wasn't found") {
        t!("The column “{name}” is not in the data anymore.", name = name)
    } else if let Some(name) = between("The field '", "' already exists") {
        t!("Two columns of the data would have the same name: “{name}”.", name = name)
    } else if error.contains(" has no .") && error.contains(" files.") {
        t!("The folder no longer has files of this kind.")
    } else if let Some(name) = between("The workbook has no sheet named '", "'") {
        t!("The sheet “{name}” is not in the workbook.", name = name)
    } else if let Some(name) = between("The workbook has no table named '", "'").or_else(|| between("The workbook has no name '", "'")) {
        t!("“{name}” is not in the workbook.", name = name)
    } else if error.contains(gridcraft_engine::io::PASSWORD_REQUIRED) {
        t!("“{name}” has a password. Save a copy without it to use its data.", name = file())
    } else if error.contains("is larger than") {
        t!("“{name}” is too big.", name = error.split(" is larger than").next().and_then(|p| Path::new(p).file_name()).unwrap_or_default().to_string_lossy())
    } else if error.contains("would overwrite cells") {
        t!("There is not enough free space there: the data would cover other cells.")
    } else if error.contains("would overlap") {
        t!("The data would cover another table or merged cells.")
    } else if error.contains("doesn't fit on the worksheet") || error.contains("more rows than") || error.contains("more than the") {
        t!("The data does not fit in a sheet.")
    } else if error.contains("is gone. Choose again") {
        t!("The table with this data is not in the workbook anymore.")
    } else if error.contains("os error 2)") || error.contains("No such file") {
        t!("“{name}” is no longer there. Change the source of the data to choose it again.", name = file())
    } else if error.contains("os error 13)") {
        t!("You do not have permission for this file or its folder.")
    } else if let Some(detail) = step {
        t!("One of the steps this data was prepared with does not work with what the files have now ({detail})", detail = detail.trim_end_matches('.'))
    } else {
        crate::i18n::tr(error)
    }
}
