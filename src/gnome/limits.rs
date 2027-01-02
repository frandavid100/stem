//! Lo que admite una celda: desplegar su lista, avisar de lo que no admite y cambiarlo.
use super::{
    hear,
    ui::{Ui, close},
};
use adw::prelude::*;
use gtk::{gdk, glib};
use std::{cell::RefCell, rc::Rc};
use stem::{
    core::CellRef,
    engine::cmd::data::filter_list_items,
    limits::{self, Choice, Form, Others, Refusal},
    model::ValidationKind as Kind,
    t,
};

/// Las filas que se enseñan a la vez; las demás se encuentran escribiendo.
const MAX_ROWS: usize = 500;
/// Una lista más larga se puede filtrar.
const SHORT: usize = 10;

/// Despliega la lista de una celda.
pub fn choose(ui: &Rc<Ui>, cell: CellRef, at: gdk::Rectangle) {
    let Some(page) = ui.page() else { return };
    let (found, now) = {
        let doc = page.doc.borrow();
        let Some(limit) = limits::list_at(doc.sheet(), cell) else { return };
        let found = limits::choices(doc.wb(), doc.sheet_index(), cell, limit);
        let now = found.find(&doc.sheet().value(cell)).cloned();
        (found, now)
    };
    if found.list.is_empty() {
        return ui.toast(&t!("The list of this cell is empty"));
    }
    let (choices, labels): (Rc<[Choice]>, Vec<String>) = (found.list.iter().cloned().collect(), found.list.iter().map(|c| c.label.clone()).collect());
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["navigation-sidebar"]).build();
    let shown: Rc<RefCell<Vec<usize>>> = Rc::default();
    let fill = glib::clone!(
        #[weak]
        list,
        #[strong]
        shown,
        #[strong]
        choices,
        move |typed: &str| {
            list.remove_all();
            let rows = filter_list_items(&labels, typed, MAX_ROWS);
            for i in &rows {
                let name = choices[*i].label.replace('\n', " ");
                let label = gtk::Label::builder().label(&name).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(50).build();
                list.append(&hear::row(&label, &name, ""));
            }
            let chosen = rows.iter().position(|i| now.as_ref() == Some(&choices[*i])).unwrap_or(0);
            list.select_row(list.row_at_index(chosen as i32).as_ref());
            shown.replace(rows);
        }
    );
    fill("");
    // Al menos tan ancha como la celda.
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).width_request((at.width() - 12).clamp(120, 400)).build();
    let search = gtk::SearchEntry::builder().placeholder_text(t!("Find")).build();
    search.update_property(&[gtk::accessible::Property::Label(&t!("Find"))]);
    let long = choices.len() > SHORT;
    if long {
        content.append(&search);
    }
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).propagate_natural_width(true).max_content_height(300).build();
    content.append(&scrolled);
    search.connect_search_changed(move |s| fill(&s.text()));
    search.connect_stop_search(|s| close(s));
    search.connect_activate(glib::clone!(
        #[weak]
        list,
        move |_| {
            if let Some(row) = list.selected_row() {
                row.activate();
            }
        }
    ));
    // Desde la búsqueda, las flechas pasan a la lista.
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        list,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, _| {
            if !matches!(key, gdk::Key::Down | gdk::Key::KP_Down) {
                return glib::Propagation::Proceed;
            }
            let next = list.selected_row().map_or(0, |r| r.index() + 1);
            if let Some(row) = list.row_at_index(next).or_else(|| list.selected_row()) {
                list.select_row(Some(&row));
                row.grab_focus();
            }
            glib::Propagation::Stop
        }
    ));
    search.add_controller(keys);
    list.connect_row_activated(glib::clone!(
        #[weak]
        ui,
        #[weak]
        page,
        move |list, row| {
            let Some(choice) = shown.borrow().get(row.index() as usize).map(|i| choices[*i].clone()) else { return };
            close(list);
            let result = page.doc.borrow_mut().choose(cell, &choice);
            ui.finish(&page, result.map(|()| serde_json::Value::Null));
            page.grid.grab_focus();
        }
    ));
    let popover = gtk::Popover::builder().child(&content).build();
    super::ui::popup(&popover, &page.grid, at.x() as f64, (at.y() + at.height()) as f64);
    if long {
        search.grab_focus();
    } else if let Some(row) = list.selected_row() {
        row.grab_focus();
    }
    // La fila elegida ya tiene sitio: se deja a la vista.
    glib::idle_add_local_once(move || {
        if let Some(r) = list.selected_row().and_then(|row| row.compute_bounds(&list)) {
            let a = scrolled.vadjustment();
            a.clamp_page(r.y() as f64, (r.y() + r.height()) as f64);
        }
    });
}

