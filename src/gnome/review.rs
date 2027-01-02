//! Lo que el panel enseña de un libro en Estructura y en Revisión.
use super::ui::{Page, Ui};
use gtk::glib;
use posy_ui::{
    icons,
    outline::Item,
    review::{Finding, Kind, Reply},
};
use serde_json::{Value as Json, json};
use std::{collections::HashMap, rc::Rc};
use stem::{
    core::{CellError, CellRef, RangeRef, Value},
    document::Document,
    model::{Comment, ObjKind, ObjRef},
    names,
    t,
};

pub use posy_ui::review::Act;

/// Más tarjetas no ayudan, y GTK tarda en ponerlas todas.
const LIMIT: usize = 200;
/// Letras de una celda que se enseñan en una diferencia.
const SHORT: usize = 120;
/// Los tipos del filtro, en el orden de Leaf. El último solo está mientras se compara.
pub const CORRECTIONS: usize = 0;
const COMMENTS: usize = 1;
const ERRORS: usize = 2;
pub const DIFFERENCES: usize = 3;

pub fn outline_kinds() -> [String; 3] {
    [t!("Tables"), t!("Charts"), t!("Names")]
}

/// Las hojas, con sus tablas, sus gráficos y los nombres que llevan a alguna de sus celdas.
pub fn outline(doc: &Document) -> Vec<Item> {
    let wb = doc.wb();
    let mut items = Vec::new();
    let named: Vec<(usize, usize)> = wb.names.iter().enumerate().filter(|(_, n)| names::is_shown(n)).filter_map(|(i, n)| Some((names::cells(wb, n)?.0, i))).collect();
    for (i, sheet) in wb.sheets.iter().enumerate() {
        items.push(Item { id: format!("sheet:{i}"), label: sheet.name.clone(), icon: None, level: 0, kind: None });
        let mut add = |id: String, label: String, icon, kind| items.push(Item { id: format!("{id}:{i}:{label}"), label, icon: Some(icon), level: 1, kind: Some(kind) });
        sheet.tables.iter().for_each(|t| add(format!("cell:{}", t.range.start.a1()), t.name.clone(), icons::TABLE, 0));
        for chart in &sheet.charts {
            let title = chart.title.as_ref().map(|t| t.replace('\n', " ")).filter(|t| !t.trim().is_empty());
            add(format!("chart:{}", chart.id), title.unwrap_or_else(|| t!("Chart")), icons::CHART, 1);
        }
        for (_, index) in named.iter().filter(|(on, _)| *on == i) {
            add(format!("name:{index}"), wb.names[*index].name.clone(), "user-bookmarks-symbolic", 2);
        }
    }
    items
}

pub fn follow(ui: &Rc<Ui>, id: &str) {
    let parts: Vec<&str> = id.splitn(4, ':').collect();
    let number = |i: usize| parts.get(i).and_then(|n| n.parse::<usize>().ok());
    match parts[..] {
        ["sheet", _] => {
            if let Some(sheet) = number(1) {
                go(ui, sheet, None);
            }
        }
        ["cell", cell, ..] => {
            if let Some(sheet) = number(2) {
                go(ui, sheet, CellRef::parse(cell));
            }
        }
        ["name", ..] => {
            let Some(page) = ui.page() else { return };
            let place = {
                let doc = page.doc.borrow();
                number(1).and_then(|i| doc.wb().names.get(i)).and_then(|n| names::cells(doc.wb(), n))
            };
            if let Some((sheet, ranges)) = place {
                go(ui, sheet, None);
                page.doc.borrow_mut().select(&ranges, ranges[0].start);
                page.grid.refresh();
                page.grid.show_active();
                ui.update();
            }
        }
        ["chart", ..] => {
            if let Some((chart, sheet)) = number(1).zip(number(2)) {
                go(ui, sheet, None);
                if let Some(page) = ui.page() {
                    page.grid.show_object(ObjRef::new(ObjKind::Chart, chart as u32));
                }
            }
        }
        _ => {}
    }
}

