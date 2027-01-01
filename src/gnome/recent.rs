//! Los libros usados hace poco y el tema elegido, que se recuerdan entre sesiones.
use super::ui::{item, section};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
};
use stem::t;

pub const NAME: &str = "Stem";
const LIMIT: usize = 10;

thread_local! {
    // Todas las ventanas enseñan la misma lista, así que comparten el menú.
    static MENU: gio::Menu = {
        let menu = gio::Menu::new();
        let weak = menu.downgrade();
        gtk::RecentManager::default().connect_changed(move |_| {
            if let Some(menu) = weak.upgrade() {
                fill(&menu);
            }
        });
        fill(&menu);
        menu
    };
}

pub fn menu() -> gio::Menu {
    MENU.with(Clone::clone)
}

fn books() -> Vec<gtk::RecentInfo> {
    let mut items: Vec<_> = gtk::RecentManager::default().items().into_iter().filter(|i| i.has_application(NAME)).collect();
    items.sort_by_key(|i| std::cmp::Reverse(i.modified().to_unix()));
    items
}

/// La lista avisa de cualquier cambio, también al guardar otra vez el mismo libro. El menú se rehace
/// solo si cambia algo de él: GTK no suelta los elementos que ya no están.
fn fill(menu: &gio::Menu) {
    thread_local!(static SHOWN: RefCell<Option<Vec<glib::GString>>> = const { RefCell::new(None) });
    let name = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let files: Vec<_> = books().into_iter().filter(|i| i.exists()).filter_map(|i| Some((i.uri(), gio::File::for_uri(&i.uri()).path()?))).take(LIMIT).collect();
    let now: Vec<_> = files.iter().map(|(uri, _)| uri.clone()).collect();
    if SHOWN.replace(Some(now.clone())).as_ref() == Some(&now) {
        return;
    }
    menu.remove_all();
    if files.is_empty() {
        // La acción no existe, así que solo se lee, en gris.
        return section(menu, [item(t!("No Recent Workbooks"), "win.no-recent")]);
    }
    section(
        menu,
        files.iter().map(|(uri, path)| {
            let mut label = name(path);
            if files.iter().filter(|(_, p)| name(p) == label).count() > 1
                && let Some(folder) = path.parent()
            {
                label = format!("{label} ({})", name(folder));
            }
            // Un guion bajo solo sería una tecla de acceso.
            let item = gio::MenuItem::new(Some(&label.replace('_', "__")), None);
            item.set_action_and_target_value(Some("win.open-recent"), Some(&uri.to_variant()));
            item
        }),
    );
    section(menu, [item(t!("Clear Recent Workbooks"), "win.clear-recent")]);
}

pub fn remember(path: &Path) {
    let (mime, _) = gio::content_type_guess(Some(path), None::<&[u8]>);
    let mime = gio::content_type_get_mime_type(&mime).unwrap_or_else(|| "application/octet-stream".into());
    let data = gtk::RecentData::new(None, None, &mime, NAME, "stem %u", &[], false);
    gtk::RecentManager::default().add_full(&gio::File::for_path(path).uri(), &data);
}

/// Borra solo lo de Stem: la lista es de todas las aplicaciones.
pub fn clear() {
    for book in books() {
        let _ = gtk::RecentManager::default().remove_item(&book.uri());
    }
    posy_ui::thumbnails::clean(NAME);
}

fn settings() -> PathBuf {
    glib::user_config_dir().join("stem").join("settings.ini")
}

/// Una preferencia guardada, o un texto vacío.
pub fn setting(key: &str) -> String {
    let file = glib::KeyFile::new();
    let _ = file.load_from_file(settings(), glib::KeyFileFlags::NONE);
    file.string("window", key).map(Into::into).unwrap_or_default()
}

fn theme() -> usize {
    let name = setting("theme");
    THEMES.iter().position(|n| *n == name).unwrap_or(0)
}

const THEMES: [&str; 3] = ["follow", "light", "dark"];

fn set_theme(theme: usize) {
    set("theme", THEMES[theme]);
    apply_theme();
}

pub fn set(key: &str, value: &str) {
    let (path, file) = (settings(), glib::KeyFile::new());
    let _ = file.load_from_file(&path, glib::KeyFileFlags::KEEP_COMMENTS);
    file.set_string("window", key, value);
    let _ = path.parent().map(std::fs::create_dir_all);
    if let Err(e) = file.save_to_file(&path) {
        eprintln!("stem: {e}");
    }
}

pub fn apply_theme() {
    use adw::ColorScheme::{Default, ForceDark, ForceLight};
    adw::StyleManager::default().set_color_scheme([Default, ForceLight, ForceDark][theme()]);
}

pub fn theme_selector() -> gtk::Box {
    let row = gtk::Box::builder().spacing(12).hexpand(true).css_classes(["stem-theme-selector"]).build();
    let labels = [t!("Follow System"), t!("Light"), t!("Dark")];
    let mut buttons: Vec<gtk::CheckButton> = Vec::new();
    for (i, label) in labels.into_iter().enumerate() {
        let button =
            gtk::CheckButton::builder().css_classes(["theme-selector", THEMES[i]]).hexpand(true).halign(gtk::Align::Center).focus_on_click(false).tooltip_text(&label).build();
        button.update_property(&[gtk::accessible::Property::Label(&label)]);
        button.set_group(buttons.first());
        button.set_active(theme() == i);
        button.connect_toggled(move |b| {
            if b.is_active() && theme() != i {
                set_theme(i);
            }
        });
        row.append(&button);
        buttons.push(button);
    }
    // Otra ventana ha podido cambiarlo.
    row.connect_map(move |_| buttons[theme()].set_active(true));
    row
}
