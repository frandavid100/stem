//! Una ventana: pestañas con sus libros y las herramientas, que siguen a la pestaña visible.
use super::{bar::Bar, dialogs, files, grid::{Event, Grid}, recent, sidebar::Sidebar};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use serde_json::{Value as Json, json};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
};
use stem::{document::Document, model::ObjKind, t};

pub struct Page {
    pub grid: Grid,
    pub doc: Rc<RefCell<Document>>,
    pub tab: adw::TabPage,
}

pub struct Ui {
    pub window: adw::ApplicationWindow,
    pub tabs: adw::TabView,
    pub toasts: adw::ToastOverlay,
    pub pages: RefCell<Vec<Rc<Page>>>,
    pub busy: gtk::Spinner,
    split: adw::OverlaySplitView,
    title: adw::WindowTitle,
    modified: gtk::Label,

    undo: History,
    redo: History,
    name_box: gtk::Entry,
    formula: gtk::TextView,
    zoom: gtk::Label,
    sidebar: OnceCell<Rc<Sidebar>>,
    bar: OnceCell<Rc<Bar>>,
}

struct History {
    root: gtk::Box,
    list: gtk::ListBox,
}

thread_local! {
    /// Las ventanas viven mientras estén abiertas; el resto de referencias son débiles.
    static WINDOWS: RefCell<Vec<Rc<Ui>>> = const { RefCell::new(Vec::new()) };
}

pub fn item(label: String, action: &str) -> gio::MenuItem {
    gio::MenuItem::new(Some(&label), Some(action))
}

/// Una opción de menú que ejecuta un comando del motor. `action` decide cuándo está disponible:
/// `run` siempre, `run-table` en una tabla, `run-chart` con un gráfico seleccionado…
pub fn run_item(label: String, action: &str, id: &str, params: Json) -> gio::MenuItem {
    let item = gio::MenuItem::new(Some(&label), None);
    item.set_action_and_target_value(Some(&format!("win.{action}")), Some(&(id, params.to_string()).to_variant()));
    item
}

pub fn section(menu: &gio::Menu, items: impl IntoIterator<Item = gio::MenuItem>) {
    let section = gio::Menu::new();
    items.into_iter().for_each(|i| section.append_item(&i));
    menu.append_section(None, &section);
}

/// Abre un menú o una ventanita en un punto de `parent` y la retira al cerrarse.
pub fn popup(popover: &impl IsA<gtk::Popover>, parent: &impl IsA<gtk::Widget>, x: f64, y: f64) {
    let popover = popover.as_ref();
    popover.set_parent(parent);
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        // La acción elegida se ejecuta después de cerrarse: hay que dejarle el menú vivo.
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

/// Cierra el menú en el que está un control.
pub fn close(inside: &impl IsA<gtk::Widget>) {
    if let Some(popover) = inside.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() {
        popover.popdown();
    }
}

pub fn main_menu() -> gtk::MenuButton {
    let menu = gio::Menu::new();
    let theme = gio::MenuItem::new(None, None);
    theme.set_attribute_value("custom", Some(&"theme".to_variant()));
    menu.append_item(&theme);
    section(
        &menu,
        [
            item(t!("New Window"), "win.new-window"),
            item(t!("New Workbook"), "win.new"),
            item(t!("Open…"), "win.open"),
            gio::MenuItem::new_submenu(Some(&t!("Open Recent")), &recent::menu()),
        ],
    );
    section(&menu, [item(t!("Keyboard Shortcuts"), "win.shortcuts"), item(t!("About Stem"), "win.about")]);
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.add_child(&recent::theme_selector(), "theme");
    gtk::MenuButton::builder().icon_name("open-menu-symbolic").popover(&popover).primary(true).tooltip_text(t!("Main Menu")).build()
}

impl History {
    fn new(icon: &str, tooltip: String, command: &'static str) -> History {
        let button = gtk::Button::builder().icon_name(icon).tooltip_text(&tooltip).build();
        button.set_action_name(Some(if command == "edit.undo" { "win.undo" } else { "win.redo" }));
        button.set_action_target_value(Some(&1i32.to_variant()));
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk::SelectionMode::None);
        let scrolled = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(360)
            .build();
        let popover = gtk::Popover::builder().child(&scrolled).build();
        popover.add_css_class("menu");
        let menu = gtk::MenuButton::builder().icon_name("pan-down-symbolic").popover(&popover).tooltip_text(t!("History")).build();
        menu.set_sensitive(false);
        list.connect_row_activated(move |list, row| {
            close(list);
            let action = if command == "edit.undo" { "win.undo" } else { "win.redo" };
            let _ = list.activate_action(action, Some(&(row.index() + 1).to_variant()));
        });
        let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        root.append(&button);
        root.append(&menu);
        History { root, list }
    }

    fn update(&self, labels: &[String]) {
        if let Some(menu) = self.root.last_child() {
            menu.set_sensitive(!labels.is_empty());
        }
        self.list.remove_all();
        for label in labels.iter().take(50) {
            self.list.append(&gtk::Label::builder().label(stem::i18n::tr(label)).xalign(0.0).margin_top(4).margin_bottom(4).build());
        }
    }
}

