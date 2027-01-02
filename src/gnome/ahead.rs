//! El libro con el que se arranca el programa se empieza a leer antes de preparar GTK y la ventana,
//! que tardan un cuarto de segundo: con un libro grande, ese tiempo se gana entero.
use adw::{prelude::*, subclass::prelude::*};
use gtk::{gio, glib};
use posy_ui::watch::Stamp;
use std::{cell::RefCell, path::{Path, PathBuf}, thread::JoinHandle};
use stem::document::{Document, OpenError};

pub type Read = Result<(Document, Stamp), OpenError>;

thread_local! {
    static READING: RefCell<Option<(PathBuf, JoinHandle<Read>)>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub struct App;

#[glib::object_subclass]
impl ObjectSubclass for App {
    const NAME: &'static str = "StemApplication";
    type Type = Application;
    type ParentType = adw::Application;
}

impl ObjectImpl for App {}
impl ApplicationImpl for App {
    /// Solo arranca el primer Stem: si ya hay uno abierto, el libro lo lee él.
    fn startup(&self) {
        start();
        self.parent_startup();
    }
}
impl GtkApplicationImpl for App {}
impl AdwApplicationImpl for App {}

glib::wrapper! {
    pub struct Application(ObjectSubclass<App>) @extends adw::Application, gtk::Application, gio::Application, @implements gio::ActionGroup, gio::ActionMap;
}

/// Lee un libro y apunta cómo estaba antes de leerlo: si cambia mientras tanto, se sabrá.
pub fn read(path: &Path, password: Option<&str>) -> Read {
    let stamp = Stamp::of(path);
    Document::open_soon(path, password).map(|doc| (doc, stamp))
}

fn start() {
    let mut args = std::env::args_os().skip(1);
    let (Some(arg), None) = (args.next(), args.next()) else { return };
    if arg.to_string_lossy().starts_with('-') {
        return;
    }
    let Some(path) = gio::File::for_commandline_arg(arg).path().filter(|p| p.is_file()) else { return };
    // El papel de un CSV se le pregunta a GTK, que todavía no está.
    if !path.extension().is_some_and(|e| ["xlsx", "xlsm", "ods"].iter().any(|known| e.eq_ignore_ascii_case(known))) {
        return;
    }
    stem::document::know_region();
    let from = path.clone();
    if let Ok(reading) = std::thread::Builder::new().name("stem-open".into()).stack_size(8 << 20).spawn(move || read(&from, None)) {
        READING.set(Some((path, reading)));
    }
}

/// Lo que ya se está leyendo de ese archivo, si es el del arranque.
pub fn take(path: &Path) -> Option<JoinHandle<Read>> {
    READING.take().filter(|(from, _)| from == path).map(|(_, reading)| reading)
}
