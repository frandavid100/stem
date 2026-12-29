//! Ventanitas: filtro de una columna, notas, enlaces, atajos y «Acerca de».
use super::ui::{Ui, close};
use adw::prelude::*;
use gtk::{gdk, glib};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
use stem::{
    core::{CellRef, addr::col_to_letters},
    engine::cmd::data::{FilterChoice, filter_choices_params},
    t,
};

const MAX_CHOICES: usize = 2000;

pub fn filter(ui: &Rc<Ui>, cell: CellRef, at: gdk::Rectangle) {
    let Some(page) = ui.page() else { return };
    if page.grid.is_editing() && !page.grid.commit(false) {
        return;
    }
    let column = col_to_letters(cell.col);
    // El motor filtra la tabla o el rango que contiene la celda activa.
    page.grid.select_cell(cell);
    let choices = match page.doc.borrow().filter_choices(cell) {
        Ok(choices) => choices,
        Err(e) => return ui.toast(&e),
    };
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    for (label, id) in [(t!("Sort Ascending"), "data.sortAscending"), (t!("Sort Descending"), "data.sortDescending")] {
        let label = gtk::Label::builder().label(label).xalign(0.0).css_classes(["body"]).build();
        let button = gtk::Button::builder().child(&label).build();
        button.add_css_class("flat");
        button.connect_clicked(glib::clone!(
            #[weak]
            ui,
            #[strong]
            column,
            move |b| {
                close(b);
                ui.run(id, json!({"column": column}));
            }
        ));
        content.append(&button);
    }
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let search = gtk::SearchEntry::builder().placeholder_text(t!("Find")).build();
    content.append(&search);
    let all = gtk::CheckButton::builder().label(t!("Select All")).build();
    content.append(&all);
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
    let checks: Vec<gtk::CheckButton> = choices
        .iter()
        .take(MAX_CHOICES)
        .map(|c| {
            let value = match c.label.as_str() {
                "TRUE" => Some(stem::core::Value::Bool(true)),
                "FALSE" => Some(stem::core::Value::Bool(false)),
                text => stem::core::CellError::parse(text).map(stem::core::Value::Error),
            };
            let label = value.as_ref().and_then(stem::local::value).map_or_else(|| c.label.clone(), str::to_string);
            let label = if c.value.is_none() { t!("(Blank)") } else { label };
            let check = gtk::CheckButton::builder().label(label).active(c.checked).build();
            list.append(&check);
            check
        })
        .collect();
    list.set_filter_func(glib::clone!(
        #[weak]
        search,
        #[upgrade_or]
        true,
        move |row| {
            let text = row.child().and_downcast::<gtk::CheckButton>().and_then(|c| c.label()).unwrap_or_default();
            text.to_lowercase().contains(&search.text().to_lowercase())
        }
    ));
    search.connect_search_changed(glib::clone!(
        #[weak]
        list,
        move |_| list.invalidate_filter()
    ));
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).min_content_height(180).max_content_height(260).min_content_width(240).build();
    content.append(&scrolled);

    let updating = Rc::new(RefCell::new(()));
    let refresh = {
        let (all, checks, updating) = (all.clone(), checks.clone(), updating.clone());
        move || {
            let _guard = updating.try_borrow_mut();
            let on = checks.iter().filter(|c| c.is_active()).count();
            all.set_inconsistent(on > 0 && on < checks.len());
            all.set_active(on == checks.len());
        }
    };
    refresh();
    for check in &checks {
        let (refresh, updating) = (refresh.clone(), updating.clone());
        check.connect_toggled(move |_| {
            if updating.try_borrow_mut().is_ok() {
                refresh();
            }
        });
    }
    all.connect_toggled({
        let (checks, updating) = (checks.clone(), updating.clone());
        move |all| {
            let Ok(_guard) = updating.try_borrow_mut() else { return };
            all.set_inconsistent(false);
            // Con una búsqueda escrita, solo cambia lo que se ve.
            checks.iter().filter(|c| c.parent().is_none_or(|r| r.is_child_visible())).for_each(|c| c.set_active(all.is_active()));
        }
    });

    let clear = gtk::Button::builder().label(t!("Clear Filter")).hexpand(true).build();
    clear.set_sensitive(choices.iter().any(|c| !c.checked));
    let apply = gtk::Button::builder().label(t!("Apply")).hexpand(true).css_classes(["suggested-action"]).build();
    clear.connect_clicked(glib::clone!(
        #[weak]
        ui,
        #[strong]
        column,
        move |b| {
            close(b);
            ui.filter(cell, json!({"column": column, "clear": true}));
        }
    ));
    apply.connect_clicked(glib::clone!(
        #[weak]
        ui,
        #[weak]
        search,
        move |b| {
            // Con una búsqueda escrita se queda lo marcado de lo que se ve, como en Excel.
            let searching = !search.text().is_empty();
            let on = |check: &gtk::CheckButton| check.is_active() && (!searching || check.parent().is_none_or(|r| r.is_child_visible()));
            let picked: Vec<(&FilterChoice, bool)> = choices.iter().enumerate().map(|(i, c)| (c, checks.get(i).map_or(c.checked && !searching, on))).collect();
            if picked.iter().all(|(_, on)| !on) {
                return;
            }
            let params = filter_choices_params(&column, &picked);
            close(b);
            ui.filter(cell, params);
        }
    ));
    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    buttons.append(&clear);
    buttons.append(&apply);
    content.append(&buttons);
    search.connect_activate(glib::clone!(
        #[weak]
        apply,
        move |_| apply.emit_clicked()
    ));
    search.connect_stop_search(|s| close(s));
    let popover = gtk::Popover::builder().child(&content).build();
    super::ui::popup(&popover, &page.grid, (at.x() + at.width() / 2) as f64, (at.y() + at.height()) as f64);
    search.grab_focus();
}

