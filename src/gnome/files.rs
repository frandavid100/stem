//! Abrir, guardar, exportar e imprimir.
use super::ui::{Page, Ui};
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    rc::Rc,
};
use stem::{
    document::{Document, OpenError},
    risks::Risk,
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

pub fn choose(ui: &Rc<Ui>) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let all = [(t!("Spreadsheets"), &["xlsx", "xlsm", "xltx", "xltm", "xls", "xlsb", "ods", "csv", "tsv"][..])];
        let dialog = gtk::FileDialog::builder().title(t!("Open")).filters(&filters(&all)).build();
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
                    let losses = !doc.risks.is_empty();
                    ui.add_page(doc);
                    gtk::RecentManager::default().add_item(&file.uri());
                    if losses {
                        ui.toast(&t!("Stem cannot save everything in this workbook"));
                    }
                }
                Ok(Err(e @ (OpenError::NeedsPassword | OpenError::WrongPassword))) => {
                    password = ask_password(&ui, &path, matches!(e, OpenError::WrongPassword)).await;
                    if password.is_some() {
                        continue;
                    }
                }
                Ok(Err(OpenError::Other(e))) => failed(&ui, t!("The File Could Not Be Opened"), &e),
                Err(_) => failed(&ui, t!("The File Could Not Be Opened"), &t!("Stem found something in it that it does not understand.")),
            }
            break;
        }
        if ui.pages.borrow().is_empty() {
            ui.new_document();
        }
    });
}

async fn ask_password(ui: &Ui, path: &Path, wrong: bool) -> Option<String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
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

fn failed(ui: &Ui, title: String, detail: &str) {
    let dialog = adw::AlertDialog::new(Some(&title), Some(&stem::i18n::tr(detail)));
    dialog.add_response("ok", &t!("Close"));
    dialog.present(Some(&ui.window));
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

/// Guarda en su sitio; si se fuera a perder algo del original, lo pregunta antes.
async fn save_page(ui: &Rc<Ui>, page: &Rc<Page>) -> bool {
    if !page.grid.commit(false) {
        return false;
    }
    let (path, risks) = {
        let doc = page.doc.borrow();
        (doc.path.clone(), doc.risks.clone())
    };
    let Some(path) = path else { return save_copy(ui, page).await };
    if risks.contains(&Risk::ImportOnly) {
        return save_copy(ui, page).await;
    }
    if !risks.is_empty() {
        match ask_losses(ui, &risks).await.as_str() {
            "copy" => return save_copy(ui, page).await,
            "overwrite" => {}
            _ => return false,
        }
    }
    write(ui, page, &path)
}

async fn ask_losses(ui: &Ui, risks: &[Risk]) -> glib::GString {
    let dialog = adw::AlertDialog::new(
        Some(&t!("Some Content Would Be Lost")),
        Some(&t!("Stem cannot save these things yet. Save a copy to keep the original file as it is.")),
    );
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    risks.iter().for_each(|r| list.append(&adw::ActionRow::builder().title(r.describe()).build()));
    dialog.set_extra_child(Some(&list));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("overwrite", &t!("Save Anyway")), ("copy", &t!("Save a Copy…"))]);
    dialog.set_response_appearance("overwrite", adw::ResponseAppearance::Destructive);
    dialog.set_response_appearance("copy", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("copy"));
    dialog.set_close_response("cancel");
    dialog.choose_future(Some(&ui.window)).await
}

async fn save_copy(ui: &Rc<Ui>, page: &Rc<Page>) -> bool {
    let (path, risks) = {
        let doc = page.doc.borrow();
        (doc.path.clone().unwrap_or_else(|| PathBuf::from(doc.title())), doc.risks.clone())
    };
    let keep = path.extension().and_then(|e| e.to_str()).filter(|e| ["xlsx", "xlsm", "csv", "tsv"].contains(&e.to_lowercase().as_str()));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // La copia que protege al original no propone su mismo nombre.
    let stem = if risks.is_empty() || risks.contains(&Risk::ImportOnly) { stem } else { t!("{name} (copy)", name = stem) };
    let name = format!("{stem}.{}", keep.unwrap_or("xlsx"));
    let kinds = [(t!("Excel Workbook (.xlsx)"), &["xlsx", "xlsm"][..]), (t!("Text with Commas (.csv)"), &["csv"]), (t!("Text with Tabs (.tsv)"), &["tsv"])];
    let list = filters(&kinds);
    let dialog = gtk::FileDialog::builder().title(t!("Save As")).initial_name(name).filters(&list).build();
    if let Some(folder) = path.parent().filter(|p| p.is_dir()) {
        dialog.set_initial_folder(Some(&gio::File::for_path(folder)));
    }
    let Ok(file) = dialog.save_future(Some(&ui.window)).await else { return false };
    let Some(mut to) = file.path() else {
        ui.toast(&t!("Only files on this computer can be saved"));
        return false;
    };
    if to.extension().is_none() {
        to.set_extension(keep.unwrap_or("xlsx"));
    }
    write(ui, page, &to)
}

fn write(ui: &Rc<Ui>, page: &Rc<Page>, path: &Path) -> bool {
    let result = page.doc.borrow_mut().save(path);
    ui.update();
    match result {
        Ok(()) => {
            gtk::RecentManager::default().add_item(&gio::File::for_path(path).uri());
            ui.toast(&t!("Workbook saved"));
            true
        }
        Err(e) => {
            failed(ui, t!("The Workbook Could Not Be Saved"), &e);
            false
        }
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
    let dialog = adw::AlertDialog::new(Some(&t!("Save Changes?")), Some(&t!("“{name}” has changes that are not saved. If you do not save them, they will be lost.", name = name)));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("discard", &t!("Discard")), ("save", &t!("Save"))]);
    dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    match dialog.choose_future(Some(&ui.window)).await.as_str() {
        "save" => save_page(ui, page).await,
        "discard" => true,
        _ => false,
    }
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
        let dialog = gtk::FileDialog::builder().title(t!("Add Image")).filters(&filters(&[(t!("Images"), &["png", "jpg", "jpeg", "gif", "bmp", "webp"])])).build();
        if let Some(path) = dialog.open_future(Some(&ui.window)).await.ok().and_then(|f| f.path()) {
            ui.run("insert.picture", json!({"path": path.to_string_lossy()}));
        }
    });
}