impl Ui {
    pub fn current(app: &adw::Application) -> Option<Rc<Ui>> {
        let active = app.active_window();
        WINDOWS.with_borrow(|w| w.iter().find(|ui| Some(ui.window.upcast_ref()) == active.as_ref()).or(w.last()).cloned())
    }

    pub fn open_window(app: &adw::Application) -> Rc<Ui> {
        let window = adw::ApplicationWindow::builder().application(app).default_width(1240).default_height(780).title("Stem").build();
        window.set_size_request(360, 294);
        let tabs = adw::TabView::new();
        tabs.remove_shortcuts(adw::TabViewShortcuts::ALL_SHORTCUTS);
        tabs.add_shortcuts(adw::TabViewShortcuts::CONTROL_TAB | adw::TabViewShortcuts::CONTROL_SHIFT_TAB | adw::TabViewShortcuts::ALT_DIGITS);
        let title = adw::WindowTitle::new("Stem", "");

        let header = adw::HeaderBar::new();
        let modified = gtk::Label::builder().label("•").css_classes(["heading"]).tooltip_text(t!("Unsaved Changes")).visible(false).build();
        let title_box = gtk::Box::builder().halign(gtk::Align::Center).build();
        title_box.append(&modified);
        title_box.append(&title);
        header.set_title_widget(Some(&title_box));
        let sidebar_button = gtk::ToggleButton::builder().icon_name("sidebar-show-symbolic").tooltip_text(t!("Sheets")).build();
        header.pack_start(&sidebar_button);
        let search = gtk::Button::builder().icon_name("edit-find-symbolic").tooltip_text(t!("Find in Workbook")).action_name("win.find").build();
        header.pack_start(&search);
        let undo = History::new("edit-undo-symbolic", t!("Undo"), "edit.undo");
        let redo = History::new("edit-redo-symbolic", t!("Redo"), "edit.redo");
        header.pack_start(&undo.root);
        header.pack_start(&redo.root);
        let main_menu = main_menu();
        let (document_menu, zoom) = document_menu();
        header.pack_end(&document_menu);
        header.pack_end(&main_menu);
        let busy = gtk::Spinner::new();
        header.pack_end(&busy);

        let name_box = gtk::Entry::builder().width_chars(8).max_width_chars(10).tooltip_text(t!("Go To")).valign(gtk::Align::Start).build();
        let formula = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).accepts_tab(false).hexpand(true).build();
        formula.update_property(&[gtk::accessible::Property::Label(&t!("Cell Contents"))]);
        let field = gtk::ScrolledWindow::builder()
            .child(&formula)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(120)
            .hexpand(true)
            .build();
        field.add_css_class("formula-field");
        let formula_bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        formula_bar.add_css_class("formula-bar");
        formula_bar.append(&name_box);
        formula_bar.append(&field);

