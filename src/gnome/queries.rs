//! Datos de otros archivos: elegirlos, ver cómo llegan, insertarlos como una tabla y actualizarla.
use super::{
    files, hear, places, recent,
    ui::{Page, Ui},
};
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::{Value as Json, json};
use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
};
use stem::{
    core::Value,
    engine::{cmd::query, display, query::read_ahead},
    arrange::View,
    queries::{self, BOOKS, Choice, Look, TEXT},
    t,
};

mod parts;

/// Más columnas no se miran antes de insertar, y crear sus etiquetas tarda.
const COLUMNS: usize = 40;

/// Los libros que pueden leer otros archivos: su ruta y los sitios que lee.
const PASSES: &str = "data-sources";
const MOST_PASSES: usize = 200;

/// La ventana con la que se eligen los datos, nuevos o de una tabla que ya está.
struct Window {
    ui: Rc<Ui>,
    page: Rc<Page>,
    dialog: adw::Dialog,
    nav: adw::NavigationView,
    stack: gtk::Stack,
    accept: gtk::Button,
    busy: gtk::Spinner,
    from: adw::ActionRow,
    kind: adw::ComboRow,
    item: adw::ComboRow,
    headers: adw::SwitchRow,
    place: adw::ComboRow,
    parts: parts::Parts,
    preview: Preview,
    /// La página que está encima.
    open: RefCell<Option<parts::Open>>,
    problem: adw::StatusPage,
    /// La consulta que se está cambiando.
    name: Option<String>,
    choice: RefCell<Option<Choice>>,
    look: RefCell<Option<Look>>,
    /// Lo leído para otra elección ya no vale.
    asked: Cell<usize>,
    filling: Cell<bool>,
}

/// Datos nuevos.
pub fn insert(ui: &Rc<Ui>) {
    if let Some(window) = Window::new(ui, None) {
        window.dialog.present(Some(&ui.window));
    }
}

/// De dónde salen los de la tabla en la que se está.
pub fn change(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let (name, choice, places) = {
        let doc = page.doc.borrow();
        let Some(name) = query::query_at_selection(doc.state()) else { return };
        let choice = doc.wb().queries.iter().find(|q| q.name == name).and_then(|q| Some(Choice { gone: q.load.removed.clone(), ..Choice::of(&q.source, &q.steps)? }));
        (name.to_string(), choice, query::places_read(doc.wb(), Some(name)))
    };
    let Some(choice) = choice else {
        // Lo que se preparó en Excel solo se puede buscar en otro sitio.
        if places.is_empty() {
            return ui.toast(&t!("This data does not come from a file"));
        }
        let (again, on) = (ui.clone(), page.clone());
        return places::ask(ui, &page, places, move |chosen| update(&again, on, vec![name], chosen));
    };
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if !allowed(&ui, &page, &[]).await {
            return;
        }
        if let Some(window) = Window::new(&ui, Some(name)) {
            window.dialog.present(Some(&ui.window));
            window.read(choice);
        }
    });
}

