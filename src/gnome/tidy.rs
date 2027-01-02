//! Diálogos para ordenar por varias columnas, quitar filas repetidas y separar un texto.
use super::{hear, ui::Ui};
use adw::prelude::*;
use gtk::glib;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use stem::{core::RangeRef, t, tidy::{self, Block, SEPARATORS}};

/// Filas de ejemplo en la vista previa.
const SAMPLE: usize = 4;
/// A partir de cuántas columnas se ofrece marcarlas todas de una vez.
const MANY: usize = 5;

fn dialog(title: &str, body: Option<&str>, label: &str, child: &impl IsA<gtk::Widget>) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(Some(title), body);
    dialog.set_extra_child(Some(child));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("do", label)]);
    dialog.set_default_response(Some("do"));
    dialog.set_close_response("cancel");
    dialog
}

fn answer(ui: &Rc<Ui>, dialog: adw::AlertDialog, done: impl FnOnce(&Rc<Ui>) + 'static) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&ui.window)).await == "do" {
            done(&ui);
        }
    });
}

fn list() -> gtk::ListBox {
    gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build()
}

/// Una lista que puede ser más alta que el diálogo: se desplaza dentro de su marco, que conserva las
/// cuatro esquinas redondas.
pub(super) fn scrolled_card(list: &gtk::ListBox, height: i32) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder()
        .child(list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(height)
        .css_classes(["card"])
        .overflow(gtk::Overflow::Hidden)
        .build()
}

/// Los datos con los que se trabaja, con la celda que se esté escribiendo ya terminada.
fn block(ui: &Rc<Ui>) -> Option<Block> {
    let page = ui.page()?;
    if page.grid.is_editing() && !page.grid.commit(false) {
        return None;
    }
    let block = page.doc.borrow().block().filter(|b| b.range.height() > 1);
    if block.is_none() {
        ui.toast(&t!("Select some data first"));
    }
    block
}

/// Las dos dudas sobre los datos elegidos: si la primera fila son los títulos y, cuando lo seleccionado
/// deja fuera columnas con datos, si se incluyen.
struct About {
    block: Block,
    header: adw::SwitchRow,
    beside: adw::SwitchRow,
}

impl About {
    fn new(block: Block, header: String) -> Rc<About> {
        let header = adw::SwitchRow::builder().title(header).active(block.header).build();
        let beside = adw::SwitchRow::builder().title(t!("Include the Columns Beside")).active(true).visible(block.beside.is_some()).build();
        Rc::new(About { block, header, beside })
    }
    fn range(&self) -> RangeRef {
        self.block.beside.filter(|_| self.beside.is_active()).unwrap_or(self.block.range)
    }
    fn list(&self) -> gtk::ListBox {
        let list = list();
        list.append(&self.header);
        list.append(&self.beside);
        list
    }
    fn names(&self, ui: &Rc<Ui>) -> Vec<String> {
        ui.page().map(|p| p.doc.borrow().column_names(self.range(), self.header.is_active())).unwrap_or_default()
    }
    fn connect(&self, changed: impl Fn() + Clone + 'static) {
        let again = changed.clone();
        self.header.connect_active_notify(move |_| again());
        self.beside.connect_active_notify(move |_| changed());
    }
}

/// Las columnas por las que se ordena, en su orden, y las filas que las enseñan.
struct Levels {
    ui: Rc<Ui>,
    about: Rc<About>,
    list: gtk::ListBox,
    by: RefCell<Vec<(u32, bool)>>,
}