/// La celda no admite lo escrito. Mientras se pregunta, sigue sin guardarse.
pub fn refused(ui: &Rc<Ui>, refusal: Refusal) {
    let Some(page) = ui.page() else { return };
    let dialog = adw::AlertDialog::new(Some(&refusal.title), Some(&refusal.message));
    if refusal.may {
        dialog.add_responses(&[("edit", &t!("Keep Editing")), ("keep", &t!("Enter Anyway"))]);
    } else {
        dialog.add_responses(&[("discard", &t!("Discard")), ("edit", &t!("Keep Editing"))]);
        dialog.set_response_appearance("edit", adw::ResponseAppearance::Suggested);
    }
    dialog.set_default_response(Some("edit"));
    dialog.set_close_response("edit");
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        match dialog.choose_future(Some(&ui.window)).await.as_str() {
            "keep" => page.grid.commit_anyway(),
            "discard" => page.grid.cancel(),
            _ => {
                ui.take_keyboard();
            }
        }
    });
}

fn kind_names() -> [String; 8] {
    [t!("Any Value"), t!("A List"), t!("Whole Numbers"), t!("Numbers"), t!("Dates"), t!("Times"), t!("Text of a Certain Length"), t!("What Meets a Formula")]
}

/// Cambia lo que admiten las celdas elegidas.
pub fn edit(ui: &Rc<Ui>) {
    let Some(page) = ui.page().filter(|p| p.grid.selected_object().is_none()) else { return };
    if page.grid.is_editing() && !page.grid.commit(false) {
        return;
    }
    let (was, form) = {
        let doc = page.doc.borrow();
        let was = limits::start(doc.sheet(), &doc.selection().ranges, doc.selection().active);
        let form = Form::of(doc.wb(), doc.sheet_index(), &was);
        (was, form)
    };
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).width_request(380).css_classes(["boxed-list"]).build();
    let combo = |title: String, options: &[String]| {
        let options: Vec<&str> = options.iter().map(String::as_str).collect();
        adw::ComboRow::builder().title(title).model(&gtk::StringList::new(&options)).build()
    };
    let entry = |title: String, text: &str| {
        let row = adw::EntryRow::builder().title(title).activates_default(true).build();
        row.set_text(text);
        row
    };
    let cells = entry(t!("Cells"), &form.cells);
    let kind = combo(t!("Allow"), &kind_names());
    let op = combo(
        t!("Condition"),
        &[t!("Between"), t!("Not Between"), t!("Equal To"), t!("Different From"), t!("Greater Than"), t!("Less Than"), t!("At Least"), t!("At Most")],
    );
    let first = entry(String::new(), &form.first);
    let second = entry(t!("Maximum"), &form.second);
    let others = combo(t!("Other Values"), &[t!("Reject"), t!("Ask First"), t!("Allow")]);
    let refusal = entry(t!("When Something Else Is Entered"), &form.refusal);
    let hint = entry(t!("When the Cell Is Selected"), &form.hint);
    // Lo que admite Excel.
    for row in [&refusal, &hint] {
        if let Some(text) = row.delegate().and_downcast::<gtk::Text>().filter(|t| t.text().chars().count() <= 255) {
            text.set_max_length(255);
        }
    }
    let messages = adw::ExpanderRow::builder().title(t!("Messages")).expanded(!form.refusal.is_empty() || !form.hint.is_empty()).build();
    messages.add_row(&hint);
    messages.add_row(&refusal);
    for row in [cells.upcast_ref::<gtk::Widget>(), kind.upcast_ref(), op.upcast_ref(), first.upcast_ref(), second.upcast_ref(), others.upcast_ref(), messages.upcast_ref()] {
        list.append(row);
    }
    kind.set_selected(limits::KINDS.iter().position(|k| *k == form.kind).unwrap_or(0) as u32);
    op.set_selected(limits::OPERATORS.iter().position(|o| *o == form.op).unwrap_or(0) as u32);
    others.set_selected(form.others as u32);
    let problem = gtk::Label::builder().wrap(true).xalign(0.0).max_width_chars(44).css_classes(["error", "caption"]).margin_start(12).margin_end(12).build();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 9);
    content.append(&list);
    content.append(&problem);

    let dialog = adw::AlertDialog::new(Some(&t!("Allowed Values")), None);
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("save", &t!("Apply"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_focus(Some(&kind));

    // Lo que dice el diálogo en este momento.
    let now = {
        let (cells, kind, op, first, second, others, refusal, hint) =
            (cells.clone(), kind.clone(), op.clone(), first.clone(), second.clone(), others.clone(), refusal.clone(), hint.clone());
        Rc::new(move || Form {
            cells: cells.text().trim().into(),
            kind: limits::KINDS[(kind.selected() as usize).min(7)],
            op: limits::OPERATORS[(op.selected() as usize).min(7)],
            first: first.text().into(),
            second: second.text().into(),
            others: [Others::Reject, Others::Ask, Others::Allow][(others.selected() as usize).min(2)],
            refusal: refusal.text().into(),
            hint: hint.text().into(),
        })
    };
    let refresh: Rc<dyn Fn()> = {
        let (now, was, page) = (now.clone(), was.clone(), page.clone());
        let (cells, op, first, second, others, refusal, problem) = (cells.clone(), op.clone(), first.clone(), second.clone(), others.clone(), refusal.clone(), problem.clone());
        let dialog = dialog.downgrade();
        Rc::new(move || {
            let form = now();
            let limited = !matches!(form.kind, Kind::Any | Kind::List | Kind::Custom);
            let two = limited && limits::takes_two(form.op);
            op.set_visible(limited);
            first.set_visible(form.kind != Kind::Any);
            second.set_visible(two);
            others.set_visible(form.kind != Kind::Any);
            refusal.set_visible(form.kind != Kind::Any && form.others != Others::Allow);
            first.set_title(&match form.kind {
                Kind::List => t!("Values, or Cells Such as D2:D9"),
                Kind::Custom => t!("Formula for the First Cell"),
                _ if two => t!("Minimum"),
                _ => t!("Value"),
            });
            let doc = page.doc.borrow();
            let result = form.read(doc.wb(), doc.sheet_index(), &was);
            problem.set_visible(result.as_ref().is_err_and(|e| !e.is_empty()));
            let why = result.as_ref().err().map_or("", String::as_str);
            problem.set_label(why);
            for text in [&cells, &first, &second].into_iter().filter_map(|row| row.delegate()) {
                text.update_property(&[gtk::accessible::Property::Description(why)]);
            }
            if let Some(dialog) = dialog.upgrade() {
                dialog.set_response_enabled("save", result.is_ok());
            }
        })
    };
    refresh();
    for row in [&kind, &op, &others] {
        let refresh = refresh.clone();
        row.connect_selected_notify(move |_| refresh());
    }
    // Lo escrito para un tipo no vale para otro.
    kind.connect_selected_notify(glib::clone!(
        #[weak]
        first,
        #[weak]
        second,
        #[strong]
        form,
        move |kind| {
            let same = limits::KINDS.get(kind.selected() as usize) == Some(&form.kind);
            first.set_text(if same { &form.first } else { "" });
            second.set_text(if same { &form.second } else { "" });
        }
    ));
    for row in [&cells, &first, &second] {
        let refresh = refresh.clone();
        row.connect_changed(move |_| refresh());
    }
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let answer = dialog.choose_future(Some(&ui.window)).await;
        // Si el cursor estaba en un texto del diálogo, GTK no sabe a dónde devolver el teclado.
        glib::idle_add_local_once(glib::clone!(
            #[weak]
            ui,
            move || ui.take_keyboard()
        ));
        if answer != "save" {
            return;
        }
        let new = {
            let doc = page.doc.borrow();
            now().read(doc.wb(), doc.sheet_index(), &was)
        };
        let Ok(new) = new else { return };
        if new != was {
            let result = page.doc.borrow_mut().set_limit(&was, new);
            ui.finish(&page, result.map(|()| serde_json::Value::Null));
        }
    });
}