impl Window {
    fn new(ui: &Rc<Ui>, name: Option<String>) -> Option<Rc<Window>> {
        let page = ui.page()?;
        if !page.grid.commit(false) {
            return None;
        }
        let choose = list();
        let option = |icon: &str, title: String, subtitle: String| {
            let row = adw::ActionRow::builder().title(title).subtitle(subtitle).activatable(true).build();
            row.add_prefix(&gtk::Image::from_icon_name(icon));
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            choose.append(&row);
            row
        };
        let folder = option("folder-symbolic", t!("A Folder"), t!("All its files together, one below the other"));
        let file = option("x-office-spreadsheet-symbolic", t!("A File"), t!("CSV or Excel workbook"));
        choose.set_valign(gtk::Align::Start);

        let from = adw::ActionRow::builder().css_classes(["property"]).subtitle_lines(1).build();
        let again = gtk::Button::builder().label(t!("Change…")).valign(gtk::Align::Center).build();
        from.add_suffix(&again);
        let kind = adw::ComboRow::builder().title(t!("Files")).build();
        let item = adw::ComboRow::builder().title(t!("Sheet")).build();
        let headers = adw::SwitchRow::builder().title(t!("The First Row Has the Titles")).build();
        let place = adw::ComboRow::builder().title(t!("Put the Data In")).visible(name.is_none()).build();
        let (cell, empty) = {
            let doc = page.doc.borrow();
            (doc.selection().active.a1(), doc.sheet().used_range().is_none())
        };
        place.set_model(Some(&gtk::StringList::new(&[&t!("A New Sheet"), &t!("This Sheet, from {cell}", cell = cell)])));
        // En un libro nuevo no hace falta otra hoja.
        place.set_selected(u32::from(empty));
        [&kind, &item, &place].into_iter().for_each(hear::describe_choice);
        let options = list();
        for row in [from.upcast_ref::<gtk::Widget>(), kind.upcast_ref(), item.upcast_ref(), headers.upcast_ref(), place.upcast_ref()] {
            options.append(row);
        }
        let (parts, preview) = (parts::Parts::new(), Preview::new());
        let data = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(12).margin_bottom(18).margin_start(18).margin_end(18).build();
        for widget in [options.upcast_ref::<gtk::Widget>(), parts.list.upcast_ref(), preview.caption.upcast_ref(), preview.sample.upcast_ref()] {
            data.append(widget);
        }
        let problem = adw::StatusPage::builder().icon_name("dialog-warning-symbolic").title(t!("Could Not Read the Data")).build();
        let other = gtk::Button::builder().label(t!("Choose Another Source")).halign(gtk::Align::Center).css_classes(["pill"]).build();
        problem.set_child(Some(&other));
        let waiting = gtk::Spinner::builder().spinning(true).width_request(32).height_request(32).halign(gtk::Align::Center).valign(gtk::Align::Center).build();

        let stack = gtk::Stack::builder().vhomogeneous(false).build();
        choose.set_margin_top(12);
        choose.set_margin_start(18);
        choose.set_margin_end(18);
        stack.add_named(&choose, Some("choose"));
        stack.add_named(&waiting, Some("waiting"));
        stack.add_named(&problem, Some("problem"));
        stack.add_named(&scrolled(&data), Some("data"));

        let bar = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
        let cancel = gtk::Button::builder().label(t!("Cancel")).build();
        let accept = gtk::Button::builder().label(if name.is_some() { t!("Apply") } else { t!("Insert") }).css_classes(["suggested-action"]).sensitive(false).build();
        let busy = gtk::Spinner::new();
        bar.pack_start(&cancel);
        bar.pack_end(&accept);
        bar.pack_end(&busy);
        let view = adw::ToolbarView::builder().content(&stack).build();
        view.add_top_bar(&bar);
        let title = if name.is_some() { t!("Source of the Data") } else { t!("Data from Other Files") };
        let nav = adw::NavigationView::new();
        nav.add(&adw::NavigationPage::builder().title(&title).tag("data").child(&view).build());
        let dialog = adw::Dialog::builder().title(&title).content_width(620).child(&nav).build();
        if name.is_none() {
            dialog.set_focus(Some(&folder));
        }
        // Para elegir entre dos cosas basta con una ventana pequeña.
        let fit = glib::clone!(
            #[weak]
            dialog,
            #[weak]
            accept,
            move |stack: &gtk::Stack| {
                let choosing = stack.visible_child_name().is_some_and(|n| n == "choose");
                dialog.set_content_height(if choosing { 200 } else { 680 });
                accept.set_visible(!choosing);
            }
        );
        fit(&stack);
        stack.connect_visible_child_notify(fit);
        cancel.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            move |_| {
                dialog.close();
            }
        ));

        let this = Rc::new(Window {
            ui: ui.clone(),
            page,
            dialog,
            nav,
            stack,
            accept,
            busy,
            from,
            kind,
            item,
            headers,
            place,
            parts,
            preview,
            open: RefCell::default(),
            problem,
            name,
            choice: RefCell::default(),
            look: RefCell::default(),
            asked: Cell::default(),
            filling: Cell::default(),
        });
        let on = |act: fn(&Rc<Window>)| {
            let weak = Rc::downgrade(&this);
            move || {
                if let Some(this) = weak.upgrade() {
                    act(&this);
                }
            }
        };
        let act = on(|w| w.pick(true));
        folder.connect_activated(move |_| act());
        let act = on(|w| w.pick(false));
        file.connect_activated(move |_| act());
        let act = on(|w| w.pick(w.choice.borrow().as_ref().is_some_and(|c| c.folder)));
        again.connect_clicked(move |_| act());
        let act = on(|w| w.stack.set_visible_child_name("choose"));
        other.connect_clicked(move |_| act());
        let act = on(Window::accept);
        this.accept.connect_clicked(move |_| act());
        let act = on(|w| {
            w.again(|choice, look| {
                let (extension, _) = look.extensions.get(w.kind.selected() as usize)?;
                choice.extension = Some(extension.clone());
                choice.item = None;
                Some(())
            })
        });
        this.kind.connect_selected_notify(move |_| act());
        let act = on(|w| {
            w.again(|choice, look| {
                // En una carpeta, la primera opción es la primera hoja de cada libro.
                let index = (w.item.selected() as usize).checked_sub(usize::from(choice.folder));
                choice.item = index.and_then(|i| look.items.get(i)).map(|i| (i.name.clone(), i.kind.clone()));
                choice.headers = choice.headers.filter(|_| choice.folder);
                Some(())
            })
        });
        this.item.connect_selected_notify(move |_| act());
        let act = on(|w| {
            w.again(|choice, _| {
                choice.headers = Some(w.headers.is_active());
                Some(())
            })
        });
        this.headers.connect_active_notify(move |_| act());
        this.parts.connect(&this);
        let act = on(|w| {
            w.open.take();
        });
        this.nav.connect_popped(move |_, _| act());
        // La ventana se sostiene a sí misma mientras está abierta.
        let keep = RefCell::new(Some(this.clone()));
        this.dialog.connect_closed(move |_| {
            if let Some(this) = keep.take() {
                this.asked.set(usize::MAX);
            }
        });
        Some(this)
    }

    /// Cambia la elección con lo que se ha tocado y vuelve a leer.
    fn again(self: &Rc<Self>, edit: impl FnOnce(&mut Choice, &Look) -> Option<()>) {
        if self.filling.get() {
            return;
        }
        let changed = {
            let (choice, look) = (self.choice.borrow(), self.look.borrow());
            let (Some(choice), Some(look)) = (choice.as_ref(), look.as_ref()) else { return };
            let mut changed = choice.clone();
            changed.steps = None;
            changed.shape = Some(look.shape.clone());
            edit(&mut changed, look).map(|()| changed)
        };
        if let Some(choice) = changed {
            self.read(choice);
        }
    }

    /// Pide la carpeta o el archivo.
    fn pick(self: &Rc<Self>, folder: bool) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            let dialog = gtk::FileDialog::builder().title(if folder { t!("Choose a Folder") } else { t!("Choose a File") }).accept_label(t!("Choose")).modal(true).build();
            let mut before = this.choice.borrow().clone();
            if let (Some(choice), Some(look)) = (before.as_mut(), this.look.borrow().as_ref()) {
                choice.shape = Some(look.shape.clone());
            }
            let start = before.as_ref().map(|c| c.path.clone()).or_else(|| this.page.doc.borrow().path.clone());
            if let Some(parent) = start.as_deref().and_then(Path::parent).filter(|p| p.is_dir()) {
                dialog.set_initial_folder(Some(&gio::File::for_path(parent)));
            }
            let chosen = if folder {
                dialog.select_folder_future(Some(&this.ui.window)).await
            } else {
                let suffixes: Vec<&str> = TEXT.iter().chain(&BOOKS).copied().collect();
                dialog.set_filters(Some(&files::filters(&[(t!("CSV Files and Workbooks"), &suffixes)])));
                dialog.open_future(Some(&this.ui.window)).await
            };
            let Ok(file) = chosen else { return };
            let Some(path) = file.path() else { return this.fail(&t!("Only files on this computer can be opened")) };
            // Otra carpeta con los mismos archivos se lee igual; si no son iguales, desde cero.
            let same = before.filter(|c| c.folder == folder && this.name.is_some());
            this.read(match same {
                Some(choice) => Choice { path, ..choice },
                None => Choice::new(path, folder),
            });
        });
    }

    fn read(self: &Rc<Self>, choice: Choice) {
        let ticket = self.asked.get().saturating_add(1);
        self.asked.set(ticket);
        self.accept.set_sensitive(false);
        self.parts.list.set_sensitive(false);
        if self.stack.visible_child_name().is_none_or(|n| n != "data") {
            self.stack.set_visible_child_name("waiting");
        } else {
            self.busy.start();
        }
        self.choice.replace(Some(choice.clone()));
        let wb = self.page.doc.borrow().wb().clone();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let look = gio::spawn_blocking(move || queries::look(&wb, &choice)).await;
            if this.asked.get() != ticket {
                return;
            }
            this.busy.stop();
            match look {
                Ok(Ok(look)) => this.show(look),
                Ok(Err(e)) => this.fail(&e),
                Err(_) => this.fail(&t!("Stem found something in it that it does not understand.")),
            }
        });
    }

    fn fail(&self, why: &str) {
        self.problem.set_description(Some(&glib::markup_escape_text(why)));
        self.turn("problem");
    }

    fn show(&self, look: Look) {
        let choice = self.choice.borrow();
        let Some(choice) = choice.as_ref() else { return };
        self.filling.set(true);
        self.from.set_title(&if choice.folder { t!("Folder") } else { t!("File") });
        self.from.set_subtitle(&glib::markup_escape_text(&files::shown(&choice.path)));
        self.kind.set_visible(look.extensions.len() > 1);
        let kinds: Vec<String> = look.extensions.iter().map(|(e, n)| format!(".{e} ({n})")).collect();
        let (extension, sheet) = match &look.source {
            stem::model::query::QuerySource::Folder { extension, sheet, .. } => (extension.clone(), sheet.clone()),
            stem::model::query::QuerySource::Workbook { item, .. } => (None, Some(item.clone())),
            _ => (None, None),
        };
        choose(&self.kind, &kinds, look.extensions.iter().position(|(e, _)| Some(e) == extension.as_ref()));
        let first = choice.folder.then(|| t!("The First One"));
        let names: Vec<String> = first.iter().cloned().chain(look.items.iter().map(|i| i.name.clone())).collect();
        let at = look.items.iter().position(|i| sheet.as_ref() == Some(&i.name) && choice.item.as_ref().is_none_or(|(_, kind)| *kind == i.kind));
        choose(&self.item, &names, at.map(|i| i + usize::from(choice.folder)));
        self.item.set_title(&if look.items.iter().all(|i| i.kind == "sheet") { t!("Sheet") } else { t!("Sheet or Table") });
        self.item.set_visible(look.items.len() > 1);
        // Una tabla ya tiene sus títulos.
        let table = choice.item.as_ref().is_some_and(|(_, kind)| kind == "table");
        self.headers.set_visible(!table);
        self.headers.set_active(look.headers);
        self.look.replace(Some(look));
        self.show_parts(false);
        self.filling.set(false);
        self.accept.set_sensitive(true);
        self.parts.list.set_sensitive(true);
        self.turn("data");
    }

    /// Cuántas filas son y, si no están agrupadas, de cuántos archivos.
    fn amount_of(&self, look: &Look, rows: usize, from: bool) -> String {
        let count = |n: usize| display::format(&Value::Number(n as f64), "#,##0", self.page.doc.borrow().wb()).text.trim().to_string();
        let extension = match &look.source {
            stem::model::query::QuerySource::Folder { extension, .. } => extension.as_ref(),
            _ => None,
        };
        let files = look.extensions.iter().find(|(e, _)| Some(e) == extension).map(|(_, n)| *n).filter(|n| from && *n > 1);
        match files {
            None if rows == 1 => t!("1 row"),
            None => t!("{n} rows", n = count(rows)),
            Some(files) => t!("{n} rows from {files} files", n = count(rows), files = count(files)),
        }
    }

    /// Mientras se leía no había dónde tener el teclado: sigue en lo primero que se enseña.
    fn turn(&self, name: &str) {
        if self.stack.visible_child_name().is_some_and(|n| n != name) {
            self.stack.set_visible_child_name(name);
            hear::leave(&self.ui.window);
            // Lo nuevo todavía no tiene su sitio.
            glib::idle_add_local_once(glib::clone!(
                #[weak(rename_to = stack)]
                self.stack,
                move || {
                    stack.child_focus(gtk::DirectionType::TabForward);
                }
            ));
        }
    }

    fn accept(self: &Rc<Self>) {
        let Some(look) = self.look.take() else { return };
        let mut params = json!({"source": look.source, "steps": look.steps()});
        let id = match &self.name {
            Some(name) => {
                params["name"] = name.as_str().into();
                params["refresh"] = true.into();
                // Las borradas de la tabla que se han vuelto a elegir.
                params["restoreColumns"] = true.into();
                "query.edit"
            }
            None => {
                let (sheet, cell) = {
                    let doc = self.page.doc.borrow();
                    (doc.sheet().name.clone(), doc.selection().active.a1())
                };
                if self.place.selected() == 1 {
                    params["sheet"] = sheet.into();
                    params["cell"] = cell.into();
                }
                "query.create"
            }
        };
        self.accept.set_sensitive(false);
        self.ui.busy.start();
        let done = with_sources(&self.page, look.read.clone(), |page| {
            let mut doc = page.doc.borrow_mut();
            // Los acaba de elegir quien tiene delante el libro.
            let _ = doc.run("query.allow", json!({}));
            doc.insert_data(id, params, &look.arranged.amounts)
        });
        self.ui.busy.stop();
        match done {
            Ok(done) => {
                self.dialog.close();
                self.ui.finish(&self.page, Ok(Json::Null));
                self.page.grid.show_active();
                // Quedan vacías, y sin decirlo un total parecería bueno.
                if let Some(unread) = done["errors"].as_f64().filter(|n| *n > 0.0) {
                    self.ui.toast(&updated(&self.page, done["rows"].as_f64().unwrap_or_default(), unread));
                }
            }
            Err(e) => {
                self.look.replace(Some(look));
                self.accept.set_sensitive(true);
                let alert = adw::AlertDialog::new(Some(&t!("Could Not Insert the Data")), Some(&queries::explain(&e)));
                alert.add_response("close", &t!("Close"));
                alert.present(Some(&self.dialog));
            }
        }
    }
}