/// El nombre que hay en una fila de Estructura, por su lugar en el libro.
pub fn name_in(id: &str) -> Option<usize> {
    id.strip_prefix("name:")?.split(':').next()?.parse().ok()
}

pub fn go(ui: &Rc<Ui>, sheet: usize, cell: Option<CellRef>) {
    let hidden = ui.page().is_some_and(|p| p.doc.borrow().wb().sheet(sheet).is_some_and(|s| s.visibility != stem::model::sheet::Visibility::Visible));
    if hidden {
        ui.run("sheet.unhide", json!({"sheet": sheet}));
    }
    if ui.run("sheet.activate", json!({"sheet": sheet})).is_none() {
        return;
    }
    if let (Some(cell), Some(page)) = (cell, ui.page()) {
        page.grid.select_cell(cell);
        page.grid.show_active();
    }
}

/// `listed`: ya se sabe qué faltas de ortografía hay.
pub fn kinds(comparing: bool, listed: bool) -> Vec<Kind> {
    let mut kinds = vec![
        super::spelling::kind(listed),
        Kind { name: t!("Comments"), icon: icons::COMMENT, none: (t!("No Comments"), String::new()) },
        Kind { name: t!("Errors"), icon: "dialog-warning-symbolic", none: (t!("No Cells with Errors"), String::new()) },
    ];
    if comparing {
        kinds.push(Kind { name: t!("Differences"), icon: "view-dual-symbolic", none: (t!("No Differences"), String::new()) });
    }
    kinds
}

/// Las correcciones, los comentarios y los errores, en el orden de las hojas y de sus celdas.
pub fn findings(page: &Page, doc: &Document) -> Vec<Finding> {
    let wb = doc.wb();
    let sheets: Vec<String> = wb.sheets.iter().map(|s| s.name.clone()).collect();
    let (mut list, words) = page.spelling.findings(&sheets);
    let (mut errors, mut more) = (0, 0);
    for (i, sheet) in wb.sheets.iter().enumerate() {
        let place = |c: CellRef| format!("{}, {}", sheet.name, c.a1());
        list.extend(sheet.comments.iter().map(|(cell, comment)| (i, *cell, finding(i, *cell, comment, place(*cell)))));
        let mut wrong: Vec<_> = sheet.cells.iter().filter_map(|(c, cell)| Some((c, cell.value.as_error()?))).collect();
        wrong.sort_by_key(|(c, _)| (c.row, c.col));
        for (cell, error) in wrong {
            if errors == LIMIT {
                more += 1;
                continue;
            }
            let title = stem::local::value(&Value::Error(error)).map_or_else(|| error.as_str().to_string(), Into::into);
            errors += 1;
            list.push((i, cell, Finding { id: format!("error:{}:{i}", cell.a1()), kind: ERRORS, title, text: explain(error), detail: place(cell), ..Default::default() }));
        }
    }
    list.sort_by_key(|(sheet, cell, f)| (*sheet, cell.row, cell.col, f.kind));
    let mut list: Vec<Finding> = list.into_iter().map(|(.., f)| f).collect();
    if words > 0 {
        list.push(Finding { id: "more-words".into(), kind: CORRECTIONS, title: t!("{n} more words", n = words), text: t!("They will appear here as you review the others."), ..Default::default() });
    }
    if more > 0 {
        list.push(Finding { id: "more".into(), kind: ERRORS, title: t!("{n} more errors", n = more), text: t!("They will appear here as you fix the others."), ..Default::default() });
    }
    list
}

pub struct Differences {
    pub name: String,
    /// Cómo se ha comparado y qué falta en la lista.
    pub note: String,
    pub list: Vec<Finding>,
}

