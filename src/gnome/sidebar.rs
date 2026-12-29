//! El panel lateral: la pieza común, con las hojas y la búsqueda de Stem.
use super::{
    review, start,
    ui::{Ui, item, main_menu, run_item},
};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use posy_ui::View;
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

const THUMBNAIL: (i32, i32) = (190, 118);

pub struct Sidebar {
    pub panel: posy_ui::Sidebar,
    ui: Weak<Ui>,
    list: gtk::ListBox,
    results: gtk::ListBox,
    stack: gtk::Stack,
    search: gtk::SearchEntry,
    replace: gtk::Entry,
    replace_all: gtk::Button,
    pub search_button: gtk::ToggleButton,
    shown: RefCell<(Vec<Entry>, usize)>,
    found: RefCell<Vec<(usize, String)>>,
    updating: Cell<bool>,
    pictures: RefCell<Vec<gtk::Picture>>,
    /// El libro que enseñan las miniaturas; cambia con cada edición.
    drawn: Cell<(usize, usize, bool)>,
    waiting: RefCell<Option<glib::SourceId>>,
    starting: Cell<bool>,
    /// El nombre de la versión con la que se compara.
    comparing: RefCell<Option<String>>,
}

impl Sidebar {
    pub fn new(ui: Weak<Ui>) -> Rc<Sidebar> {
        let panel = posy_ui::Sidebar::new(&t!("Sheets"));
        let search_button = gtk::ToggleButton::builder().icon_name("edit-find-symbolic").tooltip_text(t!("Find in Workbook")).build();
        panel.header.pack_start(&search_button);
        panel.header.pack_end(&main_menu());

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
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.add_css_class("sheet-list");
        let results = gtk::ListBox::new();
        results.add_css_class("navigation-sidebar");
        let empty = adw::StatusPage::builder().icon_name("edit-find-symbolic").title(t!("No Results")).build();
        empty.add_css_class("compact");
        let stack = gtk::Stack::builder().vexpand(true).build();
        stack.add_named(&gtk::Box::new(gtk::Orientation::Vertical, 0), Some("nothing"));
        stack.add_named(&gtk::ScrolledWindow::builder().child(&results).hscrollbar_policy(gtk::PolicyType::Never).build(), Some("results"));
        stack.add_named(&empty, Some("empty"));
        let finder = gtk::Box::new(gtk::Orientation::Vertical, 0);
        finder.append(&fields);
        finder.append(&stack);
        panel.set_search(&finder);
        panel.set_pages(&list);
        let add = gtk::Button::builder().child(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t!("New Sheet")).build()).build();
        panel.set_add(&add);
        let kinds = review::outline_kinds();
        panel.outline.set_kinds(&kinds.each_ref().map(String::as_str));
        panel.review.set_kinds(review::kinds(false));
        panel.review.set_can_compare(true);