fn choose(row: &adw::ComboRow, names: &[String], at: Option<usize>) {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    row.set_model(Some(&gtk::StringList::new(&names)));
    row.set_selected(at.unwrap_or(0) as u32);
}

fn list() -> gtk::ListBox {
    gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build()
}

/// En una ventana baja, todo se puede alcanzar.
fn scrolled(child: &gtk::Box) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(child).build()
}

/// Las primeras filas de los datos, y cuántas son.
struct Preview {
    caption: gtk::Box,
    amount: gtk::Label,
    sample: gtk::ScrolledWindow,
}

impl Preview {
    fn new() -> Preview {
        let title = gtk::Label::builder().label(t!("Preview")).xalign(0.0).hexpand(true).css_classes(["heading"]).build();
        let amount = gtk::Label::builder().css_classes(["dim-label", "numeric"]).build();
        let caption = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        caption.append(&title);
        caption.append(&amount);
        let sample = gtk::ScrolledWindow::builder().vexpand(true).min_content_height(180).css_classes(["card"]).overflow(gtk::Overflow::Hidden).accessible_role(gtk::AccessibleRole::Group).build();
        sample.update_property(&[gtk::accessible::Property::Label(&t!("Preview"))]);
        Preview { caption, amount, sample }
    }

    fn show(&self, view: &View, amount: &str) {
        self.amount.set_label(amount);
        self.sample.set_child(Some(&grid(view)));
        self.sample.hadjustment().set_value(0.0);
        self.sample.vadjustment().set_value(0.0);
    }
}

