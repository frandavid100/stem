//! La ortografía de un libro, como en Leaf: se revisa aparte mientras se escribe, las faltas salen
//! subrayadas y están en el panel de Revisión, y el menú de una celda propone qué poner.
use super::{recent, review, ui::{self, Page, Ui, run_item}};
use adw::prelude::*;
use gtk::{gio, glib};
use posy_ui::{View, review::{Finding, Kind}};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
};
use stem::{
    core::CellRef,
    spelling::{self, Checked, Checker, Misspelling},
    t,
};

thread_local! {
    /// Si se revisa mientras se escribe. Vale para todos los libros.
    static LIVE: Cell<bool> = const { Cell::new(true) };
}

#[derive(Default)]
pub struct Spelling {
    found: RefCell<Rc<Checked>>,
    /// Ya se ha revisado alguna vez, con las sugerencias que enseña el panel.
    listed: Cell<bool>,
    /// Lo que se da por bueno mientras el libro esté abierto.
    ignored: RefCell<HashSet<String>>,
    checker: RefCell<Checker>,
    running: Cell<bool>,
    again: Cell<bool>,
}

impl Spelling {
    /// Si se está revisando ahora el libro: mientras, tiene su propia referencia a él.
    pub fn is_reading(&self) -> bool {
        self.running.get()
    }

    /// Si el panel puede decir ya qué hay.
    pub fn is_listed(&self) -> bool {
        self.listed.get()
    }

    /// Una tarjeta por palabra, con el sitio en el que sale por primera vez, y cuántas no caben.
    pub fn findings(&self, sheets: &[String]) -> (Vec<(usize, CellRef, Finding)>, usize) {
        if !self.listed.get() {
            return Default::default();
        }
        let found = self.found.borrow();
        (found.words.iter().map(|m| (m.sheet, m.cell, finding(m, sheets))).collect(), found.more)
    }
}

pub fn kind(listed: bool) -> Kind {
    let none = if listed { (t!("No Corrections"), t!("Spelling mistakes appear here, in the languages that Stem can check")) } else { (t!("Checking…"), String::new()) };
    Kind { name: t!("Corrections"), icon: "tools-check-spelling-symbolic", none }
}

/// Las palabras que caben en el menú de una tarjeta o de una celda.
const OTHERS: [&str; 5] = ["word-0", "word-1", "word-2", "word-3", "word-4"];

fn finding(m: &Misspelling, sheets: &[String]) -> Finding {
    let place = format!("{}, {}", sheets.get(m.sheet).map(String::as_str).unwrap_or_default(), m.cell.a1());
    let place = if m.cells > 1 { t!("{place} and {n} more", place = place, n = m.cells - 1) } else { place };
    let mut actions = vec![("ignore", t!("Ignore"))];
    if !m.suggestions.is_empty() {
        actions.insert(0, (OTHERS[0], t!("Apply")));
    }
    let mut more: Vec<_> = OTHERS.into_iter().zip(m.suggestions.iter().cloned()).collect();
    more.push(("add", t!("Add to Dictionary")));
    Finding {
        id: format!("spelling:{}", m.word),
        kind: review::CORRECTIONS,
        title: m.word.clone(),
        text: t!("Possible spelling mistake"),
        detail: m.suggestions.first().map(|s| t!("Suggestion: {text}", text = s) + "\n").unwrap_or_default() + &place,
        actions,
        more,
        ..Default::default()
    }
}

/// Las palabras que se han añadido, una por línea.
fn own_words() -> PathBuf {
    glib::user_config_dir().join("stem").join("dictionary.txt")
}

fn added() -> HashSet<String> {
    let words = std::fs::read_to_string(own_words()).unwrap_or_default();
    words.lines().map(str::trim).filter(|w| !w.is_empty()).map(Into::into).collect()
}

fn add(word: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = own_words();
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    writeln!(std::fs::OpenOptions::new().create(true).append(true).open(path)?, "{word}")
}

/// F7: el panel de Revisión, con las correcciones a la vista.
pub fn show(ui: &Rc<Ui>) {
    if ui.page().is_some_and(|p| p.grid.commit(false)) {
        ui.show_review(review::CORRECTIONS);
    }
}

/// La opción del menú del libro.
pub fn action() -> gio::SimpleAction {
    let on = recent::setting("spelling") != "off";
    LIVE.set(on);
    let action = gio::SimpleAction::new_stateful("spelling", None, &on.to_variant());
    action.connect_change_state(|action, on| {
        let Some(on) = on.and_then(|on| on.get::<bool>()) else { return };
        action.set_state(&on.to_variant());
        recent::set("spelling", if on { "on" } else { "off" });
        LIVE.set(on);
        ui::windows().iter().for_each(check);
    });
    action
}

/// Subraya lo que se ha encontrado, si se revisa mientras se escribe.
fn underline(page: &Page) {
    page.grid.underline(LIVE.get().then(|| page.spelling.found.borrow().clone()));
}