impl Levels {
    fn fill(self: &Rc<Self>) {
        self.list.remove_all();
        let (range, names) = (self.about.range(), self.about.names(&self.ui));
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        {
            let mut by = self.by.borrow_mut();
            let first = by.first().map_or(range.start.col, |b| b.0);
            by.retain(|(col, _)| (range.start.col..=range.end.col).contains(col));
            if by.is_empty() {
                by.push((first.clamp(range.start.col, range.end.col), false));
            }
        }
        let by = self.by.borrow().clone();
        for (i, (col, down)) in by.iter().copied().enumerate() {
            let row = adw::ComboRow::builder()
                .title(if i == 0 { t!("Sort By") } else { t!("Then By") })
                .model(&gtk::StringList::new(&names))
                .selected(col - range.start.col)
                .build();
            row.connect_selected_notify(glib::clone!(
                #[weak(rename_to = levels)]
                self,
                move |row| {
                    levels.by.borrow_mut()[i].0 = range.start.col + row.selected();
                }
            ));
            let order = gtk::Button::builder().valign(gtk::Align::Center).css_classes(["flat"]).build();
            let show = |order: &gtk::Button, down: bool| {
                order.set_icon_name(if down { "view-sort-descending-symbolic" } else { "view-sort-ascending-symbolic" });
                order.set_tooltip_text(Some(&if down { t!("Descending") } else { t!("Ascending") }));
            };
            show(&order, down);
            order.connect_clicked(glib::clone!(
                #[weak(rename_to = levels)]
                self,
                move |order| {
                    let down = !levels.by.borrow()[i].1;
                    levels.by.borrow_mut()[i].1 = down;
                    show(order, down);
                }
            ));
            row.add_suffix(&order);
            if by.len() > 1 {
                let remove = gtk::Button::builder().icon_name("list-remove-symbolic").tooltip_text(t!("Remove")).valign(gtk::Align::Center).css_classes(["flat"]).build();
                remove.connect_clicked(glib::clone!(
                    #[weak(rename_to = levels)]
                    self,
                    move |_| {
                        levels.by.borrow_mut().remove(i);
                        levels.fill_soon(i.saturating_sub(1));
                    }
                ));
                row.add_suffix(&remove);
            }
            self.list.append(&row);
        }
        // La siguiente columna que todavía no ordena.
        let next = (range.start.col..=range.end.col).find(|c| by.iter().all(|b| b.0 != *c));
        if let Some(next) = next {
            let label = adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t!("Add Column")).build();
            let add = gtk::Button::builder().child(&label).css_classes(["flat"]).build();
            add.connect_clicked(glib::clone!(
                #[weak(rename_to = levels)]
                self,
                move |_| {
                    let mut by = levels.by.borrow_mut();
                    by.push((next, false));
                    levels.fill_soon(by.len() - 1);
                }
            ));
            // El teclado va al botón, no también a su fila.
            self.list.append(&gtk::ListBoxRow::builder().child(&add).activatable(false).focusable(false).build());
        }
    }

    /// Las filas no se pueden quitar mientras una de ellas atiende el clic. Después, el teclado sigue
    /// en la columna `at`.
    fn fill_soon(self: &Rc<Self>, at: usize) {
        let levels = self.clone();
        glib::idle_add_local_once(move || {
            hear::leave(&levels.ui.window);
            levels.fill();
            if let Some(row) = levels.list.row_at_index(at as i32) {
                row.grab_focus();
            }
        });
    }
}

pub fn sort(ui: &Rc<Ui>) {
    let Some(block) = block(ui) else { return };
    let Some(active) = ui.page().map(|p| p.doc.borrow().selection().active.col) else { return };
    let about = About::new(block, t!("Keep the First Row on Top"));
    let levels = Rc::new(Levels { ui: ui.clone(), about: about.clone(), list: list(), by: RefCell::new(vec![(active, false)]) });
    levels.fill();
    about.connect(glib::clone!(
        #[weak]
        levels,
        move || levels.fill()
    ));
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).width_request(360).build();
    content.append(&levels.list);
    content.append(&about.list());
    let scrolled = gtk::ScrolledWindow::builder().child(&content).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(420).build();
    let dialog = dialog(&t!("Sort"), None, &t!("Sort"), &scrolled);
    dialog.set_response_appearance("do", adw::ResponseAppearance::Suggested);
    answer(ui, dialog, move |ui| {
        let Some(page) = ui.page() else { return };
        let by = levels.by.borrow().clone();
        let done = page.doc.borrow_mut().sort(about.range(), about.header.is_active(), &by);
        ui.finish(&page, done.map(|_| serde_json::Value::Null));
    });
}

pub fn duplicates(ui: &Rc<Ui>) {
    let Some(block) = block(ui) else { return };
    let about = About::new(block, t!("The First Row Has the Titles"));
    let columns = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).show_separators(true).build();
    let checks: Rc<RefCell<Vec<gtk::CheckButton>>> = Rc::default();
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).width_request(360).build();
    let scrolled = scrolled_card(&columns, 300);
    content.append(&scrolled);
    content.append(&about.list());
    let body = t!("Rows with the same content in these columns are deleted, except the first one.");
    let dialog = dialog(&t!("Delete Duplicate Rows"), Some(&body), &t!("Delete"), &content);
    dialog.set_response_appearance("do", adw::ResponseAppearance::Destructive);
    // Intro no borra por descuido.
    dialog.set_default_response(Some("cancel"));
    let fill = glib::clone!(
        #[weak]
        ui,
        #[weak]
        about,
        #[weak]
        columns,
        #[weak]
        dialog,
        #[strong]
        checks,
        move || {
            columns.remove_all();
            let before: Vec<bool> = checks.borrow().iter().map(|c| c.is_active()).collect();
            let names = about.names(&ui);
            let keep = before.len() == names.len();
            let new: Vec<_> = (0..names.len()).map(|i| gtk::CheckButton::builder().active(!keep || before[i]).valign(gtk::Align::Center).build()).collect();
            let row = |title: &str, check: &gtk::CheckButton| {
                let row = adw::ActionRow::builder().title(glib::markup_escape_text(title)).activatable_widget(check).build();
                row.add_prefix(check);
                columns.append(&row);
            };
            let all = gtk::CheckButton::builder().valign(gtk::Align::Center).build();
            if names.len() > MANY {
                row(&t!("Select All"), &all);
            }
            names.iter().zip(&new).for_each(|(name, check)| row(name, check));
            let busy = Rc::new(Cell::new(false));
            let count = glib::clone!(
                #[weak]
                all,
                #[weak]
                dialog,
                #[strong]
                new,
                #[strong]
                busy,
                move || {
                    if busy.get() {
                        return;
                    }
                    let on = new.iter().filter(|c| c.is_active()).count();
                    busy.set(true);
                    all.set_inconsistent(on > 0 && on < new.len());
                    all.set_active(on == new.len());
                    busy.set(false);
                    dialog.set_response_enabled("do", on > 0);
                }
            );
            count();
            for check in &new {
                let count = count.clone();
                check.connect_toggled(move |_| count());
            }
            all.connect_toggled(glib::clone!(
                #[strong]
                new,
                move |all| {
                    if !busy.replace(true) {
                        new.iter().for_each(|c| c.set_active(all.is_active()));
                        busy.set(false);
                        count();
                    }
                }
            ));
            checks.replace(new);
        }
    );
    fill();
    about.connect(fill);
    answer(ui, dialog, move |ui| {
        let Some(page) = ui.page() else { return };
        let range = about.range();
        let columns: Vec<u32> = (range.start.col..).zip(checks.borrow().iter()).filter(|(_, c)| c.is_active()).map(|(col, _)| col).collect();
        let done = page.doc.borrow_mut().drop_duplicates(range, about.header.is_active(), &columns);
        let removed = done.as_ref().ok().copied();
        ui.finish(&page, done.map(|_| serde_json::Value::Null));
        match removed {
            Some(0) => ui.toast(&t!("There are no duplicate rows")),
            Some(1) => ui.toast(&t!("1 row deleted")),
            Some(n) => ui.toast(&t!("{n} rows deleted", n = n)),
            None => {}
        }
    });
}