        let tab_bar = adw::TabBar::builder().view(&tabs).autohide(true).build();
        let view = adw::ToolbarView::builder().top_bar_style(adw::ToolbarStyle::Raised).bottom_bar_style(adw::ToolbarStyle::Raised).build();
        view.add_top_bar(&header);
        view.add_top_bar(&tab_bar);
        view.add_top_bar(&formula_bar);
        view.set_content(Some(&tabs));
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&view));
        let split = adw::OverlaySplitView::builder().content(&toasts).min_sidebar_width(240.0).max_sidebar_width(240.0).build();
        split.bind_property("show-sidebar", &sidebar_button, "active").bidirectional().sync_create().build();
        for hidden in [main_menu.upcast_ref::<gtk::Widget>(), search.upcast_ref()] {
            split.bind_property("show-sidebar", hidden, "visible").invert_boolean().sync_create().build();
        }
        window.set_content(Some(&split));
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 760sp").expect("condición fija"));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow);
        // En lo más estrecho, deshacer y rehacer ceden su sitio: siguen en el menú del libro.
        let narrowest = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 460sp").expect("condición fija"));
        narrowest.add_setter(&split, "collapsed", Some(&true.to_value()));
        narrowest.add_setter(&undo.root, "visible", Some(&false.to_value()));
        narrowest.add_setter(&redo.root, "visible", Some(&false.to_value()));
        window.add_breakpoint(narrowest);

        let ui = Rc::new(Ui {
            window,
            tabs,
            toasts,
            pages: Default::default(),
            busy,
            split,
            title,
            modified,

            undo,
            redo,
            name_box,
            formula,
            zoom,
            sidebar: OnceCell::new(),
            bar: OnceCell::new(),
        });
        let sidebar = Sidebar::new(Rc::downgrade(&ui));
        ui.split.set_sidebar(Some(&sidebar.root));
        let _ = ui.sidebar.set(sidebar);
        ui.add_actions();
        let bar = Bar::new(&ui);
        view.add_bottom_bar(&bar.toolbar.root);
        let _ = ui.bar.set(bar);
        ui.connect();
        WINDOWS.with_borrow_mut(|w| w.push(ui.clone()));
        ui.window.present();
        ui
    }

    fn connect(self: &Rc<Self>) {
        self.tabs.connect_selected_page_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                if let Some(page) = ui.page() {
                    ui.formula.set_buffer(Some(&page.grid.buffer()));
                    page.grid.grab_focus();
                    ui.update();
                }
            }
        ));
        self.tabs.connect_close_page(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |tabs, tab| {
                let Some(page) = ui.pages.borrow().iter().find(|p| p.tab == *tab).cloned() else { return glib::Propagation::Proceed };
                let tabs = tabs.clone();
                glib::spawn_future_local(async move {
                    let close = files::may_close(&ui, &page).await;
                    if close {
                        ui.pages.borrow_mut().retain(|p| !Rc::ptr_eq(p, &page));
                    }
                    tabs.close_page_finish(&page.tab, close);
                    if ui.pages.borrow().is_empty() {
                        ui.window.close();
                    }
                });
                glib::Propagation::Stop
            }
        ));
        let asking = Rc::new(Cell::new(false));
        self.window.connect_close_request(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                if ui.pages.borrow().iter().all(|p| !p.doc.borrow().is_dirty() && !p.grid.is_editing()) {
                    ui.forget();
                    return glib::Propagation::Proceed;
                }
                if !asking.replace(true) {
                    let asking = asking.clone();
                    glib::spawn_future_local(async move {
                        let pages = ui.pages.borrow().clone();
                        for page in pages {
                            if !files::may_close(&ui, &page).await {
                                asking.set(false);
                                return;
                            }
                        }
                        ui.forget();
                        ui.window.destroy();
                    });
                }
                glib::Propagation::Stop
            }
        ));
        self.split.connect_show_sidebar_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| ui.update()
        ));
        self.name_box.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |entry| {
                if let Some(page) = ui.page()
                    && ui.run("edit.goTo", json!({"reference": entry.text().as_str()})).is_some()
                {
                    page.grid.show_active();
                    page.grid.grab_focus();
                }
            }
        ));
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| {
                if ui.page().is_some_and(|p| p.grid.bar_key(key, state)) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
            }
        ));
        self.formula.add_controller(keys);
        adw::StyleManager::default().connect_dark_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                ui.pages.borrow().iter().for_each(|p| p.grid.queue_draw());
                ui.update();
            }
        ));
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        drop.connect_drop(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[upgrade_or]
            false,
            move |_, value, _, _| {
                let Ok(list) = value.get::<gdk::FileList>() else { return false };
                list.files().into_iter().for_each(|f| files::open(&ui, f));
                true
            }
        ));
        self.window.add_controller(drop);
    }

    fn forget(&self) {
        WINDOWS.with_borrow_mut(|w| w.retain(|ui| ui.window != self.window));
    }

    fn add_actions(self: &Rc<Self>) {
        let plain: [(&str, fn(&Rc<Ui>)); 25] = [
            ("new", |ui| ui.new_document()),
            ("new-window", |ui| {
                if let Some(app) = ui.window.application().and_downcast::<adw::Application>() {
                    Ui::open_window(&app).new_document();
                }
            }),
            ("open", |ui| files::choose(ui)),
            ("save", |ui| files::save(ui)),
            ("save-as", |ui| files::save_as(ui)),
            ("export-pdf", |ui| files::export_pdf(ui)),
            ("print", |ui| files::print(ui)),
            ("close-tab", |ui| {
                if let Some(page) = ui.page() {
                    ui.tabs.close_page(&page.tab);
                }
            }),
            ("fullscreen", |ui| ui.window.set_fullscreened(!ui.window.is_fullscreen())),
            ("clear-recent", |_| recent::clear()),
            ("find", |ui| {
                ui.split.set_show_sidebar(true);
                if let Some(sidebar) = ui.sidebar.get() {
                    sidebar.search_button.set_active(true);
                }
            }),
            ("sidebar", |ui| ui.split.set_show_sidebar(!ui.split.shows_sidebar())),
            ("zoom-in", |ui| ui.zoom_by(10.0)),
            ("zoom-out", |ui| ui.zoom_by(-10.0)),
            ("zoom-reset", |ui| {
                if let Some(page) = ui.page() {
                    page.grid.set_zoom(100.0);
                }
            }),
            ("chart-title", |ui| dialogs::chart_title(ui)),
            ("note", |ui| dialogs::note(ui)),
            ("link", |ui| dialogs::link(ui)),
            ("note-add", |ui| dialogs::note(ui)),
            ("note-edit", |ui| dialogs::note(ui)),
            ("link-add", |ui| dialogs::link(ui)),
            ("link-edit", |ui| dialogs::link(ui)),
            ("picture", |ui| files::insert_picture(ui)),
            ("shortcuts", |ui| dialogs::shortcuts(ui)),
            ("about", |ui| dialogs::about(ui)),
        ];
        for (name, run) in plain {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_, _| run(&ui)
            ));
            self.window.add_action(&action);
        }
        let open = gio::SimpleAction::new("open-recent", Some(glib::VariantTy::STRING));
        open.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, uri| {
                if let Some(uri) = uri.and_then(|u| u.str()) {
                    files::open(&ui, gio::File::for_uri(uri));
                }
            }
        ));
        self.window.add_action(&open);
        let zoom = gio::SimpleAction::new("zoom", Some(glib::VariantTy::DOUBLE));
        zoom.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, percent| {
                if let Some((page, percent)) = ui.page().zip(percent.and_then(|p| p.get::<f64>())) {
                    page.grid.set_zoom(percent);
                }
            }
        ));
        self.window.add_action(&zoom);
        for name in ["cut", "copy", "paste"] {
            let action = gio::SimpleAction::new(name, None);
            action.connect_activate(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_, _| {
                    let Some(page) = ui.page() else { return };
                    match name {
                        "paste" => page.grid.paste(),
                        _ => page.grid.copy(name == "cut"),
                    }
                }
            ));
            self.window.add_action(&action);
        }
        for (name, command) in [("undo", "edit.undo"), ("redo", "edit.redo")] {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::INT32));
            action.connect_activate(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_, steps| {
                    if let Some(page) = ui.page().filter(|p| p.grid.is_editing()) {
                        // Con una celda a medias, deshacer la deja como estaba.
                        return page.grid.cancel();
                    }
                    ui.run(command, json!({"steps": steps.and_then(|s| s.get::<i32>()).unwrap_or(1)}));
                }
            ));
            self.window.add_action(&action);
        }
        for name in ["run", "run-never", "run-table", "run-no-table", "run-chart", "run-image", "run-object", "run-note", "run-link", "run-cells"] {
            let action = gio::SimpleAction::new(name, Some(&<(String, String)>::static_variant_type()));
            action.set_enabled(name == "run");
            action.connect_activate(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |_, target| {
                    let Some((id, params)) = target.and_then(|t| t.get::<(String, String)>()) else { return };
                    let mut params = serde_json::from_str(&params).unwrap_or(json!({}));
                    ui.aim(&id, &mut params);
                    ui.run(&id, params);
                }
            ));
            self.window.add_action(&action);
        }
        // Opciones que se marcan: su estado se lee del libro en `update`.
        for (name, command, key) in TOGGLES {
            let action = gio::SimpleAction::new_stateful(name, None, &false.to_variant());
            action.connect_activate(glib::clone!(
                #[weak(rename_to = ui)]
                self,
                move |action, _| {
                    let on = !action.state().and_then(|s| s.get::<bool>()).unwrap_or(false);
                    let mut params = json!({key: on});
                    if command == "chart.set" && key == "legend" {
                        params = json!({"legend": if on { "bottom" } else { "none" }});
                    }
                    let command = if name == "freeze" && !on { "view.unfreezePanes" } else { command };
                    if name == "freeze" {
                        params = if on { json!({"cell": ui.page().map(|p| p.doc.borrow().selection().active.a1())}) } else { json!({}) };
                    }
                    ui.aim(command, &mut params);
                    ui.run(command, params);
                }
            ));
            self.window.add_action(&action);
        }
    }

    /// Los comandos de objetos actúan sobre el que está seleccionado.
    fn aim(&self, id: &str, params: &mut Json) {
        let Some(object) = self.page().and_then(|p| p.grid.selected_object()) else { return };
        if id.starts_with("chart.") {
            params["chart"] = object.id.into();
        } else if id.starts_with("object.") {
            params["kind"] = object.kind.name().into();
            params["id"] = object.id.into();
        }
    }

    pub fn page(&self) -> Option<Rc<Page>> {
        let tab = self.tabs.selected_page()?;
        self.pages.borrow().iter().find(|p| p.tab == tab).cloned()
    }

    /// Ejecuta un comando en el libro visible; antes guarda lo que se esté escribiendo.
    pub fn run(&self, id: &str, params: Json) -> Option<Json> {
        let page = self.page()?;
        if page.grid.is_editing() && id != "sheet.activate" && !page.grid.commit(false) {
            return None;
        }
        let result = page.doc.borrow_mut().run(id, params);
        self.finish(&page, result)
    }

    pub fn filter(&self, cell: stem::core::CellRef, params: Json) {
        if let Some(page) = self.page() {
            let result = page.doc.borrow_mut().filter(cell, params);
            self.finish(&page, result);
        }
    }

    fn finish(&self, page: &Page, result: Result<Json, String>) -> Option<Json> {
        page.grid.refresh();
        self.update();
        self.back_to_sheet();
        match result {
            Ok(value) => Some(value),
            Err(e) => {
                self.toast(&e);
                None
            }
        }
    }

    /// Después de usar la barra se sigue en la hoja: lo siguiente que se teclee es para ella.
    pub fn back_to_sheet(&self) {
        let (window, bar) = (self.window.clone(), self.bar.get().map(|b| b.toolbar.root.clone()));
        let (Some(bar), Some(grid)) = (bar, self.page().map(|p| p.grid.clone())) else { return };
        // Los menús terminan de cerrarse antes.
        glib::idle_add_local_once(move || {
            let Some(focus) = gtk::prelude::GtkWindowExt::focus(&window) else { return };
            let open = focus.ancestor(gtk::MenuButton::static_type()).and_downcast::<gtk::MenuButton>().is_some_and(|b| b.is_active());
            if focus.is_ancestor(&bar) && !open && !focus.is::<gtk::Text>() && focus.ancestor(gtk::Popover::static_type()).is_none() {
                grid.grab_focus();
            }
        });
    }

    pub fn toast(&self, text: &str) {
        let toast = adw::Toast::builder().title(text).use_markup(false).build();
        self.toasts.add_toast(toast);
    }

    pub fn new_document(self: &Rc<Self>) {
        let n = self.pages.borrow().iter().filter(|p| p.doc.borrow().path.is_none()).count();
        let title = if n == 0 { t!("Untitled Workbook") } else { t!("Untitled Workbook {n}", n = n + 1) };
        self.add_page(Document::blank(title));
    }

    pub fn add_page(self: &Rc<Self>, doc: Document) {
        // Un libro nuevo sin tocar deja su sitio al que se abre.
        let spare = self.page().filter(|p| doc.path.is_some() && p.doc.borrow().path.is_none() && !p.doc.borrow().is_dirty() && !p.grid.is_editing());
        let grid = Grid::default();
        let doc = Rc::new(RefCell::new(doc));
        let scrolled = gtk::ScrolledWindow::builder().child(&grid).build();
        let tab = self.tabs.append(&scrolled);
        grid.connect(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |event| ui.event(event)
        ));
        let page = Rc::new(Page { grid: grid.clone(), doc: doc.clone(), tab: tab.clone() });
        self.pages.borrow_mut().push(page);
        grid.set_document(doc);
        self.tabs.set_selected_page(&tab);
        self.formula.set_buffer(Some(&grid.buffer()));
        if let Some(spare) = spare {
            self.tabs.close_page(&spare.tab);
        }
        self.update();
        grid.grab_focus();
    }

    fn event(self: &Rc<Self>, event: Event) {
        match event {
            Event::Changed => self.update(),
            Event::Error(e) => self.toast(&e),
            Event::Context(x, y) => self.context_menu(x, y),
            Event::Filter(cell, at) => dialogs::filter(self, cell, at),
            Event::OpenLink(target) => self.follow(target),
        }
    }

    fn follow(&self, target: String) {
        if target.contains("://") || target.starts_with("mailto:") {
            gtk::UriLauncher::new(&target).launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
        } else if self.run("edit.goTo", json!({"reference": target.trim_start_matches('#')})).is_some()
            && let Some(page) = self.page()
        {
            page.grid.show_active();
        }
    }

    fn zoom_by(&self, by: f64) {
        if let Some(page) = self.page() {
            let zoom = page.doc.borrow().sheet().zoom as f64;
            page.grid.set_zoom(zoom + by);
        }
    }

    fn enable(&self, name: &str, on: bool) {
        if let Some(action) = self.window.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            action.set_enabled(on);
        }
    }

    fn check(&self, name: &str, state: Option<bool>) {
        if let Some(action) = self.window.lookup_action(name).and_downcast::<gio::SimpleAction>() {
            action.set_enabled(state.is_some());
            action.set_state(&state.unwrap_or(false).to_variant());
        }
    }

    /// Pone las herramientas al día con la celda activa.
    pub fn update(&self) {
        let Some(page) = self.page() else { return };
        let Ok(doc) = page.doc.try_borrow() else { return };
        for p in self.pages.borrow().iter() {
            if let Ok(d) = p.doc.try_borrow() {
                p.tab.set_title(&if d.is_dirty() { format!("• {}", d.title()) } else { d.title().to_string() });
            }
        }
        self.title.set_title(doc.title());
        self.modified.set_visible(doc.is_dirty());
        self.title.set_subtitle(if self.split.shows_sidebar() && !self.split.is_collapsed() { "" } else { &doc.sheet().name });
        self.window.set_title(Some(&format!("{} - Stem", doc.title())));
        let sheet = doc.sheet();
        let selection = doc.selection();
        let object = page.grid.selected_object();
        if self.name_box.focus_child().is_none() {
            self.name_box.set_text(&match object.map(|o| o.kind) {
                Some(ObjKind::Chart) => t!("Chart"),
                Some(ObjKind::Image) => t!("Image"),
                Some(_) => t!("Object"),
                None => selection.active.a1(),
            });
        }
        self.zoom.set_label(&format!("{} %", sheet.zoom));
        if let Some(sidebar) = self.sidebar.get() {
            sidebar.update(&doc);
        }
        if let Some(bar) = self.bar.get() {
            bar.update(&doc, object);
        }

        let state = doc.state();
        let undo: Vec<String> = state.undo.iter().rev().map(|e| e.label.to_string()).collect();
        let redo: Vec<String> = state.redo.iter().rev().map(|e| e.label.to_string()).collect();
        self.enable("undo", !undo.is_empty() || page.grid.is_editing());
        self.enable("redo", !redo.is_empty());
        self.undo.update(&undo);
        self.redo.update(&redo);

        let table = sheet.table_at(selection.active).filter(|_| object.is_none());
        self.enable("run-table", table.is_some());
        self.enable("run-no-table", table.is_none() && object.is_none());
        self.enable("run-object", object.is_some());
        let image = object.is_some_and(|o| o.kind == ObjKind::Image);
        self.enable("run-image", image);
        let chart = object.filter(|o| o.kind == ObjKind::Chart).and_then(|o| sheet.charts.iter().find(|c| c.id == o.id));
        self.enable("run-chart", chart.is_some());
        self.enable("chart-title", chart.is_some());
        for (on, names) in [
            (sheet.comments.contains_key(&selection.active), ["run-note", "note-edit", "note-add"]),
            (sheet.hyperlinks.contains_key(&selection.active), ["run-link", "link-edit", "link-add"]),
        ] {
            let cells = object.is_none();
            self.enable(names[0], on && cells);
            self.enable(names[1], on && cells);
            self.enable(names[2], !on && cells);
        }
        self.enable("run-cells", object.is_none());
        self.check("table-header", table.map(|t| t.header_row));
        self.check("table-total", table.map(|t| t.totals_row));
        self.check("table-rows", table.map(|t| t.banded_rows));
        self.check("table-cols", table.map(|t| t.banded_cols));
        self.check("table-first", table.map(|t| t.first_col));
        self.check("table-last", table.map(|t| t.last_col));
        self.check("chart-legend", chart.map(|c| c.legend != stem::model::LegendPos::None));
        self.check("chart-labels", chart.map(|c| c.data_labels));
        self.check("chart-grid", chart.map(|c| c.gridlines));
        self.check("freeze", Some(sheet.freeze.is_some()));
        self.check("gridlines", Some(sheet.show_gridlines));
        self.check("filter", object.is_none().then_some(sheet.autofilter.is_some()));
    }

    fn context_menu(self: &Rc<Self>, x: f64, y: f64) {
        let Some(page) = self.page() else { return };
        let menu = gio::Menu::new();
        let object = page.grid.selected_object();
        let (cols, rows, note, link) = {
            let doc = page.doc.borrow();
            let s = doc.selection();
            (
                s.ranges.iter().all(|r| r.is_full_cols()),
                s.ranges.iter().all(|r| r.is_full_rows()),
                doc.sheet().comments.contains_key(&s.active),
                doc.sheet().hyperlinks.contains_key(&s.active),
            )
        };
        if object.is_some() {
            section(&menu, [run_item(t!("Delete"), "run-object", "object.delete", json!({}))]);
            return popup(&gtk::PopoverMenu::from_model(Some(&menu)), &page.grid, x, y);
        }
        let special = gio::Menu::new();
        for (label, what) in [(t!("Values Only"), "values"), (t!("Formulas Only"), "formulas"), (t!("Format Only"), "formats"), (t!("Column Widths"), "columnWidths")] {
            special.append_item(&run_item(label, "run", "edit.pasteSpecial", json!({"what": what})));
        }
        special.append_item(&run_item(t!("Rows as Columns"), "run", "edit.pasteSpecial", json!({"what": "all", "transpose": true})));
        section(
            &menu,
            [item(t!("Cut"), "win.cut"), item(t!("Copy"), "win.copy"), item(t!("Paste"), "win.paste"), gio::MenuItem::new_submenu(Some(&t!("Paste Special")), &special)],
        );
        if cols && !rows {
            section(
                &menu,
                [
                    run_item(t!("Insert Columns"), "run", "home.insertColumns", json!({})),
                    run_item(t!("Delete Columns"), "run", "home.deleteColumns", json!({})),
                    run_item(t!("Hide Columns"), "run", "home.hideColumns", json!({})),
                    run_item(t!("Show Hidden Columns"), "run", "home.unhideColumns", json!({})),
                    run_item(t!("Fit Width to Contents"), "run", "home.autofitColumnWidth", json!({})),
                ],
            );
        } else if rows && !cols {
            section(
                &menu,
                [
                    run_item(t!("Insert Rows"), "run", "home.insertRows", json!({})),
                    run_item(t!("Delete Rows"), "run", "home.deleteRows", json!({})),
                    run_item(t!("Hide Rows"), "run", "home.hideRows", json!({})),
                    run_item(t!("Show Hidden Rows"), "run", "home.unhideRows", json!({})),
                    run_item(t!("Fit Height to Contents"), "run", "home.autofitRowHeight", json!({})),
                ],
            );
        } else {
            let insert = gio::Menu::new();
            insert.append_item(&run_item(t!("Rows Above"), "run", "home.insertRows", json!({})));
            insert.append_item(&run_item(t!("Columns Before"), "run", "home.insertColumns", json!({})));
            insert.append_item(&run_item(t!("Cells, Moving Down"), "run", "home.insertCells", json!({"shift": "down"})));
            insert.append_item(&run_item(t!("Cells, Moving Right"), "run", "home.insertCells", json!({"shift": "right"})));
            let delete = gio::Menu::new();
            delete.append_item(&run_item(t!("Rows"), "run", "home.deleteRows", json!({})));
            delete.append_item(&run_item(t!("Columns"), "run", "home.deleteColumns", json!({})));
            delete.append_item(&run_item(t!("Cells, Moving Up"), "run", "home.deleteCells", json!({"shift": "up"})));
            delete.append_item(&run_item(t!("Cells, Moving Left"), "run", "home.deleteCells", json!({"shift": "left"})));
            let clear = gio::Menu::new();
            clear.append_item(&run_item(t!("Contents"), "run", "edit.clearContents", json!({})));
            clear.append_item(&run_item(t!("Format"), "run", "edit.clearFormats", json!({})));
            clear.append_item(&run_item(t!("Everything"), "run", "edit.clearAll", json!({})));
            section(
                &menu,
                [
                    gio::MenuItem::new_submenu(Some(&t!("Insert Cells")), &insert),
                    gio::MenuItem::new_submenu(Some(&t!("Delete Cells")), &delete),
                    gio::MenuItem::new_submenu(Some(&t!("Clear")), &clear),
                ],
            );
        }
        let sort = gio::Menu::new();
        sort.append_item(&run_item(t!("Ascending"), "run", "data.sortAscending", json!({})));
        sort.append_item(&run_item(t!("Descending"), "run", "data.sortDescending", json!({})));
        section(&menu, [gio::MenuItem::new_submenu(Some(&t!("Sort")), &sort), item(t!("Filter"), "win.filter")]);
        let mut extra = vec![item(if note { t!("Edit Note…") } else { t!("Insert Note…") }, "win.note")];
        if note {
            extra.push(run_item(t!("Delete Note"), "run-note", "review.deleteComment", json!({})));
        }
        extra.push(item(if link { t!("Edit Link…") } else { t!("Insert Link…") }, "win.link"));
        if link {
            extra.push(run_item(t!("Remove Link"), "run-link", "edit.clearHyperlinks", json!({})));
        }
        section(&menu, extra);
        popup(&gtk::PopoverMenu::from_model(Some(&menu)), &page.grid, x, y);
    }
}