/// En qué se distingue el libro de la versión con la que se compara, si se compara con alguna.
/// `problems` dice por qué no se han podido recuperar algunas.
pub fn differences(doc: &mut Document, problems: &HashMap<String, String>) -> Option<Differences> {
    doc.state().compare.as_ref()?;
    let found = doc.run("review.revisions", json!({})).ok()?;
    let changes = found["changes"].as_array()?;
    let list: Vec<_> = changes
        .iter()
        .take(LIMIT)
        .map(|change| {
            let mut finding = difference(doc, change);
            finding.problem = problems.get(&finding.id).cloned().unwrap_or_default();
            finding
        })
        .collect();
    let mut note = Vec::new();
    if changes.len() > LIMIT || found["truncated"] == true {
        note.push(t!("There are more differences: they will appear here as you review these."));
    }
    if found["byPosition"] == true {
        note.push(t!("Each cell is compared with the one in the same place. If you have inserted rows or columns, there will be more differences."));
    }
    let left_out: Vec<String> = found["notCompared"].as_array().into_iter().flatten().filter_map(|part| left_out(part.as_str()?)).collect();
    if !left_out.is_empty() {
        note.push(t!("Not compared: {parts}.", parts = left_out.join(", ")));
    }
    Some(Differences { name: found["name"].as_str()?.to_string(), note: note.join("\n"), list })
}

/// Lo que el motor no compara, con su nombre.
fn left_out(part: &str) -> Option<String> {
    Some(match part {
        "formats" => t!("formats"),
        "comments" => t!("comments"),
        "charts" => t!("charts"),
        "pivotTables" => t!("pivot tables"),
        "sizes" => t!("row and column sizes"),
        "names" => t!("names"),
        _ => return None,
    })
}

/// Una diferencia, para volver a encontrarla aunque la lista haya cambiado.
fn difference_id(change: &Json) -> String {
    ["kind", "what", "range", "name"].iter().fold("difference".into(), |id, key| format!("{id}:{}", change[key].as_str().unwrap_or_default()))
}

fn difference(doc: &Document, change: &Json) -> Finding {
    let name = change["name"].as_str().unwrap_or_default();
    let range = change["range"].as_str().unwrap_or_default();
    let index = change["sheet"].as_u64().unwrap_or_default() as usize;
    let content = |side: &str| {
        let side = &change[side];
        let text = match side["formula"].as_str() {
            Some(formula) => stem::formula_text::display(formula, Document::locale(), doc.wb(), index),
            None => stem::local::shown(side["text"].as_str().unwrap_or_default()).to_string(),
        };
        let short: String = text.chars().take(SHORT).collect();
        let short = if short.len() < text.len() { short + "…" } else { short };
        // Un texto va entre comillas; una cantidad, sin separarse de su moneda.
        if short.starts_with(char::is_alphabetic) { t!("“{text}”", text = short) } else { short.replace(' ', "\u{a0}") }
    };
    let (before, now) = (content("before"), content("now"));
    let (title, back) = match change["onlyIn"].as_str() {
        Some("book") => (t!("Added"), t!("Remove")),
        Some(_) => (t!("Removed"), t!("Restore")),
        None => (t!("Changed"), t!("Restore")),
    };
    let what = change["what"].as_str();
    let lines = matches!(what, Some("rows" | "columns"));
    let several = range.split_once(':').is_some_and(|(first, last)| first != last);
    let text = match (what, change["onlyIn"].as_str()) {
        (Some("rows"), Some("book")) if several => t!("The rows were not in the other version"),
        (Some("rows"), Some("book")) => t!("The row was not in the other version"),
        (Some("rows"), _) if several => t!("The rows were in the other version"),
        (Some("rows"), _) => t!("The row was in the other version"),
        (Some("columns"), Some("book")) if several => t!("The columns were not in the other version"),
        (Some("columns"), Some("book")) => t!("The column was not in the other version"),
        (Some("columns"), _) if several => t!("The columns were in the other version"),
        (Some("columns"), _) => t!("The column was in the other version"),
        (Some("sheet"), Some("book")) => t!("The sheet was not in the other version"),
        (Some("sheet"), _) => t!("The sheet was in the other version"),
        (Some("cells"), Some("book")) => t!("It was empty and now it is {now}", now = now),
        (Some("cells"), Some(_)) => t!("It was {before} and now it is empty", before = before),
        (Some("cells"), None) if before == now => t!("It looks the same, but its value is different"),
        (Some("cells"), None) => t!("It was {before} and now it is {now}", before = before, now = now),
        _ => String::new(),
    };
    // De varias celdas juntas se cuenta la primera, y de una fila, lo primero que tiene.
    let content = if before.is_empty() { &now } else { &before };
    let text = match range.split_once(':') {
        _ if lines && content.is_empty() => text,
        _ if lines => format!("{text}: {content}{}", if several { "…" } else { "" }),
        Some((first, _)) if !text.is_empty() => format!("{first}: {text}"),
        _ => text,
    };
    Finding {
        id: difference_id(change),
        kind: DIFFERENCES,
        title,
        text,
        detail: match range.split_once(':') {
            _ if range.is_empty() => name.to_string(),
            Some((line, _)) if lines && !several => format!("{name}, {line}"),
            _ => format!("{name}, {range}"),
        },
        actions: vec![("accept", back), ("reject", t!("Keep"))],
        ..Default::default()
    }
}

