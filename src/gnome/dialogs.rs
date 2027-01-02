//! Ventanitas: filtro de una columna, notas, enlaces, atajos y «Acerca de».
use super::{
    hear,
    ui::{Ui, close},
};
use adw::prelude::*;
use gtk::{gdk, glib};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};
use stem::{
    core::{CellRef, Value, addr::col_to_letters},
    engine::{cmd::data::{FilterChoice, filter_choices_params}, display},
    names, numbers, protect, t,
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
    search.update_property(&[gtk::accessible::Property::Label(&t!("Find"))]);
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
            let check = gtk::CheckButton::builder().label(&label).active(c.checked).build();
            list.append(&hear::row(&check, &label, ""));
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

fn ask(ui: &Rc<Ui>, title: String, label: String, child: &impl IsA<gtk::Widget>, focus: &impl IsA<gtk::Widget>, done: impl FnOnce(&Rc<Ui>) + 'static) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(&title), None);
    dialog.set_extra_child(Some(child));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("save", &label)]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_focus(Some(focus));
    let (ui, shown) = (ui.clone(), dialog.clone());
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&ui.window)).await == "save" {
            done(&ui);
        }
    });
    shown
}

/// Los símbolos que no están en el teclado. Los últimos usados se guardan con los ajustes.
pub fn symbols(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let recent: Vec<String> = super::recent::setting("symbols").split(' ').filter(|s| !s.is_empty()).map(String::from).collect();
    let used = recent.clone();
    posy_ui::symbols::show(&ui.window, &recent, move |symbol| {
        super::recent::set("symbols", &posy_ui::symbols::remember(&used, symbol).join(" "));
        page.grid.insert_text(symbol);
    });
}

/// Un formato de número escrito a mano, con los del libro y unos ejemplos para partir de ellos.
pub fn number_format(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let (code, value, mine) = {
        let doc = page.doc.borrow();
        let (sheet, cell) = (doc.sheet(), doc.selection().active);
        let known: Vec<String> = super::bar::formats().into_iter().map(|(_, code)| code).chain(numbers::examples().map(|(code, _)| code.to_string())).collect();
        (doc.wb().styles.get(sheet.style_id(cell)).num_fmt.as_str().to_string(), sheet.value(cell), numbers::in_book(doc.wb(), &known, 6))
    };
    let value = if value == Value::Empty { Value::Number(1234.5) } else { value };
    let region = page.doc.borrow().region();
    let text = {
        let page = page.clone();
        move |code: &str, value: &Value| display::format(value, code, page.doc.borrow().wb()).text.trim().to_string()
    };
    let boxed = || gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let entry = adw::EntryRow::builder().title(t!("Format")).text(numbers::shown(&code, region)).activates_default(true).build();
    let sample = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["numeric"]).build();
    let result = adw::ActionRow::builder().title(t!("Result")).build();
    result.add_suffix(&sample);
    let list = boxed();
    list.append(&entry);
    list.append(&result);
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).width_request(360).build();
    content.append(&list);
    let mine: Vec<(String, Value)> = mine.into_iter().map(|code| (code, value.clone())).collect();
    let examples = numbers::examples().map(|(code, value)| (code.to_string(), value)).to_vec();
    for (title, formats) in [(t!("In This Workbook"), mine), (t!("Examples"), examples)] {
        if formats.is_empty() {
            continue;
        }
        content.append(&gtk::Label::builder().label(title).xalign(0.0).margin_top(12).css_classes(["heading"]).build());
        let list = boxed();
        for (code, value) in formats {
            let code = numbers::shown(&code, region);
            let row = adw::ActionRow::builder().title(glib::markup_escape_text(&code)).activatable(true).build();
            let shown = text(&numbers::typed(&code, region).unwrap_or_default(), &value);
            // Por su cuenta, la fila se describe con su subtítulo, que no tiene.
            row.reset_relation(gtk::AccessibleRelation::DescribedBy);
            row.update_property(&[gtk::accessible::Property::Description(&shown)]);
            row.add_suffix(&gtk::Label::builder().label(shown).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label", "numeric"]).build());
            row.connect_activated(glib::clone!(
                #[weak]
                entry,
                move |_| {
                    entry.set_text(&code);
                    entry.grab_focus();
                }
            ));
            list.append(&row);
        }
        content.append(&list);
    }
    let dialog = ask(
        ui,
        t!("Number Format"),
        t!("Apply"),
        &content,
        &entry,
        glib::clone!(
            #[weak]
            entry,
            move |ui| {
                if let Some(code) = numbers::typed(&entry.text(), region) {
                    ui.run("home.numberFormat", json!({"code": code}));
                }
                ui.take_keyboard();
            }
        ),
    );
    let check = glib::clone!(
        #[weak]
        dialog,
        move |entry: &adw::EntryRow| {
            let code = numbers::typed(&entry.text(), region);
            dialog.set_response_enabled("save", code.is_some());
            hear::set_wrong(entry, code.is_none() && !entry.text().is_empty());
            let shown = code.map_or_else(|| "–".to_string(), |code| text(&code, &value));
            if let Some(field) = entry.delegate() {
                field.update_property(&[gtk::accessible::Property::Description(&format!("{}: {shown}", t!("Result")))]);
            }
            sample.set_label(&shown);
        }
    );
    check(&entry);
    entry.connect_changed(check);
}

