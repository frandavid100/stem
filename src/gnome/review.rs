//! Lo que el panel enseña de un libro en Estructura y en Revisión.
use super::ui::Ui;
use gtk::glib;
use posy_ui::{
    icons,
    outline::Item,
    review::{Act, Finding, Kind, Reply},
};
use serde_json::{Value as Json, json};
use std::rc::Rc;
use stem::{
    core::{CellError, CellRef, Value},
    document::Document,
    model::{Comment, ObjKind, ObjRef},
    t,
};

/// Más tarjetas no ayudan, y GTK tarda en ponerlas todas.
const LIMIT: usize = 200;
/// Letras de una celda que se enseñan en una diferencia.
const SHORT: usize = 120;
/// El tipo que solo está mientras se compara.
pub const DIFFERENCES: usize = 2;
const CHART: &str = "stem-chart-symbolic";

pub fn outline_kinds() -> [String; 3] {
    [t!("Tables"), t!("Charts"), t!("Names")]
}

/// Las hojas, con sus tablas, sus gráficos y los nombres que llevan a alguna de sus celdas.
pub fn outline(doc: &Document) -> Vec<Item> {
    let wb = doc.wb();
    let mut items = Vec::new();
    for (i, sheet) in wb.sheets.iter().enumerate() {
        items.push(Item { id: format!("sheet:{i}"), label: sheet.name.clone(), icon: None, level: 0, kind: None });
        let mut add = |id: String, label: String, icon, kind| items.push(Item { id: format!("{id}:{i}:{label}"), label, icon: Some(icon), level: 1, kind: Some(kind) });
        sheet.tables.iter().for_each(|t| add(format!("cell:{}", t.range.start.a1()), t.name.clone(), icons::TABLE, 0));
        for chart in &sheet.charts {
            let title = chart.title.as_ref().map(|t| t.replace('\n', " ")).filter(|t| !t.trim().is_empty());
            add(format!("chart:{}", chart.id), title.unwrap_or_else(|| t!("Chart")), CHART, 1);
        }
        let quoted = format!("'{}'!", sheet.name.replace('\'', "''"));
        let plain = format!("{}!", sheet.name);
        for name in wb.names.iter().filter(|n| !n.hidden && !n.name.starts_with("_xlnm")) {
            let place = name.formula.strip_prefix(&quoted).or_else(|| name.formula.strip_prefix(&plain));
            let cell = place.and_then(|p| CellRef::parse(p.replace('$', "").split([':', ',']).next()?));
            if let Some(cell) = cell {
                add(format!("cell:{}", cell.a1()), name.name.clone(), "user-bookmarks-symbolic", 2);
            }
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

fn go(ui: &Rc<Ui>, sheet: usize, cell: Option<CellRef>) {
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

pub fn kinds(comparing: bool) -> Vec<Kind> {
    let mut kinds = vec![
        Kind { name: t!("Comments"), icon: icons::COMMENT, none: (t!("No Comments"), t!("Notes are added from the ⋮ menu of the bottom bar")) },
        Kind { name: t!("Errors"), icon: "dialog-warning-symbolic", none: (t!("No Cells with Errors"), String::new()) },
    ];
    if comparing {
        kinds.push(Kind { name: t!("Differences"), icon: "view-dual-symbolic", none: (t!("No Differences"), t!("Formats, comments, charts and column sizes are not compared")) });
    }
    kinds
}

/// Primero los comentarios y después los errores, en el orden de las hojas.
pub fn findings(doc: &Document) -> Vec<Finding> {
    let wb = doc.wb();
    let (mut list, mut errors, mut more) = (Vec::new(), Vec::new(), 0);
    for (i, sheet) in wb.sheets.iter().enumerate() {
        let place = |c: CellRef| format!("{}, {}", sheet.name, c.a1());
        let mut notes: Vec<_> = sheet.comments.iter().collect();
        notes.sort_by_key(|(c, _)| (c.row, c.col));
        for (cell, comment) in notes {
            list.push(finding(i, *cell, comment, place(*cell)));
        }
        let mut wrong: Vec<_> = sheet.cells.iter().filter_map(|(c, cell)| Some((c, cell.value.as_error()?))).collect();
        wrong.sort_by_key(|(c, _)| (c.row, c.col));
        for (cell, error) in wrong {
            if errors.len() == LIMIT {
                more += 1;
                continue;
            }
            let title = stem::local::value(&Value::Error(error)).map_or_else(|| error.as_str().to_string(), Into::into);
            errors.push(Finding { id: format!("error:{}:{i}", cell.a1()), kind: 1, title, text: explain(error), detail: place(cell), ..Default::default() });
        }
    }
    if more > 0 {
        errors.push(Finding { id: "more".into(), kind: 1, title: t!("{n} more errors", n = more), text: t!("They will appear here as you fix the others."), ..Default::default() });
    }
    list.append(&mut errors);
    list
}

pub struct Differences {
    pub name: String,
    pub by_position: bool,
    pub list: Vec<Finding>,
}

/// En qué se distingue el libro de la versión con la que se compara, si se compara con alguna.
pub fn differences(doc: &mut Document) -> Option<Differences> {
    doc.state().compare.as_ref()?;
    let found = doc.run("review.revisions", json!({})).ok()?;
    let changes = found["changes"].as_array()?;
    let mut list: Vec<_> = changes.iter().take(LIMIT).map(|change| difference(doc, change)).collect();
    if changes.len() > LIMIT || found["truncated"] == true {
        list.push(Finding { id: "more-differences".into(), kind: DIFFERENCES, title: t!("There Are More Differences"), text: t!("They will appear here as you review the others."), ..Default::default() });
    }
    Some(Differences { name: found["name"].as_str()?.to_string(), by_position: found["byPosition"] == true, list })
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
    let text = match (change["what"].as_str(), change["onlyIn"].as_str()) {
        (Some("sheet"), Some("book")) => t!("The sheet was not in the other version"),
        (Some("sheet"), _) => t!("The sheet was in the other version"),
        (Some("cells"), Some("book")) => t!("It was empty and now it is {now}", now = now),
        (Some("cells"), Some(_)) => t!("It was {before} and now it is empty", before = before),
        (Some("cells"), None) if before == now => t!("It looks the same, but its value is different"),
        (Some("cells"), None) => t!("It was {before} and now it is {now}", before = before, now = now),
        _ => String::new(),
    };
    // De varias celdas juntas se cuenta la primera.
    let text = match range.split_once(':') {
        Some((first, _)) if !text.is_empty() => format!("{first}: {text}"),
        _ => text,
    };
    Finding {
        id: difference_id(change),
        kind: DIFFERENCES,
        title,
        text,
        detail: if range.is_empty() { name.to_string() } else { format!("{name}, {range}") },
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
        let cell = change["range"].as_str().and_then(|r| CellRef::parse(r.split(':').next()?));
        go(ui, change["sheet"].as_u64().unwrap_or_default() as usize, cell);
    }
    match what {
        "accept" => drop(ui.run("review.accept", json!({"index": index}))),
        "reject" => drop(ui.run("review.reject", json!({"index": index}))),
        _ => return,
    }
    ui.fill_sidebar();
}

fn finding(sheet: usize, cell: CellRef, comment: &Comment, detail: String) -> Finding {
    let date = |i: usize| comment.dates.get(i).and_then(|d| when(d)).unwrap_or_default();
    let author = |name: &str| if name.trim().is_empty() { t!("No Author") } else { name.to_string() };
    let mut more = Vec::new();
    if comment.threaded {
        more.push(if comment.resolved { ("reopen", t!("Reopen")) } else { ("resolve", t!("Resolve")) });
    } else {
        more.push(("edit", t!("Edit Note…")));
    }
    more.push(("delete", t!("Delete")));
    Finding {
        id: format!("comment:{}:{sheet}", cell.a1()),
        title: if comment.threaded || !comment.author.trim().is_empty() { author(&comment.author) } else { t!("Note") },
        text: comment.text.trim().to_string(),
        detail,
        date: date(0),
        replies: comment.replies.iter().enumerate().map(|(i, (who, text))| Reply { author: author(who), date: date(i + 1), text: text.trim().to_string() }).collect(),
        resolved: comment.resolved,
        can_reply: comment.threaded,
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
        Act::Compare => super::files::compare(ui),
        Act::EndComparison => {
            ui.run("review.endCompare", json!({}));
            ui.fill_sidebar();
        }
    }
}