/// Lo que se ha pulsado en una diferencia. `what` vacío es ir hasta ella.
fn act_on_difference(ui: &Rc<Ui>, id: &str, what: &str) {
    let Some(page) = ui.page() else { return };
    let list = page.doc.borrow_mut().run("review.revisions", json!({})).unwrap_or_default();
    let Some((index, change)) = list["changes"].as_array().and_then(|all| all.iter().enumerate().find(|(_, change)| difference_id(change) == id)) else { return };
    // Una hoja que falta no está en ningún sitio.
    if change["what"] != "sheet" || change["onlyIn"] == "book" {
        // De unas filas o columnas, la primera celda: «9:10» es A9 y «B:B», B1.
        let cell = change["range"].as_str().and_then(|r| Some(RangeRef::parse(r)?.start));
        go(ui, change["sheet"].as_u64().unwrap_or_default() as usize, cell);
    }
    match what {
        // Si no se puede, la tarjeta dice por qué.
        "accept" => match ui.try_run("review.accept", json!({"index": index})) {
            Ok(_) => drop(page.problems.borrow_mut().remove(id)),
            Err(e) => drop(page.problems.borrow_mut().insert(id.to_string(), e)),
        },
        "reject" => drop(ui.run("review.reject", json!({"index": index}))),
        _ => return,
    }
    ui.fill_sidebar();
}

/// Recupera todo lo que se pueda en un solo paso, y apunta por qué se queda lo demás.
fn restore_all(ui: &Rc<Ui>) {
    let Some(page) = ui.page().filter(|p| p.grid.commit(false)) else { return };
    let mut problems = HashMap::new();
    let result = (|| {
        let mut doc = page.doc.borrow_mut();
        let group = doc.session.group_begin("Accept").map_err(|e| e.to_string())?;
        let done = doc.run("review.accept", json!({"all": true}));
        let list = doc.run("review.revisions", json!({})).unwrap_or_default();
        for (index, change) in list["changes"].as_array().into_iter().flatten().enumerate().take(LIMIT) {
            // Sola tampoco se puede: así se sabe el motivo.
            if let Err(e) = doc.run("review.accept", json!({"index": index})) {
                problems.insert(difference_id(change), e);
            } else {
                break;
            }
        }
        doc.session.group_end(group).map_err(|e| e.to_string())?;
        done
    })();
    page.problems.replace(problems);
    ui.finish(&page, result);
    ui.fill_sidebar();
}

/// La tarjeta del comentario o la nota de una celda.
pub fn comment_id(cell: CellRef, sheet: usize) -> String {
    format!("comment:{}:{sheet}", cell.a1())
}