/// Acción, comando y parámetro de cada opción que se marca y se desmarca.
const TOGGLES: [(&str, &str, &str); 12] = [
    ("table-header", "table.headerRow", "on"),
    ("table-total", "table.totalRow", "on"),
    ("table-rows", "table.bandedRows", "on"),
    ("table-cols", "table.bandedColumns", "on"),
    ("table-first", "table.firstColumn", "on"),
    ("table-last", "table.lastColumn", "on"),
    ("chart-legend", "chart.set", "legend"),
    ("chart-labels", "chart.set", "dataLabels"),
    ("chart-grid", "chart.set", "gridlines"),
    ("freeze", "view.freezePanes", "cell"),
    ("gridlines", "view.gridlines", "on"),
    ("filter", "data.filter", "toggle"),
];

fn document_menu() -> (gtk::MenuButton, gtk::Label) {
    let menu = gio::Menu::new();
    let zoom = gio::MenuItem::new(None, None);
    zoom.set_attribute_value("custom", Some(&"zoom".to_variant()));
    section(&menu, [zoom]);
    let step = |label: String, action: &str| {
        let item = gio::MenuItem::new(Some(&label), None);
        item.set_action_and_target_value(Some(action), Some(&1i32.to_variant()));
        item
    };
    section(&menu, [step(t!("Undo"), "win.undo"), step(t!("Redo"), "win.redo")]);
    section(&menu, [item(t!("Save"), "win.save"), item(t!("Save As…"), "win.save-as"), item(t!("Export as PDF…"), "win.export-pdf"), item(t!("Print…"), "win.print")]);
    section(&menu, [item(t!("Freeze Rows and Columns Before the Cell"), "win.freeze"), item(t!("Grid Lines"), "win.gridlines")]);
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    // Elegir un zoom cierra su lista, no el menú que la contiene.
    popover.set_cascade_popdown(false);
    let value = gtk::Label::builder().css_classes(["numeric"]).build();
    popover.add_child(&zoom_row(&value), "zoom");
    (gtk::MenuButton::builder().icon_name("view-more-symbolic").popover(&popover).tooltip_text(t!("Workbook Menu")).build(), value)
}

