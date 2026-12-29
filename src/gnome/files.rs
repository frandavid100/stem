//! Abrir, guardar, exportar e imprimir.
use super::ui::{Page, Ui};
use adw::prelude::*;
use gtk::{gio, glib};
use posy_ui::dialogs::{self, Changes, Losses, Unsaved};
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
    [(t!("Spreadsheets"), &["xlsx", "xlsm", "xltx", "xltm", "xls", "xlsb", "ods", "csv", "tsv"])]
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
    let already = ui.pages.borrow().iter().find(|p| p.doc.borrow().path.as_deref() == Some(&path)).map(|p| p.tab.clone());
    if let Some(tab) = already {
        return ui.tabs.set_selected_page(&tab);
    }
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let mut password: Option<String> = None;
        loop {
            ui.busy.start();
            let (from, with) = (path.clone(), password.clone());
            // Un libro grande tarda: se lee aparte para que la ventana siga respondiendo.
            let result = gio::spawn_blocking(move || Document::open(&from, with.as_deref())).await;
            ui.busy.stop();
            match result {
                Ok(Ok(doc)) => {
                    ui.add_page(doc);
                    super::recent::remember(&path);
                }
                Ok(Err(e @ (OpenError::NeedsPassword | OpenError::WrongPassword))) => {
                    password = ask_password(&ui, &file_name(&path), matches!(e, OpenError::WrongPassword)).await;
                    if password.is_some() {
                        continue;
                    }
                }
                Ok(Err(OpenError::Other(e))) => dialogs::open_failed(&ui.window, &file_name(&path), &stem::i18n::tr(&e)).await,
                Err(_) => dialogs::open_failed(&ui.window, &file_name(&path), &t!("Stem found something in it that it does not understand.")).await,
            }
            break;
        }
        if ui.pages.borrow().is_empty() {
            ui.new_document();
        }
    });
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
                    password = ask_password(&ui, &file_name(&path), matches!(e, OpenError::WrongPassword)).await;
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
        Ok(inside) if inside.as_os_str().is_empty() => "~".into(),
        Ok(inside) => format!("~/{}", inside.display()),
        Err(_) => folder.display().to_string(),
    }
}

pub async fn ask_password(ui: &Ui, name: &str, wrong: bool) -> Option<String> {
    let dialog = adw::AlertDialog::new(Some(&t!("Password Required")), Some(&if wrong { t!("The password is not correct. Try again.") } else { t!("“{name}” is protected.", name = name) }));
    let entry = gtk::PasswordEntry::builder().show_peek_icon(true).activates_default(true).build();
    dialog.set_extra_child(Some(&entry));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("open", &t!("Open"))]);
    dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("open"));
    dialog.set_close_response("cancel");
    dialog.set_focus(Some(&entry));
    (dialog.choose_future(Some(&ui.window)).await == "open").then(|| entry.text().to_string())
}

