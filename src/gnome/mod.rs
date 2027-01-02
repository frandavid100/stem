//! La interfaz de Stem, en GTK 4 y libadwaita.
mod ahead;
mod bar;
mod check;
mod check_books;
mod check_large;
mod check_mix;
mod check_tidy;
mod dialogs;
mod files;
mod functions;
mod grid;
mod hear;
mod limits;
mod places;
mod printing;
mod queries;
mod recent;
mod review;
mod rules;
mod shapes;
mod sidebar;
mod spelling;
mod start;
mod subtotals;
mod tidy;
mod ui;
mod updates;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use ui::Ui;

pub const APP_ID: &str = "io.github.frandavid100.stem";
/// El paquete de prueba, que se instala junto al publicado (`packaging/build-bundle.sh --test`).
pub const DEVEL_ID: &str = "io.github.frandavid100.stem.Devel";

/// La identidad del paquete instalado. Flatpak solo deja a cada uno su nombre en el bus, y con el del
/// publicado la versión de prueba abriría sus libros en el otro Stem.
pub fn app_id() -> &'static str {
    static ID: std::sync::LazyLock<&str> =
        std::sync::LazyLock::new(|| if std::env::var_os("FLATPAK_ID").is_some_and(|id| id == DEVEL_ID) { DEVEL_ID } else { APP_ID });
    *ID
}
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// En Windows, AltGr llega como Control y Alt a la vez: `€` y `@` son letras, no atajos.
fn without_altgr(state: gdk::ModifierType) -> gdk::ModifierType {
    let both = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK;
    if cfg!(windows) && state.contains(both) { state - both } else { state }
}

/// En un Mac, lo que se pide fuera de un evento de GTK, como salir desde el Dock, no se atiende hasta
/// el siguiente movimiento del ratón si no se despierta su bucle.
fn wake() {
    if cfg!(target_os = "macos") {
        glib::MainContext::default().wakeup();
    }
}

/// En un Mac, `present` enseña la ventana, pero si otra aplicación está delante, las teclas siguen
/// llegando a esa. El `activate` de macOS 14, que sustituye a este, no le quita el sitio.
fn come_forward() {
    #[cfg(target_os = "macos")]
    {
        use objc2::{class, msg_send, runtime::AnyObject};
        // SAFETY: GTK ya ha creado la aplicación, y todo lo suyo corre en el hilo principal.
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, activateIgnoringOtherApps: true];
        }
    }
}

/// Los modificadores de una tecla como si fuera Linux: en un Mac, Comando llega como Control.
fn key_state(key: gdk::Key, state: gdk::ModifierType) -> gdk::ModifierType {
    posy_ui::keys::state(key, without_altgr(state))
}

