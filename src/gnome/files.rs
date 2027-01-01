//! Abrir, guardar, exportar e imprimir.
use super::ui::{Page, Ui};
use adw::prelude::*;
use gtk::{gio, glib};
use posy_ui::{
    dialogs::{self, Changes, Losses, Protection, Unsaved},
    thumbnails,
    watch::Stamp,
};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};
use stem::{
    document::{Document, OpenError},
    t,
};

fn filters(list: &[(String, &[&str])]) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::FileFilter>();
    for (name, suffixes) in list {
        let filter = gtk::FileFilter::new();
        filter.set_name(Some(name));
        suffixes.iter().for_each(|s| filter.add_suffix(s));
        store.append(&filter);
    }
    store
}

fn spreadsheets() -> [(String, &'static [&'static str]); 1] {
    [(t!("Spreadsheets"), &["xlsx", "xlsm", "xltx", "xltm", "xls", "xlsb", "ods", "ots", "csv", "tsv"])]
}

pub fn choose(ui: &Rc<Ui>) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let dialog = gtk::FileDialog::builder().title(t!("Open")).filters(&filters(&spreadsheets())).build();
        if let Ok(files) = dialog.open_multiple_future(Some(&ui.window)).await {
            for file in (0..files.n_items()).filter_map(|i| files.item(i).and_downcast::<gio::File>()) {
                open(&ui, file);
            }
        }
    });
}

pub fn open(ui: &Rc<Ui>, file: gio::File) {
    let Some(path) = file.path() else {
        return ui.toast(&t!("Only files on this computer can be opened"));
    };
    let already = ui.pages.borrow().iter().find(|p| p.doc.borrow().path.as_deref() == Some(&path)).cloned();
    if let Some(page) = already {
        ui.tabs.set_selected_page(&page.tab);
        // Si lo ha cambiado otro programa, sale el aviso con «Recargar».
        page.watch.changed();
        return;
    }
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if let Some((doc, stamp)) = read(&ui, &path).await {
            let page = ui.add_page(doc);
            page.watch.follow(Some((&path, stamp)));
            remember(&page, &path);
        }
        if ui.pages.borrow().is_empty() {
            ui.new_document();
        }
    });
}

/// Lee un libro, y pide su contraseña si la tiene. Si no se puede, lo dice.
async fn read(ui: &Rc<Ui>, path: &Path) -> Option<(Document, Stamp)> {
    let mut password: Option<String> = None;
    loop {
        ui.busy.start();
        let (from, with) = (path.to_path_buf(), password.clone());
        // Un libro grande tarda: se lee aparte para que la ventana siga respondiendo.
        let result = gio::spawn_blocking(move || {
            // Antes de leerlo: si cambia mientras tanto, se sabrá.
            let stamp = Stamp::of(&from);
            Document::open(&from, with.as_deref()).map(|doc| (doc, stamp))
        })
        .await;
        ui.busy.stop();
        match result {
            Ok(Ok(read)) => return Some(read),
            Ok(Err(e @ (OpenError::NeedsPassword | OpenError::WrongPassword))) => {
                password = dialogs::ask_password(&ui.window, &file_name(path), matches!(e, OpenError::WrongPassword)).await;
                password.as_ref()?;
                continue;
            }
            Ok(Err(OpenError::Other(e))) => dialogs::open_failed(&ui.window, &file_name(path), &stem::i18n::tr(&e)).await,
            Err(_) => dialogs::open_failed(&ui.window, &file_name(path), &t!("Stem found something in it that it does not understand.")).await,
        }
        return None;
    }
}

/// Vuelve a leer el archivo de una pestaña. Si no se puede, se queda el libro que había.
pub fn reload(ui: &Rc<Ui>, page: &Rc<Page>) {
    let Some(path) = page.doc.borrow().path.clone() else { return };
    let (ui, page) = (ui.clone(), page.clone());
    glib::spawn_future_local(async move {
        page.saved().await;
        // Lo que se escribiera mientras se lee se perdería sin haberlo preguntado.
        page.lock(true);
        let read = read(&ui, &path).await;
        page.lock(false);
        if let Some((doc, stamp)) = read {
            ui.put_back(&page, doc);
            page.backup.discard();
            page.watch.follow(Some((&path, stamp)));
            remember(&page, &path);
        }
        if ui.page().is_some_and(|p| Rc::ptr_eq(&p, &page)) {
            page.focus();
        }
    });
}