/// Las primeras filas, con sus títulos.
fn grid(look: &View) -> gtk::Grid {
    let grid = gtk::Grid::builder().column_spacing(18).row_spacing(6).margin_top(9).margin_bottom(9).margin_start(12).margin_end(12).build();
    let label = |text: &str, right: bool| {
        let text = text.replace(['\n', '\r'], " ");
        gtk::Label::builder().label(text).xalign(if right { 1.0 } else { 0.0 }).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(28).build()
    };
    for (c, name) in look.columns.iter().take(COLUMNS).enumerate() {
        let right = look.sample.iter().filter_map(|row| row.get(c)).find(|(text, _)| !text.is_empty()).is_some_and(|(_, right)| *right);
        let title = label(name, right);
        title.add_css_class("heading");
        grid.attach(&title, c as i32, 0, 1, 1);
        for (r, (text, right)) in look.sample.iter().enumerate().filter_map(|(r, row)| Some((r, row.get(c)?))) {
            let value = label(text, *right);
            value.add_css_class("numeric");
            grid.attach(&value, c as i32, r as i32 + 1, 1, 1);
        }
    }
    grid
}

/// Hace algo con lo que ya se ha leído, que no se queda para la próxima vez.
fn with_sources<T>(page: &Page, read: stem::engine::query::ReadAhead, act: impl FnOnce(&Page) -> T) -> T {
    page.doc.borrow_mut().session.query_sources = read;
    let done = act(page);
    page.doc.borrow_mut().session.query_sources = Vec::new();
    done
}

