//! La ortografía de un libro, en el panel de Revisión. Se comprueba cuando se pide, y desde entonces
//! la lista se pone al día con cada cambio.
use super::{review, ui::Ui};
use gtk::{gio, glib};
use posy_ui::review::{Finding, Kind};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
};
use stem::{
    spelling::{self, Checked, Checker, Misspelling},
    t,
};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum State {
    /// Nadie lo ha pedido en este libro.
    #[default]
    Off,
    Checking,
    Done,
    /// No hay diccionario para el idioma de sus textos.
    Unknown,
}

#[derive(Default)]
pub struct Spelling {
    state: Cell<State>,
    found: RefCell<Checked>,
    /// Lo que se da por bueno mientras el libro esté abierto.
    ignored: RefCell<HashSet<String>>,
    checker: RefCell<Checker>,
    running: Cell<bool>,
    again: Cell<bool>,
}

impl Spelling {
    pub fn state(&self) -> State {
        self.state.get()
    }

    pub fn findings(&self, sheets: &[String], kind: usize) -> Vec<Finding> {
        let found = self.found.borrow();
        let mut list: Vec<_> = found.words.iter().map(|m| finding(m, sheets, kind)).collect();
        if found.more > 0 {
            list.push(Finding { id: "more-words".into(), kind, title: t!("{n} more words", n = found.more), text: t!("They will appear here as you review the others."), ..Default::default() });
        }
        list
    }
}

pub fn kind(state: State) -> Kind {
    let none = match state {
        State::Checking | State::Off => (t!("Checking Spelling…"), String::new()),
        State::Done => (t!("No Spelling Mistakes"), String::new()),
        State::Unknown => (t!("No Dictionary for This Language"), t!("Stem checks Spanish and English, and the languages whose Hunspell dictionary is installed in the system")),
    };
    Kind { name: t!("Spelling"), icon: "tools-check-spelling-symbolic", none }
}

fn finding(m: &Misspelling, sheets: &[String], kind: usize) -> Finding {
    let place = format!("{}, {}", sheets.get(m.sheet).map(String::as_str).unwrap_or_default(), m.cell.a1());
    let mut actions = vec![("ignore", t!("Ignore"))];
    if !m.suggestions.is_empty() {
        actions.insert(0, ("apply", t!("Apply")));
    }
    let others = ["other-1", "other-2", "other-3", "other-4"];
    let mut more: Vec<_> = others.into_iter().zip(m.suggestions.iter().skip(1).map(|s| t!("Change to “{word}”", word = s))).collect();
    more.push(("add", t!("Add to Dictionary")));
    Finding {
        id: format!("spelling:{}", m.word),
        kind,
        title: m.word.clone(),
        text: m.suggestions.first().map(|s| t!("Suggestion: {text}", text = s)).unwrap_or_else(|| t!("No suggestions")),
        detail: if m.cells > 1 { t!("{place} and {n} more", place = place, n = m.cells - 1) } else { place },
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

/// Lo pide el menú del libro, o F7.
pub fn start(ui: &Rc<Ui>) {
    let Some(page) = ui.page().filter(|p| p.grid.commit(false)) else { return };
    page.spelling.state.set(State::Checking);
    ui.show_review();
    check(ui);
}

/// Comprueba aparte el libro que se ve, si alguien lo ha pedido en él.
pub fn check(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let spelling = &page.spelling;
    if spelling.state.get() == State::Off {
        return;
    }
    if spelling.running.replace(true) {
        return spelling.again.set(true);
    }
    let wb = page.doc.borrow().wb().clone();
    let mut ignored = spelling.ignored.borrow().clone();
    let mut checker = spelling.checker.take();
    let weak = Rc::downgrade(ui);
    glib::spawn_future_local(async move {
        let done = gio::spawn_blocking(move || {
            ignored.extend(added());
            let found = checker.check(&wb, &ignored);
            (checker, found)
        })
        .await;
        let spelling = &page.spelling;
        spelling.running.set(false);
        let Ok((checker, found)) = done else { return };
        spelling.checker.replace(checker);
        let again = spelling.again.replace(false);
        if !again {
            spelling.state.set(if found.unknown { State::Unknown } else { State::Done });
            spelling.found.replace(found);
        }
        // Mientras tanto se puede haber cambiado de libro: al volver a él se comprueba otra vez.
        let Some(ui) = weak.upgrade().filter(|ui| ui.page().is_some_and(|p| Rc::ptr_eq(&p, &page))) else { return };
        if again { check(&ui) } else { ui.list_review() }
    });
}

/// Lo que se ha pulsado en una palabra. `what` vacío es ir hasta ella.
pub fn act(ui: &Rc<Ui>, word: &str, what: &str) {
    let Some(page) = ui.page().filter(|p| p.grid.commit(false)) else { return };
    let Some(m) = page.spelling.found.borrow().words.iter().find(|m| m.word == word).cloned() else { return };
    let choice = match what {
        "apply" => Some(0),
        other => other.strip_prefix("other-").and_then(|n| n.parse::<usize>().ok()),
    };
    match what {
        "ignore" => drop(page.spelling.ignored.borrow_mut().insert(m.word.clone())),
        "add" => {
            if let Err(e) = add(&m.word) {
                return ui.toast(&e.to_string());
            }
        }
        _ => review::go(ui, m.sheet, Some(m.cell)),
    }
    if let Some(with) = choice.and_then(|n| m.suggestions.get(n)) {
        let (left, reason) = spelling::replace(&mut page.doc.borrow_mut(), &m.word, with);
        ui.refresh(&page);
        if let Some(reason) = reason {
            return if m.cells == 1 { ui.toast(&reason) } else { ui.toast(&t!("{n} cells were not changed: {reason}", n = left, reason = reason)) };
        }
    } else if what.is_empty() {
        return;
    }
    page.spelling.found.borrow_mut().words.retain(|m| m.word != word);
    ui.list_review();
    check(ui);
}