/// Apunta el archivo en los recientes, con la miniatura de su primera hoja.
fn remember(page: &Page, path: &Path) {
    super::recent::remember(path);
    let first = {
        let doc = page.doc.borrow();
        if doc.password().is_some() { None } else { doc.wb().sheets.iter().position(|s| s.visibility == stem::model::sheet::Visibility::Visible) }
    };
    let image = first.and_then(|index| page.grid.thumbnail(index, super::start::PREVIEW.0, super::start::PREVIEW.1));
    thumbnails::keep(super::recent::NAME, &gio::File::for_path(path).uri(), image.as_ref());
}

/// Pide otra versión del libro, y la compara con lo que hay abierto.
pub fn compare(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let dialog = gtk::FileDialog::builder().title(t!("Compare with Another Version")).accept_label(t!("Compare")).filters(&filters(&spreadsheets())).build();
        let folder = page.doc.borrow().path.as_deref().and_then(Path::parent).map(gio::File::for_path);
        dialog.set_initial_folder(folder.as_ref());
        let Ok(file) = dialog.open_future(Some(&ui.window)).await else { return };
        let Some(path) = file.path() else {
            return ui.toast(&t!("Only files on this computer can be opened"));
        };
        let mut password: Option<String> = None;
        loop {
            ui.busy.start();
            let (from, with) = (path.clone(), password.clone());
            let result = gio::spawn_blocking(move || Document::read_version(&from, with.as_deref())).await;
            ui.busy.stop();
            match result {
                Ok(Ok(version)) => {
                    page.problems.borrow_mut().clear();
                    page.doc.borrow_mut().compare_with(file_name(&path), version);
                    ui.fill_sidebar();
                }
                Ok(Err(e @ (OpenError::NeedsPassword | OpenError::WrongPassword))) => {
                    password = dialogs::ask_password(&ui.window, &file_name(&path), matches!(e, OpenError::WrongPassword)).await;
                    if password.is_some() {
                        continue;
                    }
                }
                Ok(Err(OpenError::Other(e))) => dialogs::open_failed(&ui.window, &file_name(&path), &e).await,
                Err(_) => dialogs::open_failed(&ui.window, &file_name(&path), &t!("Stem found something in it that it does not understand.")).await,
            }
            return;
        }
    });
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// La carpeta de un libro, para leerla. El portal de Flatpak da a cada archivo una ruta propia y
/// guarda la de verdad en un atributo.
fn folder(path: &Path) -> String {
    const REAL: &str = "xattr::document-portal.host-path";
    let real = gio::File::for_path(path)
        .query_info(REAL, gio::FileQueryInfoFlags::NONE, gio::Cancellable::NONE)
        .ok()
        .and_then(|info| info.attribute_as_string(REAL))
        .map_or_else(|| path.to_path_buf(), |real| PathBuf::from(real.trim_end_matches("\\x00")));
    let folder = real.parent().unwrap_or(Path::new(""));
    match folder.strip_prefix(glib::home_dir()) {
        _ if cfg!(windows) => folder.display().to_string(),
        Ok(inside) if inside.as_os_str().is_empty() => "~".into(),
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => folder.display().to_string(),
    }
}

