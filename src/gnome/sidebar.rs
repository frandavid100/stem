//! El panel lateral: la pieza común, con las hojas y la búsqueda de Stem.
use super::{
    dialogs, hear, review, spelling, start,
    ui::{Page, Place, Ui, item, main_menu, run_item},
};
use adw::prelude::*;
use gtk::{gdk, gio, glib};
use posy_ui::{Search, View, search::{Act, Hit}};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};
use stem::{core::CellRef, model::sheet::Visibility, search::{self, Found}, t};

/// Lo que se ve de una hoja en la lista.
#[derive(PartialEq, Clone)]
struct Entry {
    place: Place,
    name: String,
    color: Option<[u8; 3]>,
    hidden: bool,
    protected: bool,
}

const THUMBNAIL: (i32, i32) = (190, 118);

pub struct Sidebar {
    pub panel: posy_ui::Sidebar,
    ui: Weak<Ui>,
    list: gtk::ListBox,
    search: Search,
    pub search_button: gtk::ToggleButton,
    shown: RefCell<(Vec<Entry>, Option<Place>)>,
    /// La búsqueda que se ve, con lo encontrado.
    found: RefCell<(search::Query, Vec<Found>)>,
    /// Las búsquedas pedidas: solo vale la respuesta de la última.
    asked: Cell<usize>,
    /// Ya están los botones para todas las diferencias.
    all: Cell<bool>,
    updating: Cell<bool>,
    pictures: RefCell<Vec<gtk::Picture>>,
    /// El libro que enseñan las miniaturas; cambia con cada edición.
    drawn: Cell<(usize, usize, bool)>,
    waiting: RefCell<Option<glib::SourceId>>,
    starting: Cell<bool>,
    /// El nombre de la versión con la que se compara.
    comparing: RefCell<Option<String>>,
    /// Ya se sabe qué faltas de ortografía hay.
    listed: Cell<bool>,
    /// El libro, la hoja y la celda del comentario que se está empezando.
    about: RefCell<Option<(Weak<Page>, String, CellRef)>>,
}

impl Sidebar {
    pub fn new(ui: Weak<Ui>) -> Rc<Sidebar> {
        let panel = posy_ui::Sidebar::new(&t!("Sheets"));
        let search_button = gtk::ToggleButton::builder().icon_name("edit-find-symbolic").tooltip_text(t!("Find in Workbook")).build();
        panel.header.pack_start(&search_button);
        panel.header.pack_end(&main_menu());

        let scopes = [t!("Entire Workbook"), t!("This Sheet")];
        let search = Search::new(&t!("Find in Workbook"), &t!("Entire Cells"), &scopes.each_ref().map(String::as_str));
        panel.set_search(&search.root);
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.add_css_class("sheet-list");
        panel.set_pages(&list);
        let add = gtk::Button::builder().child(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t!("New Sheet")).build()).build();
        panel.set_add(&add);
        let kinds = review::outline_kinds();
        panel.outline.set_kinds(&kinds.each_ref().map(String::as_str));
        panel.review.set_kinds(review::kinds(false, false));
        panel.review.set_can_compare(true);

