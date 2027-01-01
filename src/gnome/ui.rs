//! Una ventana: pestañas con sus libros y las herramientas, que siguen a la pestaña visible.
use super::{bar::Bar, dialogs, files, functions, grid::{Event, Grid}, limits, pivots, printing, queries, recent, rules, shapes, sidebar::Sidebar, spelling::Spelling, start::{self, Backup}, subtotals, tidy};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use posy_ui::{FileWatch, History, LossesButton, Room, Zoom, icons, menu::fill_when_opened};
use serde_json::{Value as Json, json};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};
use stem::{
    document::Document,
    model::{ObjKind, ObjRef, ShapeKind},
    names, protect, search, t,
};

pub struct Page {
    pub grid: Grid,
    pub doc: Rc<RefCell<Document>>,
    pub tab: adw::TabPage,
    pub backup: Backup,
    /// Por si otro programa cambia su archivo.
    pub watch: FileWatch,
    /// Ya se ha hecho algo en él, aunque después se haya deshecho.
    touched: Cell<bool>,
    saving: Rc<Cell<bool>>,
    /// Cuántos esperan a que acabe de escribirse para guardar otra vez.
    waiting: Cell<usize>,
    /// Por qué no se han podido recuperar algunas diferencias con otra versión.
    pub problems: RefCell<HashMap<String, String>>,
    pub spelling: Spelling,
    /// La hoja que es solo un gráfico que se está viendo en lugar de la activa.
    chart: Cell<Option<usize>>,
    stack: gtk::Stack,
    picture: gtk::Picture,
}

/// Lo que necesita un libro recién leído antes de enseñarse.
pub(super) fn prepare(doc: &mut Document) {
    doc.session.measure_with(std::sync::Arc::new(super::grid::text_width));
    doc.fit_imported();
}

impl Page {
    /// Un libro nuevo en el que no se ha hecho nada: su panel enseña Inicio.
    pub fn is_untouched(&self) -> bool {
        if !self.touched.get() && (self.grid.is_editing() || self.doc.try_borrow().is_ok_and(|d| d.is_dirty())) {
            self.touched.set(true);
        }
        !self.touched.get()
    }

    /// Lo que se está viendo.
    pub fn place(&self) -> Place {
        self.chart.get().map_or_else(|| Place::Sheet(self.doc.borrow().sheet_index()), Place::Chart)
    }

    /// Las hojas y los gráficos que ocupan una hoja, en su orden.
    pub fn places(&self, doc: &Document) -> Vec<Place> {
        let charts = self.grid.chart_sheets(doc);
        let at = |before: usize| charts.list.iter().enumerate().filter(move |(_, c)| c.before == before).map(|(i, _)| Place::Chart(i));
        let n = doc.wb().sheets.len();
        let mut all: Vec<Place> = (0..n).flat_map(|i| at(i).chain([Place::Sheet(i)])).collect();
        all.extend(charts.list.iter().enumerate().filter(|(_, c)| c.before >= n).map(|(i, _)| Place::Chart(i)));
        all
    }

    /// Mientras se vuelve a leer su archivo no se puede cambiar nada.
    pub fn lock(&self, on: bool) {
        self.grid.cancel();
        self.stack.set_sensitive(!on);
    }

    /// Hay que tenerlo mientras se escribe el libro en otro hilo. Si tarda, se dice.
    pub fn start_saving(&self, ui: &Ui) -> SavingNow {
        self.saving.set(true);
        let (saving, busy) = (self.saving.clone(), ui.busy.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            if saving.get() {
                busy.start();
            }
        });
        SavingNow(self.saving.clone(), ui.busy.clone())
    }

    fn is_saving(&self) -> bool {
        self.saving.get() || self.waiting.get() > 0
    }

    /// Espera a que acabe de escribirse y a los guardados que ya se hayan pedido.
    pub async fn saved(&self) {
        while self.is_saving() {
            glib::timeout_future(std::time::Duration::from_millis(30)).await;
        }
    }

    /// Lo mismo para quien va a guardar, que no espera a los demás que esperan.
    pub async fn turn_to_save(&self) {
        self.waiting.set(self.waiting.get() + 1);
        while self.saving.get() {
            glib::timeout_future(std::time::Duration::from_millis(30)).await;
        }
        self.waiting.set(self.waiting.get() - 1);
    }

    /// El teclado, para lo que se está viendo.
    pub fn focus(&self) -> bool {
        if self.chart.get().is_some() { self.picture.grab_focus() } else if self.grid.is_writing() { self.grid.take_keyboard() } else { self.grid.grab_focus() }
    }
}

pub struct SavingNow(Rc<Cell<bool>>, gtk::Spinner);

impl Drop for SavingNow {
    fn drop(&mut self) {
        self.0.set(false);
        self.1.stop();
    }
}

/// Una hoja del libro, o una de las que son solo un gráfico, que van aparte.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    Sheet(usize),
    Chart(usize),
}

pub struct Ui {
    pub window: adw::ApplicationWindow,
    pub tabs: adw::TabView,
    pub toasts: adw::ToastOverlay,
    pub pages: RefCell<Vec<Rc<Page>>>,
    pub busy: gtk::Spinner,
    split: adw::OverlaySplitView,
    title: adw::WindowTitle,
    modified: gtk::Image,
    history: Rc<History>,
    losses: LossesButton,
    /// El libro y el estado con los que se miró si se pierde algo al guardar.
    weighed: Cell<(usize, bool, bool, bool)>,
    name_box: gtk::Entry,
    formula: gtk::TextView,
    zoom: Zoom,
    pub sidebar: OnceCell<Rc<Sidebar>>,
    /// Ya se ha enseñado lo que se puede recuperar.
    pub offered: Cell<bool>,
    bar: OnceCell<Rc<Bar>>,
}

thread_local! {
    /// Las ventanas viven mientras estén abiertas; el resto de referencias son débiles.
    static WINDOWS: RefCell<Vec<Rc<Ui>>> = const { RefCell::new(Vec::new()) };
}