/// Pone, cambia o quita la contraseña del libro, como en Leaf.
pub fn protect(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    if !page.grid.commit(false) {
        return;
    }
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        page.saved().await;
        let protected = page.doc.borrow().password().is_some();
        let password = match dialogs::ask_protection(&ui.window, protected, "").await {
            Protection::Set(password) => Some(password),
            Protection::Remove => None,
            Protection::Cancel => return,
        };
        let result = page.doc.borrow_mut().set_password(password.as_deref());
        if let Err(e) = result {
            return ui.toast(&e);
        }
        // La copia de recuperación que hubiera tenía la contraseña de antes, o ninguna.
        page.backup.discard();
        ui.update();
        ui.toast(&if password.is_some() { t!("Save the workbook to protect the file") } else { t!("Save the workbook to remove the password") });
    });
}

pub fn save(ui: &Rc<Ui>) {
    if let Some(page) = ui.page() {
        let ui = ui.clone();
        glib::spawn_future_local(async move { save_page(&ui, &page).await });
    }
}

pub fn save_as(ui: &Rc<Ui>, page: &Rc<Page>) {
    let (ui, page) = (ui.clone(), page.clone());
    glib::spawn_future_local(async move { page.grid.commit(false) && save_copy(&ui, &page).await });
}

/// Pregunta antes de guardar encima del original, si se fuera a perder algo de él.
async fn may_lose(ui: &Rc<Ui>, page: &Rc<Page>) -> Losses {
    let (reason, losses) = {
        let doc = page.doc.borrow();
        (doc.loss_reason(), doc.losses())
    };
    if losses.is_empty() { Losses::Overwrite } else { dialogs::ask_losses(&ui.window, &reason, &losses, true).await }
}

/// Guarda en su sitio; si se fuera a perder algo del original, lo pregunta antes.
async fn save_page(ui: &Rc<Ui>, page: &Rc<Page>) -> bool {
    // «Guardar como» puede estar cambiando de archivo: antes de que acabe, este sería el anterior.
    page.turn_to_save().await;
    if !page.grid.commit(false) {
        return false;
    }
    let path = {
        let doc = page.doc.borrow();
        doc.path.clone().filter(|_| !doc.import_only())
    };
    let Some(path) = path else { return save_copy(ui, page).await };
    match may_lose(ui, page).await {
        Losses::Copy => return save_copy(ui, page).await,
        Losses::Overwrite => {}
        Losses::Cancel => return false,
    }
    match page.watch.before_saving(&ui.window, &path).await {
        Losses::Copy => return save_copy(ui, page).await,
        Losses::Overwrite => {}
        Losses::Cancel => return false,
    }
    match write(ui, page, &path).await {
        Some(saved) => saved,
        None => save_copy(ui, page).await,
    }
}

async fn save_copy(ui: &Rc<Ui>, page: &Rc<Page>) -> bool {
    let (path, losses, import_only) = {
        let doc = page.doc.borrow();
        (doc.path.clone().or(doc.origin.clone()).unwrap_or_else(|| PathBuf::from(doc.title())), page.watch.changed() || doc.original().is_some() && !doc.losses().is_empty(), doc.import_only())
    };
    let keep = path.extension().and_then(|e| e.to_str()).filter(|e| ["xlsx", "xlsm", "csv", "tsv"].contains(&e.to_lowercase().as_str()));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // La copia que protege al original no propone su mismo nombre.
    let stem = if !losses || import_only { stem } else { t!("{name} (copy)", name = stem) };
    let name = format!("{stem}.{}", keep.unwrap_or("xlsx"));
    let kinds = [(t!("Excel Workbook (.xlsx)"), &["xlsx", "xlsm"][..]), (t!("Text with Commas (.csv)"), &["csv"]), (t!("Text with Tabs (.tsv)"), &["tsv"])];
    let list = filters(&kinds);
    let dialog = gtk::FileDialog::builder().title(t!("Save As")).initial_name(name).filters(&list).build();
    if let Some(folder) = path.parent().filter(|p| p.is_dir()) {
        dialog.set_initial_folder(Some(&gio::File::for_path(folder)));
    }
    loop {
        let Ok(file) = dialog.save_future(Some(&ui.window)).await else { return false };
        let Some(mut to) = file.path() else {
            ui.toast(&t!("Only files on this computer can be saved"));
            return false;
        };
        // «Informe v1.2» no tiene extensión, aunque lo parezca.
        if !to.extension().and_then(|e| e.to_str()).is_some_and(|e| ["xlsx", "xlsm", "csv", "tsv"].contains(&e.to_lowercase().as_str())) {
            to = to.with_file_name(format!("{}.{}", file_name(&to), keep.unwrap_or("xlsx")));
        }
        let original = page.doc.borrow().original() == Some(&*to);
        if original {
            match may_lose(ui, page).await {
                Losses::Copy => continue,
                Losses::Overwrite => {}
                Losses::Cancel => return false,
            }
            match page.watch.before_saving(&ui.window, &to).await {
                Losses::Copy => continue,
                Losses::Overwrite => {}
                Losses::Cancel => return false,
            }
        }
        if let Some(saved) = write(ui, page, &to).await {
            return saved;
        }
    }
}