/// Quien firma las notas y las respuestas.
pub fn me() -> String {
    glib::real_name().to_string_lossy().into_owned()
}

pub fn note(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    // Una nota sustituiría al comentario, con todas sus respuestas.
    let threaded = {
        let doc = page.doc.borrow();
        doc.sheet().comments.get(&doc.selection().active).is_some_and(|c| c.threaded)
    };
    if threaded {
        return ui.comment();
    }
    let (cell, text) = {
        let doc = page.doc.borrow();
        let cell = doc.selection().active;
        (cell, doc.sheet().comments.get(&cell).map(|c| c.text.clone()).unwrap_or_default())
    };
    let view = gtk::TextView::builder().accepts_tab(false).wrap_mode(gtk::WrapMode::WordChar).top_margin(9).bottom_margin(9).left_margin(9).right_margin(9).build();
    view.buffer().set_text(&text);
    let frame = gtk::ScrolledWindow::builder().child(&view).min_content_height(120).css_classes(["card"]).overflow(gtk::Overflow::Hidden).build();
    let buffer = view.buffer();
    ask(ui, t!("Note in {cell}", cell = cell.a1()), t!("Apply"), &frame, &view, move |ui| {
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
    let entry = gtk::Entry::builder().text(&target).placeholder_text(t!("Web address or cell")).activates_default(true).build();
    let label = if target.is_empty() { t!("Insert") } else { t!("Apply") };
    let text = entry.clone();
    let dialog = ask(ui, t!("Link in {cell}", cell = cell.a1()), label, &entry.clone(), &entry.clone(), move |ui| {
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
    let check = move |text: &gtk::Entry| dialog.set_response_enabled("save", !text.text().trim().is_empty());
    check(&text);
    text.connect_changed(check);
}

/// Cambia un nombre o las celdas que nombra.
pub fn name(ui: &Rc<Ui>, index: usize) {
    let Some(page) = ui.page() else { return };
    let Some((name, cells, sheet)) = ({
        let doc = page.doc.borrow();
        let found = doc.wb().names.get(index).and_then(|n| Some((n.name.clone(), names::cells(doc.wb(), n)?)));
        found.map(|(name, (sheet, ranges))| (name, names::text(&ranges), doc.wb().sheets[sheet].name.clone()))
    }) else {
        return;
    };
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).width_request(320).css_classes(["boxed-list"]).build();
    let title = adw::EntryRow::builder().title(t!("Name")).text(&name).activates_default(true).build();
    let place = adw::EntryRow::builder().title(t!("Cells in {sheet}", sheet = sheet)).text(&cells).activates_default(true).build();
    list.append(&title);
    list.append(&place);
    let wb = page.doc.borrow().wb().clone();
    let (title_row, place_row) = (title.clone(), place.clone());
    let dialog = ask(ui, t!("Edit Name"), t!("Apply"), &list, &title.clone(), move |ui| {
        let (new, to) = (title.text().trim().to_string(), place.text().trim().to_string());
        if new == name && to == cells {
            return;
        }
        let changed = names::change(&mut page.doc.borrow_mut(), index, &new, (to != cells).then_some(to.as_str()));
        ui.refresh(&page);
        ui.take_keyboard();
        if let Err(error) = changed {
            ui.toast(&error);
        }
    });
    // Lo que no vale se señala antes de aceptar, para no perder lo escrito.
    for row in [&title_row, &place_row] {
        row.connect_changed(glib::clone!(
            #[weak]
            dialog,
            #[weak]
            title_row,
            #[weak]
            place_row,
            #[strong]
            wb,
            move |_| {
                let right = [names::can_be(&wb, index, title_row.text().trim()), names::parse(&wb, Some(0), &place_row.text()).is_some()];
                for (row, right) in [&title_row, &place_row].into_iter().zip(right) {
                    hear::set_wrong(row, !right);
                }
                dialog.set_response_enabled("save", right == [true; 2]);
            }
        ));
    }
}

/// Protege una hoja, con o sin contraseña, y deja elegir qué celdas se podrán cambiar.
pub fn protect_sheet(ui: &Rc<Ui>, sheet: usize) {
    let Some(page) = ui.page() else { return };
    let (wb, name, free, selected) = {
        let doc = page.doc.borrow();
        let Some(s) = doc.wb().sheet(sheet) else { return };
        let selected = (doc.sheet_index() == sheet).then(|| names::text(&doc.selection().ranges));
        (doc.wb().clone(), s.name.clone(), protect::free_cells(doc.wb(), s), selected)
    };
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).width_request(340).css_classes(["boxed-list"]).build();
    let before = free.as_deref().map(names::text).unwrap_or_default();
    let cells = adw::EntryRow::builder().title(t!("Cells That Can Still Be Changed")).text(&before).activates_default(true).build();
    if free.is_some() {
        list.append(&cells);
    }
    if let Some(selected) = selected.filter(|s| *s != before && s.chars().count() < 16) {
        let take = gtk::Button::builder().label(t!("Use {cells}", cells = selected)).tooltip_text(t!("The selected cells")).valign(gtk::Align::Center).css_classes(["flat"]).build();
        take.connect_clicked(glib::clone!(
            #[weak]
            cells,
            move |take| {
                cells.set_text(&selected);
                take.set_visible(false);
                // El botón tenía el teclado.
                cells.grab_focus();
            }
        ));
        cells.add_suffix(&take);
    }
    let password = adw::PasswordEntryRow::builder().title(t!("Password (Optional)")).activates_default(true).build();
    let again = adw::PasswordEntryRow::builder().title(t!("Repeat Password")).activates_default(true).visible(false).build();
    list.append(&password);
    list.append(&again);
    let book = wb.clone();
    let (cells_row, password_row, again_row) = (cells.clone(), password.clone(), again.clone());
    let dialog = ask(ui, t!("Protect “{name}”", name = name), t!("Protect"), &list, &cells.clone(), move |ui| {
        let text = cells.text();
        let to = if text.trim().is_empty() { Some(Vec::new()) } else { names::parse(&wb, Some(sheet), &text).map(|(_, ranges)| ranges) };
        let to = to.filter(|_| free.is_some() && text != before);
        let done = protect::protect(&mut page.doc.borrow_mut(), sheet, to.as_deref(), &password.text());
        ui.refresh(&page);
        ui.take_keyboard();
        if let Err(error) = done {
            ui.toast(&error);
        }
    });
    dialog.set_body(&t!("It prevents changes made by mistake. Anyone who opens the workbook can still see the sheet."));
    dialog.set_response_label("save", &t!("Protect"));
    for row in [cells_row.upcast_ref::<gtk::Editable>(), password_row.upcast_ref(), again_row.upcast_ref()] {
        row.connect_changed(glib::clone!(
            #[weak]
            dialog,
            #[weak]
            cells_row,
            #[weak]
            password_row,
            #[weak]
            again_row,
            #[strong(rename_to = wb)]
            book,
            move |_| {
                again_row.set_visible(!password_row.text().is_empty());
                let text = cells_row.text();
                let right = text.trim().is_empty() || names::parse(&wb, Some(sheet), &text).is_some_and(|(on, _)| on == sheet);
                let same = password_row.text() == again_row.text() || password_row.text().is_empty();
                hear::set_wrong(&cells_row, !right);
                hear::set_wrong(&again_row, !same && !again_row.text().is_empty());
                dialog.set_response_enabled("save", right && same);
            }
        ));
    }
}

/// Quita la protección de una hoja; si tiene contraseña, la pide hasta que sea esa.
pub fn unprotect_sheet(ui: &Rc<Ui>, sheet: usize) {
    ask_to_unprotect(ui, sheet, false);
}

fn ask_to_unprotect(ui: &Rc<Ui>, sheet: usize, wrong: bool) {
    let Some(page) = ui.page() else { return };
    let Some((name, asks)) = page.doc.borrow().wb().sheet(sheet).filter(|s| s.is_protected()).map(|s| (s.name.clone(), protect::has_password(s))) else { return };
    let said = t!("That is not the password of “{name}”. Try again.", name = name);
    let remove = move |ui: &Rc<Ui>, password: &str| {
        let done = protect::unprotect(&mut page.doc.borrow_mut(), sheet, password);
        ui.refresh(&page);
        ui.take_keyboard();
        done
    };
    if !asks {
        match remove(ui, "") {
            Ok(()) => ui.toast_undo(&t!("“{name}” is no longer protected", name = name)),
            Err(error) => ui.toast(&error),
        }
        return;
    }
    let entry = gtk::PasswordEntry::builder().show_peek_icon(true).activates_default(true).placeholder_text(t!("Password")).build();
    let dialog = ask(ui, t!("Unprotect “{name}”", name = name), t!("Unprotect"), &entry.clone(), &entry.clone(), move |ui| {
        if remove(ui, &entry.text()).is_err() {
            ask_to_unprotect(ui, sheet, true);
        }
    });
    if wrong {
        dialog.set_body(&said);
    }
    dialog.set_response_label("save", &t!("Unprotect"));
}

/// Al soltar unas celdas sobre otras con datos.
pub fn overwrite(ui: &Rc<Ui>, from: stem::core::RangeRef, to: CellRef) {
    let Some(page) = ui.page() else { return };
    let dialog = adw::AlertDialog::new(Some(&t!("Replace the Data There?")), Some(&t!("The cells where you dropped the selection already have data.")));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("replace", &t!("Replace"))]);
    dialog.set_response_appearance("replace", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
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
    ask(ui, t!("Chart Title"), t!("Apply"), &entry.clone(), &entry.clone(), move |ui| {
        ui.run("chart.set", json!({"chart": object.id, "title": entry.text().as_str()}));
    });
}

/// Las barras de error verticales de una serie, o de todas a la vez.
pub fn chart_errors(ui: &Rc<Ui>) {
    use stem::model::ErrorAmount as Amount;
    const KINDS: [&str; 5] = ["standardError", "standardDeviation", "percentage", "fixedValue", "cells"];
    let Some(page) = ui.page() else { return };
    let Some(object) = page.grid.selected_object() else { return };
    // Lo que tiene cada serie: el tipo, su cantidad y las celdas de arriba y de abajo.
    type Bars = (u32, Option<f64>, String, String);
    let (series, names, bars) = {
        let doc = page.doc.borrow();
        let Some(chart) = doc.sheet().charts.iter().find(|c| c.id == object.id) else { return };
        let series = stem::document::error_series(chart);
        let data = gridcraft_chart::resolve(doc.wb(), doc.sheet_index(), chart);
        let names: Vec<String> = series.iter().map(|i| data.series.get(*i).map(|s| s.name.clone()).unwrap_or_default()).collect();
        let read = |i: &usize| -> Option<Bars> {
            let none = String::new;
            Some(match &chart.series.get(*i)?.error_bars.iter().find(|e| !e.across)?.amount {
                Amount::StandardError => (1, None, none(), none()),
                Amount::StandardDeviation(n) => (2, Some(*n), none(), none()),
                Amount::Percentage(n) => (3, Some(*n), none(), none()),
                Amount::Fixed(n) => (4, Some(*n), none(), none()),
                Amount::Cells { plus, minus } => (5, None, plus.clone().unwrap_or_default(), minus.clone().filter(|m| Some(m) != plus.as_ref()).unwrap_or_default()),
            })
        };
        let bars: Vec<Option<Bars>> = series.iter().map(read).collect();
        (series, names, bars)
    };
    if series.is_empty() {
        return;
    }
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).width_request(340).css_classes(["boxed-list"]).build();
    let combo = |title: String, options: &[String]| {
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        adw::ComboRow::builder().title(title).model(&gtk::StringList::new(&options)).build()
    };
    let which = combo(t!("Series"), &std::iter::once(t!("All")).chain(names).collect::<Vec<_>>());
    let kind = combo(t!("Type"), &[t!("None"), t!("Standard Error"), t!("Standard Deviation"), t!("Percentage"), t!("Fixed Value"), t!("From Cells")]);
    let value = adw::SpinRow::with_range(0.0, 1e9, 1.0);
    value.set_digits(2);
    let plus = adw::EntryRow::builder().title(t!("Error Above, Such as D2:D9")).activates_default(true).build();
    let minus = adw::EntryRow::builder().title(t!("Error Below, if Different")).activates_default(true).build();
    if series.len() > 1 {
        list.append(&which);
    }
    for row in [kind.upcast_ref::<gtk::Widget>(), value.upcast_ref(), plus.upcast_ref(), minus.upcast_ref()] {
        list.append(row);
    }
    let refresh = glib::clone!(
        #[weak]
        value,
        #[weak]
        plus,
        #[weak]
        minus,
        move |kind: &adw::ComboRow| {
            let kind = kind.selected();
            value.set_visible((2..5).contains(&kind));
            value.set_title(&match kind {
                2 => t!("Number of Deviations"),
                3 => t!("Percentage"),
                _ => t!("Value"),
            });
            plus.set_visible(kind == 5);
            minus.set_visible(kind == 5);
        }
    );
    refresh(&kind);
    kind.connect_selected_notify(move |kind| refresh(kind));
    let show = glib::clone!(
        #[weak]
        kind,
        #[weak]
        value,
        #[weak]
        plus,
        #[weak]
        minus,
        #[strong]
        bars,
        move |which: usize| {
            let is = if which == 0 { bars.iter().flatten().next() } else { bars[which - 1].as_ref() };
            kind.set_selected(is.map_or(0, |b| b.0));
            value.set_value(is.and_then(|b| b.1).unwrap_or(1.0));
            plus.set_text(is.map_or("", |b| &b.2));
            minus.set_text(is.map_or("", |b| &b.3));
        }
    );
    show(0);
    // Lo habitual en Excel: un 5 % o una desviación.
    kind.connect_selected_notify(glib::clone!(
        #[weak]
        value,
        move |kind| match kind.selected() {
            3 if value.value() == 1.0 => value.set_value(5.0),
            2 | 4 if value.value() == 5.0 => value.set_value(1.0),
            _ => {}
        }
    ));
    which.connect_selected_notify(move |which| show(which.selected() as usize));
    ask(ui, t!("Error Bars"), t!("Apply"), &list.clone(), &kind.clone(), move |ui| {
        let (which, chosen) = (which.selected() as usize, kind.selected());
        let targets = if which == 0 { &bars[..] } else { &bars[which - 1..which] };
        let (plus, minus) = (plus.text().trim().to_string(), minus.text().trim().to_string());
        let new: Option<Bars> = match chosen {
            0 => None,
            1 => Some((1, None, String::new(), String::new())),
            5 => Some((5, None, plus.clone(), minus.clone())),
            _ => Some((chosen, Some(value.value()), String::new(), String::new())),
        };
        if targets.iter().all(|b| *b == new) {
            return;
        }
        let mut params = json!({"chart": object.id, "element": "errorBars", "on": chosen > 0});
        if which > 0 {
            params["series"] = series[which - 1].into();
        }
        if let Some((kind, value, ..)) = new {
            params["type"] = KINDS[kind as usize - 1].into();
            if let Some(value) = value {
                params["value"] = value.into();
            }
            if kind == 5 {
                if !plus.is_empty() {
                    params["plus"] = plus.into();
                }
                if !minus.is_empty() {
                    params["minus"] = minus.into();
                }
            }
        }
        ui.run("chart.addElement", params);
    });
}