fn finding(sheet: usize, cell: CellRef, comment: &Comment, detail: String) -> Finding {
    let date = |i: usize| comment.dates.get(i).and_then(|d| when(d)).unwrap_or_default();
    let author = |name: &str| if name.trim().is_empty() { t!("No Author") } else { name.to_string() };
    let me = super::dialogs::me();
    let mut more = Vec::new();
    if comment.threaded {
        more.push(if comment.resolved { ("reopen", t!("Reopen")) } else { ("resolve", t!("Resolve")) });
    } else {
        more.push(("edit", t!("Edit Note…")));
    }
    more.push(("delete", t!("Delete")));
    Finding {
        id: comment_id(cell, sheet),
        kind: COMMENTS,
        title: if comment.threaded || !comment.author.trim().is_empty() { author(&comment.author) } else { t!("Note") },
        text: comment.text.trim().to_string(),
        detail,
        date: date(0),
        replies: comment.replies.iter().enumerate().map(|(i, (who, text))| Reply { author: author(who), date: date(i + 1), text: text.trim().to_string(), own: *who == me }).collect(),
        resolved: comment.resolved,
        can_reply: comment.threaded,
        own: comment.author == me,
        opens: true,
        more,
        ..Default::default()
    }
}

/// «2026-12-29T13:52:00.00» en la hora de quien mira. El archivo la guarda en UTC.
fn when(iso: &str) -> Option<String> {
    let zone = glib::TimeZone::utc();
    let date = glib::DateTime::from_iso8601(iso, Some(&zone)).ok()?.to_local().ok()?;
    date.format("%x").ok().map(Into::into)
}

fn explain(error: CellError) -> String {
    match error {
        CellError::Div0 => t!("The formula divides by zero or by an empty cell"),
        CellError::Value => t!("The formula uses a value of the wrong type"),
        CellError::Ref => t!("The formula points to a cell that no longer exists"),
        CellError::UnavailableWorkbook => t!("The formula needs another workbook"),
        CellError::Name => t!("The formula uses a name that does not exist"),
        CellError::UnavailableFunction => t!("Stem does not have one of the functions of this formula"),
        CellError::Num => t!("The result is not a valid number"),
        CellError::NA => t!("The value it looks for has not been found"),
        CellError::Null => t!("The ranges of the formula do not cross"),
        CellError::Spill => t!("There is not enough free space for all the results"),
        _ => t!("The formula cannot be calculated"),
    }
}

pub fn act(ui: &Rc<Ui>, act: Act) {
    let place = |id: &str| {
        let mut parts = id.split(':').skip(1);
        Some((CellRef::parse(parts.next()?)?, parts.next()?.parse::<usize>().ok()?))
    };
    match act {
        Act::Go(id) if id.starts_with("difference:") => act_on_difference(ui, &id, ""),
        Act::Do(id, what) if id.starts_with("difference:") => act_on_difference(ui, &id, what),
        Act::Go(id) if id.starts_with("spelling:") => super::spelling::act(ui, &id["spelling:".len()..], ""),
        Act::Do(id, what) if id.starts_with("spelling:") => super::spelling::act(ui, &id["spelling:".len()..], what),
        Act::Go(id) => {
            if let Some((cell, sheet)) = place(&id) {
                go(ui, sheet, Some(cell));
            }
        }
        Act::Reply(id, text) => {
            if let Some((cell, sheet)) = place(&id) {
                go(ui, sheet, Some(cell));
                ui.run("review.replyComment", json!({"cell": cell.a1(), "text": text.trim(), "author": super::dialogs::me()}));
            }
        }
        Act::Do(id, what) => {
            let Some((cell, sheet)) = place(&id) else { return };
            go(ui, sheet, Some(cell));
            let cell = cell.a1();
            match what {
                "edit" => super::dialogs::note(ui),
                "delete" => drop(ui.run("review.deleteComment", json!({"cell": cell}))),
                _ => drop(ui.run("review.resolveComment", json!({"cell": cell, "resolved": what == "resolve"}))),
            }
        }
        Act::All("accept") => restore_all(ui),
        Act::All(_) => {
            ui.run("review.reject", json!({"all": true}));
            ui.fill_sidebar();
        }
        // De empezar un comentario se ocupa el panel, y no hay asistente.
        Act::Comment | Act::New(_) | Act::Ask | Act::Question(_) | Act::Open(_) => {}
        Act::Compare => super::files::compare(ui),
        Act::EndComparison => {
            ui.run("review.endCompare", json!({}));
            ui.fill_sidebar();
        }
    }
}