/// `None`: no se ha podido y hay que elegir otro sitio.
async fn write(ui: &Rc<Ui>, page: &Rc<Page>, path: &Path) -> Option<bool> {
    page.turn_to_save().await;
    let same = !page.watch.changed();
    let result = {
        let _saving = (page.start_saving(ui), page.watch.saving());
        let started = page.doc.borrow().start_saving(path);
        let result = match started {
            Ok(saving) => {
                let copied = page.backup.has(page.doc.borrow().wb());
                match gio::spawn_blocking(move || saving.write(&stem::recovery::root(), copied)).await {
                    Ok(written) => page.doc.borrow_mut().saved(written),
                    Err(_) => Err("panic".into()),
                }
            }
            Err(e) => Err(e),
        };
        // Si se ha llegado a escribir en él y ha fallado, tampoco ha sido otro programa.
        if result.is_ok() || same && page.doc.borrow().path.as_deref() == Some(path) {
            page.watch.follow(Some((path, Stamp::of(path))));
        }
        result
    };
    ui.update();
    match result {
        Ok(()) => {
            page.backup.discard();
            remember(page, path);
            super::ui::release_memory_soon();
            Some(true)
        }
        Err(e) => (!dialogs::save_failed(&ui.window, &file_name(path), &stem::i18n::tr(&e)).await).then_some(false),
    }
}

/// Pregunta por los cambios sin guardar. `false`: hay que dejar abierto el libro.
pub async fn may_close(ui: &Rc<Ui>, page: &Rc<Page>) -> bool {
    page.saved().await;
    if !page.grid.commit(false) {
        return false;
    }
    if !page.doc.borrow().is_dirty() {
        return true;
    }
    ui.tabs.set_selected_page(&page.tab);
    let name = page.doc.borrow().title().to_string();
    match dialogs::ask_save(&ui.window, &name).await {
        Changes::Save => save_page(ui, page).await,
        Changes::Discard => true,
        Changes::Cancel => false,
    }
}

/// Lo mismo al cerrar la ventana, con una sola pregunta para todos los libros.
pub async fn may_close_all(ui: &Rc<Ui>) -> bool {
    // Al salir desde el Dock o para instalar una actualización, otra ventana puede estar delante y
    // llevarse las teclas.
    ui.window.present();
    super::come_forward();
    let mut pages = ui.pages.borrow().clone();
    for page in &pages {
        page.saved().await;
        if !page.grid.commit(false) {
            ui.tabs.set_selected_page(&page.tab);
            return false;
        }
    }
    pages.retain(|p| p.doc.borrow().is_dirty());
    if let [page] = &pages[..] {
        return may_close(ui, page).await;
    }
    let unsaved: Vec<Unsaved> = pages
        .iter()
        .map(|page| {
            let doc = page.doc.borrow();
            Unsaved { name: doc.title().to_string(), place: doc.path.as_deref().map(folder) }
        })
        .collect();
    let Some(answer) = dialogs::ask_save_all(&ui.window, &unsaved).await else { return false };
    for (page, _) in pages.iter().zip(answer).filter(|(_, keep)| *keep) {
        ui.tabs.set_selected_page(&page.tab);
        if !save_page(ui, page).await {
            return false;
        }
    }
    true
}

