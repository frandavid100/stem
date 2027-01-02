//! El diálogo de las tablas dinámicas: qué va en filas, columnas, valores y filtros.
use super::{
    hear,
    ui::{Page, Ui},
};
use adw::prelude::*;
use gtk::{gdk, gio, glib, pango};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use stem::{
    document::Document,
    pivots::{self, Area, FUNCTIONS, Plan, function_name, group_name},
    t,
};

/// Los datos de un filtro que se enseñan para marcar; con más, el panel no cabría en la memoria.
const MOST_ITEMS: usize = 1000;

/// La de la celda activa, por su número.
fn with(ui: &Rc<Ui>, change: impl FnOnce(&mut Document, (usize, usize)) -> Result<(), String>) {
    let Some(page) = ui.page().filter(|p| p.grid.commit(false)) else { return };
    let at = {
        let doc = page.doc.borrow();
        pivots::at(&doc, doc.selection().active)
    };
    if let Some(at) = at {
        let result = change(&mut page.doc.borrow_mut(), at);
        ui.finish(&page, result.map(|()| serde_json::Value::Null));
    }
}

pub fn refresh(ui: &Rc<Ui>) {
    with(ui, Document::refresh_pivot);
}

pub fn sort(ui: &Rc<Ui>, descending: bool) {
    with(ui, |doc, at| doc.sort_pivot(at, descending));
}

pub fn delete(ui: &Rc<Ui>) {
    with(ui, Document::delete_pivot);
}

/// Crea una con la lista en la que se está, o cambia la que hay en la celda activa.
pub fn edit(ui: &Rc<Ui>) {
    let Some(page) = ui.page().filter(|p| p.grid.commit(false)) else { return };
    let plan = {
        let doc = page.doc.borrow();
        match pivots::at(&doc, doc.selection().active) {
            Some(at) => Plan::of(&doc, at),
            None => Plan::new(&doc),
        }
    };
    let plan = match plan {
        Ok(plan) => plan,
        Err(e) => return ui.toast(&e),
    };
    let cancel = gtk::Button::with_label(&t!("Cancel"));
    let save = gtk::Button::builder().label(if plan.is_new() { t!("Create") } else { t!("Apply") }).css_classes(["suggested-action"]).build();
    let header = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&save);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    let clamp = adw::Clamp::builder().child(&content).maximum_size(560).margin_top(12).margin_bottom(24).margin_start(12).margin_end(12).build();
    let scrolled = gtk::ScrolledWindow::builder().child(&clamp).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).build();
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&scrolled));
    let view = adw::ToolbarView::builder().content(&toasts).build();
    view.add_top_bar(&header);
    let dialog = adw::Dialog::builder().title(t!("Pivot Table")).content_width(440).content_height(520).child(&view).default_widget(&save).build();

    let form = Rc::new(Form { page: page.clone(), plan: RefCell::new(plan), save: save.clone(), sections: RefCell::default() });
    for area in Area::ALL {
        let section = form.section(area);
        content.append(&section);
    }
    form.fill(None);
    cancel.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    save.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        #[strong]
        form,
        #[strong]
        ui,
        move |_| {
            let result = form.page.doc.borrow_mut().put_pivot(&form.plan.borrow());
            match result {
                Ok(()) => {
                    ui.finish(&form.page, Ok(serde_json::Value::Null));
                    dialog.close();
                }
                // El diálogo sigue abierto para poder cambiar lo que no cabe.
                Err(e) => toasts.add_toast(adw::Toast::builder().title(&e).use_markup(false).build()),
            }
        }
    ));
    // Los controles guardan el formulario, y el formulario los controles.
    dialog.connect_closed(move |_| form.sections.borrow_mut().clear());
    dialog.set_focus(Some(&save));
    dialog.present(Some(&ui.window));
}

struct Form {
    page: Rc<Page>,
    plan: RefCell<Plan>,
    save: gtk::Button,
    sections: RefCell<Vec<Section>>,
}

struct Section {
    area: Area,
    add: gtk::MenuButton,
    list: gtk::ListBox,
}

