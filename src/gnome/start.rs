//! Inicio, en el panel de un libro sin tocar: lo que se puede recuperar, las plantillas y el historial. También
//! las copias de los libros con cambios, que se ponen al día cada poco.
use super::{
    files,
    grid::Grid,
    ui::{Page, Ui, windows},
};
use gtk::{gio, glib, prelude::*};
use posy_ui::{
    dialogs,
    start::{self, Card, Choice, Kind},
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Weak},
    time::{Duration, Instant},
};
use stem::{
    document::{Document, OpenError},
    model::Workbook,
    recovery::{self, Copy, Record},
    t,
};

const EVERY: Duration = Duration::from_secs(2);
/// Lo que tarda en escribirse la copia de un libro que ya ocupa mucha memoria.
const LONG: Duration = Duration::from_millis(100);
pub const PREVIEW: (f64, f64) = (168.0, 105.0);
/// Una copia más grande tarda demasiado para enseñar solo una miniatura.
const PREVIEW_LIMIT: u64 = 8 << 20;
const TEMPLATES: [&str; 9] = ["xltx", "xltm", "xlt", "xlsx", "xlsm", "xls", "xlsb", "ods", "ots"];

/// La copia de recuperación de una pestaña.
#[derive(Default)]
pub struct Backup {
    copy: RefCell<Option<Arc<Copy>>>,
    /// El estado del libro que ya está copiado.
    copied: RefCell<Weak<Workbook>>,
    writing: Cell<bool>,
    /// Un libro que tarda en guardarse se copia menos a menudo.
    next: Cell<Option<Instant>>,
}

impl Backup {
    pub fn new(copy: Option<Copy>) -> Backup {
        Backup { copy: RefCell::new(copy.map(Arc::new)), ..Default::default() }
    }

    /// Lo que hay ahora en el libro ya está copiado.
    pub fn has(&self, wb: &Arc<Workbook>) -> bool {
        !self.writing.get() && self.copy.borrow().is_some() && self.copied.borrow().as_ptr() == Arc::as_ptr(wb)
    }

    /// El libro ya no tiene nada que recuperar.
    pub fn discard(&self) {
        if let Some(copy) = self.copy.take() {
            copy.discard();
        }
        self.copied.replace(Weak::new());
    }
}

/// Se llama una vez, al arrancar.
pub fn watch() {
    gtk::RecentManager::default().connect_changed(|_| show_recent());
    glib::timeout_add_local(EVERY, || {
        for ui in windows() {
            let pages = ui.pages.borrow().clone();
            pages.iter().for_each(|page| back_up(&ui, page));
        }
        glib::ControlFlow::Continue
    });
}

fn back_up(ui: &Rc<Ui>, page: &Rc<Page>) {
    let Ok(doc) = page.doc.try_borrow() else { return };
    let backup = &page.backup;
    if !doc.is_dirty() {
        return backup.discard();
    }
    let wb = doc.wb().clone();
    if backup.writing.get() || backup.next.get().is_some_and(|t| t > Instant::now()) || backup.copied.borrow().as_ptr() == Arc::as_ptr(&wb) {
        return;
    }
    let existing = backup.copy.borrow().clone();
    let copy = match existing {
        Some(copy) => copy,
        None => match Copy::new(&recovery::root()) {
            Ok(copy) => backup.copy.borrow_mut().insert(Arc::new(copy)).clone(),
            Err(e) => return failed(ui, &e.to_string()),
        },
    };
    let (name, origin) = (doc.title().to_string(), doc.path.clone().or(doc.origin.clone()));
    let (password, cut) = (doc.password().cloned(), doc.cut.clone());
    backup.writing.set(true);
    let (state, file) = (Arc::downgrade(&wb), doc.to_write());
    let (ui, page) = (Rc::downgrade(ui), page.clone());
    glib::spawn_future_local(async move {
        let start = Instant::now();
        let result = gio::spawn_blocking(move || copy.write(&file, &name, origin.as_deref(), password.as_ref(), &cut)).await;
        page.backup.writing.set(false);
        page.backup.next.set(Some(Instant::now() + start.elapsed() * 5));
        page.backup.copied.replace(state);
        // Escribir un libro grande ocupa bastante un momento, y glibc se lo queda.
        if start.elapsed() > LONG {
            stem::memory::release_unused();
        }
        let error = match result {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(_) => "panic".into(),
        };
        if let Some(ui) = ui.upgrade() {
            failed(&ui, &error);
        }
    });
}

/// Se avisa una vez: repetirlo cada dos segundos no ayudaría a nadie.
fn failed(ui: &Ui, error: &str) {
    thread_local!(static SAID: Cell<bool> = const { Cell::new(false) });
    eprintln!("recovery: {error}");
    if !SAID.replace(true) {
        ui.toast(&t!("Recovery copies could not be saved. Save your work often."));
    }
}

/// El historial. No abre ningún archivo.
fn show_recent() {
    windows().iter().filter_map(|ui| ui.sidebar.get()).for_each(|s| s.panel.start.show_recent(super::recent::NAME));
}

