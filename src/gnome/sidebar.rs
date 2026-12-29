//! El panel de hojas y la búsqueda en todo el libro.
use super::ui::{Ui, item, main_menu, run_item};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use stem::{model::sheet::Visibility, t};

/// Lo que se ve de una hoja en la lista.
#[derive(PartialEq, Clone)]
struct Entry {
    name: String,
    color: Option<[u8; 3]>,
    hidden: bool,
}

pub struct Sidebar {
    pub root: adw::ToolbarView,
    ui: Weak<Ui>,
    list: gtk::ListBox,
    results: gtk::ListBox,
    stack: gtk::Stack,
    search: gtk::SearchEntry,
    replace: gtk::Entry,
    replace_all: gtk::Button,
    pub search_button: gtk::ToggleButton,
    /// Las hojas en pestañas, bajo la cuadrícula, en lugar del panel.
    pub strip: Option<gtk::Box>,
    strip_tabs: gtk::Box,
    shown: RefCell<(Vec<Entry>, usize)>,
    found: RefCell<Vec<(usize, String)>>,
    updating: Cell<bool>,
}

impl Sidebar {
    /// `tabs`: las hojas van en pestañas y la búsqueda en una ventanita de su botón.
    pub fn new(ui: Weak<Ui>, tabs: bool) -> Rc<Sidebar> {
        let root = adw::ToolbarView::new();
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&adw::WindowTitle::new(&t!("Sheets"), "")));
        let search_button = gtk::ToggleButton::builder().icon_name("edit-find-symbolic").tooltip_text(t!("Find in Workbook")).build();
        header.pack_start(&search_button);
        header.pack_end(&main_menu());
        root.add_top_bar(&header);

        let search = gtk::SearchEntry::builder().placeholder_text(t!("Find")).hexpand(true).build();
        let replace = gtk::Entry::builder().placeholder_text(t!("Replace with")).hexpand(true).build();
        let replace_all = gtk::Button::builder().label(t!("Replace All")).sensitive(false).build();
        let fields = gtk::Box::new(gtk::Orientation::Vertical, 6);
        fields.append(&search);
        fields.append(&replace);
        fields.append(&replace_all);
        fields.set_margin_start(12);
        fields.set_margin_end(12);
        fields.set_margin_bottom(6);
        let revealer = gtk::Revealer::builder().child(&fields).build();
        search_button.bind_property("active", &revealer, "reveal-child").sync_create().build();
        root.add_top_bar(&revealer);

        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.add_css_class("sheet-list");
        let results = gtk::ListBox::new();
        results.add_css_class("navigation-sidebar");
        let empty = adw::StatusPage::builder().icon_name("edit-find-symbolic").title(t!("No Results")).build();
        empty.add_css_class("compact");
        let stack = gtk::Stack::new();
        let scrolled = |w: &gtk::ListBox| gtk::ScrolledWindow::builder().child(w).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
        stack.add_named(&scrolled(&list), Some("sheets"));
        stack.add_named(&scrolled(&results), Some("results"));
        stack.add_named(&empty, Some("empty"));
        let strip_tabs = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let strip = tabs.then(|| gtk::Box::new(gtk::Orientation::Horizontal, 2));
        if tabs {
            header.remove(&search_button);
            revealer.set_child(gtk::Widget::NONE);
            let found = gtk::Box::new(gtk::Orientation::Vertical, 6);
            fields.set_margin_top(6);
            fields.set_margin_start(6);
            fields.set_margin_end(6);
            found.append(&fields);
            found.append(&stack);
            stack.set_visible(false);
            stack.set_size_request(280, 320);
            let popover = gtk::Popover::builder().child(&found).build();
            popover.set_parent(&search_button);
            search_button.connect_toggled(glib::clone!(
                #[weak]
                popover,
                move |b| if b.is_active() { popover.popup() } else { popover.popdown() }
            ));
            popover.connect_closed(glib::clone!(
                #[weak]
                search_button,
                move |_| search_button.set_active(false)
            ));
        } else {
            root.set_content(Some(&stack));
        }

        let add = gtk::Button::builder().build();
        add.set_child(Some(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t!("New Sheet")).build()));
        add.add_css_class("flat");
        add.set_hexpand(true);
        let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bottom.add_css_class("tool-bar");
        bottom.append(&add);
        root.add_bottom_bar(&bottom);
        if let Some(strip) = &strip {
            strip.add_css_class("sheet-strip");
            let scrolled = gtk::ScrolledWindow::builder()
                .child(&strip_tabs)
                .vscrollbar_policy(gtk::PolicyType::Never)
                .hscrollbar_policy(gtk::PolicyType::External)
                .propagate_natural_width(true)
                .build();
            strip.append(&scrolled);
            bottom.remove(&add);
            add.set_hexpand(false);
            add.set_child(Some(&gtk::Image::from_icon_name("list-add-symbolic")));
            add.set_tooltip_text(Some(&t!("New Sheet")));
            strip.append(&add);
        }

        let this = Rc::new(Sidebar {
            root,
            ui,
            list,
            results,
            stack,
            search,
            replace,
            replace_all,
            search_button,
            strip,
            strip_tabs,
            shown: Default::default(),
            found: Default::default(),
            updating: Cell::new(false),
        });
        this.connect(&add);
        this
    }

    fn connect(self: &Rc<Self>, add: &gtk::Button) {
        add.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                let Some(ui) = this.ui.upgrade() else { return };
                let after = ui.page().map(|p| p.doc.borrow().sheet_index() + 1);
                let name = ui.page().map(|p| free_name(&p.doc.borrow()));
                ui.run("home.insertSheet", json!({"before": after, "name": name}));
            }
        ));
        self.list.connect_row_selected(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, row| {
                let (Some(row), Some(ui)) = (row, this.ui.upgrade()) else { return };
                if !this.updating.get() {
                    this.go(&ui, row.index() as usize);
                }
            }
        ));
        self.connect_search();
    }

    fn go(&self, ui: &Ui, index: usize) {
        if self.shown.borrow().0.get(index).is_some_and(|e| e.hidden) {
            ui.run("sheet.unhide", json!({"sheet": index}));
        }
        if let Some(page) = ui.page().filter(|p| p.doc.borrow().sheet_index() != index) {
            // Al escribir una fórmula, cambiar de hoja sirve para señalar celdas de otra.
            if page.grid.is_editing() && !page.grid.buffer_is_formula() && !page.grid.commit(false) {
                return;
            }
            ui.run("sheet.activate", json!({"sheet": index}));
        }
    }

    fn connect_search(self: &Rc<Self>) {
        let search = glib::clone!(
            #[weak(rename_to = this)]
            self,
            move || this.find()
        );
        self.search.connect_search_changed(move |_| search());
        self.search.connect_stop_search(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.search_button.set_active(false)
        ));
        self.search_button.connect_toggled(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |b| {
                if b.is_active() {
                    this.search.grab_focus();
                } else {
                    this.search.set_text("");
                    if let Some(page) = this.ui.upgrade().and_then(|ui| ui.page()) {
                        page.grid.grab_focus();
                    }
                }
                this.find();
            }
        ));
        self.results.connect_row_activated(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, row| {
                let target = this.found.borrow().get(row.index() as usize).cloned();
                if let (Some((sheet, cell)), Some(ui)) = (target, this.ui.upgrade()) {
                    ui.run("sheet.activate", json!({"sheet": sheet}));
                    ui.run("selection.set", json!({"range": cell}));
                    if let Some(page) = ui.page() {
                        page.grid.show_active();
                    }
                }
            }
        ));
        self.replace_all.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| {
                let Some(ui) = this.ui.upgrade() else { return };
                let params = json!({"what": this.search.text().as_str(), "with": this.replace.text().as_str(), "all": true, "within": "workbook"});
                if let Some(done) = ui.run("edit.replace", params) {
                    ui.toast(&t!("{n} replacements", n = done["replaced"].as_u64().unwrap_or(0)));
                }
                this.find();
            }
        ));
    }

    fn find(&self) {
        let what = self.search.text();
        let searching = self.search_button.is_active() && !what.is_empty();
        self.replace_all.set_sensitive(false);
        if self.strip.is_some() {
            self.stack.set_visible(searching);
        }
        if !searching {
            self.stack.set_visible_child_name("sheets");
            return;
        }
        self.results.remove_all();
        self.found.borrow_mut().clear();
        let Some(page) = self.ui.upgrade().and_then(|ui| ui.page()) else { return };
        let found = page.doc.borrow_mut().run("edit.find", json!({"what": what.as_str(), "all": true, "within": "workbook", "lookIn": "values"}));
        let list = found.ok().and_then(|f| f["results"].as_array().cloned()).unwrap_or_default();
        let doc = page.doc.borrow();
        for hit in list.iter().take(500) {
            let (name, cell) = (hit["sheet"].as_str().unwrap_or_default(), hit["cell"].as_str().unwrap_or_default());
            let Some(index) = doc.wb().sheets.iter().position(|s| s.name == name) else { continue };
            let shown = stem::core::CellRef::parse(cell).map(|c| stem::engine::display::cell_text(doc.wb(), &doc.wb().sheets[index], c));
            let shown = shown.unwrap_or_default().replace('\n', " ");
            let text = gtk::Label::builder().label(shown).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
            let place = gtk::Label::builder().label(format!("{name}, {cell}")).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
            place.add_css_class("caption");
            place.add_css_class("dim-label");
            let row = gtk::Box::new(gtk::Orientation::Vertical, 2);
            row.set_margin_top(6);
            row.set_margin_bottom(6);
            row.append(&text);
            row.append(&place);
            self.results.append(&row);
            self.found.borrow_mut().push((index, cell.to_string()));
        }
        self.replace_all.set_sensitive(!list.is_empty());
        self.stack.set_visible_child_name(if list.is_empty() { "empty" } else { "results" });
    }

    pub fn update(self: &Rc<Self>, doc: &stem::document::Document) {
        let entries: Vec<Entry> = doc
            .wb()
            .sheets
            .iter()
            .map(|s| Entry {
                name: s.name.clone(),
                color: s.tab_color.as_ref().and_then(|c| c.resolve(&doc.wb().theme)),
                hidden: s.visibility != Visibility::Visible,
            })
            .collect();
        let active = doc.sheet_index();
        let before = self.shown.replace((entries.clone(), active));
        if before == (entries.clone(), active) && self.list.first_child().is_some() {
            return;
        }
        self.updating.set(true);
        if before.0 != entries || self.list.first_child().is_none() {
            self.list.remove_all();
            for (i, entry) in entries.iter().enumerate() {
                self.list.append(&self.row(i, entry));
            }
        }
        self.list.select_row(self.list.row_at_index(active as i32).as_ref());
        if self.strip.is_some() {
            self.fill_strip(&entries, active);
        }
        self.updating.set(false);
    }

    fn fill_strip(self: &Rc<Self>, entries: &[Entry], active: usize) {
        while let Some(child) = self.strip_tabs.first_child() {
            self.strip_tabs.remove(&child);
        }
        for (index, entry) in entries.iter().enumerate() {
            let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
            let label = gtk::Label::builder().label(&entry.name).vexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(24).build();
            content.append(&label);
            if entry.hidden {
                label.add_css_class("dim-label");
            }
            let mark = gtk::DrawingArea::builder().content_height(3).build();
            if let Some(color) = entry.color {
                paint_mark(&mark, color);
            }
            content.append(&mark);
            let tab = gtk::ToggleButton::builder().child(&content).active(index == active).build();
            tab.add_css_class("flat");
            tab.connect_clicked(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |tab| {
                    tab.set_active(index == this.shown.borrow().1);
                    if let Some(ui) = this.ui.upgrade() {
                        this.go(&ui, index);
                    }
                }
            ));
            self.add_gestures(&tab, index);
            self.strip_tabs.append(&tab);
        }
    }

    fn row(self: &Rc<Self>, index: usize, entry: &Entry) -> gtk::ListBoxRow {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let dot = gtk::DrawingArea::builder().content_width(4).content_height(18).valign(gtk::Align::Center).build();
        if let Some(color) = entry.color {
            paint_mark(&dot, color);
        }
        content.append(&dot);
        let label = gtk::Label::builder().label(&entry.name).xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        content.append(&label);
        if entry.hidden {
            label.add_css_class("dim-label");
            content.append(&gtk::Image::builder().icon_name("view-conceal-symbolic").tooltip_text(t!("Hidden sheet")).css_classes(["dim-label"]).build());
        }
        let row = gtk::ListBoxRow::builder().child(&content).build();
        self.add_gestures(&row, index);
        row
    }

    /// Menú, doble clic para renombrar y arrastre para ordenar, en una fila o en una pestaña.
    fn add_gestures(self: &Rc<Self>, row: &impl IsA<gtk::Widget>, index: usize) {
        let row = row.upcast_ref::<gtk::Widget>();
        let open = glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[weak]
            row,
            move |x: f64, y: f64| this.menu(&row, index, x, y)
        );
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        click.connect_pressed(glib::clone!(
            #[strong]
            open,
            move |_, _, x, y| open(x, y)
        ));
        row.add_controller(click);
        let long = gtk::GestureLongPress::builder().touch_only(true).build();
        long.connect_pressed(move |_, x, y| open(x, y));
        row.add_controller(long);
        let double = gtk::GestureClick::new();
        double.connect_pressed(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[weak]
            row,
            move |_, n, _, _| {
                if n == 2 {
                    this.rename(&row, index);
                }
            }
        ));
        row.add_controller(double);

        let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
        drag.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&(index as u32).to_value())));
        row.add_controller(drag);
        let drop = gtk::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
        drop.connect_drop(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            false,
            move |_, value, _, _| {
                let Ok(from) = value.get::<u32>() else { return false };
                if let Some(ui) = this.ui.upgrade() {
                    ui.run("sheet.move", json!({"sheet": from, "to": index}));
                }
                true
            }
        ));
        row.add_controller(drop);
    }

    fn menu(self: &Rc<Self>, row: &gtk::Widget, index: usize, x: f64, y: f64) {
        let entries = self.shown.borrow().0.clone();
        let visible = entries.iter().filter(|e| !e.hidden).count();
        let menu = gio::Menu::new();
        let first = gio::Menu::new();
        first.append_item(&item(t!("Rename…"), "sheet.rename"));
        first.append_item(&run_item(t!("Duplicate"), "run", "sheet.move", json!({"sheet": index, "to": index + 1, "copy": true})));
        let colors = gio::Menu::new();
        for (name, color) in [
            (t!("None"), "none"),
            (t!("Blue"), "#3584E4"),
            (t!("Green"), "#33D17A"),
            (t!("Yellow"), "#F6D32D"),
            (t!("Orange"), "#FF7800"),
            (t!("Red"), "#E01B24"),
            (t!("Purple"), "#9141AC"),
        ] {
            colors.append_item(&run_item(name, "run", "sheet.tabColor", json!({"sheet": index, "color": color})));
        }
        first.append_submenu(Some(&t!("Color")), &colors);
        menu.append_section(None, &first);
        let last = gio::Menu::new();
        if entries[index].hidden {
            last.append_item(&run_item(t!("Show"), "run", "sheet.unhide", json!({"sheet": index})));
        } else {
            last.append_item(&run_item(t!("Hide"), if visible > 1 { "run" } else { "run-never" }, "sheet.hide", json!({"sheet": index})));
        }
        last.append_item(&run_item(t!("Delete"), if visible > 1 || entries[index].hidden { "run" } else { "run-never" }, "home.deleteSheet", json!({"sheet": index})));
        menu.append_section(None, &last);

        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        let actions = gio::SimpleActionGroup::new();
        let rename = gio::ActionEntry::builder("rename")
            .activate(glib::clone!(
                #[weak(rename_to = this)]
                self,
                #[weak]
                row,
                move |_: &gio::SimpleActionGroup, _, _| this.rename(&row, index)
            ))
            .build();
        actions.add_action_entries([rename]);
        popover.insert_action_group("sheet", Some(&actions));
        super::ui::popup(&popover, row, x, y);
    }

    fn rename(self: &Rc<Self>, row: &gtk::Widget, index: usize) {
        let entry = gtk::Entry::builder().text(&self.shown.borrow().0[index].name).max_length(31).activates_default(false).build();
        let popover = gtk::Popover::builder().child(&entry).build();
        entry.connect_activate(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[weak]
            popover,
            move |entry| {
                popover.popdown();
                if let Some(ui) = this.ui.upgrade() {
                    ui.run("sheet.rename", json!({"sheet": index, "name": entry.text().as_str()}));
                }
            }
        ));
        super::ui::popup(&popover, row, row.width() as f64 / 2.0, row.height() as f64);
        entry.grab_focus();
    }
}

fn paint_mark(area: &gtk::DrawingArea, color: [u8; 3]) {
    area.set_draw_func(move |_, cr, w, h| {
        let [r, g, b] = color.map(|v| v as f64 / 255.0);
        cr.set_source_rgb(r, g, b);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
}

/// «Hoja N» con el primer número libre.
fn free_name(doc: &stem::document::Document) -> String {
    (1..).map(|n| t!("Sheet{n}", n = n)).find(|name| !doc.wb().sheets.iter().any(|s| s.name.eq_ignore_ascii_case(name))).unwrap_or_default()
}
