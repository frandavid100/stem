//! Lo que oye quien usa los diálogos con un lector de pantalla y GTK no dice por su cuenta.
use adw::prelude::*;
use gtk::{
    AccessibleRole,
    accessible::{Property, State},
};

/// Cada diálogo se presenta con su título.
pub fn name_dialogs(window: &adw::ApplicationWindow) {
    window.connect_visible_dialog_notify(|window| {
        let Some(dialog) = window.visible_dialog() else { return };
        let title = dialog.downcast_ref::<adw::AlertDialog>().and_then(|d| d.heading()).unwrap_or_else(|| dialog.title());
        // En un `AdwDialog`, lo que se anuncia como diálogo es una pieza de dentro.
        if let Some(sheet) = find(dialog.upcast_ref(), &|w| matches!(w.accessible_role(), AccessibleRole::Dialog | AccessibleRole::AlertDialog)) {
            sheet.update_property(&[Property::Label(&title)]);
        }
    });
}

/// El primero que sea lo que se busca, empezando por el propio control.
fn find(widget: &gtk::Widget, is: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if is(widget) {
        return Some(widget.clone());
    }
    std::iter::successors(widget.first_child(), |w| w.next_sibling()).find_map(|w| find(&w, is))
}

/// Quita el teclado a lo que va a desaparecer. Si no, GTK lo mueve después por su cuenta.
pub fn leave(window: &impl IsA<gtk::Window>) {
    gtk::prelude::GtkWindowExt::set_focus(window, gtk::Widget::NONE);
}

/// Una fila hecha a mano, con su nombre y, si hace falta, lo que se cuenta después.
pub fn row(child: &impl IsA<gtk::Widget>, name: &str, more: &str) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::builder().child(child).build();
    row.update_property(&[Property::Label(name), Property::Description(more)]);
    row
}

/// Señala un campo que no se entiende, también para quien no ve el color.
pub fn set_wrong(row: &impl IsA<gtk::Editable>, wrong: bool) {
    let row = row.as_ref();
    let Some(widget) = row.dynamic_cast_ref::<gtk::Widget>() else { return };
    if wrong { widget.add_css_class("error") } else { widget.remove_css_class("error") }
    let state = [State::Invalid(if wrong { gtk::AccessibleInvalidState::True } else { gtk::AccessibleInvalidState::False })];
    // El foco lo tiene el texto de dentro.
    match row.delegate() {
        Some(text) => text.update_state(&state),
        None => widget.update_state(&state),
    }
}