/// Lo que se enseña en Inicio, el mismo en todas las ventanas.
pub fn refresh() {
    show_recent();
    glib::spawn_future_local(async {
        let folder = start::templates_folder();
        let found = gio::spawn_blocking(move || (recovery::list(&recovery::root()), folder.map(|f| start::templates(&f, &TEMPLATES)).unwrap_or_default())).await;
        let Ok((records, templates)) = found else { return };
        let mut lost: Vec<Card> = Vec::new();
        for record in &records {
            let time = glib::DateTime::from_unix_local(record.saved_at).and_then(|d| d.format("%x %H:%M"));
            lost.push(Card { id: record.id.clone(), name: record.name.clone(), detail: time.ok().map(Into::into) });
        }
        let ready: Vec<Card> = templates
            .iter()
            .map(|path| Card { id: path.to_string_lossy().into_owned(), name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), detail: None })
            .collect();
        for ui in windows() {
            let Some(sidebar) = ui.sidebar.get() else { continue };
            sidebar.panel.start.set(Kind::Recovery, lost.clone());
            sidebar.panel.start.set(Kind::Template, ready.clone());
            offer(&ui, !lost.is_empty());
        }
        for record in records {
            let id = record.id.clone();
            if record.locked {
                windows().iter().filter_map(|ui| ui.sidebar.get()).for_each(|s| s.panel.start.set_locked(Kind::Recovery, &id));
                continue;
            }
            preview(Kind::Recovery, id, move || load(&record)).await;
        }
        for path in templates {
            let id = path.to_string_lossy().into_owned();
            preview(Kind::Template, id, move || small(&path).then(|| Document::from_template(&path, String::new()).ok()).flatten()).await;
        }
    });
}

fn small(path: &Path) -> bool {
    path.metadata().is_ok_and(|m| m.len() < PREVIEW_LIMIT)
}

fn load(record: &Record) -> Option<Document> {
    small(record.file()).then(|| recovery::preview(record)).flatten()
}

async fn preview(kind: Kind, id: String, open: impl FnOnce() -> Option<Document> + Send + 'static) {
    let Ok(Some(doc)) = gio::spawn_blocking(open).await else { return };
    let index = doc.sheet_index();
    let grid = Grid::default();
    grid.set_document(Rc::new(RefCell::new(doc)));
    if let Some(image) = grid.thumbnail(index, PREVIEW.0, PREVIEW.1) {
        windows().iter().filter_map(|ui| ui.sidebar.get()).for_each(|s| s.panel.start.set_preview(kind, &id, &image));
    }
}

/// Lo recuperable se tiene que ver aunque el panel estuviera escondido o se haya abierto un archivo.
fn offer(ui: &Rc<Ui>, any: bool) {
    if !any || ui.offered.replace(true) {
        return;
    }
    if ui.page().is_some_and(|p| p.is_untouched()) {
        return ui.show_sidebar();
    }
    let toast = adw::Toast::builder().title(t!("There are workbooks to recover")).button_label(t!("Show")).action_name("win.recoverable").timeout(0).build();
    ui.toasts.add_toast(toast);
}

pub fn choose(ui: &Rc<Ui>, choice: Choice) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        match choice {
            Choice::Recover(id) => recover(&ui, id).await,
            Choice::Discard(id) => {
                let _ = gio::spawn_blocking(move || recovery::discard(&recovery::root(), &id)).await;
                refresh();
            }
            Choice::Template(path) => template(&ui, path.into()).await,
            Choice::TemplatesFolder => templates_folder(&ui).await,
            Choice::Open(uri) => files::open(&ui, gio::File::for_uri(&uri)),
        }
    });
}

async fn recover(ui: &Rc<Ui>, id: String) {
    let of = id.clone();
    let name = gio::spawn_blocking(move || recovery::list(&recovery::root()).into_iter().find(|r| r.id == of).map(|r| r.name)).await.ok().flatten();
    let name = name.unwrap_or_else(|| t!("Recovery Copy"));
    let mut password: Option<String> = None;
    loop {
        ui.busy.start();
        let (id, with) = (id.clone(), password.clone());
        let result = gio::spawn_blocking(move || recovery::recover(&recovery::root(), &id, with.as_deref())).await;
        ui.busy.stop();
        match result {
            Ok(Ok((doc, copy))) => ui.add_page_with(doc, Some(copy)),
            Ok(Err(e @ (OpenError::NeedsPassword | OpenError::WrongPassword))) => {
                password = dialogs::ask_password(&ui.window, &name, matches!(e, OpenError::WrongPassword)).await;
                if password.is_some() {
                    continue;
                }
            }
            Ok(Err(OpenError::Other(e))) => dialogs::open_failed(&ui.window, &t!("Recovery Copy"), &e).await,
            Err(_) => dialogs::open_failed(&ui.window, &t!("Recovery Copy"), &t!("Stem found something in it that it does not understand.")).await,
        }
        break;
    }
    refresh();
}

async fn template(ui: &Rc<Ui>, path: PathBuf) {
    let (from, title) = (path.clone(), ui.untitled());
    ui.busy.start();
    let result = gio::spawn_blocking(move || Document::from_template(&from, title)).await;
    ui.busy.stop();
    let detail = match result {
        Ok(Ok(doc)) => {
            ui.add_page(doc);
            return;
        }
        Ok(Err(OpenError::Other(e))) => e,
        Ok(Err(_)) => t!("Templates with a password cannot be used."),
        Err(_) => t!("Stem found something in it that it does not understand."),
    };
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    dialogs::open_failed(&ui.window, &name, &detail).await;
}

async fn templates_folder(ui: &Rc<Ui>) {
    let Some(folder) = start::templates_folder().filter(|f| f.is_dir()) else {
        return ui.toast(&t!("There is no templates folder on this computer"));
    };
    let launcher = gtk::FileLauncher::new(Some(&gio::File::for_path(folder)));
    if let Err(e) = launcher.launch_future(Some(&ui.window)).await
        && !e.matches(gtk::DialogError::Dismissed)
    {
        ui.toast(e.message());
    }
}