pub fn export_pdf(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let name = Path::new(page.doc.borrow().title()).with_extension("pdf");
        let dialog = gtk::FileDialog::builder().title(t!("Export as PDF")).initial_name(name.to_string_lossy()).filters(&filters(&[("PDF".into(), &["pdf"])])).build();
        if let Some(path) = dialog.save_future(Some(&ui.window)).await.ok().and_then(|f| f.path())
        {
            if !page.grid.commit(false) {
                return;
            }
            let made = page.doc.borrow_mut().pdf();
            let result = match made {
                Ok(pdf) => gio::spawn_blocking(move || stem::document::write_pdf(&path, &pdf)).await.unwrap_or_else(|_| Err("panic".into())),
                Err(e) => Err(e),
            };
            ui.toast(&result.map_or_else(|e| e, |()| t!("PDF exported")));
        }
    });
}

pub fn print(ui: &Rc<Ui>) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let Some(done) = ui.run("file.print", json!({"sheets": "active"})) else { return };
        use base64::Engine;
        let Some(pdf) = done["base64"].as_str().and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()) else { return };
        send(&ui, &pdf).await;
    });
}

#[cfg(not(any(windows, target_os = "macos")))]
async fn send(ui: &Rc<Ui>, pdf: &[u8]) {
    let Ok((file, _)) = gio::File::new_tmp(Some("stem-XXXXXX.pdf")) else { return };
    if file.path().is_some_and(|p| std::fs::write(p, pdf).is_ok()) {
        let dialog = gtk::PrintDialog::builder().title(t!("Print")).build();
        let result = dialog.print_file_future(Some(&ui.window), None, &file).await;
        if let Err(e) = result.as_ref()
            && !e.matches(gtk::DialogError::Dismissed)
        {
            ui.toast(e.message());
        }
    }
    let _ = file.delete(gio::Cancellable::NONE);
}

/// GTK solo sabe imprimir un PDF en Linux. Aquí se abre con el programa de los PDF, que sí puede.
#[cfg(any(windows, target_os = "macos"))]
async fn send(ui: &Rc<Ui>, pdf: &[u8]) {
    let title = ui.page().map(|p| p.doc.borrow().title().to_string()).unwrap_or_default();
    match print_copy(&title, pdf) {
        Ok(path) => match gtk::FileLauncher::new(Some(&gio::File::for_path(path))).launch_future(Some(&ui.window)).await {
            Ok(()) => ui.toast(&t!("Print it from the app that has opened")),
            Err(e) if e.matches(gtk::DialogError::Dismissed) => {}
            Err(e) => ui.toast(e.message()),
        },
        Err(e) => ui.toast(&e.to_string()),
    }
}

/// El otro programa puede tardar en leerla, así que se borra otro día, al volver a imprimir.
#[cfg(any(windows, target_os = "macos"))]
fn print_copy(title: &str, pdf: &[u8]) -> std::io::Result<PathBuf> {
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    let root = std::env::temp_dir().join("stem-print");
    for old in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let age = old.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > Duration::from_secs(24 * 3600)) {
            let _ = std::fs::remove_dir_all(old.path());
        }
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    let folder = root.join(format!("{now:x}"));
    std::fs::create_dir_all(&folder)?;
    let name = Path::new(title).file_stem().filter(|n| !n.is_empty()).unwrap_or("Stem".as_ref());
    let path = folder.join(name).with_extension("pdf");
    std::fs::write(&path, pdf)?;
    Ok(path)
}

pub fn insert_picture(ui: &Rc<Ui>) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let dialog = gtk::FileDialog::builder().title(t!("Insert Image")).filters(&filters(&[(t!("Images"), &["png", "jpg", "jpeg", "gif", "bmp", "webp"])])).build();
        if let Some(path) = dialog.open_future(Some(&ui.window)).await.ok().and_then(|f| f.path()) {
            ui.run("insert.picture", json!({"path": path.to_string_lossy()}));
        }
    });
}