impl Form {
    /// El título de una parte, con su botón de añadir, y lo que hay en ella.
    fn section(self: &Rc<Self>, area: Area) -> gtk::Box {
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        head.append(&gtk::Label::builder().label(area.name()).xalign(0.0).hexpand(true).css_classes(["heading"]).build());
        let label = match area {
            Area::Rows => t!("Add to Rows"),
            Area::Columns => t!("Add to Columns"),
            Area::Values => t!("Add to Values"),
            Area::Filters => t!("Add to Filters"),
        };
        let add = gtk::MenuButton::builder().icon_name("list-add-symbolic").tooltip_text(label).css_classes(["flat"]).build();
        let action = gio::SimpleAction::new("field", Some(glib::VariantTy::UINT64));
        action.connect_activate(glib::clone!(
            #[weak(rename_to = form)]
            self,
            move |_, field| {
                let Some(field) = field.and_then(|f| f.get::<u64>()) else { return };
                form.plan.borrow_mut().add(area, field as usize);
                let last = form.plan.borrow().names(area).len().saturating_sub(1);
                form.fill_later(area, last);
            }
        ));
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&action);
        add.insert_action_group("add", Some(&actions));
        // Se llena al abrirse: cambia con lo que hay en las demás partes.
        add.set_create_popup_func(glib::clone!(
            #[weak(rename_to = form)]
            self,
            move |button| {
                let (plan, menu) = (form.plan.borrow(), gio::Menu::new());
                for i in plan.offered(area) {
                    let item = gio::MenuItem::new(Some(&plan.fields[i].name.replace('\n', " ").replace('_', "__")), None);
                    item.set_action_and_target_value(Some("add.field"), Some(&(i as u64).to_variant()));
                    menu.append_item(&item);
                }
                button.set_menu_model(Some(&menu));
            }
        ));
        head.append(&add);
        let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        list.update_property(&[gtk::accessible::Property::Label(&area.name())]);
        let all = gtk::Box::new(gtk::Orientation::Vertical, 6);
        all.append(&head);
        all.append(&list);
        self.sections.borrow_mut().push(Section { area, add, list });
        all
    }

    /// Escribe las cuatro listas otra vez y lleva el teclado a la fila que se ha tocado.
    fn fill(self: &Rc<Self>, focus: Option<(Area, usize)>) {
        let mut focused = None;
        for section in self.sections.borrow().iter() {
            section.list.remove_all();
            let names = self.plan.borrow().names(section.area);
            section.list.set_visible(!names.is_empty());
            for (i, name) in names.iter().enumerate() {
                let row = self.row(section, name, i);
                section.list.append(&row);
                if focus == Some((section.area, i)) {
                    focused = Some(row);
                }
            }
            section.add.set_sensitive(!self.plan.borrow().offered(section.area).is_empty());
            if focus.is_some_and(|(area, i)| area == section.area && i >= names.len()) {
                section.add.grab_focus();
            }
        }
        self.save.set_sensitive(self.plan.borrow().is_ready());
        if let Some(row) = focused {
            row.grab_focus();
        }
    }

    fn row(self: &Rc<Self>, section: &Section, name: &str, index: usize) -> adw::ActionRow {
        let area = section.area;
        let row = adw::ActionRow::builder().title(name.replace('\n', " ")).use_markup(false).title_lines(1).focusable(true).build();
        match area {
            Area::Values => row.add_suffix(&self.function(index)),
            Area::Filters => row.add_suffix(&self.filter(index)),
            Area::Rows | Area::Columns => {
                if let Some(choice) = self.dates(area, index) {
                    row.add_suffix(&choice);
                }
            }
        }
        let remove = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(t!("Remove")).valign(gtk::Align::Center).css_classes(["flat", "circular"]).build();
        remove.update_property(&[gtk::accessible::Property::Label(&t!("Remove {name}", name = name))]);
        remove.connect_clicked(glib::clone!(
            #[weak(rename_to = form)]
            self,
            move |_| {
                form.plan.borrow_mut().remove(area, index);
                form.fill_later(area, index);
            }
        ));
        row.add_suffix(&remove);
        self.reorder(section, &row, index);
        row
    }

    /// Cuando acabe de atenderse a la fila que se va a quitar.
    fn fill_later(self: &Rc<Self>, area: Area, index: usize) {
        glib::idle_add_local_once(glib::clone!(
            #[weak(rename_to = form)]
            self,
            move || {
                let last = form.plan.borrow().names(area).len();
                form.fill(Some((area, if last == 0 { 0 } else { index.min(last - 1) })));
            }
        ));
    }

    /// Lo que se calcula con un valor.
    fn function(self: &Rc<Self>, index: usize) -> gtk::DropDown {
        let now = self.plan.borrow().table.values[index].func;
        let mut functions = FUNCTIONS.to_vec();
        if !functions.contains(&now) {
            functions.push(now);
        }
        let names: Vec<String> = functions.iter().map(|f| function_name(*f)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let choice = drop_down(&names, functions.iter().position(|f| *f == now), &t!("Calculate"));
        choice.connect_selected_notify(glib::clone!(
            #[weak(rename_to = form)]
            self,
            move |choice| {
                if let Some(f) = functions.get(choice.selected() as usize) {
                    form.plan.borrow_mut().set_function(index, *f);
                }
            }
        ));
        choice
    }

    /// Cómo se agrupa una fecha; en lo demás no hay nada que elegir.
    fn dates(self: &Rc<Self>, area: Area, index: usize) -> Option<gtk::DropDown> {
        let plan = self.plan.borrow();
        let (groups, now) = (plan.date_groups(area, index), plan.date_group(area, index));
        if groups.is_empty() {
            return None;
        }
        let names: Vec<String> = groups.iter().map(|g| group_name(*g)).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let choice = drop_down(&names, groups.iter().position(|g| *g == now), &t!("Group Dates"));
        choice.connect_selected_notify(glib::clone!(
            #[weak(rename_to = form)]
            self,
            move |choice| {
                if let Some(group) = groups.get(choice.selected() as usize) {
                    // Puede haber entrado antes otra fila, la de los años.
                    let index = form.plan.borrow_mut().set_date_group(area, index, *group);
                    form.fill_later(area, index);
                }
            }
        ));
        Some(choice)
    }

    /// Lo que deja pasar un filtro: todo, o lo que se marque.
    fn filter(self: &Rc<Self>, index: usize) -> gtk::MenuButton {
        let button = gtk::MenuButton::builder().valign(gtk::Align::Center).css_classes(["flat"]).always_show_arrow(true).build();
        let label = gtk::Label::builder().ellipsize(pango::EllipsizeMode::End).max_width_chars(18).build();
        button.set_child(Some(&label));
        let field = self.plan.borrow().names(Area::Filters)[index].clone();
        label.connect_label_notify(glib::clone!(
            #[weak]
            button,
            move |label| hear::name_button(&button, &format!("{field}, {}", label.label()))
        ));
        label.set_text(&self.passes(index));
        let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(6).margin_bottom(6).margin_start(6).margin_end(12).build();
        let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).propagate_natural_width(true).max_content_height(300).build();
        let popover = gtk::Popover::builder().child(&scrolled).build();
        popover.connect_map(glib::clone!(
            #[weak]
            list,
            move |_| {
                list.child_focus(gtk::DirectionType::TabForward);
            }
        ));
        button.set_popover(Some(&popover));
        // Antes de abrirse, para que el teclado encuentre ya las casillas.
        button.set_create_popup_func(glib::clone!(
            #[weak(rename_to = form)]
            self,
            move |_| form.offer(&list, &label, index)
        ));
        button
    }

    fn passes(&self, index: usize) -> String {
        match self.plan.borrow().selected(index) {
            None => t!("Everything"),
            Some(some) if some.len() == 1 => some.concat(),
            Some(some) => t!("{n} selected", n = some.len()),
        }
    }

    fn offer(self: &Rc<Self>, list: &gtk::Box, label: &gtk::Label, index: usize) {
        let items = self.plan.borrow().items(&self.page.doc.borrow(), index);
        while let Some(old) = list.first_child() {
            list.remove(&old);
        }
        let all = gtk::CheckButton::with_label(&t!("Everything"));
        list.append(&all);
        let checks: Rc<Vec<gtk::CheckButton>> = Rc::new(
            items
                .iter()
                .take(MOST_ITEMS)
                .map(|item| {
                    let text = gtk::Label::builder().label(item.shown.replace('\n', " ")).xalign(0.0).ellipsize(pango::EllipsizeMode::End).max_width_chars(40).build();
                    let check = gtk::CheckButton::builder().child(&text).active(item.on).build();
                    list.append(&check);
                    check
                })
                .collect(),
        );
        let items = Rc::new(items);
        let busy = Rc::new(Cell::new(false));
        let show_all = {
            let (all, checks) = (all.downgrade(), Rc::downgrade(&checks));
            move || {
                let (Some(all), Some(checks)) = (all.upgrade(), checks.upgrade()) else { return };
                let on = checks.iter().filter(|c| c.is_active()).count();
                all.set_active(on == checks.len());
                all.set_inconsistent(on > 0 && on < checks.len());
            }
        };
        show_all();
        let read = glib::clone!(
            #[weak(rename_to = form)]
            self,
            #[weak]
            label,
            #[strong]
            checks,
            move || {
                let on = |i: usize| checks.get(i).map_or(items[i].on, |c| c.is_active());
                let some: Vec<String> = (0..items.len()).filter(|i| on(*i)).map(|i| items[i].label.clone()).collect();
                // Sin nada marcado no habría tabla: se deja pasar todo.
                let every = some.is_empty() || some.len() == items.len();
                form.plan.borrow_mut().set_filter(index, (!every).then_some(some));
                label.set_text(&form.passes(index));
            }
        );
        for check in checks.iter() {
            let (busy, show_all, read) = (busy.clone(), show_all.clone(), read.clone());
            check.connect_toggled(move |_| {
                if !busy.replace(true) {
                    show_all();
                    read();
                    busy.set(false);
                }
            });
        }
        all.connect_toggled(move |all| {
            if !busy.replace(true) {
                all.set_inconsistent(false);
                checks.iter().for_each(|c| c.set_active(all.is_active()));
                read();
                busy.set(false);
            }
        });
    }

    /// Cambiar el orden, arrastrando o con Alt y las flechas, como en «Personalizar la barra».
    fn reorder(self: &Rc<Self>, section: &Section, row: &adw::ActionRow, index: usize) {
        let (area, list) = (section.area, section.list.downgrade());
        let hint = t!("Drag, or press Alt+Up or Alt+Down, to change the order");
        let handle = gtk::Image::builder().icon_name("list-drag-handle-symbolic").width_request(24).height_request(24).tooltip_text(&hint).build();
        handle.set_cursor_from_name(Some("grab"));
        row.add_prefix(&handle);
        row.update_property(&[gtk::accessible::Property::Description(&hint)]);
        let to = Rc::new(glib::clone!(
            #[weak(rename_to = form)]
            self,
            move |to: usize| {
                let count = form.plan.borrow().names(area).len();
                if to < count && to != index {
                    form.plan.borrow_mut().shift(area, index, to);
                    form.fill_later(area, to);
                }
            }
        ));
        let keys = gtk::EventControllerKey::new();
        let go = to.clone();
        keys.connect_key_pressed(move |_, key, _, state| {
            let place = match key {
                _ if !state.contains(gdk::ModifierType::ALT_MASK) => return glib::Propagation::Proceed,
                gdk::Key::Up | gdk::Key::KP_Up => index.checked_sub(1),
                gdk::Key::Down | gdk::Key::KP_Down => Some(index + 1),
                _ => return glib::Propagation::Proceed,
            };
            if let Some(place) = place {
                go(place);
            }
            glib::Propagation::Stop
        });
        row.add_controller(keys);
        let drag = gtk::GestureDrag::builder().button(gdk::BUTTON_PRIMARY).propagation_phase(gtk::PropagationPhase::Capture).build();
        let start = Rc::new(Cell::new(None::<f64>));
        let clear = {
            let list = list.clone();
            move || {
                let first = list.upgrade().and_then(|l| l.first_child());
                for row in std::iter::successors(first, |r| r.next_sibling()) {
                    row.remove_css_class("posy-drop-before");
                    row.remove_css_class("posy-drop-after");
                }
            }
        };
        let under = {
            let (list, start) = (list.clone(), start.clone());
            move |dy: f64| list.upgrade()?.row_at_y((start.get()? + dy).round() as i32)
        };
        let begin = start.clone();
        drag.connect_drag_begin(move |drag, _, y| {
            if let (Some(list), Some(handle)) = (list.upgrade(), drag.widget())
                && let Some(bounds) = handle.compute_bounds(&list)
            {
                begin.set(Some(f64::from(bounds.y()) + y));
                drag.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        let (marks, below) = (clear.clone(), under.clone());
        drag.connect_drag_update(move |_, _, dy| {
            marks();
            if let Some(row) = below(dy).filter(|r| r.index() != index as i32) {
                row.add_css_class(if row.index() < index as i32 { "posy-drop-before" } else { "posy-drop-after" });
            }
        });
        let marks = clear.clone();
        drag.connect_drag_end(move |_, _, dy| {
            marks();
            let row = under(dy);
            start.set(None);
            if let Some(row) = row {
                to(row.index() as usize);
            }
        });
        drag.connect_cancel(move |_, _| clear());
        handle.add_controller(drag);
    }
}

fn drop_down(names: &[&str], now: Option<usize>, label: &str) -> gtk::DropDown {
    let choice = gtk::DropDown::from_strings(names);
    choice.set_valign(gtk::Align::Center);
    choice.add_css_class("flat");
    choice.set_selected(now.unwrap_or(0) as u32);
    choice.update_property(&[gtk::accessible::Property::Label(label)]);
    choice
}