/// Los archivos y carpetas que leen unas consultas.
fn places_of(page: &Page, names: &[String]) -> Vec<String> {
    let doc = page.doc.borrow();
    let mut places: Vec<String> = names.iter().flat_map(|name| query::places_read(doc.wb(), Some(name))).collect();
    places.sort();
    places.dedup();
    places
}

/// Un libro que llega de fuera no lee otros archivos hasta que lo permite quien lo abre. Elegir
/// un sitio ya es permitirlo.
async fn allowed(ui: &Rc<Ui>, page: &Rc<Page>, chosen: &[String]) -> bool {
    if page.doc.borrow().state().queries_allowed {
        return true;
    }
    // El permiso vale para todo el libro: se enseña todo lo que lee.
    let names: Vec<String> = page.doc.borrow().wb().queries.iter().map(|q| q.name.clone()).collect();
    let places = places_of(page, &names);
    let unknown = page.doc.borrow().wb().queries.iter().any(|q| q.source.is_external() && query::files_of(page.doc.borrow().wb(), q).is_empty());
    let asked = !unknown && !places.is_empty() && places.iter().all(|p| chosen.contains(p));
    let mut places: Vec<String> = places.iter().map(|p| files::shown(Path::new(p))).collect();
    if unknown {
        places.push(t!("Other files that it will look for when it is updated"));
    }
    // Lo que ya se permitió a este libro no se vuelve a preguntar mientras lea lo mismo.
    let pass = page.doc.borrow().path.as_ref().map(|path| format!("{}\t{}", path.display(), places.join("\t")));
    let passes = recent::setting(PASSES);
    if pass.as_ref().is_some_and(|pass| passes.lines().any(|p| p == pass)) {
        return page.doc.borrow_mut().run("query.allow", json!({})).is_ok();
    }
    if !asked {
        let body = t!("This workbook takes data from other files on this computer. Let it only if you trust whoever made it.");
        let alert = adw::AlertDialog::new(Some(&t!("Read Other Files?")), Some(&format!("{body}\n\n{}", places.join("\n"))));
        alert.add_responses(&[("cancel", &t!("Cancel")), ("read", &t!("Read"))]);
        alert.set_response_appearance("read", adw::ResponseAppearance::Suggested);
        alert.set_close_response("cancel");
        if alert.choose_future(Some(&ui.window)).await != "read" {
            return false;
        }
    }
    if let Some(pass) = pass {
        let kept = passes.lines().rev().take(MOST_PASSES - 1).collect::<Vec<_>>();
        let all: Vec<&str> = kept.into_iter().rev().chain([pass.as_str()]).collect();
        recent::set(PASSES, &all.join("\n"));
    }
    page.doc.borrow_mut().run("query.allow", json!({})).is_ok()
}

