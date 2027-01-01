//! Dónde están ahora los archivos de unos datos que se prepararon en otro equipo, quizá en Excel.
use super::{
    files,
    ui::{Page, Ui},
};
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::json;
use std::{cell::RefCell, path::Path, rc::Rc};
use stem::{
    queries::{BOOKS, TEXT, is_file, moved, name_of},
    t,
};

/// Un archivo o una carpeta: dónde lo busca el libro, dónde está y su fila.
struct Place {
    from: String,
    to: RefCell<Option<String>>,
    row: adw::ActionRow,
    choose: gtk::Button,
}

impl Place {
    fn new(from: String) -> Rc<Place> {
        let file = is_file(&from);
        let row = adw::ActionRow::builder().title(glib::markup_escape_text(name_of(&from))).subtitle_lines(2).build();
        row.add_prefix(&gtk::Image::from_icon_name(if file { "x-office-spreadsheet-symbolic" } else { "folder-symbolic" }));
        let choose = gtk::Button::builder().valign(gtk::Align::Center).build();
        row.add_suffix(&choose);
        let here = Path::new(&from).exists().then(|| from.clone());
        let place = Rc::new(Place { from, to: RefCell::default(), row, choose });
        place.put(here);
        place
    }

    fn put(&self, to: Option<String>) {
        let subtitle = match &to {
            Some(to) => files::shown(Path::new(to)),
            None => t!("Not on this computer\n{path}", path = self.from),
        };
        self.row.set_subtitle(&glib::markup_escape_text(&subtitle));
        self.choose.set_label(&if to.is_some() { t!("Change…") } else { t!("Choose…") });
        let about = if to.is_some() { t!("Change {name}", name = name_of(&self.from)) } else { t!("Choose Where {name} Is", name = name_of(&self.from)) };
        self.choose.update_property(&[gtk::accessible::Property::Label(&about)]);
        self.to.replace(to);
    }

    async fn pick(&self, ui: &Ui, start: Option<&Path>) -> Option<String> {
        let file = is_file(&self.from);
        let dialog = gtk::FileDialog::builder().title(if file { t!("Choose a File") } else { t!("Choose a Folder") }).accept_label(t!("Choose")).modal(true).build();
        if let Some(start) = start.filter(|p| p.is_dir()) {
            dialog.set_initial_folder(Some(&gio::File::for_path(start)));
        }
        let chosen = if file {
            let suffixes: Vec<&str> = TEXT.iter().chain(&BOOKS).copied().collect();
            dialog.set_filters(Some(&files::filters(&[(t!("CSV Files and Workbooks"), &suffixes)])));
            dialog.open_future(Some(&ui.window)).await
        } else {
            dialog.select_folder_future(Some(&ui.window)).await
        };
        let path = chosen.ok()?.path()?;
        let path = path.to_str().map(str::to_string);
        if path.is_none() {
            ui.toast(&t!("Stem can’t use this name."));
        }
        path
    }
}

/// Pide dónde está cada sitio, lo apunta en el libro y sigue con los que se han elegido.
pub fn ask(ui: &Rc<Ui>, page: &Rc<Page>, places: Vec<String>, then: impl FnOnce(Vec<String>) + 'static) {
    let places: Rc<Vec<Rc<Place>>> = Rc::new(places.into_iter().map(Place::new).collect());
    let missing = places.iter().filter(|p| p.to.borrow().is_none()).count();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).valign(gtk::Align::Start).build();
    for place in places.iter() {
        list.append(&place.row);
    }
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(12).margin_bottom(18).margin_start(18).margin_end(18).build();
    if missing > 0 {
        let text = if missing == 1 {
            t!("This workbook takes its data from a place that is not on this computer. Choose where it is now.")
        } else {
            t!("This workbook takes its data from places that are not on this computer. Choose where they are now.")
        };
        content.append(&gtk::Label::builder().label(text).wrap(true).xalign(0.0).build());
    }
    content.append(&list);
    let scrolled = gtk::ScrolledWindow::builder().child(&content).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(520).build();
    let bar = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
    let cancel = gtk::Button::builder().label(t!("Cancel")).build();
    let accept = gtk::Button::builder().label(t!("Update")).css_classes(["suggested-action"]).sensitive(missing == 0).build();
    bar.pack_start(&cancel);
    bar.pack_end(&accept);
    let view = adw::ToolbarView::builder().content(&scrolled).build();
    view.add_top_bar(&bar);
    let dialog = adw::Dialog::builder().title(t!("Source of the Data")).content_width(560).child(&view).build();

    for place in places.iter() {
        let (ui, page, place, places, accept) = (ui.clone(), Rc::downgrade(page), Rc::downgrade(place), Rc::downgrade(&places), accept.downgrade());
        let button = place.upgrade().map(|p| p.choose.clone());
        let pick = move |_: &gtk::Button| {
            let (ui, page, place, places, accept) = (ui.clone(), page.clone(), place.clone(), places.clone(), accept.clone());
            glib::spawn_future_local(async move {
                let Some(place) = place.upgrade() else { return };
                let start = place.to.borrow().as_deref().and_then(|p| Path::new(p).parent()).map(Path::to_path_buf).or_else(|| page.upgrade().and_then(|p| p.doc.borrow().path.as_deref().and_then(Path::parent).map(Path::to_path_buf)));
                let Some(to) = place.pick(&ui, start.as_deref()).await else { return };
                let (Some(places), Some(accept)) = (places.upgrade(), accept.upgrade()) else { return };
                // Lo que estaba junto a esto en el otro equipo suele estarlo también aquí.
                for other in places.iter().filter(|p| p.to.borrow().is_none()) {
                    if let Some(beside) = moved(&other.from, &place.from, &to).filter(|p| Path::new(p).exists()) {
                        other.put(Some(beside));
                    }
                }
                place.put(Some(to));
                accept.set_sensitive(places.iter().all(|p| p.to.borrow().is_some()));
            });
        };
        if let Some(button) = button {
            button.connect_clicked(pick);
        }
    }

    cancel.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    let (weak, page, then) = (dialog.downgrade(), page.clone(), RefCell::new(Some(then)));
    accept.connect_clicked(move |_| {
        if let Some(dialog) = weak.upgrade() {
            dialog.close();
        }
        // Primero lo de más adentro: después ya no estaría donde se busca.
        let mut inside: Vec<&Rc<Place>> = places.iter().collect();
        inside.sort_by_key(|p| std::cmp::Reverse(p.from.len()));
        let mut chosen = Vec::new();
        for place in inside {
            let Some(to) = place.to.borrow().clone().filter(|to| *to != place.from) else { continue };
            if page.doc.borrow_mut().run("query.relocate", json!({"from": place.from, "to": to})).is_ok() {
                chosen.push(to);
            }
        }
        if let Some(then) = then.take() {
            then(chosen);
        }
    });
    dialog.present(Some(&ui.window));
}