fn ask(ui: &Rc<Ui>, title: String, child: &impl IsA<gtk::Widget>, focus: &impl IsA<gtk::Widget>, done: impl FnOnce(&Rc<Ui>) + 'static) {
    let dialog = adw::AlertDialog::new(Some(&title), None);
    dialog.set_extra_child(Some(child));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("save", &t!("OK"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_focus(Some(focus));
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&ui.window)).await == "save" {
            done(&ui);
        }
    });
}

/// Quien firma las notas y las respuestas.
pub fn me() -> String {
    glib::real_name().to_string_lossy().into_owned()
}

pub fn note(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let (cell, text) = {
        let doc = page.doc.borrow();
        let cell = doc.selection().active;
        (cell, doc.sheet().comments.get(&cell).map(|c| c.text.clone()).unwrap_or_default())
    };
    let view = gtk::TextView::builder().accepts_tab(false).wrap_mode(gtk::WrapMode::WordChar).top_margin(9).bottom_margin(9).left_margin(9).right_margin(9).build();
    view.buffer().set_text(&text);
    let frame = gtk::ScrolledWindow::builder().child(&view).min_content_height(120).css_classes(["card"]).build();
    let buffer = view.buffer();
    ask(ui, t!("Note in {cell}", cell = cell.a1()), &frame, &view, move |ui| {
        let (a, b) = buffer.bounds();
        let new = buffer.text(&a, &b, false);
        if new.trim().is_empty() {
            ui.run("review.deleteComment", json!({"cell": cell.a1()}));
        } else {
            ui.run("review.newNote", json!({"cell": cell.a1(), "text": new.as_str(), "author": me()}));
        }
    });
}

pub fn link(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let (cell, target, empty) = {
        let doc = page.doc.borrow();
        let cell = doc.selection().active;
        (cell, doc.sheet().hyperlinks.get(&cell).map(|l| l.target.clone()).unwrap_or_default(), doc.sheet().value(cell).is_empty())
    };
    let entry = gtk::Entry::builder().text(target).placeholder_text(t!("Web address or cell")).activates_default(true).build();
    ask(ui, t!("Link in {cell}", cell = cell.a1()), &entry.clone(), &entry.clone(), move |ui| {
        let mut to = entry.text().trim().to_string();
        if to.is_empty() {
            return;
        }
        // «gnome.org» es una dirección; «Hoja2!A1» y «A1», una celda.
        let is_cell = to.contains('!') || stem::core::RangeRef::parse(&to).is_some();
        if !is_cell && !to.contains(':') && to.contains('.') {
            to = format!("https://{to}");
        }
        let mut params = json!({"cell": cell.a1(), "target": to});
        if empty {
            params["text"] = entry.text().trim().into();
        }
        ui.run("insert.link", params);
    });
}