/// Vuelve a leer los archivos de la tabla en la que se está, o los de todo el libro.
pub fn refresh(ui: &Rc<Ui>, all: bool) {
    let Some(page) = ui.page() else { return };
    if !page.grid.commit(false) {
        return;
    }
    let names: Vec<String> = {
        let doc = page.doc.borrow();
        let here = query::query_at_selection(doc.state()).map(str::to_string);
        let every = doc.wb().queries.iter().filter(|q| q.load.table.is_some()).map(|q| q.name.clone());
        if all { every.collect() } else { here.into_iter().collect() }
    };
    if names.is_empty() {
        return;
    }
    let places = places_of(&page, &names);
    let away: Vec<String> = places.into_iter().filter(|p| !Path::new(p).exists()).collect();
    if away.is_empty() {
        return update(ui, page, names, Vec::new());
    }
    let (again, on) = (ui.clone(), page.clone());
    places::ask(ui, &page, away, move |chosen| update(&again, on, names, chosen));
}

/// Cuántas filas han llegado, y cuántas celdas no se han podido leer.
fn updated(page: &Page, rows: f64, unread: f64) -> String {
    let count = |n: f64| display::format(&Value::Number(n), "#,##0", page.doc.borrow().wb()).text.trim().to_string();
    if unread > 0.0 {
        t!("Data updated. Rows: {n}. Cells that could not be read: {m}", n = count(rows), m = count(unread))
    } else {
        t!("Data updated. Rows: {n}", n = count(rows))
    }
}