/// La línea de tendencia de una serie, o de todas a la vez.
pub fn chart_trendline(ui: &Rc<Ui>) {
    use stem::model::{Trendline, TrendlineKind as Kind};
    const KINDS: [&str; 6] = ["linear", "exponential", "logarithmic", "polynomial", "power", "movingAverage"];
    let Some(page) = ui.page() else { return };
    let Some(object) = page.grid.selected_object() else { return };
    let (series, names, lines) = {
        let doc = page.doc.borrow();
        let Some(chart) = doc.sheet().charts.iter().find(|c| c.id == object.id) else { return };
        let series = stem::document::trend_series(chart);
        let data = gridcraft_chart::resolve(doc.wb(), doc.sheet_index(), chart);
        let names: Vec<String> = series.iter().map(|i| data.series.get(*i).map(|s| s.name.clone()).unwrap_or_default()).collect();
        let lines: Vec<Option<Trendline>> = series.iter().map(|i| chart.series[*i].trendlines.first().cloned()).collect();
        (series, names, lines)
    };
    if series.is_empty() {
        return;
    }
    let several = series.len() > 1;
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).width_request(340).css_classes(["boxed-list"]).build();
    let combo = |title: String, options: &[String]| {
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        adw::ComboRow::builder().title(title).model(&gtk::StringList::new(&options)).build()
    };
    let which = combo(t!("Series"), &std::iter::once(t!("All")).chain(names).collect::<Vec<_>>());
    let kind = combo(t!("Type"), &[t!("None"), t!("Linear"), t!("Exponential"), t!("Logarithmic"), t!("Polynomial"), t!("Power"), t!("Moving Average")]);
    let order = adw::SpinRow::with_range(2.0, 6.0, 1.0);
    order.set_title(&t!("Degree"));
    let period = adw::SpinRow::with_range(2.0, 255.0, 1.0);
    period.set_title(&t!("Points to Average"));
    let equation = adw::SwitchRow::builder().title(t!("Show Equation")).build();
    let squared = adw::SwitchRow::builder().title(t!("Show R²")).build();
    if several {
        list.append(&which);
    }
    for row in [kind.upcast_ref::<gtk::Widget>(), order.upcast_ref(), period.upcast_ref(), equation.upcast_ref(), squared.upcast_ref()] {
        list.append(row);
    }
    kind.connect_selected_notify(glib::clone!(
        #[weak]
        order,
        #[weak]
        period,
        #[weak]
        equation,
        #[weak]
        squared,
        move |kind| {
            let kind = kind.selected();
            order.set_visible(kind == 4);
            period.set_visible(kind == 6);
            // La media móvil no tiene ecuación.
            equation.set_visible((1..6).contains(&kind));
            squared.set_visible((1..6).contains(&kind));
        }
    ));
    let show = glib::clone!(
        #[weak]
        kind,
        #[weak]
        order,
        #[weak]
        period,
        #[weak]
        equation,
        #[weak]
        squared,
        #[strong]
        lines,
        move |which: usize| {
            let line = if which == 0 { lines.iter().flatten().next() } else { lines[which - 1].as_ref() };
            kind.set_selected(match line.map(|l| l.kind) {
                None => 0,
                Some(Kind::Linear) => 1,
                Some(Kind::Exponential) => 2,
                Some(Kind::Logarithmic) => 3,
                Some(Kind::Polynomial(_)) => 4,
                Some(Kind::Power) => 5,
                Some(Kind::MovingAverage(_)) => 6,
            });
            order.set_value(if let Some(Kind::Polynomial(n)) = line.map(|l| l.kind) { n.into() } else { 2.0 });
            period.set_value(if let Some(Kind::MovingAverage(n)) = line.map(|l| l.kind) { n.into() } else { 2.0 });
            equation.set_active(line.is_some_and(|l| l.display_equation));
            squared.set_active(line.is_some_and(|l| l.display_r_squared));
        }
    );
    kind.notify("selected");
    show(0);
    which.connect_selected_notify(move |which| show(which.selected() as usize));
    ask(ui, t!("Trendline"), t!("Apply"), &list.clone(), &kind.clone(), move |ui| {
        let (which, chosen) = (which.selected() as usize, kind.selected() as usize);
        let targets = if which == 0 { &lines[..] } else { &lines[which - 1..which] };
        let mut params = json!({"chart": object.id, "on": chosen > 0});
        if which > 0 {
            params["series"] = series[which - 1].into();
        }
        if chosen > 0 {
            let (order, period) = (order.value() as u32, period.value() as u32);
            let (equation, squared) = (chosen < 6 && equation.is_active(), chosen < 6 && squared.is_active());
            let new = match chosen {
                1 => Kind::Linear,
                2 => Kind::Exponential,
                3 => Kind::Logarithmic,
                4 => Kind::Polynomial(order as u8),
                5 => Kind::Power,
                _ => Kind::MovingAverage(period),
            };
            let same = |l: &Option<Trendline>| l.as_ref().is_some_and(|l| (l.kind, l.display_equation, l.display_r_squared) == (new, equation, squared));
            if targets.iter().all(same) {
                return;
            }
            params["type"] = KINDS[chosen - 1].into();
            params["order"] = order.into();
            params["period"] = period.into();
            params["displayEquation"] = equation.into();
            params["displayRSquared"] = squared.into();
        } else if targets.iter().all(Option::is_none) {
            return;
        }
        ui.run("chart.trendline", params);
    });
}

pub fn about(ui: &Rc<Ui>) {
    let comments = t!("Spreadsheets for GNOME, compatible with Excel");
    let about = posy_ui::About {
        name: "Stem",
        id: super::app_id(),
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
                (t!("Copy Formatting"), "<Control><Shift>c"),
                (t!("Find in Workbook"), "<Control>f"),
                (t!("Replace"), "<Control>h"),
                (t!("Spelling"), "F7"),
                (t!("Previous or Next Sheet"), "<Control>Page_Up <Control>Page_Down"),
                (t!("Move the Sheet Selected in the Sidebar"), "<Alt>Up <Alt>Down"),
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
                (t!("Today’s Date"), "<Control>semicolon"),
                (t!("Number Format"), "<Control>1"),
                (t!("Filter"), "<Control><Shift>l"),
                (t!("Group Rows or Columns"), "<Shift><Alt>Right"),
                (t!("Ungroup Rows or Columns"), "<Shift><Alt>Left"),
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
                (t!("Charts, Images and Shapes, One After Another"), "<Control><Alt>5 Tab"),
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
    posy_ui::shortcuts::show(&ui.window, &groups);
}