/// Al soltar unas celdas sobre otras con datos.
pub fn overwrite(ui: &Rc<Ui>, from: stem::core::RangeRef, to: CellRef) {
    let Some(page) = ui.page() else { return };
    let dialog = adw::AlertDialog::new(Some(&t!("Replace the Data There?")), Some(&t!("The cells where you dropped the selection already have data.")));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("replace", &t!("Replace"))]);
    dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("replace"));
    dialog.set_close_response("cancel");
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&ui.window)).await == "replace" {
            page.grid.move_cells(from, to, true);
        }
        page.grid.grab_focus();
    });
}

pub fn chart_title(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let Some(object) = page.grid.selected_object() else { return };
    let title = page.doc.borrow().sheet().charts.iter().find(|c| c.id == object.id).and_then(|c| c.title.clone()).unwrap_or_default();
    let entry = gtk::Entry::builder().text(title).activates_default(true).build();
    ask(ui, t!("Chart Title"), &entry.clone(), &entry.clone(), move |ui| {
        ui.run("chart.set", json!({"chart": object.id, "title": entry.text().as_str()}));
    });
}

pub fn about(ui: &Rc<Ui>) {
    let comments = t!("Spreadsheets for GNOME, compatible with Excel");
    let about = posy_ui::About {
        name: "Stem",
        id: super::APP_ID,
        version: super::VERSION,
        developer: "David Prieto",
        comments: &comments,
        repository: Some("https://github.com/frandavid100/stem"),
        news: &[],
    };
    let dialog = about.dialog();
    dialog.add_acknowledgement_section(Some(&t!("Spreadsheet engine")), &["GridCraft https://github.com/storytold/gridcraft"]);
    dialog.present(Some(&ui.window));
}

pub fn shortcuts(ui: &Rc<Ui>) {
    let groups = [
        (
            t!("File"),
            vec![
                (t!("New Workbook"), "<Control>n <Control>t"),
                (t!("New Window"), "<Control><Shift>n"),
                (t!("Open"), "<Control>o"),
                (t!("Save"), "<Control>s"),
                (t!("Save As…"), "<Control><Shift>s"),
                (t!("Print…"), "<Control>p"),
                (t!("Close Workbook"), "<Control>w"),
                (t!("Quit"), "<Control>q"),
            ],
        ),
        (
            t!("Edit"),
            vec![
                (t!("Undo"), "<Control>z"),
                (t!("Redo"), "<Control>y"),
                (t!("Repeat Last Action"), "F4"),
                (t!("Paste What Was Just Copied"), "Return"),
                (t!("Paste Values Only"), "<Control><Shift>v"),
                (t!("Find in Workbook"), "<Control>f"),
                (t!("Replace"), "<Control>h"),
                (t!("Previous or Next Sheet"), "<Control>Page_Up <Control>Page_Down"),
            ],
        ),
        (
            t!("Cells"),
            vec![
                (t!("Edit the Cell"), "F2"),
                (t!("New Line in the Cell"), "<Alt>Return"),
                (t!("Fill the Selection"), "<Control>Return"),
                (t!("Fill Down"), "<Control>d"),
                (t!("Fill Right"), "<Control>r"),
                (t!("Sum"), "<Alt>equal"),
                (t!("Today's Date"), "<Control>semicolon"),
                (t!("Number Format"), "<Control>1"),
                (t!("Filter"), "<Control><Shift>l"),
                (t!("Insert Link…"), "<Control>k"),
                (t!("Fixed Reference in a Formula"), "F4"),
            ],
        ),
        (
            t!("Selection"),
            vec![
                (t!("To the Edge of the Data"), "<Control>Left <Control>Right"),
                (t!("Extend"), "<Shift>Left <Shift>Right"),
                (t!("Whole Column"), "<Control>space"),
                (t!("Whole Row"), "<Shift>space"),
                (t!("The Data Around, Then Everything"), "<Control>a"),
            ],
        ),
        (
            t!("Interface"),
            vec![
                (t!("Show or Hide Side Panel"), "F9"),
                (t!("Full Screen"), "F11"),
                (t!("Zoom In"), "<Control>plus"),
                (t!("Zoom Out"), "<Control>minus"),
                (t!("Normal Size (100 %)"), "<Control>0"),
            ],
        ),
    ];
    // En un Mac, Comando y espacio es del sistema: ahí se queda Control.
    let keys = |keys: &'static str| -> &'static str { if keys.contains("space") { keys } else { super::for_system(keys).leak() } };
    let groups = groups.map(|(title, items)| (title, items.into_iter().map(|(name, k)| (name, keys(k))).collect::<Vec<_>>()));
    posy_ui::shortcuts::show(&ui.window, &groups);
}