        let this = Rc::new(Sidebar {
            panel,
            ui,
            list,
            search,
            search_button,
            shown: Default::default(),
            found: Default::default(),
            asked: Default::default(),
            all: Default::default(),
            updating: Cell::new(false),
            pictures: Default::default(),
            drawn: Default::default(),
            waiting: Default::default(),
            starting: Default::default(),
            comparing: Default::default(),
            listed: Default::default(),
            about: Default::default(),
        });
        this.connect(&add);
        this
    }

    fn connect(self: &Rc<Self>, add: &gtk::Button) {
        // En la hoja lo hace ella. Aquí, tras aplicar una corrección o responder a un comentario. Lo que
        // se está escribiendo en un campo lo deshace él, y la tecla no llega.
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(|keys, key, _, state| {
            let held = super::key_state(key, state) & (gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK);
            let action = match key.to_lower() {
                gdk::Key::z if held == gdk::ModifierType::CONTROL_MASK => "win.undo",
                gdk::Key::z if held == gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK => "win.redo",
                gdk::Key::y if held == gdk::ModifierType::CONTROL_MASK => "win.redo",
                _ => return glib::Propagation::Proceed,
            };
            let _ = keys.widget().map(|panel| panel.activate_action(action, Some(&1i32.to_variant())));
            glib::Propagation::Stop
        });
        self.panel.root.add_controller(keys);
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
        let weak = Rc::downgrade(self);
        self.panel.outline.connect_menu(
            |id| review::name_in(id).is_some(),
            move |id, x, y| {
                if let Some((this, index)) = weak.upgrade().zip(review::name_in(id)) {
                    this.name_menu(index, x, y);
                }
            },
        );
        let ui = self.ui.clone();
        self.panel.review.connect_act(move |act| {
            if let Some(ui) = ui.upgrade() {
                match act {
                    review::Act::Comment => ui.comment(),
                    review::Act::New(text) => ui.add_comment(&text),
                    act => review::act(&ui, act),
                }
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
                ui.take_keyboard();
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
                let Some((place, hidden)) = this.shown.borrow().0.get(row.index() as usize).map(|e| (e.place, e.hidden)) else { return };
                let index = match place {
                    Place::Sheet(index) => index,
                    Place::Chart(index) => {
                        ui.show_chart(index);
                        // Con una celda a medias que no se puede dejar, sigue la hoja de antes.
                        return this.select(ui.page().map(|p| p.place()));
                    }
                };
                if hidden {
                    // Mostrarla rehace la lista, y esta fila todavía está atendiendo el clic.
                    glib::idle_add_local_once(move || {
                        ui.run("sheet.unhide", json!({"sheet": index}));
                        ui.run("sheet.activate", json!({"sheet": index}));
                    });
                    return;
                }
                if let Some(page) = ui.page().filter(|p| p.place() != place) {
                    // Al escribir una fórmula, cambiar de hoja sirve para señalar celdas de otra.
                    if page.grid.is_editing() && !page.grid.buffer_is_formula() && !page.grid.commit(false) {
                        return;
                    }
                    ui.run("sheet.activate", json!({"sheet": index}));
                }
            }
        ));
        let weak = Rc::downgrade(self);
        self.search.connect_find(move |query| {
            if let Some(this) = weak.upgrade() {
                this.find(query);
            }
        });
        let weak = Rc::downgrade(self);
        self.search.connect_act(move |act| {
            if let Some(this) = weak.upgrade() {
                this.act(act);
            }
        });
        self.search_button.connect_toggled(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |b| {
                this.panel.set_searching(b.is_active());
                if b.is_active() {
                    this.search.start(false);
                } else if let Some(page) = this.ui.upgrade().and_then(|ui| ui.page()) {
                    page.grid.grab_focus();
                }
            }
        ));
    }

    /// Para Ctrl+F y Ctrl+H.
    pub fn start_search(&self, replace: bool) {
        self.panel.show(View::Search);
        self.search.start(replace);
    }

    /// Busca aparte, para que se pueda seguir escribiendo en un libro grande.
    fn find(self: &Rc<Self>, query: posy_ui::search::Query) {
        let Some(page) = self.ui.upgrade().and_then(|ui| ui.page()) else { return };
        let (wb, sheet) = {
            let doc = page.doc.borrow();
            (doc.wb().clone(), doc.sheet_index())
        };
        let query = search::Query { text: query.text, match_case: query.match_case, whole: query.whole, sheet: (query.scope == 1).then_some(sheet), replacing: query.replacing };
        let turn = self.asked.get() + 1;
        self.asked.set(turn);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let what = query.clone();
            let names: Vec<String> = wb.sheets.iter().map(|s| s.name.clone()).collect();
            let Ok(found) = gio::spawn_blocking(move || search::find(&wb, &what)).await else { return };
            let Some(this) = weak.upgrade().filter(|this| this.asked.get() == turn) else { return };
            let hit = |f: &Found| Hit { text: f.text.clone(), range: f.range.clone(), place: f.cell.a1(), group: names[f.sheet].clone(), ..Default::default() };
            let hits = found.iter().map(hit).collect();
            this.found.replace((query, found));
            this.search.set(hits);
        });
    }

    fn act(&self, act: Act) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (query, found) = self.found.borrow().clone();
        let (list, with) = match act {
            Act::Close => return self.search_button.set_active(false),
            Act::Go(index) => {
                if let Some(f) = found.get(index) {
                    review::go(&ui, f.sheet, Some(f.cell));
                }
                return;
            }
            Act::Replace(index, with) => (found.get(index).cloned().into_iter().collect(), with),
            Act::ReplaceAll(with) => (found, with),
        };
        // La lista puede ser de antes de activar «Reemplazar»: no se cambia nada con ella.
        if query.replacing {
            ui.replace(&query, &list, &with);
        }
        self.search.refresh();
    }

    fn select(&self, place: Option<Place>) {
        let row = self.shown.borrow().0.iter().position(|e| Some(e.place) == place).and_then(|i| self.list.row_at_index(i as i32));
        let updating = self.updating.replace(true);
        self.list.select_row(row.as_ref());
        self.updating.set(updating);
    }

    /// La hoja en la lista, que puede tener por medio las que son solo un gráfico.
    fn sheet(&self, index: usize) -> Option<(gtk::ListBoxRow, Entry)> {
        let shown = self.shown.borrow();
        let at = shown.0.iter().position(|e| e.place == Place::Sheet(index))?;
        Some((self.list.row_at_index(at as i32)?, shown.0[at].clone()))
    }

    pub fn update(self: &Rc<Self>, doc: &stem::document::Document, page: &Page) {
        let charts = page.grid.chart_sheets(doc);
        let entry = |place| match place {
            Place::Sheet(i) => {
                let s = &doc.wb().sheets[i];
                Entry {
                    place,
                    name: s.name.clone(),
                    color: s.tab_color.as_ref().and_then(|c| c.resolve(&doc.wb().theme)),
                    hidden: s.visibility != Visibility::Visible,
                    protected: s.is_protected(),
                }
            }
            Place::Chart(i) => {
                let c = &charts.list[i];
                Entry { place, name: c.name.clone(), color: c.color, hidden: c.hidden, protected: false }
            }
        };
        let entries: Vec<Entry> = page.places(doc).into_iter().map(entry).collect();
        let active = Some(page.place());
        let state = doc.state();
        let drawn = (std::sync::Arc::as_ptr(doc.wb()) as usize, state.undo.len() + state.redo.len(), adw::StyleManager::default().is_dark());
        if self.drawn.replace(drawn) != drawn || self.shown.borrow().0 != entries {
            self.draw_soon();
            self.search.refresh();
        }
        let before = self.shown.replace((entries.clone(), active));
        if before == (entries.clone(), active) && self.list.first_child().is_some() {
            return;
        }
        self.updating.set(true);
        let view = self.list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
        let place = view.map(|v| v.vadjustment().value()).unwrap_or_default();
        if before.0 != entries || self.list.first_child().is_none() {
            self.list.remove_all();
            self.pictures.borrow_mut().clear();
            for entry in &entries {
                self.list.append(&self.row(entry));
            }
        }
        self.select(active);
        self.updating.set(false);
        // Al rehacer la lista se pierde el sitio en el que estaba.
        self.reveal((before.1 != active || before.0.len() != entries.len()).then(|| entries.iter().position(|e| Some(e.place) == active)).flatten(), place);
    }

    /// Deja la lista donde estaba y trae a la vista la miniatura de la hoja activa, si ha cambiado.
    fn reveal(&self, index: Option<usize>, place: f64) {
        let frames = Cell::new(0);
        // Las miniaturas nuevas todavía no tienen su sitio.
        self.list.add_tick_callback(move |list, _| {
            if frames.replace(frames.get() + 1) == 0 {
                return glib::ControlFlow::Continue;
            }
            if let Some(view) = list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>() {
                let a = view.vadjustment();
                let (now, row) = (a.value(), index.and_then(|i| list.row_at_index(i as i32)));
                a.set_value(place);
                if let Some(at) = row.and_then(|row| row.compute_bounds(&view)) {
                    let top = now + at.y() as f64;
                    a.clamp_page(top, top + at.height() as f64);
                }
            }
            glib::ControlFlow::Break
        });
    }

    /// Inicio, mientras no se haga nada en el libro.
    pub fn set_starting(&self, on: bool) {
        if self.starting.replace(on) != on {
            self.panel.set_starting(on);
        }
    }

    /// Estructura y Revisión recorren todo el libro: solo se llenan cuando se ven.
    pub fn fill(&self) {
        if let Some(ui) = self.ui.upgrade() {
            spelling::check(&ui);
        }
        self.list();
    }

    /// Sin volver a revisar la ortografía.
    pub fn list(&self) {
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
                let differences = review::differences(&mut doc, &page.problems.borrow());
                let mut list = review::findings(&page, &doc);
                // Antes de tocar el panel: al cambiar lo que dice un botón, GTK pregunta en el acto qué
                // hay bajo el ratón, y si es la hoja, esta lee el libro.
                drop(doc);
                self.set_comparison(differences.as_ref(), page.spelling.is_listed());
                list.extend(differences.into_iter().flat_map(|d| d.list));
                self.panel.review.set(list);
                // Viendo un gráfico que ocupa la hoja no hay celda que comentar.
                self.panel.review.set_can_comment(matches!(page.place(), Place::Sheet(_)));
                // El comentario a medias de otro libro se deja: su celda no es de este.
                if self.about.borrow().as_ref().is_some_and(|(of, ..)| !of.upgrade().is_some_and(|of| Rc::ptr_eq(&of, &page))) {
                    self.about.take();
                    self.panel.review.set_filter(None);
                }
            }
            _ => {}
        }
    }

    /// Empieza un comentario en la celda activa, o abre el que ya tiene.
    pub fn comment(&self, page: &Rc<Page>) {
        let (index, sheet, cell, has) = {
            let doc = page.doc.borrow();
            let cell = doc.selection().active;
            (doc.sheet_index(), doc.sheet().name.clone(), cell, doc.sheet().comments.contains_key(&cell))
        };
        self.panel.show(View::Review);
        if has {
            self.panel.reveal(&review::comment_id(cell, index));
            return;
        }
        // El sitio es el de ahora, aunque después se elija otra celda.
        self.panel.review.compose(&format!("{sheet}, {}", cell.a1()), "", "");
        self.about.replace(Some((Rc::downgrade(page), sheet, cell)));
    }

    /// Pone lo escrito en su celda y lo abre. Si no se puede, sigue en el campo.
    pub fn add_comment(&self, ui: &Rc<Ui>, text: &str) {
        let Some((page, sheet, cell)) = self.about.take() else { return };
        let Some(page) = page.upgrade().filter(|p| ui.page().is_some_and(|now| Rc::ptr_eq(&now, p))) else { return };
        let index = page.doc.borrow().wb().sheets.iter().position(|s| s.name == sheet);
        let done = index.filter(|index| {
            review::go(ui, *index, Some(cell));
            // Uno puesto entretanto no se pisa.
            let taken = page.doc.borrow().sheet().comments.contains_key(&cell);
            !taken && ui.run("review.newComment", json!({"cell": cell.a1(), "text": text.trim(), "author": dialogs::me()})).is_some()
        });
        match done {
            Some(index) => {
                self.list();
                self.panel.reveal(&review::comment_id(cell, index));
            }
            None => {
                self.panel.review.compose(&format!("{sheet}, {}", cell.a1()), "", text);
                self.about.replace(Some((Rc::downgrade(&page), sheet, cell)));
            }
        }
    }

    /// Al empezar a comparar se ven solo las diferencias.
    fn set_comparison(&self, with: Option<&review::Differences>, listed: bool) {
        let panel = &self.panel.review;
        panel.set_comparison_note(with.map(|d| d.note.as_str()).filter(|n| !n.is_empty()));
        let all = with.is_some_and(|d| !d.list.is_empty());
        if self.all.replace(all) != all {
            let names = [("accept", t!("Restore All")), ("reject", t!("Keep All"))];
            panel.set_all(&names.each_ref().map(|(key, name)| (*key, name.as_str()))[..if all { 2 } else { 0 }]);
        }
        let name = with.map(|d| d.name.clone());
        let compared = self.comparing.replace(name.clone()) != name;
        if self.listed.replace(listed) != listed || compared {
            panel.set_kinds(review::kinds(name.is_some(), listed));
        }
        if compared {
            panel.set_comparison(name.as_deref());
            panel.set_filter(name.map(|_| review::DIFFERENCES));
        }
    }

    fn mark(&self, doc: &stem::document::Document) {
        self.panel.outline.select(Some(&format!("sheet:{}", doc.sheet_index())));
    }

    /// Las miniaturas se ponen al día cuando se deja de escribir, no con cada cambio.
    pub fn draw_soon(self: &Rc<Self>) {
        if let Some(source) = self.waiting.take() {
            source.remove();
        }
        let weak = Rc::downgrade(self);
        let source = glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            let Some(this) = weak.upgrade() else { return };
            this.waiting.take();
            let Some(page) = this.ui.upgrade().and_then(|ui| ui.page()) else { return };
            this.fill();
            let (w, h) = (THUMBNAIL.0 as f64, THUMBNAIL.1 as f64);
            for (entry, picture) in this.shown.borrow().0.iter().zip(this.pictures.borrow().iter()) {
                let paintable = match entry.place {
                    Place::Sheet(index) => page.grid.thumbnail(index, w, h),
                    Place::Chart(index) => page.doc.try_borrow().ok().and_then(|doc| page.grid.chart_sheet_picture(&doc, index, Some((w, h)))),
                };
                picture.set_paintable(paintable.as_ref());
            }
        });
        self.waiting.replace(Some(source));
    }

    fn row(self: &Rc<Self>, entry: &Entry) -> gtk::ListBoxRow {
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
        if entry.protected {
            line.append(&gtk::Image::builder().icon_name("channel-secure-symbolic").tooltip_text(t!("Protected sheet")).css_classes(["dim-label"]).build());
        }
        let about: Vec<String> = [(entry.hidden, t!("Hidden sheet")), (entry.protected, t!("Protected sheet"))].into_iter().filter(|(on, _)| *on).map(|(_, text)| text).collect();
        let row = hear::row(&content, &entry.name, &about.join(", "));
        // Una hoja que es solo un gráfico se ve, pero no se mueve ni cambia de nombre.
        let Place::Sheet(index) = entry.place else {
            row.add_controller(self.after_click());
            return row;
        };

        let open = glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[weak]
            row,
            move |x: f64, y: f64| this.menu(&row, index, x, y)
        );
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[strong]
            open,
            #[weak(rename_to = this)]
            self,
            #[weak]
            row,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| {
                if state.contains(gdk::ModifierType::ALT_MASK) {
                    return match key {
                        gdk::Key::Up | gdk::Key::KP_Up => this.shift(index, false),
                        gdk::Key::Down | gdk::Key::KP_Down => this.shift(index, true),
                        _ => return glib::Propagation::Proceed,
                    };
                }
                if key != gdk::Key::Menu && !(key == gdk::Key::F10 && state.contains(gdk::ModifierType::SHIFT_MASK)) {
                    return glib::Propagation::Proceed;
                }
                open(row.width() as f64 / 2.0, row.height() as f64 / 2.0);
                glib::Propagation::Stop
            }
        ));
        row.add_controller(keys);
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
        row.add_controller(self.after_click());

        let drag = gtk::DragSource::builder().actions(gdk::DragAction::MOVE).build();
        drag.connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&(index as u32).to_value())));
        // Se arrastra la miniatura, y la hoja sobre la que caería queda señalada.
        drag.connect_drag_begin(glib::clone!(
            #[weak]
            picture,
            move |source, _| source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&picture))), THUMBNAIL.0 / 2, THUMBNAIL.1 / 2)
        ));
        row.add_controller(drag);
        let drop = gtk::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
        drop.connect_enter(glib::clone!(
            #[weak]
            row,
            #[upgrade_or]
            gdk::DragAction::empty(),
            move |_, _, _| {
                if let Some(list) = row.parent().and_downcast::<gtk::ListBox>() {
                    list.drag_highlight_row(&row);
                }
                gdk::DragAction::MOVE
            }
        ));
        drop.connect_leave(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_| this.list.drag_unhighlight_row()
        ));
        drop.connect_drop(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[upgrade_or]
            false,
            move |_, value, _, _| {
                let Ok(from) = value.get::<u32>() else { return false };
                if let Some(ui) = this.ui.upgrade() {
                    // Moverla rehace la lista, y esta fila todavía está atendiendo el arrastre.
                    glib::idle_add_local_once(move || {
                        ui.run("sheet.move", json!({"sheet": from, "to": index}));
                        ui.take_keyboard();
                    });
                }
                true
            }
        ));
        row.add_controller(drop);
        row
    }

    /// Mueve una hoja un sitio, con Alt y las flechas. El teclado se queda en ella.
    fn shift(self: &Rc<Self>, index: usize, down: bool) -> glib::Propagation {
        let weak = Rc::downgrade(self);
        // Moverla rehace la lista, y esta fila todavía está atendiendo la tecla.
        glib::idle_add_local_once(move || {
            let Some((this, ui)) = weak.upgrade().and_then(|this| Some((this.clone(), this.ui.upgrade()?))) else { return };
            let count = this.shown.borrow().0.iter().filter(|e| matches!(e.place, Place::Sheet(_))).count();
            let Some(to) = (if down { Some(index + 1).filter(|to| *to < count) } else { index.checked_sub(1) }) else { return };
            hear::leave(&ui.window);
            ui.run("sheet.move", json!({"sheet": index, "to": to}));
            if let Some((row, _)) = this.sheet(to) {
                row.grab_focus();
                posy_ui::access::announce(&row, &t!("{n} of {all}", n = to + 1, all = count));
            }
        });
        glib::Propagation::Stop
    }

    /// Elegida una hoja, lo que se teclea va a ella.
    fn after_click(self: &Rc<Self>) -> gtk::GestureClick {
        let click = gtk::GestureClick::new();
        click.connect_released(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |_, n, _, _| {
                if let Some(ui) = this.ui.upgrade().filter(|_| n == 1) {
                    // La lista se queda con el teclado después de esto.
                    glib::idle_add_local_once(move || ui.take_keyboard());
                }
            }
        ));
        click
    }

    fn menu(self: &Rc<Self>, row: &gtk::ListBoxRow, index: usize, x: f64, y: f64) {
        let Some((_, entry)) = self.sheet(index) else { return };
        let visible = self.shown.borrow().0.iter().filter(|e| !e.hidden && matches!(e.place, Place::Sheet(_))).count();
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
        first.append_item(&item(if entry.protected { t!("Unprotect") } else { t!("Protect…") }, "sheet.protect"));
        menu.append_section(None, &first);
        let last = gio::Menu::new();
        if entry.hidden {
            last.append_item(&run_item(t!("Show"), "run", "sheet.unhide", json!({"sheet": index})));
        } else {
            last.append_item(&run_item(t!("Hide"), if visible > 1 { "run" } else { "run-never" }, "sheet.hide", json!({"sheet": index})));
        }
        last.append_item(&run_item(t!("Delete"), if visible > 1 || entry.hidden { "run" } else { "run-never" }, "home.deleteSheet", json!({"sheet": index})));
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
        let protect = gio::ActionEntry::builder("protect")
            .activate(glib::clone!(
                #[weak(rename_to = ui)]
                self.ui.upgrade().expect("hay ventana"),
                move |_: &gio::SimpleActionGroup, _, _| if entry.protected { dialogs::unprotect_sheet(&ui, index) } else { dialogs::protect_sheet(&ui, index) }
            ))
            .build();
        actions.add_action_entries([rename, protect]);
        popover.insert_action_group("sheet", Some(&actions));
        self.popup(&popover, row, x, y);
        let ui = self.ui.clone();
        popover.connect_closed(move |_| {
            let ui = ui.clone();
            glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                // «Renombrar…» abre su propio menú, que se queda el teclado.
                if let Some(ui) = ui.upgrade()
                    && gtk::prelude::GtkWindowExt::focus(&ui.window).is_none_or(|f| !f.is::<gtk::Text>())
                {
                    ui.take_keyboard();
                }
            });
        });
    }

    /// El menú de un nombre, en Estructura.
    fn name_menu(&self, index: usize, x: f64, y: f64) {
        let Some(ui) = self.ui.upgrade() else { return };
        let menu = gio::Menu::new();
        menu.append_item(&item(t!("Edit…"), "name.edit"));
        menu.append_item(&item(t!("Delete"), "name.delete"));
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        let entry = |name: &str, run: fn(&Rc<Ui>, usize)| {
            let ui = self.ui.clone();
            let act = move |_: &gio::SimpleActionGroup, _: &gio::SimpleAction, _: Option<&glib::Variant>| {
                if let Some(ui) = ui.upgrade() {
                    run(&ui, index);
                }
            };
            gio::ActionEntry::builder(name).activate(act).build()
        };
        let actions = gio::SimpleActionGroup::new();
        actions.add_action_entries([entry("edit", dialogs::name), entry("delete", Ui::delete_name)]);
        popover.insert_action_group("name", Some(&actions));
        super::ui::popup(&popover, &self.panel.outline.root, x, y);
        drop(ui);
    }

    /// Abre un menú junto a una miniatura. No cuelga de ella, porque lo que se elija puede rehacer la
    /// lista: GTK se cierra si una fila desaparece con su menú dentro.
    fn popup(&self, popover: &impl IsA<gtk::Popover>, row: &gtk::ListBoxRow, x: f64, y: f64) {
        let Some(home) = self.list.ancestor(gtk::Box::static_type()) else { return };
        let Some(at) = row.compute_point(&home, &gtk::graphene::Point::new(x as f32, y as f32)) else { return };
        super::ui::popup(popover, &home, at.x() as f64, at.y() as f64);
    }

    fn rename(self: &Rc<Self>, row: &gtk::ListBoxRow, index: usize) {
        let Some((_, Entry { name, .. })) = self.sheet(index) else { return };
        let entry = gtk::Entry::builder().text(&name).max_length(31).activates_default(false).build();
        entry.update_property(&[gtk::accessible::Property::Label(&t!("Sheet Name"))]);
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
                    ui.take_keyboard();
                }
            }
        ));
        let ui = self.ui.clone();
        popover.connect_closed(move |_| {
            let ui = ui.clone();
            glib::idle_add_local_once(move || {
                if let Some(ui) = ui.upgrade() {
                    ui.take_keyboard();
                }
            });
        });
        self.popup(&popover, row, row.width() as f64 / 2.0, row.height() as f64);
        entry.grab_focus();
    }
}