pub fn windows() -> Vec<Rc<Ui>> {
    WINDOWS.with_borrow(Clone::clone)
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

/// Lo que puede crecer la barra de fórmulas antes de desplazarse.
const FORMULA_HEIGHT: i32 = 120;

/// Abre un menú o una ventanita en un punto de `parent` y la retira al cerrarse.
pub fn popup(popover: &impl IsA<gtk::Popover>, parent: &impl IsA<gtk::Widget>, x: f64, y: f64) {
    let popover = popover.as_ref();
    popover.set_parent(parent);
    popover.set_has_arrow(false);
    popover.set_halign(gtk::Align::Start);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    let owner = parent.as_ref().clone().downgrade();
    let had_keyboard = parent.as_ref().has_focus();
    popover.connect_closed(move |p| {
        // Si la acción cambia lo que se ve, GTK puede llevarse el teclado al primer botón de la ventana.
        if let Some(owner) = owner.upgrade().filter(|_| had_keyboard) {
            owner.grab_focus();
        }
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
    let popover = gtk::PopoverMenu::from_model(gio::MenuModel::NONE);
    fill_when_opened(&popover, |popover| {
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
        super::updates::section(&menu);
        section(&menu, [item(t!("Keyboard Shortcuts"), "win.shortcuts"), item(t!("About Stem"), "win.about")]);
        popover.set_menu_model(Some(&menu));
        popover.add_child(&recent::theme_selector(), "theme");
    });
    popover.connect_show(|_| recent::refresh());
    popover.connect_closed(|popover| {
        let ui = WINDOWS.with_borrow(|w| w.iter().find(|ui| popover.root().is_some_and(|r| r == *ui.window.upcast_ref::<gtk::Root>())).cloned());
        if let Some(ui) = ui {
            ui.back_to_sheet();
        }
    });
    gtk::MenuButton::builder().icon_name("open-menu-symbolic").popover(&popover).primary(true).tooltip_text(t!("Main Menu")).build()
}

/// Cuando pase un momento desde que se abrió o se cerró el último libro.
pub fn release_memory_soon() {
    thread_local! { static ASKED: Cell<u32> = const { Cell::new(0) } }
    let turn = ASKED.get().wrapping_add(1);
    ASKED.set(turn);
    glib::timeout_add_local_once(std::time::Duration::from_secs(1), move || {
        if ASKED.get() == turn {
            stem::memory::release_unused();
        }
    });
}

impl Ui {
    pub fn current(app: &adw::Application) -> Option<Rc<Ui>> {
        let active = app.active_window();
        WINDOWS.with_borrow(|w| w.iter().find(|ui| Some(ui.window.upcast_ref()) == active.as_ref()).or(w.last()).cloned())
    }

    pub fn open_window(app: &adw::Application) -> Rc<Ui> {
        let window = adw::ApplicationWindow::builder().application(app).default_width(1240).default_height(780).title("Stem").build();
        window.set_size_request(360, 294);
        if super::app_id() == super::DEVEL_ID {
            // La cabecera a rayas de las versiones de prueba de GNOME.
            window.add_css_class("devel");
        }
        let tabs = adw::TabView::new();
        tabs.remove_shortcuts(adw::TabViewShortcuts::ALL_SHORTCUTS);
        tabs.add_shortcuts(adw::TabViewShortcuts::CONTROL_TAB | adw::TabViewShortcuts::CONTROL_SHIFT_TAB | adw::TabViewShortcuts::ALT_DIGITS);
        posy_ui::keys::free_digits(&tabs);
        let title = adw::WindowTitle::new("Stem", "");

        let header = adw::HeaderBar::new();
        let modified = gtk::Image::builder().icon_name(icons::UNSAVED).tooltip_text(t!("Unsaved Changes")).visible(false).build();
        let title_box = gtk::Box::builder().halign(gtk::Align::Center).build();
        title_box.append(&modified);
        title_box.append(&title);
        header.set_title_widget(Some(&title_box));
        let sidebar_button = gtk::ToggleButton::builder().icon_name("sidebar-show-symbolic").tooltip_text(t!("Side Panel")).build();
        header.pack_start(&sidebar_button);
        let search = gtk::Button::builder().icon_name("edit-find-symbolic").tooltip_text(t!("Find in Workbook")).action_name("win.find").build();
        header.pack_start(&search);
        let own: Rc<RefCell<Weak<Ui>>> = Rc::default();
        let (reader, traveller) = (own.clone(), own.clone());
        let history = History::new(
            "win.undo(1)",
            "win.redo(1)",
            move |redo| reader.borrow().upgrade().map(|ui| ui.steps(redo)).unwrap_or_default(),
            move |redo, count| {
                if let Some(ui) = traveller.borrow().upgrade() {
                    let _ = WidgetExt::activate_action(&ui.window, if redo { "win.redo" } else { "win.undo" }, Some(&(count as i32).to_variant()));
                    if let Some(page) = ui.page() {
                        page.grid.grab_focus();
                    }
                }
            },
        );
        header.pack_start(&history.root);
        let main_menu = main_menu();
        let (document_menu, zoom) = document_menu(&history.menu);
        header.pack_end(&document_menu);
        header.pack_end(&main_menu);
        let busy = gtk::Spinner::new();
        header.pack_end(&busy);
        let losses = LossesButton::new("win.save-as");
        header.pack_end(&losses.root);

        let name_box = gtk::Entry::builder().width_chars(8).max_width_chars(10).tooltip_text(t!("Go to a Cell, or Name the Selected Ones")).valign(gtk::Align::Start).build();
        let formula = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar).accepts_tab(false).hexpand(true).left_margin(10).right_margin(10).top_margin(7).bottom_margin(7).build();
        formula.update_property(&[gtk::accessible::Property::Label(&t!("Cell Contents"))]);
        let field = gtk::ScrolledWindow::builder()
            .child(&formula)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(FORMULA_HEIGHT)
            .hexpand(true)
            .build();
        field.add_css_class("formula-field");
        // Al pasar a otra línea el texto se desplaza antes de que la barra crezca, y cabría entero.
        field.vadjustment().connect_value_changed(|a| {
            if a.value() > 0.0 && a.upper() <= f64::from(FORMULA_HEIGHT) {
                a.set_value(0.0);
            }
        });
        for text in [formula.upcast_ref::<gtk::Widget>(), name_box.upcast_ref()] {
            keep_from_header(text);
        }
        let formula_bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        formula_bar.add_css_class("formula-bar");
        formula_bar.append(&name_box);
        formula_bar.append(&field);

        let tab_bar = adw::TabBar::builder().view(&tabs).autohide(true).build();
        posy_ui::tabs::watch(&tab_bar);
        let view = adw::ToolbarView::builder().top_bar_style(adw::ToolbarStyle::Raised).bottom_bar_style(adw::ToolbarStyle::Raised).build();
        view.add_top_bar(&header);
        view.add_top_bar(&tab_bar);
        view.add_top_bar(&formula_bar);
        // Los avisos salen sobre la hoja, como en Leaf, sin tapar la barra de abajo.
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&tabs));
        view.set_content(Some(&toasts));
        let split = adw::OverlaySplitView::builder().content(&view).min_sidebar_width(240.0).max_sidebar_width(240.0).build();
        split.bind_property("show-sidebar", &sidebar_button, "active").bidirectional().sync_create().build();
        for hidden in [main_menu.upcast_ref::<gtk::Widget>(), search.upcast_ref()] {
            split.bind_property("show-sidebar", hidden, "visible").invert_boolean().sync_create().build();
        }
        window.set_content(Some(&split));
        let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 760sp").expect("condición fija"));
        narrow.add_setter(&split, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow);
        let narrower = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 560sp").expect("condición fija"));
        narrower.add_setter(&split, "collapsed", Some(&true.to_value()));
        history.set_room_at(&narrower, Room::Buttons);
        window.add_breakpoint(narrower);
        // En lo más estrecho, deshacer y rehacer pasan al menú del libro.
        let narrowest = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 460sp").expect("condición fija"));
        narrowest.add_setter(&split, "collapsed", Some(&true.to_value()));
        history.set_room_at(&narrowest, Room::Menu);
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
            history: history.clone(),
            losses,
            weighed: Default::default(),
            name_box,
            formula,
            zoom,
            sidebar: OnceCell::new(),
            offered: Cell::new(false),
            bar: OnceCell::new(),
        });
        own.replace(Rc::downgrade(&ui));
        let weak = own.borrow().clone();
        history.set_repeat("win.repeat", move || own.borrow().upgrade().and_then(|ui| Some(ui.page()?.doc.borrow().repeatable())).unwrap_or_default(), move |count| {
            if let Some(ui) = weak.upgrade() {
                ui.repeat(count);
            }
        });
        if let Some(menu) = document_menu.popover() {
            let ui = Rc::downgrade(&ui);
            menu.connect_closed(move |_| {
                if let Some(ui) = ui.upgrade() {
                    ui.back_to_sheet();
                }
            });
        }
        let sidebar = Sidebar::new(Rc::downgrade(&ui));
        ui.split.set_sidebar(Some(&sidebar.panel.root));
        let _ = ui.sidebar.set(sidebar);
        ui.add_actions();
        let bar = Bar::new(&ui);
        view.add_bottom_bar(&bar.toolbar.root);
        let _ = ui.bar.set(bar);
        ui.connect();
        // En la hoja, Tab pasa de celda: para salir de ella con el teclado está F6.
        let weak = Rc::downgrade(&ui);
        let tops = [formula_bar.upcast::<gtk::Widget>(), header.upcast()];
        posy_ui::access::cycle_zones(&ui.window, move || {
            let Some(ui) = weak.upgrade() else { return vec![] };
            let sheet = ui.page().map(|page| page.grid.keyboard_place());
            let panel = ui.sidebar.get().map(|sidebar| sidebar.panel.root.clone().upcast());
            let bar = ui.bar.get().map(|bar| bar.toolbar.root.clone());
            sheet.into_iter().chain(panel).chain(bar).chain(tops.iter().cloned()).collect()
        });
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
                    ui.update();
                    page.focus();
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
                    // Puede haberse ido a otra ventana mientras se preguntaba.
                    if !ui.pages.borrow().iter().any(|p| Rc::ptr_eq(p, &page)) {
                        return;
                    }
                    if close {
                        page.backup.discard();
                        ui.pages.borrow_mut().retain(|p| !Rc::ptr_eq(p, &page));
                    }
                    posy_ui::tabs::close(&tabs, &page.tab, close);
                    release_memory_soon();
                    if ui.pages.borrow().is_empty() {
                        ui.window.close();
                    }
                });
                glib::Propagation::Stop
            }
        ));
        self.connect_moves();
        let asking = Rc::new(Cell::new(false));
        self.window.connect_close_request(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_| {
                if ui.pages.borrow().iter().all(|p| !p.doc.borrow().is_dirty() && !p.grid.is_editing() && !p.is_saving()) {
                    ui.forget();
                    return glib::Propagation::Proceed;
                }
                if !asking.replace(true) {
                    let asking = asking.clone();
                    glib::spawn_future_local(async move {
                        if !files::may_close_all(&ui).await {
                            asking.set(false);
                            return;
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
                    && ui.go_or_name(entry.text().trim())
                {
                    page.grid.clear_object();
                    page.grid.show_active();
                    page.grid.grab_focus();
                    // Ya sin el cursor en él, dice dónde se está y no lo que se tecleó.
                    ui.update();
                }
            }
        ));
        super::hear::name_dialogs(&self.window);
        // Cerrado un diálogo, se sigue en la hoja: el menú del que salió ya no existe para devolverle el teclado.
        self.window.connect_visible_dialog_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |window| {
                if window.visible_dialog().is_none() {
                    glib::idle_add_local_once(move || {
                        if gtk::prelude::GtkWindowExt::focus(&ui.window).is_none_or(|f| !f.is::<gtk::Text>()) {
                            ui.take_keyboard();
                        }
                    });
                }
            }
        ));
        // Al salir sin ir a ninguna parte, vuelve a decir dónde se está.
        let focus = gtk::EventControllerFocus::new();
        focus.connect_leave(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| {
                glib::idle_add_local_once(move || ui.update());
            }
        ));
        self.name_box.add_controller(focus);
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

    /// La ventana en la que está ahora un libro, que puede no ser la que lo abrió.
    fn of(page: &std::rc::Weak<Page>) -> Option<(Rc<Ui>, Rc<Page>)> {
        let page = page.upgrade()?;
        let ui = windows().into_iter().find(|ui| ui.pages.borrow().iter().any(|p| Rc::ptr_eq(p, &page)))?;
        Some((ui, page))
    }

    /// Una pestaña se puede arrastrar a otra ventana, o fuera para que tenga la suya.
    fn connect_moves(self: &Rc<Self>) {
        let app = self.window.application().and_downcast::<adw::Application>();
        self.tabs.connect_create_window(move |_| {
            let ui = Ui::open_window(app.as_ref()?);
            ui.offered.set(true);
            Some(ui.tabs.clone())
        });
        self.tabs.connect_page_attached(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, tab, _| {
                let moved = windows().into_iter().filter(|from| !Rc::ptr_eq(from, &ui)).find_map(|from| {
                    let mut pages = from.pages.borrow_mut();
                    let at = pages.iter().position(|p| p.tab == *tab)?;
                    Some(pages.remove(at))
                });
                let Some(page) = moved else { return };
                ui.pages.borrow_mut().push(page.clone());
                // La barra de pestañas aún está soltando el arrastre.
                glib::idle_add_local_once(move || {
                    if ui.page().is_some_and(|p| Rc::ptr_eq(&p, &page)) {
                        ui.update();
                        page.focus();
                    }
                });
            }
        ));
        // Una ventana sin pestañas se cierra, pero no mientras se arrastra la última.
        let close_empty = |ui: &Rc<Ui>| {
            let ui = Rc::downgrade(ui);
            glib::idle_add_local_once(move || {
                if let Some(ui) = ui.upgrade().filter(|ui| ui.tabs.n_pages() == 0 && ui.pages.borrow().is_empty() && !ui.tabs.is_transferring_page()) {
                    ui.window.close();
                }
            });
        };
        self.tabs.connect_page_detached(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, _, _| {
                close_empty(&ui);
            }
        ));
        self.tabs.connect_is_transferring_page_notify(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_| close_empty(&ui)
        ));
    }

    /// La ventana se cierra con todo guardado o descartado.
    fn forget(&self) {
        self.pages.borrow().iter().for_each(|p| p.backup.discard());
        WINDOWS.with_borrow_mut(|w| w.retain(|ui| ui.window != self.window));
    }

    fn add_actions(self: &Rc<Self>) {
        let plain: Vec<(&str, fn(&Rc<Ui>))> = vec![
            ("corrections", super::spelling::show),
            ("new", |ui| ui.new_document()),
            ("recoverable", |ui| {
                ui.new_document();
                ui.show_sidebar();
            }),
            ("new-window", |ui| {
                if let Some(app) = ui.window.application().and_downcast::<adw::Application>() {
                    Ui::open_window(&app).new_document();
                    start::refresh();
                }
            }),
            ("open", |ui| files::choose(ui)),
            ("save", |ui| files::save(ui)),
            ("save-as", |ui| {
                if let Some(page) = ui.page() {
                    files::save_as(ui, &page);
                }
            }),
            ("export-pdf", |ui| printing::export_pdf(ui)),
            ("print", |ui| printing::print(ui)),
            ("page-setup", |ui| printing::page_setup(ui)),
            ("protect", |ui| files::protect(ui)),
            ("unprotect-sheet", |ui| {
                if let Some(page) = ui.page() {
                    let sheet = page.doc.borrow().sheet_index();
                    dialogs::unprotect_sheet(ui, sheet);
                }
            }),
            ("number-format", |ui| {
                if let Some(bar) = ui.bar.get() {
                    bar.toolbar.open("format");
                }
            }),
            ("close-tab", |ui| {
                // Mientras una se lleva fuera, libadwaita no admite que se cierre otra.
                if let Some(page) = ui.page().filter(|_| !ui.tabs.is_transferring_page()) {
                    ui.tabs.close_page(&page.tab);
                }
            }),
            ("fullscreen", |ui| ui.window.set_fullscreened(!ui.window.is_fullscreen())),
            ("clear-recent", |_| recent::clear()),
            ("find", |ui| ui.search(false)),
            ("replace", |ui| ui.search(true)),
            ("repeat", |ui| ui.repeat(1)),
            ("sidebar", |ui| ui.split.set_show_sidebar(!ui.split.shows_sidebar())),
            ("zoom-in", |ui| ui.zoom_by(10.0)),
            ("zoom-out", |ui| ui.zoom_by(-10.0)),
            ("zoom-reset", |ui| {
                if let Some(page) = ui.page() {
                    page.grid.set_zoom(100.0);
                }
            }),
            ("copy-format", |ui| {
                if let Some(page) = ui.page().filter(|p| p.grid.take_format()) {
                    let hint = t!("Select the cells to apply the formatting to. Escape cancels.");
                    let toast = adw::Toast::builder().title(hint).use_markup(false).build();
                    ui.toasts.add_toast(toast.clone());
                    page.grid.set_notice(Some(toast));
                }
            }),
            ("sort", |ui| tidy::sort(ui)),
            ("duplicates", |ui| tidy::duplicates(ui)),
            ("split", |ui| tidy::split(ui)),
            ("chart-title", |ui| dialogs::chart_title(ui)),
            ("chart-trendline", |ui| dialogs::chart_trendline(ui)),
            ("chart-errors", |ui| dialogs::chart_errors(ui)),
            ("color-rules", |ui| rules::show(ui)),
            ("note", |ui| dialogs::note(ui)),
            ("link", |ui| dialogs::link(ui)),
            ("note-add", |ui| dialogs::note(ui)),
            ("note-edit", |ui| dialogs::note(ui)),
            ("link-add", |ui| dialogs::link(ui)),
            ("link-edit", |ui| dialogs::link(ui)),
            ("limits", |ui| limits::edit(ui)),
            ("subtotals", |ui| subtotals::edit(ui)),
            ("pivot", |ui| pivots::edit(ui)),
            ("pivot-refresh", |ui| pivots::refresh(ui)),
            ("pivot-ascending", |ui| pivots::sort(ui, false)),
            ("pivot-descending", |ui| pivots::sort(ui, true)),
            ("pivot-delete", |ui| pivots::delete(ui)),
            ("group", |ui| ui.group(true)),
            ("ungroup", |ui| ui.group(false)),
            ("picture", |ui| files::insert_picture(ui)),
            ("symbols", |ui| dialogs::symbols(ui)),
            ("shape-text", |ui| {
                if let Some(page) = ui.page() {
                    page.grid.write_in_shape(None);
                }
            }),
            ("shape-options", |ui| shapes::options(ui)),
            ("functions", |ui| functions::show(ui)),
            ("data-insert", |ui| queries::insert(ui)),
            ("data-change", |ui| queries::change(ui)),
            ("data-refresh", |ui| queries::refresh(ui, false)),
            ("data-refresh-all", |ui| queries::refresh(ui, true)),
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
        let shape = gio::SimpleAction::new("insert-shape", Some(glib::VariantTy::STRING));
        shape.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, kind| {
                if let Some(kind) = kind.and_then(|k| k.str()) {
                    ui.insert_shape(kind);
                }
            }
        ));
        self.window.add_action(&shape);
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
                        "paste" => page.grid.paste(false),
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
                        if name == "undo" && page.grid.undo_writing() {
                            return;
                        }
                        // Con una celda a medias, deshacer la deja como estaba.
                        return page.grid.cancel();
                    }
                    ui.run(command, json!({"steps": steps.and_then(|s| s.get::<i32>()).unwrap_or(1)}));
                }
            ));
            self.window.add_action(&action);
        }
        let correct = gio::SimpleAction::new("correct", Some(&<(String, String)>::static_variant_type()));
        correct.connect_activate(glib::clone!(
            #[weak(rename_to = ui)]
            self,
            move |_, target| {
                let Some((word, params)) = target.and_then(|t| t.get::<(String, String)>()) else { return };
                super::spelling::correct(&ui, &word, &serde_json::from_str(&params).unwrap_or_default());
            }
        ));
        self.window.add_action(&correct);
        for name in ["run", "run-never", "run-table", "run-no-table", "run-chart", "run-image", "run-shape", "run-object", "run-note", "run-link", "run-cells"] {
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

    fn group(&self, on: bool) {
        if let Some(page) = self.page().filter(|p| p.grid.commit(false)) {
            page.grid.group_selection(on);
        }
    }

    /// Los comandos de objetos actúan sobre el que está seleccionado.
    fn aim(&self, id: &str, params: &mut Json) {
        let Some(object) = self.page().and_then(|p| p.grid.selected_object()) else { return };
        if id.starts_with("chart.") {
            params["chart"] = object.id.into();
        } else if id.starts_with("shape.") {
            params["id"] = object.id.into();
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
        self.try_run(id, params).map_err(|e| self.toast(&e)).ok()
    }

    /// Lo mismo, para quien enseña el error en otro sitio.
    pub fn try_run(&self, id: &str, params: Json) -> Result<Json, String> {
        let Some(page) = self.page() else { return Err(String::new()) };
        if page.chart.get().is_some() {
            match id {
                "sheet.activate" | "sheet.next" | "sheet.previous" | "home.insertSheet" | "edit.goTo" | "edit.undo" | "edit.redo" => page.chart.set(None),
                "home.deleteSheet" => {}
                _ if id.starts_with("sheet.") => {}
                // Lo demás cambiaría celdas que no se ven.
                _ => return Err(t!("This sheet is only a chart")),
            }
        }
        let writing = page.grid.writing_at();
        if page.grid.is_editing() && (id != "sheet.activate" || writing.is_some()) && !page.grid.commit(false) {
            return Err(t!("Finish editing the cell first"));
        }
        let objects = |page: &Page| {
            let doc = page.doc.borrow();
            let sheet = doc.sheet();
            let charts = sheet.charts.iter().map(|c| ObjRef::new(ObjKind::Chart, c.id));
            charts.chain(sheet.images.iter().map(|i| ObjRef::new(ObjKind::Image, i.id))).collect::<Vec<_>>()
        };
        let before = id.starts_with("insert.").then(|| objects(&page));
        // Con una forma elegida, el formato es para ella.
        let change = page.grid.for_shape(id, &params);
        let shaped = change.is_some();
        let (id, params) = change.map_or((id, params), |change| ("shape.edit", change));
        let result = page.doc.borrow_mut().run(id, params);
        // Lo recién insertado queda seleccionado: si no, Supr borraría las celdas de debajo.
        if let Some(new) = before.and_then(|before| objects(&page).into_iter().find(|o| !before.contains(o))) {
            page.grid.show_object(new);
        }
        self.refresh(&page);
        if shaped && writing.is_some() {
            page.grid.write_in_shape(writing);
        }
        result
    }

    /// Un cuadro de texto queda listo para escribir en él.
    fn insert_shape(&self, kind: &str) {
        let Some(page) = self.page().filter(|p| p.grid.commit(false)) else { return };
        let result = page.doc.borrow_mut().insert_shape(kind);
        let id = result.as_ref().ok().copied();
        if let Some(id) = id {
            page.grid.show_object(ObjRef::new(ObjKind::Shape, id));
        }
        self.finish(&page, result.map(|_| Json::Null));
        if id.is_some() && kind == "textBox" {
            page.grid.write_in_shape(None);
        }
    }

    fn search(&self, replace: bool) {
        self.split.set_show_sidebar(true);
        if let Some(sidebar) = self.sidebar.get() {
            sidebar.start_search(replace);
        }
    }

    fn repeat(&self, count: usize) {
        if let Some(page) = self.page().filter(|p| p.grid.commit(false)) {
            let result = page.doc.borrow_mut().repeat(count);
            self.finish(&page, result.map(|()| Json::Null));
        }
    }

    pub fn replace(&self, query: &search::Query, found: &[search::Found], with: &str) {
        let Some(page) = self.page().filter(|p| p.grid.commit(false)) else { return };
        let done = search::replace(&mut page.doc.borrow_mut(), query, found, with);
        self.refresh(&page);
        match done.reason {
            Some(reason) if found.len() == 1 => self.toast(&reason),
            Some(reason) => self.toast(&t!("{n} replacements. {left} cells were not changed: {reason}", n = done.changed, left = done.left, reason = reason)),
            None if found.len() != 1 => self.toast(&t!("{n} replacements", n = done.changed)),
            None => {}
        }
    }

    /// Los pasos que se pueden deshacer o rehacer, el más reciente primero.
    fn steps(&self, redo: bool) -> Vec<Option<String>> {
        let Some(page) = self.page() else { return Vec::new() };
        let doc = page.doc.borrow();
        let list = if redo { &doc.state().redo } else { &doc.state().undo };
        list.iter().rev().map(|step| Some(stem::i18n::tr(&step.label))).collect()
    }

    pub fn filter(&self, cell: stem::core::CellRef, params: Json) {
        if let Some(page) = self.page() {
            let result = page.doc.borrow_mut().filter(cell, params);
            self.finish(&page, result);
        }
    }

    pub fn refresh(&self, page: &Page) {
        page.grid.refresh();
        self.update();
        self.back_to_sheet();
    }

    pub fn finish(&self, page: &Page, result: Result<Json, String>) -> Option<Json> {
        self.refresh(page);
        match result {
            Ok(value) => Some(value),
            Err(e) => {
                self.toast(&e);
                None
            }
        }
    }

    /// La siguiente tecla es para la hoja, o para la fórmula que se está escribiendo.
    pub fn take_keyboard(&self) {
        if let Some(page) = self.page()
            && !(if page.chart.get().is_some() { page.focus() } else { page.grid.take_keyboard() })
        {
            self.formula.grab_focus();
        }
    }

    /// Después de usar la barra o el menú del libro se sigue en la hoja: lo siguiente que se teclee es para ella.
    pub fn back_to_sheet(&self) {
        let (window, bar) = (self.window.clone(), self.bar.get().map(|b| b.toolbar.root.clone()));
        let (Some(bar), Some(page)) = (bar, self.page()) else { return };
        // Los menús terminan de cerrarse antes.
        glib::idle_add_local_once(move || {
            let Some(focus) = gtk::prelude::GtkWindowExt::focus(&window) else { return };
            let button = focus.ancestor(gtk::MenuButton::static_type()).and_downcast::<gtk::MenuButton>();
            let open = button.as_ref().is_some_and(|b| b.is_active());
            let menu = focus.ancestor(gtk::Popover::static_type());
            // En el tamaño de la letra, que está en la propia barra. Un campo de un menú se cierra con él.
            let writing = focus.is::<gtk::Text>() && menu.is_none();
            if (focus.is_ancestor(&bar) || button.is_some()) && !open && !writing && menu.is_none_or(|m| !m.is_visible()) {
                page.focus();
            }
        });
    }

    pub fn toast(&self, text: &str) {
        let toast = adw::Toast::builder().title(text).use_markup(false).build();
        // Quien quería cambiar algo tiene a mano cómo poder hacerlo.
        if text == protect::refusal() {
            toast.set_button_label(Some(&t!("Unprotect")));
            toast.set_action_name(Some("win.unprotect-sheet"));
        }
        self.toasts.add_toast(toast);
    }

    /// Un aviso de algo que quizá no se quería, con un botón para deshacerlo mientras sea lo último.
    pub fn toast_undo(&self, text: &str) {
        let Some(page) = self.page() else { return };
        let steps = page.doc.borrow().state().undo.len();
        let toast = adw::Toast::builder().title(text).use_markup(false).button_label(t!("Undo")).build();
        toast.connect_button_clicked(glib::clone!(
            #[weak]
            page,
            #[weak(rename_to = root)]
            self.window,
            move |_| {
                let ui = windows().into_iter().find(|ui| ui.window == root);
                let last = page.doc.borrow().state().undo.len() == steps;
                if let Some(ui) = ui.filter(|ui| last && ui.page().is_some_and(|p| Rc::ptr_eq(&p, &page))) {
                    ui.run("edit.undo", json!({}));
                }
            }
        ));
        self.toasts.add_toast(toast);
    }

    /// Lo escrito en la casilla del sitio: va a unas celdas o a un nombre, y si es un nombre nuevo, se
    /// lo pone a lo seleccionado, como en Excel.
    fn go_or_name(&self, text: &str) -> bool {
        let error = match self.try_run("edit.goTo", json!({"reference": text})) {
            Ok(_) => return true,
            Err(error) => error,
        };
        let Some(page) = self.page().filter(|p| p.grid.selected_object().is_none() && p.chart.get().is_none()) else { return false };
        if !names::looks_like_name(text) {
            self.toast(&error);
            return false;
        }
        let named = names::name_selection(&mut page.doc.borrow_mut(), text);
        self.refresh(&page);
        match named {
            Ok(cells) => self.toast_undo(&t!("“{name}” is now {cells}", name = text, cells = cells)),
            Err(error) => {
                self.toast(&error);
                return false;
            }
        }
        true
    }

    pub fn delete_name(self: &Rc<Self>, index: usize) {
        let Some(page) = self.page() else { return };
        let Some(name) = page.doc.borrow().wb().names.get(index).map(|n| n.name.clone()) else { return };
        let deleted = names::delete(&mut page.doc.borrow_mut(), index);
        self.refresh(&page);
        match deleted {
            Ok(()) => self.toast_undo(&t!("“{name}” deleted", name = name)),
            Err(error) => self.toast(&error),
        }
    }

    pub fn new_document(self: &Rc<Self>) {
        self.add(Document::blank(self.untitled()), None, false);
        start::refresh();
    }

    /// El primer nombre libre para un libro nuevo.
    pub fn untitled(&self) -> String {
        let used: Vec<String> = self.pages.borrow().iter().filter(|p| !p.is_untouched()).map(|p| p.doc.borrow().title().to_string()).collect();
        (1..).map(|n| if n == 1 { t!("Untitled Workbook") } else { t!("Untitled Workbook {n}", n = n) }).find(|t| !used.contains(t)).unwrap_or_default()
    }

    /// El panel de Revisión, con un tipo a la vista.
    pub fn show_review(&self, kind: usize) {
        self.show_sidebar();
        if let Some(sidebar) = self.sidebar.get() {
            sidebar.panel.show(posy_ui::sidebar::View::Review);
            sidebar.panel.review.show_kind(kind);
        }
    }

    /// Si se ve esa parte del panel.
    pub fn is_showing(&self, view: posy_ui::View) -> bool {
        self.split.shows_sidebar() && self.sidebar.get().is_some_and(|s| s.panel.view() == view)
    }

    /// «Comentar»: la celda que se esté escribiendo se termina antes.
    pub fn comment(&self) {
        if let Some((sidebar, page)) = self.sidebar.get().zip(self.page().filter(|p| !p.grid.is_editing() || p.grid.commit(false))) {
            self.show_sidebar();
            sidebar.comment(&page);
        }
    }

    pub fn add_comment(self: &Rc<Self>, text: &str) {
        if let Some(sidebar) = self.sidebar.get() {
            sidebar.add_comment(self, text);
        }
    }

    /// La lista de Revisión, sin volver a revisar la ortografía.
    pub fn list_review(&self) {
        if let Some(sidebar) = self.sidebar.get() {
            sidebar.list();
        }
    }

    pub fn fill_sidebar(&self) {
        if let Some(sidebar) = self.sidebar.get() {
            sidebar.fill();
        }
    }

    pub fn show_sidebar(&self) {
        self.split.set_show_sidebar(true);
    }

    pub fn add_page(self: &Rc<Self>, doc: Document) -> Rc<Page> {
        self.add(doc, None, true)
    }

    /// Un libro que ya tiene su copia de recuperación.
    pub fn add_page_with(self: &Rc<Self>, doc: Document, copy: Option<stem::recovery::Copy>) {
        self.add(doc, copy, true);
    }

    /// Otra vez el mismo archivo, en su misma pestaña.
    pub fn put_back(&self, page: &Page, mut doc: Document) {
        prepare(&mut doc);
        doc.resume(&page.doc.borrow());
        page.doc.replace(doc);
        page.problems.borrow_mut().clear();
        page.chart.set(None);
        page.grid.set_document(page.doc.clone());
        self.update();
        release_memory_soon();
    }

    fn add(self: &Rc<Self>, mut doc: Document, copy: Option<stem::recovery::Copy>, touched: bool) -> Rc<Page> {
        prepare(&mut doc);
        // Un libro nuevo sin tocar deja su sitio al que se abre.
        let spare = self.page().filter(|p| touched && p.is_untouched());
        let grid = Grid::default();
        let doc = Rc::new(RefCell::new(doc));
        let scrolled = gtk::ScrolledWindow::builder().child(&grid).build();
        let picture = gtk::Picture::builder().focusable(true).margin_top(12).margin_bottom(12).margin_start(12).margin_end(12).build();
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(|keys, key, _, state| {
            let by = match key {
                gdk::Key::Page_Up | gdk::Key::KP_Page_Up => -1,
                gdk::Key::Page_Down | gdk::Key::KP_Page_Down => 1,
                _ => return glib::Propagation::Proceed,
            };
            if !super::key_state(key, state).contains(gdk::ModifierType::CONTROL_MASK) {
                return glib::Propagation::Proceed;
            }
            // La pestaña puede haberse ido a otra ventana.
            let root = keys.widget().and_then(|w| w.root());
            if let Some(ui) = windows().into_iter().find(|ui| Some(ui.window.upcast_ref()) == root.as_ref()) {
                ui.turn(by);
            }
            glib::Propagation::Stop
        });
        picture.add_controller(keys);
        let stack = gtk::Stack::new();
        stack.add_child(&scrolled);
        stack.add_child(&picture);
        let watch = |page: &std::rc::Weak<Page>| {
            let with = |act: fn(&Rc<Ui>, &Rc<Page>)| {
                let page = page.clone();
                move || {
                    if let Some((ui, page)) = Ui::of(&page) {
                        act(&ui, &page);
                    }
                }
            };
            let page = page.clone();
            let dirty = move || page.upgrade().is_some_and(|p| p.grid.is_editing() || p.doc.borrow().is_dirty());
            (dirty, with(files::reload), with(files::save_as))
        };
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.set_vexpand(true);
        let tab = self.tabs.append(&content);
        content.append(&stack);
        let page = Rc::new_cyclic(|page| {
            let (dirty, reload, save_copy) = watch(page);
            let watch = FileWatch::new(dirty, reload, save_copy);
            content.prepend(&watch.root);
            Page { grid: grid.clone(), doc: doc.clone(), tab: tab.clone(), backup: Backup::new(copy), watch, touched: Cell::new(touched), saving: Rc::default(), waiting: Cell::default(), problems: RefCell::default(), spelling: Spelling::default(), chart: Cell::default(), stack, picture }
        });
        self.pages.borrow_mut().push(page.clone());
        let weak = Rc::downgrade(&page);
        grid.connect(move |event| {
            if let Some((ui, _)) = Ui::of(&weak) {
                ui.event(event);
            }
        });
        grid.set_document(doc);
        self.tabs.set_selected_page(&tab);
        self.formula.set_buffer(Some(&grid.buffer()));
        if let Some(spare) = spare {
            self.tabs.close_page(&spare.tab);
        }
        self.update();
        grid.grab_focus();
        Self::calculated(&page);
        release_memory_soon();
        page
    }

    /// Un libro con muchas fórmulas se enseña con los resultados de su archivo: al acabar de
    /// calcularlo se ponen los suyos. Si en ese momento se está revisando la ortografía, que lee la misma
    /// copia, se la espera un poco: sin soltarla, las celdas no se pueden quedar donde están, y los
    /// huecos ocuparían 40 MB en un libro de muchas filas.
    fn calculated(page: &Rc<Page>) {
        if !page.doc.borrow().session.is_calculating() {
            page.doc.borrow_mut().session.settle();
            return;
        }
        let page = Rc::downgrade(page);
        let mut patience = 50;
        glib::timeout_add_local(std::time::Duration::from_millis(20), move || {
            let weak = &page;
            let Some(page) = weak.upgrade() else { return glib::ControlFlow::Break };
            let Ok(mut doc) = page.doc.try_borrow_mut() else { return glib::ControlFlow::Continue };
            if doc.session.is_calculating() {
                return glib::ControlFlow::Continue;
            }
            if page.spelling.is_reading() && patience > 0 {
                patience -= 1;
                return glib::ControlFlow::Continue;
            }
            page.grid.forget_book();
            doc.session.settle();
            drop(doc);
            page.grid.queue_draw();
            if let Some((ui, _)) = Ui::of(weak) {
                ui.update();
            }
            release_memory_soon();
            glib::ControlFlow::Break
        });
    }

    fn event(self: &Rc<Self>, event: Event) {
        match event {
            Event::Changed => self.update(),
            Event::Error(e) => self.toast(&e),
            Event::Context(x, y) => self.context_menu(x, y),
            Event::Filter(cell, at) => dialogs::filter(self, cell, at),
            Event::List(cell, at) => limits::choose(self, cell, at),
            Event::Refused(refusal) => limits::refused(self, refusal),
            Event::OpenLink(target) => self.follow(target),
            Event::Overwrite(from, to) => dialogs::overwrite(self, from, to),
            Event::Turn(by) => self.turn(by),
        }
    }

    /// Enseña una hoja que es solo un gráfico.
    pub fn show_chart(&self, index: usize) {
        let Some(page) = self.page().filter(|p| p.grid.commit(false)) else { return };
        page.chart.set(Some(index));
        self.update();
        page.focus();
    }

    /// Ctrl+Re Pág y Ctrl+Av Pág: la hoja de al lado de las que se ven.
    fn turn(&self, by: i32) {
        let Some(page) = self.page() else { return };
        let to = {
            let doc = page.doc.borrow();
            let charts = page.grid.chart_sheets(&doc);
            if charts.list.is_empty() {
                None
            } else {
                let now = page.place();
                let hidden = |place: &Place| match *place {
                    Place::Sheet(i) => doc.wb().sheets[i].visibility != stem::model::sheet::Visibility::Visible,
                    Place::Chart(i) => charts.list[i].hidden,
                };
                let all: Vec<Place> = page.places(&doc).into_iter().filter(|p| *p == now || !hidden(p)).collect();
                let at = all.iter().position(|p| *p == now).unwrap_or_default() as i32 + by;
                Some(usize::try_from(at).ok().and_then(|at| all.get(at).copied()))
            }
        };
        match to {
            None => {
                self.run(if by < 0 { "sheet.previous" } else { "sheet.next" }, json!({}));
            }
            Some(Some(Place::Sheet(sheet))) => {
                if self.run("sheet.activate", json!({"sheet": sheet})).is_some() {
                    page.focus();
                }
            }
            Some(Some(Place::Chart(chart))) => self.show_chart(chart),
            Some(None) => {}
        }
    }

    fn follow(&self, target: String) {
        let target = if target.starts_with("www.") { format!("https://{target}") } else { target };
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

    /// Vuelve a pintar las hojas, también en pequeño, tras cambiar cómo se ven.
    pub fn redraw(&self) {
        self.pages.borrow().iter().for_each(|p| p.grid.queue_draw());
        if let Some(sidebar) = self.sidebar.get() {
            sidebar.draw_soon();
        }
        self.back_to_sheet();
    }

    /// Pone las herramientas al día con la celda activa.
    pub fn update(&self) {
        let Some(page) = self.page() else { return };
        let Ok(doc) = page.doc.try_borrow() else { return };
        for p in self.pages.borrow().iter() {
            if let Ok(d) = p.doc.try_borrow() {
                p.tab.set_title(d.title());
                if p.tab.indicator_icon().is_some() != d.is_dirty() {
                    p.tab.set_indicator_icon(d.is_dirty().then(|| gio::ThemedIcon::new(icons::UNSAVED)).as_ref());
                    p.tab.set_indicator_tooltip(&t!("Unsaved Changes"));
                }
            }
        }
        let charts = page.grid.chart_sheets(&doc);
        if page.chart.get().is_some_and(|i| i >= charts.list.len()) {
            page.chart.set(None);
        }
        let shown = page.chart.get();
        self.show_place(&page, &doc);
        self.title.set_title(doc.title());
        self.modified.set_visible(doc.is_dirty());
        self.title.set_subtitle(if self.split.shows_sidebar() && !self.split.is_collapsed() { "" } else { shown.map_or(&doc.sheet().name, |i| &charts.list[i].name) });
        self.window.set_title(Some(&format!("{} - Stem", doc.title())));
        let sheet = doc.sheet();
        let selection = doc.selection();
        let object = page.grid.selected_object();
        let shape = object.filter(|o| o.kind == ObjKind::Shape).and_then(|o| stem::shapes::find(&doc, o.id));
        self.formula.set_editable(object.is_none() && shown.is_none() && !protect::is_locked(doc.wb(), sheet, selection.active));
        if self.name_box.focus_child().is_none() {
            let name = match object.map(|o| o.kind) {
                Some(ObjKind::Chart) => t!("Chart"),
                Some(ObjKind::Image) => t!("Image"),
                Some(ObjKind::Shape) if shape.is_some_and(|s| s.kind == ShapeKind::TextBox) => t!("Text"),
                Some(ObjKind::Shape) => t!("Shape"),
                Some(_) => t!("Object"),
                None if shown.is_some() => t!("Chart"),
                None => names::of_selection(&doc).unwrap_or_else(|| selection.active.a1()),
            };
            if self.name_box.text() != name {
                self.name_box.set_text(&name);
            }
        }
        self.zoom.set(sheet.zoom as f64);
        self.enable("page-setup", shown.is_none());
        self.enable("zoom-in", sheet.zoom < 400);
        self.enable("zoom-out", sheet.zoom > 25);
        if let Some(sidebar) = self.sidebar.get() {
            sidebar.set_starting(page.is_untouched());
            sidebar.update(&doc, &page);
        }
        if let Some(bar) = self.bar.get() {
            bar.update(&doc, object);
        }

        let state = doc.state();
        self.enable("undo", !state.undo.is_empty() || page.grid.is_editing());
        self.enable("redo", !state.redo.is_empty());
        let repeat = object.is_none() && !doc.repeatable().is_empty();
        self.enable("repeat", repeat);
        self.history.show_repeat(repeat && state.redo.is_empty());
        self.weigh(&doc);

        let table = sheet.table_at(selection.active).filter(|_| object.is_none());
        self.enable("run-table", table.is_some());
        self.enable("run-no-table", table.is_none() && object.is_none());
        let loaded = table.is_some() && stem::engine::cmd::query::query_at_selection(state).is_some();
        self.enable("data-change", loaded);
        self.enable("data-refresh", loaded);
        self.enable("data-refresh-all", doc.wb().queries.iter().any(|q| q.load.table.is_some()));
        self.enable("run-object", object.is_some());
        let image = object.is_some_and(|o| o.kind == ObjKind::Image);
        self.enable("run-image", image);
        let changes = shape.is_some_and(stem::shapes::can_change);
        self.enable("run-shape", changes);
        self.enable("shape-options", changes);
        self.enable("shape-text", shape.is_some_and(stem::shapes::has_inside));
        self.enable("color-rules", object.is_none());
        let chart = object.filter(|o| o.kind == ObjKind::Chart).and_then(|o| sheet.charts.iter().find(|c| c.id == o.id));
        self.enable("run-chart", chart.is_some());
        self.enable("chart-title", chart.is_some());
        self.enable("chart-errors", chart.is_some_and(|c| !stem::document::error_series(c).is_empty()));
        self.enable("chart-trendline", chart.is_some_and(|c| !stem::document::trend_series(c).is_empty()));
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
        // Viendo un gráfico que ocupa la hoja, lo que cambiaría celdas queda en gris.
        for name in ["copy-format", "sort", "duplicates", "split"] {
            self.enable(name, shown.is_none() && object.is_none());
        }
        for name in ["cut", "copy", "paste", "zoom", "zoom-reset", "note", "link", "picture", "insert-shape", "number-format"] {
            self.enable(name, shown.is_none());
        }
        if shown.is_some() {
            for name in ["zoom-in", "zoom-out", "repeat", "run-table", "run-no-table", "run-object", "run-image", "run-shape", "shape-options", "shape-text", "run-chart", "chart-title", "chart-trendline", "chart-errors", "run-cells"] {
                self.enable(name, false);
            }
            for name in ["run-note", "note-edit", "note-add", "run-link", "link-edit", "link-add"].into_iter().chain(TOGGLES.map(|(name, ..)| name)) {
                self.enable(name, false);
            }
            self.history.show_repeat(false);
        }
    }

    /// La cuadrícula, o el gráfico que ocupa la hoja entera.
    fn show_place(&self, page: &Page, doc: &Document) {
        let shown = page.chart.get();
        let buffer = if let Some(index) = shown {
            page.picture.set_paintable(page.grid.chart_sheet_picture(doc, index, None).as_ref());
            page.stack.set_visible_child(&page.picture);
            gtk::TextBuffer::new(None)
        } else {
            if let Some(grid) = page.grid.parent() {
                page.stack.set_visible_child(&grid);
            }
            page.picture.set_paintable(gdk::Paintable::NONE);
            page.grid.buffer()
        };
        if self.formula.buffer() != buffer {
            self.formula.set_buffer(Some(&buffer));
        }
        // Lo que se teclee no puede acabar en la hoja que queda debajo.
        page.grid.set_can_focus(shown.is_none());
        self.formula.set_sensitive(shown.is_none());
        if let Some(bar) = self.bar.get() {
            bar.toolbar.root.set_sensitive(shown.is_none());
        }
    }

    /// Avisa en la cabecera de las partes del archivo que faltarían al guardar encima.
    fn weigh(&self, doc: &Document) {
        let now = (std::sync::Arc::as_ptr(doc.wb()) as usize, doc.is_dirty(), doc.import_only(), doc.cut.is_empty());
        if self.weighed.replace(now) == now {
            return;
        }
        let parts = doc.losses();
        if let Some(reason) = doc.not_read() {
            self.losses.show(&reason, if doc.cut.is_empty() { &doc.unread } else { &doc.cut });
        } else if doc.path.is_none() || parts.is_empty() {
            self.losses.hide();
        } else {
            self.losses.show(&doc.loss_reason(), &parts);
        }
    }

    pub fn context_menu(self: &Rc<Self>, x: f64, y: f64) {
        let Some(page) = self.page() else { return };
        let menu = gio::Menu::new();
        let object = page.grid.selected_object();
        let (cols, rows, grouped, list, table, pivot, note, link) = {
            let doc = page.doc.borrow();
            let s = doc.selection();
            (
                s.ranges.iter().all(|r| r.is_full_cols()),
                s.ranges.iter().all(|r| r.is_full_rows()),
                // Filas y columnas que ya están en un grupo.
                (
                    s.ranges.iter().any(|r| doc.sheet().rows.range(r.start.row..=r.end.row).any(|(_, l)| l.outline > 0)),
                    s.ranges.iter().any(|r| doc.sheet().cols.range(r.start.col..=r.end.col).any(|(_, l)| l.outline > 0)),
                ),
                stem::subtotals::list(&doc).is_some(),
                doc.sheet().table_at(s.active).is_some(),
                stem::pivots::at(&doc, s.active).is_some(),
                doc.sheet().comments.get(&s.active).map(|c| c.threaded),
                doc.sheet().hyperlinks.contains_key(&s.active),
            )
        };
        if let Some(shape) = page.grid.selected_shape().filter(stem::shapes::can_change) {
            let text = stem::shapes::has_inside(&shape).then(|| item(t!("Edit Text"), "win.shape-text"));
            section(&menu, text.into_iter().chain([item(t!("Shape Options…"), "win.shape-options")]));
            section(&menu, super::bar::shape_flips().map(|(label, way)| run_item(label, "run-shape", "shape.edit", json!({"flip": way}))));
            section(&menu, [run_item(t!("Delete Shape"), "run-object", "object.delete", json!({}))]);
            return popup(&gtk::PopoverMenu::from_model(Some(&menu)), &page.grid, x, y);
        }
        if object.is_some() {
            section(&menu, [run_item(t!("Delete"), "run-object", "object.delete", json!({}))]);
            return popup(&gtk::PopoverMenu::from_model(Some(&menu)), &page.grid, x, y);
        }
        if let Some(words) = super::spelling::cell_menu(&page, x, y).filter(|_| !cols && !rows) {
            menu.append_section(None, &words);
        }
        let special = gio::Menu::new();
        for (label, what) in [(t!("Values Only"), "values"), (t!("Formulas Only"), "formulas"), (t!("Format Only"), "formats"), (t!("Column Widths"), "columnWidths")] {
            special.append_item(&run_item(label, "run", "edit.pasteSpecial", json!({"what": what})));
        }
        special.append_item(&run_item(t!("Rows as Columns"), "run", "edit.pasteSpecial", json!({"what": "all", "transpose": true})));
        section(
            &menu,
            [item(t!("Cut"), "win.cut"), item(t!("Copy"), "win.copy"), item(t!("Copy Formatting"), "win.copy-format"), item(t!("Paste"), "win.paste"), gio::MenuItem::new_submenu(Some(&t!("Paste Special")), &special)],
        );
        if cols && !rows {
            section(
                &menu,
                [
                    run_item(t!("Insert Columns"), "run", "home.insertColumns", json!({})),
                    run_item(t!("Delete Columns"), "run", "home.deleteColumns", json!({})),
                    item(t!("Delete Duplicate Rows…"), "win.duplicates"),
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
                    item(t!("Delete Duplicate Rows…"), "win.duplicates"),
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
            delete.append_item(&item(t!("Duplicate Rows…"), "win.duplicates"));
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
        if pivot {
            section(&menu, [item(t!("Change Pivot Table…"), "win.pivot"), item(t!("Refresh Pivot Table"), "win.pivot-refresh"), item(t!("Delete Pivot Table"), "win.pivot-delete")]);
        }
        if cols != rows {
            let (group, ungroup, grouped) =
                if cols { (t!("Group Columns"), t!("Ungroup Columns"), grouped.1) } else { (t!("Group Rows"), t!("Ungroup Rows"), grouped.0) };
            let mut items = vec![item(group, "win.group")];
            if grouped {
                items.push(item(ungroup, "win.ungroup"));
            }
            section(&menu, items);
        }
        let sort = gio::Menu::new();
        let mut data = vec![gio::MenuItem::new_submenu(Some(&t!("Sort")), &sort)];
        if pivot {
            // El informe se ordena desde sus campos: mover sus celdas lo estropearía.
            sort.append_item(&item(t!("Ascending"), "win.pivot-ascending"));
            sort.append_item(&item(t!("Descending"), "win.pivot-descending"));
        } else {
            sort.append_item(&run_item(t!("Ascending"), "run", "data.sortAscending", json!({})));
            sort.append_item(&run_item(t!("Descending"), "run", "data.sortDescending", json!({})));
            sort.append_item(&item(t!("By Several Columns…"), "win.sort"));
            data.push(item(t!("Filter"), "win.filter"));
            if list {
                data.push(item(t!("Subtotals…"), "win.subtotals"));
            }
            if list || table {
                data.push(item(t!("Pivot Table…"), "win.pivot"));
            }
            data.push(item(t!("Split Text into Columns…"), "win.split"));
            data.push(item(t!("Allowed Values…"), "win.limits"));
        }
        section(&menu, data);
        // Lo que se puede responder es un comentario, también en Excel.
        let (edit, delete) = match note {
            Some(true) => (t!("Open Comment"), t!("Delete Comment")),
            Some(false) => (t!("Edit Note…"), t!("Delete Note")),
            None => (t!("Insert Note…"), String::new()),
        };
        let mut extra = vec![item(edit, "win.note")];
        if note.is_some() {
            extra.push(run_item(delete, "run-note", "review.deleteComment", json!({})));
        }
        extra.push(item(if link { t!("Edit Link…") } else { t!("Insert Link…") }, "win.link"));
        if link {
            extra.push(run_item(t!("Remove Link"), "run-link", "edit.clearHyperlinks", json!({})));
        }
        section(&menu, extra);
        if stem::engine::cmd::query::query_at_selection(page.doc.borrow().state()).is_some() {
            section(&menu, [item(t!("Update Data"), "win.data-refresh")]);
        }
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

fn document_menu(history: &gio::Menu) -> (gtk::MenuButton, Zoom) {
    let menu = gio::Menu::new();
    section(&menu, [Zoom::item()]);
    menu.append_section(None, history);
    section(&menu, [item(t!("Save"), "win.save"), item(t!("Save As…"), "win.save-as"), item(t!("Protect with a Password…"), "win.protect")]);
    section(&menu, [item(t!("Page Setup…"), "win.page-setup"), item(t!("Export as PDF…"), "win.export-pdf"), item(t!("Print…"), "win.print")]);
    // Solo está en los libros que tienen datos de fuera.
    let update = item(t!("Update All Data"), "win.data-refresh-all");
    update.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
    section(&menu, [update]);
    section(&menu, [item(t!("Freeze Rows and Columns Before the Cell"), "win.freeze"), item(t!("Grid Lines"), "win.gridlines"), item(t!("Show #### When a Number Doesn't Fit"), "app.hashes"), item(t!("Check Spelling as You Type"), "app.spelling")]);
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    let zoom = Zoom::new("win.zoom-out", "win.zoom-in", &[], |percent| format!("win.zoom({percent}.0)"));
    zoom.attach(&popover);
    (gtk::MenuButton::builder().icon_name("view-more-symbolic").popover(&popover).tooltip_text(t!("Workbook Menu")).build(), zoom)
}

/// Lo que se hace con el ratón en este texto no llega a la cabecera, que movería o maximizaría la
/// ventana al arrastrar o pulsar dos veces.
fn keep_from_header(text: &gtk::Widget) {
    // Un clic se desentiende en cuanto el ratón se mueve; un arrastre, no.
    let drag = gtk::GestureDrag::new();
    drag.connect_drag_begin(|drag, _, _| drop(drag.set_state(gtk::EventSequenceState::Claimed)));
    text.add_controller(drag);
}