/// Revisa aparte el libro que se ve, si se revisa mientras se escribe o se está viendo el panel.
pub fn check(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let spelling = &page.spelling;
    let listing = ui.is_showing(View::Review);
    if !LIVE.get() {
        underline(&page);
        if !listing {
            return;
        }
    }
    if spelling.running.replace(true) {
        return spelling.again.set(true);
    }
    let Ok(wb) = page.doc.try_borrow().map(|d| d.wb().clone()) else { return spelling.running.set(false) };
    let mut ignored = spelling.ignored.borrow().clone();
    let mut checker = spelling.checker.take();
    let weak = Rc::downgrade(ui);
    glib::spawn_future_local(async move {
        let done = gio::spawn_blocking(move || {
            ignored.extend(added());
            let found = checker.check(&wb, &ignored, listing);
            (checker, found)
        })
        .await;
        let spelling = &page.spelling;
        spelling.running.set(false);
        let Ok((checker, found)) = done else { return };
        let opened = checker.has_read();
        spelling.checker.replace(checker);
        if opened {
            ui::release_memory_soon();
        }
        let again = spelling.again.replace(false);
        spelling.found.replace(Rc::new(found));
        spelling.listed.set(listing);
        underline(&page);
        // Mientras tanto se puede haber cambiado de libro: al volver a él se revisa otra vez.
        let Some(ui) = weak.upgrade().filter(|ui| ui.page().is_some_and(|p| Rc::ptr_eq(&p, &page))) else { return };
        ui.list_review();
        if again {
            check(&ui);
        }
    });
}

/// Lo que se ha pulsado en la tarjeta de una palabra. `what` vacío es ir hasta ella.
pub fn act(ui: &Rc<Ui>, word: &str, what: &str) {
    let Some(page) = ui.page().filter(|p| p.grid.commit(false)) else { return };
    let Some(m) = page.spelling.found.borrow().words.iter().find(|m| m.word == word).cloned() else { return };
    if matches!(what, "ignore" | "add") {
        return accept(ui, word, what == "add");
    }
    review::go(ui, m.sheet, Some(m.cell));
    if let Some(with) = OTHERS.iter().position(|o| *o == what).and_then(|n| m.suggestions.get(n)) {
        change(ui, &page, word, with, None);
    }
}

/// Da una palabra por buena: en este libro, o en todos.
fn accept(ui: &Rc<Ui>, word: &str, always: bool) {
    let Some(page) = ui.page() else { return };
    if !always {
        page.spelling.ignored.borrow_mut().insert(word.to_string());
    } else if let Err(e) = add(word) {
        return ui.toast(&e.to_string());
    }
    forget(ui, &page, word);
}

fn change(ui: &Rc<Ui>, page: &Page, word: &str, with: &str, only: Option<(usize, CellRef)>) {
    let (left, reason) = spelling::replace(&mut page.doc.borrow_mut(), word, with, only);
    ui.refresh(page);
    match reason {
        Some(reason) if left == 1 => ui.toast(&reason),
        Some(reason) => ui.toast(&t!("{n} cells were not changed: {reason}", n = left, reason = reason)),
        None if only.is_none() => forget(ui, page, word),
        None => check(ui),
    }
}

/// Quita una palabra de la lista en el acto, sin esperar a revisar el libro otra vez.
fn forget(ui: &Rc<Ui>, page: &Page, word: &str) {
    let mut found = Checked::clone(&page.spelling.found.borrow());
    found.words.retain(|m| m.word != word);
    found.wrong.iter_mut().for_each(|w| drop(w.remove(word)));
    page.spelling.found.replace(Rc::new(found));
    underline(page);
    ui.list_review();
    check(ui);
}

/// Lo primero del menú de una celda con una falta, como en Leaf: qué poner, ignorarla o añadirla.
pub fn cell_menu(page: &Page, x: f64, y: f64) -> Option<gio::Menu> {
    let found = LIVE.get().then(|| page.spelling.found.borrow().clone())?;
    let (sheet, cell, words) = {
        let doc = page.doc.borrow();
        let (sheet, cell) = (doc.sheet_index(), doc.selection().active);
        (sheet, cell, spelling::mistakes_in(doc.wb(), &found, sheet, cell))
    };
    // La que está debajo del ratón, si hay varias.
    let pointed = page.grid.underlined_at(x, y);
    let word = pointed.as_ref().filter(|w| words.contains(w)).or(words.first())?;
    let menu = gio::Menu::new();
    // Mientras se revisa, las sugerencias están ocupadas: esta vez se buscan de nuevo.
    let suggestions = page.spelling.checker.borrow_mut().suggest(&found, sheet, word);
    for with in suggestions {
        menu.append_item(&run_item(with.clone(), "correct", word, serde_json::json!({"with": with, "cell": cell.a1()})));
    }
    menu.append_item(&run_item(t!("Ignore All"), "correct", word, serde_json::json!({})));
    menu.append_item(&run_item(t!("Add to Dictionary"), "correct", word, serde_json::json!({"add": true})));
    Some(menu)
}

/// Lo que se ha elegido en ese menú.
pub fn correct(ui: &Rc<Ui>, word: &str, params: &serde_json::Value) {
    let Some(page) = ui.page() else { return };
    match (params["with"].as_str(), params["cell"].as_str().and_then(CellRef::parse)) {
        (Some(with), Some(cell)) => {
            let sheet = page.doc.borrow().sheet_index();
            change(ui, &page, word, with, Some((sheet, cell)));
        }
        _ => accept(ui, word, params["add"] == true),
    }
}