/// Para `STEM_CHECK`: hace con las hojas todo lo de su menú mientras el menú sigue abierto, que es
/// cuando rehacer la lista podía cerrar Stem.
pub fn check(ui: &Rc<Ui>, settle: impl Fn()) {
    let Some(this) = ui.sidebar.get() else { return };
    let count = || this.shown.borrow().0.iter().filter(|e| matches!(e.place, Place::Sheet(_))).count();
    let row = |i: usize| this.sheet(i).expect("fila").0;
    let shown = |i: usize| this.sheet(i).expect("fila").1;
    ui.run("home.insertSheet", json!({"before": count(), "name": "Check"}));
    settle();
    let at = count() - 1;
    let steps = [
        ("sheet.tabColor", json!({"sheet": at, "color": "#33D17A"})),
        ("sheet.move", json!({"sheet": at, "to": at + 1, "copy": true})),
        ("sheet.hide", json!({"sheet": at})),
        ("sheet.unhide", json!({"sheet": at})),
        ("home.deleteSheet", json!({"sheet": at + 1})),
        ("sheet.hide", json!({"sheet": at})),
    ];
    for (id, params) in steps {
        this.menu(&row(at), at, 20.0, 20.0);
        settle();
        ui.run(id, params);
        settle();
    }
    this.list.select_row(Some(&row(at)));
    settle();
    assert!(!shown(at).hidden, "la hoja oculta no se ha mostrado");
    this.rename(&row(at), at);
    settle();
    let entry = gtk::prelude::GtkWindowExt::focus(&ui.window).and_then(|f| f.ancestor(gtk::Entry::static_type())).and_downcast::<gtk::Entry>().expect("el nombre");
    entry.set_text("Otra");
    entry.emit_activate();
    settle();
    assert_eq!(shown(at).name, "Otra");
    for _ in 0..8 {
        ui.run("edit.undo", json!({}));
        settle();
    }
}

/// «Hoja N» con el primer número libre.
fn free_name(doc: &stem::document::Document) -> String {
    (1..).map(|n| t!("Sheet{n}", n = n)).find(|name| !doc.wb().sheets.iter().any(|s| s.name.eq_ignore_ascii_case(name))).unwrap_or_default()
}