/// El zoom es un solo desplegable, con los pasos dentro.
fn zoom_row(value: &gtk::Label) -> gtk::Box {
    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let popover = gtk::Popover::builder().child(&list).build();
    let steps = gtk::Box::builder().spacing(6).margin_bottom(4).build();
    let step = |icon: &str, tooltip: String, action: &str| gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).action_name(action).css_classes(["flat", "circular"]).build();
    let current = gtk::Label::builder().hexpand(true).css_classes(["numeric"]).build();
    value.bind_property("label", &current, "label").sync_create().build();
    steps.append(&step("list-remove-symbolic", t!("Zoom Out"), "win.zoom-out"));
    steps.append(&current);
    steps.append(&step("list-add-symbolic", t!("Zoom In"), "win.zoom-in"));
    list.append(&steps);
    list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    for percent in [50, 75, 100, 125, 150, 200] {
        let name = gtk::Label::builder().label(format!("{percent} %")).xalign(0.0).build();
        let button = gtk::Button::builder().child(&name).css_classes(["flat", "menu-row"]).build();
        button.set_action_name(Some("win.zoom"));
        button.set_action_target_value(Some(&(percent as f64).to_variant()));
        button.connect_clicked(close);
        list.append(&button);
    }
    let label = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    label.append(value);
    label.append(&gtk::Image::from_icon_name("pan-down-symbolic"));
    let level = gtk::MenuButton::builder().child(&label).popover(&popover).tooltip_text(t!("Choose the Zoom")).build();
    let row = gtk::Box::builder().spacing(6).margin_top(6).margin_bottom(6).margin_start(12).margin_end(6).build();
    row.append(&gtk::Label::builder().label(t!("Zoom")).xalign(0.0).hexpand(true).build());
    row.append(&level);
    row
}