        let this = Rc::new(Sidebar {
            panel,
            ui,
            list,
            results,
            stack,
            search,
            replace,
            replace_all,
            search_button,
            shown: Default::default(),
            found: Default::default(),
            updating: Cell::new(false),
            pictures: Default::default(),
            drawn: Default::default(),
            waiting: Default::default(),
            starting: Default::default(),
            comparing: Default::default(),
        });
        this.connect(&add);
        this
    }

    fn connect(self: &Rc<Self>, add: &gtk::Button) {
        let ui = self.ui.clone();
        self.panel.start.connect_choice(move |choice| {
            if let Some(ui) = ui.upgrade() {
                start::choose(&ui, choice);
            }
        });
        let ui = self.ui.clone();
        self.panel.outline.connect_activated(move |id| {
            if let Some(ui) = ui.upgrade() {
                review::follow(&ui, id);
            }
        });
        let ui = self.ui.clone();
        self.panel.review.connect_act(move |act| {
            if let Some(ui) = ui.upgrade() {
                review::act(&ui, act);
            }
        });
        let weak = Rc::downgrade(self);
        self.panel.connect_view(move |view| {
            let Some(this) = weak.upgrade() else { return };
            this.search_button.set_active(view == View::Search);
            this.fill();
        });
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
                if this.updating.get() {
                    return;
                }
                let index = row.index() as usize;
                if this.shown.borrow().0.get(index).is_some_and(|e| e.hidden) {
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
        ));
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
                this.panel.set_searching(b.is_active());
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
        if !searching {
            self.stack.set_visible_child_name("nothing");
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
            let shown = stem::core::CellRef::parse(cell).map(|c| {
                let sheet = &doc.wb().sheets[index];
                stem::local::value(&sheet.value(c)).map_or_else(|| stem::engine::display::cell_text(doc.wb(), sheet, c), str::to_string)
            });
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
        let state = doc.state();
        let drawn = (std::sync::Arc::as_ptr(doc.wb()) as usize, state.undo.len() + state.redo.len(), adw::StyleManager::default().is_dark());
        if self.drawn.replace(drawn) != drawn || self.shown.borrow().0 != entries {
            self.draw_soon();
        }
        let before = self.shown.replace((entries.clone(), active));
        if before == (entries.clone(), active) && self.list.first_child().is_some() {
            return;
        }
        self.updating.set(true);
        if before.0 != entries || self.list.first_child().is_none() {
            self.list.remove_all();
            self.pictures.borrow_mut().clear();
            for (i, entry) in entries.iter().enumerate() {
                self.list.append(&self.row(i, entry));
            }
        }
        self.list.select_row(self.list.row_at_index(active as i32).as_ref());
        self.updating.set(false);
    }

    /// Inicio, mientras no se haga nada en el libro.
    pub fn set_starting(&self, on: bool) {
        if self.starting.replace(on) != on {
            self.panel.set_starting(on);
        }
    }

    /// Estructura y Revisión recorren todo el libro: solo se llenan cuando se ven.
    pub fn fill(&self) {
        let Some(page) = self.ui.upgrade().and_then(|ui| ui.page()) else { return };
        let Ok(doc) = page.doc.try_borrow() else { return };
        match self.panel.view() {
            View::Outline => {
                self.panel.outline.set(review::outline(&doc));
                self.mark(&doc);
            }
            View::Review => {
                drop(doc);
                let Ok(mut doc) = page.doc.try_borrow_mut() else { return };
                let differences = review::differences(&mut doc);
                self.set_comparison(differences.as_ref());
                let mut list = review::findings(&doc);
                list.extend(differences.into_iter().flat_map(|d| d.list));
                self.panel.review.set(list);
            }
            _ => {}
        }
    }

    /// Al empezar a comparar se ven solo las diferencias.
    fn set_comparison(&self, with: Option<&review::Differences>) {
        let panel = &self.panel.review;
        panel.set_comparison_note(with.filter(|d| d.by_position).map(|_| t!("Each cell is compared with the one in the same place. If you have inserted rows or columns, there will be more differences.")).as_deref());
        let name = with.map(|d| d.name.clone());
        if self.comparing.replace(name.clone()) != name {
            panel.set_kinds(review::kinds(name.is_some()));
            panel.set_comparison(name.as_deref());
            panel.set_filter(name.map(|_| review::DIFFERENCES));
        }
    }

    fn mark(&self, doc: &stem::document::Document) {
        self.panel.outline.select(Some(&format!("sheet:{}", doc.sheet_index())));
    }

    /// Las miniaturas se ponen al día cuando se deja de escribir, no con cada cambio.
    fn draw_soon(self: &Rc<Self>) {
        if let Some(source) = self.waiting.take() {
            source.remove();
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            let Some(this) = weak.upgrade() else { return };
            this.waiting.take();
            let Some(page) = this.ui.upgrade().and_then(|ui| ui.page()) else { return };
            this.fill();
            for (index, picture) in this.pictures.borrow().iter().enumerate() {
                picture.set_paintable(page.grid.thumbnail(index, THUMBNAIL.0 as f64, THUMBNAIL.1 as f64).as_ref());
            }
        });
        self.waiting.replace(Some(source));
    }

    fn row(self: &Rc<Self>, index: usize, entry: &Entry) -> gtk::ListBoxRow {
        let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let picture = gtk::Picture::builder().can_shrink(false).halign(gtk::Align::Center).overflow(gtk::Overflow::Hidden).css_classes(["posy-thumbnail"]).build();
        picture.set_size_request(THUMBNAIL.0, THUMBNAIL.1);
        content.append(&picture);
        self.pictures.borrow_mut().push(picture.clone());
        let line = gtk::Box::builder().spacing(8).halign(gtk::Align::Center).build();
        if let Some(color) = entry.color {
            let dot = gtk::DrawingArea::builder().content_width(10).content_height(10).valign(gtk::Align::Center).build();
            dot.set_draw_func(move |_, cr, w, h| {
                let [r, g, b] = color.map(|v| v as f64 / 255.0);
                cr.set_source_rgb(r, g, b);
                cr.arc(w as f64 / 2.0, h as f64 / 2.0, w as f64 / 2.0, 0.0, std::f64::consts::TAU);
                let _ = cr.fill();
            });
            line.append(&dot);
        }
        let label = gtk::Label::builder().label(&entry.name).ellipsize(gtk::pango::EllipsizeMode::End).build();
        line.append(&label);
        content.append(&line);
        if entry.hidden {
            label.add_css_class("dim-label");
            picture.set_opacity(0.5);
            line.append(&gtk::Image::builder().icon_name("view-conceal-symbolic").tooltip_text(t!("Hidden sheet")).css_classes(["dim-label"]).build());
        }
        let row = gtk::ListBoxRow::builder().child(&content).build();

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
        row
    }

    fn menu(self: &Rc<Self>, row: &gtk::ListBoxRow, index: usize, x: f64, y: f64) {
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

    fn rename(self: &Rc<Self>, row: &gtk::ListBoxRow, index: usize) {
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

/// «Hoja N» con el primer número libre.
fn free_name(doc: &stem::document::Document) -> String {
    (1..).map(|n| t!("Sheet{n}", n = n)).find(|name| !doc.wb().sheets.iter().any(|s| s.name.eq_ignore_ascii_case(name))).unwrap_or_default()
}