pub fn split(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    if page.grid.is_editing() && !page.grid.commit(false) {
        return;
    }
    let texts = {
        let doc = page.doc.borrow();
        if doc.selection().ranges.len() > 1 || doc.selection().current().width() > 1 {
            return ui.toast(&t!("Select texts from a single column"));
        }
        doc.texts()
    };
    if texts.is_empty() {
        return ui.toast(&t!("There are no texts in the selection"));
    }
    let names = [t!("Tab"), t!("Semicolon"), t!("Vertical Bar"), t!("Comma"), t!("Line Break"), t!("Space"), t!("Other")];
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let guess = tidy::guess_separator(&texts).and_then(|s| SEPARATORS.iter().position(|x| *x == s));
    let kind = adw::ComboRow::builder().title(t!("Separator")).model(&gtk::StringList::new(&names)).selected(guess.unwrap_or(SEPARATORS.len()) as u32).build();
    let other = adw::EntryRow::builder().title(t!("Other Separator")).activates_default(true).build();
    let options = list();
    options.append(&kind);
    options.append(&other);
    let sample = gtk::Grid::builder().column_spacing(18).row_spacing(6).margin_top(9).margin_bottom(9).margin_start(12).margin_end(12).build();
    let card = gtk::ScrolledWindow::builder().child(&sample).vscrollbar_policy(gtk::PolicyType::Never).css_classes(["card"]).overflow(gtk::Overflow::Hidden).accessible_role(gtk::AccessibleRole::Group).build();
    card.update_property(&[gtk::accessible::Property::Label(&t!("Preview"))]);
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).width_request(360).build();
    content.append(&options);
    content.append(&card);
    let dialog = dialog(&t!("Split Text into Columns"), None, &t!("Split"), &content);
    dialog.set_response_appearance("do", adw::ResponseAppearance::Suggested);
    let separator = {
        let (kind, other) = (kind.clone(), other.clone());
        move || SEPARATORS.get(kind.selected() as usize).map_or_else(|| other.text().to_string(), |s| s.to_string())
    };
    let show = glib::clone!(
        #[weak]
        sample,
        #[weak]
        dialog,
        #[weak]
        other,
        #[weak]
        kind,
        #[strong]
        separator,
        move || {
            let separator = separator();
            other.set_visible(kind.selected() as usize >= SEPARATORS.len());
            while let Some(child) = sample.first_child() {
                sample.remove(&child);
            }
            for (row, (_, text)) in texts.iter().take(SAMPLE).enumerate() {
                for (col, part) in tidy::split(text, &separator).iter().enumerate() {
                    let part = part.split_whitespace().collect::<Vec<_>>().join(" ");
                    let label = gtk::Label::builder().label(part).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(24).build();
                    sample.attach(&label, col as i32, row as i32, 1, 1);
                }
            }
            dialog.set_response_enabled("do", texts.iter().any(|(_, t)| tidy::split(t, &separator).len() > 1));
        }
    );
    show();
    let again = show.clone();
    kind.connect_selected_notify(move |_| again());
    other.connect_changed(move |_| show());
    answer(ui, dialog, move |ui| {
        let done = page.doc.borrow_mut().split_texts(&separator());
        ui.finish(&page, done.map(|_| serde_json::Value::Null));
    });
}