fn update(ui: &Rc<Ui>, page: Rc<Page>, names: Vec<String>, chosen: Vec<String>) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if !allowed(&ui, &page, &chosen).await {
            return;
        }
        // Lo que se escriba mientras tanto podría quedar debajo de los datos nuevos.
        page.lock(true);
        ui.busy.start();
        let mut problems: Vec<(String, String)> = Vec::new();
        let mut rows = 0.0;
        let mut unread = 0.0;
        for name in &names {
            let (wb, sources) = {
                let doc = page.doc.borrow();
                (doc.wb().clone(), query::sources_read(doc.state(), Some(name)))
            };
            let read = gio::spawn_blocking(move || read_ahead(&wb, sources)).await.unwrap_or_else(|_| Err(t!("Stem found something in it that it does not understand.")));
            let done = read.and_then(|read| with_sources(&page, read, |page| page.doc.borrow_mut().run("query.refresh", json!({"name": name}))));
            match done {
                Ok(done) => {
                    rows += done["rows"].as_f64().unwrap_or_default();
                    unread += done["errors"].as_f64().unwrap_or_default();
                }
                Err(e) => problems.push((name.clone(), queries::explain(&e))),
            }
        }
        ui.busy.stop();
        page.lock(false);
        ui.finish(&page, Ok(Json::Null));
        if ui.page().is_some_and(|p| Rc::ptr_eq(&p, &page)) {
            page.focus();
        }
        if problems.is_empty() {
            return ui.toast(&updated(&page, rows, unread));
        }
        let several = names.len() > 1;
        let text: Vec<String> = problems.into_iter().map(|(name, why)| if several { format!("{name}: {why}") } else { why }).collect();
        let body = t!("The data that was there is still the same.");
        let alert = adw::AlertDialog::new(Some(&t!("Could Not Update the Data")), Some(&format!("{}\n\n{body}", text.join("\n"))));
        alert.add_response("close", &t!("Close"));
        alert.present(Some(&ui.window));
    });
}