const CSS: &str = "
.card > viewport > list { background: none; }
sheet-grid { color: @accent_color; }
.cell-editor text { padding: 0; }
textview.cell-editor { padding: 1px 3px; }
.shape-writer, .shape-writer text { padding: 0; background: transparent; }
.formula-bar { padding: 0 6px 6px 6px; }
.formula-bar textview, .formula-bar textview text { background: transparent; }
.formula-field { background: alpha(currentColor, 0.08); border-radius: 9px; }
.formula-field:focus-within { outline: 2px solid alpha(@accent_color, 0.5); outline-offset: -2px; }
.tool-bar { padding: 6px; }
.tool-bar separator { margin: 6px 3px; }
.swatch { padding: 2px; min-width: 24px; min-height: 24px; border-radius: 6px; }
.menu-row { padding: 6px 10px; min-height: 24px; font-weight: normal; border-radius: 6px; }
.rule-sample { border-radius: 4px; }
.rule-choice { padding: 3px; min-height: 24px; min-width: 24px; }
.rule-choice:checked { background: none; box-shadow: inset 0 0 0 2px @accent_color; }
.completion row { padding: 5px 6px; }
.completion label.signature { padding: 5px 10px 0 10px; }
.completion label.dim-label { padding: 5px 10px; }
.cell-hint { padding: 6px 9px; border-radius: 9px; background: @popover_bg_color; color: @popover_fg_color; box-shadow: 0 1px 5px 1px alpha(black, 0.12), 0 0 0 1px alpha(black, 0.08); }
.sheet-list row { padding: 9px 6px 8px 6px; margin-bottom: 4px; }
.stats { font-feature-settings: \"tnum\"; font-weight: normal; }
";

pub fn run() -> glib::ExitCode {
    // Al arrancar, GTK crea la barra de menús de macOS: ya tiene que saber dónde están sus textos.
    #[cfg(target_os = "macos")]
    if gtk::init().is_ok() {
        stem::system::use_bundled_texts();
    }
    let app: ahead::Application = glib::Object::builder().property("application-id", app_id()).property("flags", gio::ApplicationFlags::HANDLES_OPEN).build();
    let app: adw::Application = app.upcast();
    app.connect_startup(|app| {
        glib::set_application_name("Stem");
        // Antes de crear ninguna fila con un número.
        posy_ui::access::show_spin_rows();
        #[cfg(target_os = "macos")]
        stem::system::use_bundled_texts();
        updates::start(app);
        recent::apply_theme();
        // Al imprimir y en los PDF, la letra del libro o una de sus mismos anchos.
        stem::engine::cmd::print::use_installed_fonts(true);
        stem::engine::cmd::print::use_usual_paper(stem::printing::usual_paper());
        // La prueba con muchos archivos no deja copias por recuperar.
        if ["STEM_CHECK", "STEM_CHECK_BOOKS"].iter().all(|v| std::env::var_os(v).is_none()) || ["STEM_CHECK_KILL", "STEM_CHECK_SESSION"].iter().any(|v| std::env::var_os(v).is_some()) {
            start::watch();
        }
        gtk::Window::set_default_icon_name(app_id());
        if let Some(display) = gdk::Display::default() {
            let css = gtk::CssProvider::new();
            let bars = if stem::graphics::draws_itself() { stem::graphics::BARS } else { "" };
            css.load_from_string(&format!("{CSS}{}{bars}", include_str!("../../data/theme-selector.css")));
            gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
            add_icons(&gtk::IconTheme::for_display(&display));
        }
        for (action, keys) in [
            ("win.new", &["<Control>n", "<Control>t"][..]),
            ("win.new-window", &["<Control><Shift>n"]),
            ("win.fullscreen", &["F11"]),
            ("win.open", &["<Control>o"]),
            ("win.save", &["<Control>s"]),
            ("win.save-as", &["<Control><Shift>s"]),
            ("win.print", &["<Control>p"]),
            ("win.close-tab", &["<Control>w"]),
            ("win.find", &["<Control>f"]),
            ("win.replace", &["<Control>h"]),
            ("win.corrections", &["F7"]),
            ("win.sidebar", &["F9"]),
            ("win.zoom-in", &["<Control>plus", "<Control>equal", "<Control>KP_Add"]),
            ("win.zoom-out", &["<Control>minus", "<Control>KP_Subtract"]),
            ("win.zoom-reset", &["<Control>0", "<Control>KP_0"]),
            ("win.link", &["<Control>k"]),
            ("win.shortcuts", &["<Control>question"]),
            ("app.quit", &["<Control>q"]),
        ] {
            posy_ui::keys::set_accels(app, action, keys);
        }
        let quit = gio::ActionEntry::builder("quit")
            .activate(|app: &adw::Application, _, _| {
                for window in app.windows() {
                    window.close();
                }
                wake();
            })
            .build();
        app.add_action_entries([quit]);
        // El menú que GTK pone en la barra de un Mac busca «Acerca de» en la aplicación.
        #[cfg(target_os = "macos")]
        app.add_action_entries([gio::ActionEntry::builder("about")
            .activate(|app: &adw::Application, _, _| {
                if let Some(window) = app.active_window() {
                    let _ = WidgetExt::activate_action(&window, "win.about", None);
                }
            })
            .build()]);
        // La preferencia vale para todos los libros, no se guarda en ellos.
        let hashes = recent::setting("hashes") != "off";
        grid::HASHES.set(hashes);
        let action = gio::SimpleAction::new_stateful("hashes", None, &hashes.to_variant());
        action.connect_change_state(|action, on| {
            let Some(on) = on.and_then(|on| on.get::<bool>()) else { return };
            action.set_state(&on.to_variant());
            recent::set("hashes", if on { "on" } else { "off" });
            grid::HASHES.set(on);
            ui::windows().iter().for_each(|ui| ui.redraw());
        });
        app.add_action(&action);
        app.add_action(&spelling::action());
    });
    app.connect_activate(|app| {
        let ui = Ui::open_window(app);
        ui.new_document();
        start::refresh();
        if let Some(folder) = std::env::var_os("STEM_CHECK_PACKAGE") {
            let ui = ui.clone();
            glib::idle_add_local_once(move || check::package(&ui, folder.as_ref()));
        }
        if let Some(folder) = std::env::var_os("STEM_CHECK_PICTURES") {
            let ui = ui.clone();
            glib::idle_add_local_once(move || check::pictures(&ui, folder.as_ref()));
        }
        if let (Ok(list), Some(out)) = (std::env::var("STEM_CHECK_BOOKS"), std::env::var_os("STEM_CHECK_OUT")) {
            let ui = ui.clone();
            glib::idle_add_local_once(move || check_books::run(&ui, &list, out.as_ref()));
        }
        if let Ok(rows) = std::env::var("STEM_CHECK_LARGE") {
            let ui = ui.clone();
            glib::idle_add_local_once(move || check_large::run(&ui, &rows));
        }
        if let Ok(list) = std::env::var("STEM_CHECK") {
            glib::idle_add_local_once(move || check::run(&ui, &list));
        }
    });
    app.connect_open(|app, files, _| {
        let ui = Ui::current(app).unwrap_or_else(|| Ui::open_window(app));
        for file in files {
            files::open(&ui, file.clone());
        }
        start::refresh();
        wake();
    });
    app.run()
}

/// Los iconos propios están junto al programa instalado, o en `data` si se ejecuta sin instalar.
fn add_icons(theme: &gtk::IconTheme) {
    let Ok(exe) = std::env::current_exe() else { return };
    for dir in exe.ancestors().skip(1).take(4) {
        for icons in [dir.join("share/icons"), dir.join("data/icons")] {
            if icons.join("hicolor/scalable/actions/stem-borders-symbolic.svg").exists() {
                theme.add_search_path(icons);
                return;
            }
        }
    }
}
