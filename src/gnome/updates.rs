//! Actualizar Stem desde dentro, solo en Mac y si el paquete lleva Sparkle. En los demás sistemas no
//! se ofrece nada: allí actualiza la tienda.
use super::ui;
use adw::prelude::*;
use gtk::gio;
use posy_ui::updates::Updates;
use stem::t;

/// Se llama en `startup`. Sin actualizador no crea las acciones, y el menú no las enseña.
pub fn start(app: &adw::Application) {
    let Some(updates) = Updates::start() else { return };
    let automatic = gio::SimpleAction::new_stateful("update-automatically", None, &updates.automatic().to_variant());
    let kept = updates.clone();
    automatic.connect_activate(move |action, _| {
        kept.set_automatic(!kept.automatic());
        action.set_state(&kept.automatic().to_variant());
    });
    app.add_action(&automatic);
    let check = gio::SimpleAction::new("update", None);
    check.connect_activate(move |_, _| updates.check());
    app.add_action(&check);
}

/// Su sección del menú principal, si la aplicación puede actualizarse.
pub fn section(menu: &gio::Menu) {
    if gio::Application::default().is_some_and(|app| app.has_action("update")) {
        ui::section(menu, [ui::item(t!("Check for Updates…"), "app.update"), ui::item(t!("Check for Updates Automatically"), "app.update-automatically")]);
    }
}