/// Pone, cambia o quita la contraseña del libro, como en Leaf.
pub fn protect(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    if !page.grid.commit(false) {
        return;
    }
    let body = t!("The file is encrypted the next time it is saved. Without the password nobody can open it, not even you.");
    let dialog = adw::AlertDialog::new(Some(&t!("Protect with a Password")), Some(&body));
    let entry = |label: String| {
        let entry = gtk::PasswordEntry::builder().show_peek_icon(true).activates_default(true).placeholder_text(&label).build();
        entry.update_property(&[gtk::accessible::Property::Label(&label)]);
        entry
    };
    let (first, second) = (entry(t!("Password")), entry(t!("Repeat Password")));
    let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
    fields.append(&first);
    fields.append(&second);
    dialog.set_extra_child(Some(&fields));
    dialog.add_response("cancel", &t!("Cancel"));
    if page.doc.borrow().password().is_some() {
        dialog.add_response("remove", &t!("Remove Password"));
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    }
    dialog.add_response("protect", &t!("Protect"));
    dialog.set_response_appearance("protect", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("protect", false);
    dialog.set_default_response(Some("protect"));
    dialog.set_close_response("cancel");
    dialog.set_focus(Some(&first));
    for changed in [&first, &second] {
        changed.connect_changed(glib::clone!(
            #[weak]
            dialog,
            #[weak]
            first,
            #[weak]
            second,
            move |_| {
                let same = !first.text().is_empty() && first.text() == second.text();
                dialog.set_response_enabled("protect", same);
                if same || second.text().is_empty() { second.remove_css_class("error") } else { second.add_css_class("error") }
            }
        ));
    }
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let password = match dialog.choose_future(Some(&ui.window)).await.as_str() {
            "protect" => Some(first.text().to_string()),
            "remove" => None,
            _ => return,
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

pub fn save_as(ui: &Rc<Ui>) {
    if let Some(page) = ui.page() {
        let ui = ui.clone();
        glib::spawn_future_local(async move { page.grid.commit(false) && save_copy(&ui, &page).await });
    }
}

/// Qué se perdería al guardar encima, o nada.
pub fn loss_reason(slicers: &[String]) -> String {
    if slicers.is_empty() { String::new() } else { t!("These slicers filter a pivot table or a table that has changed or is gone.") }
}

/// Qué le falta a un libro de un formato que se lee a medias.
pub fn import_reason(no_formulas: bool) -> String {
    if no_formulas {
        t!("Only the data of OpenDocument workbooks can be read. Formulas have been replaced with their results, and formats, charts and images are missing.")
    } else {
        t!("Only the data and formulas of .xlsb workbooks can be read. Formats, charts and images are missing.")
    }
}

/// Guarda en su sitio; si se fuera a perder algo del original, lo pregunta antes.
async fn save_page(ui: &Rc<Ui>, page: &Rc<Page>) -> bool {
    if !page.grid.commit(false) {
        return false;
    }
    let (path, losses) = {
        let doc = page.doc.borrow();
        (doc.path.clone().filter(|_| !doc.import_only()), doc.losses())
    };
    let Some(path) = path else { return save_copy(ui, page).await };
    let reason = loss_reason(&losses);
    if !reason.is_empty() {
        match dialogs::ask_losses(&ui.window, &reason, &losses, true).await {
            Losses::Copy => return save_copy(ui, page).await,
            Losses::Overwrite => {}
            Losses::Cancel => return false,
        }
    }
    match write(ui, page, &path).await {
        Some(saved) => saved,
        None => save_copy(ui, page).await,
    }
}

async fn save_copy(ui: &Rc<Ui>, page: &Rc<Page>) -> bool {
    let (path, losses, import_only) = {
        let doc = page.doc.borrow();
        (doc.path.clone().or(doc.origin.clone()).unwrap_or_else(|| PathBuf::from(doc.title())), doc.path.is_some() && !doc.losses().is_empty(), doc.import_only())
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
        if let Some(saved) = write(ui, page, &to).await {
            return saved;
        }
    }
}

/// `None`: no se ha podido y hay que elegir otro sitio.
async fn write(ui: &Rc<Ui>, page: &Rc<Page>, path: &Path) -> Option<bool> {
    let result = page.doc.borrow_mut().save(path);
    ui.update();
    match result {
        Ok(()) => {
            page.backup.discard();
            super::recent::remember(path);
            Some(true)
        }
        Err(e) => (!dialogs::save_failed(&ui.window, &file_name(path), &stem::i18n::tr(&e)).await).then_some(false),
    }
}

/// Pregunta por los cambios sin guardar. `false`: hay que dejar abierto el libro.
pub async fn may_close(ui: &Rc<Ui>, page: &Rc<Page>) -> bool {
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
    let mut pages = ui.pages.borrow().clone();
    for page in &pages {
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
            && ui.run("file.exportPdf", json!({"path": path.to_string_lossy(), "sheets": "all"})).is_some()
        {
            ui.toast(&t!("PDF exported"));
        }
    });
}

pub fn print(ui: &Rc<Ui>) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let Some(done) = ui.run("file.print", json!({"sheets": "active"})) else { return };
        use base64::Engine;
        let Some(pdf) = done["base64"].as_str().and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()) else { return };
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
    });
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
