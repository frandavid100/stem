//! Lo que oye quien usa los diálogos con un lector de pantalla y GTK no dice por su cuenta.
use adw::prelude::*;
use gtk::{
    AccessibleRole,
    accessible::{Property, State},
    glib,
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

/// El nombre de un desplegable: lo lleva el botón de dentro, que es el que recibe el teclado.
pub fn name_button(widget: &impl IsA<gtk::Widget>, name: &str) {
    if let Some(button) = find(widget.upcast_ref(), &|w| w.is::<gtk::ToggleButton>()) {
        button.update_property(&[Property::Label(name)]);
    }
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

/// Lo que pone a la derecha de una fila, que solo se ve: se dice después de su nombre.
pub fn describe(row: &impl IsA<gtk::Accessible>, value: &str) {
    // Las filas se describen con su subtítulo, que aquí está vacío.
    row.reset_relation(gtk::AccessibleRelation::DescribedBy);
    row.update_property(&[Property::Description(value)]);
}

/// Lo elegido en una lista desplegable, también cuando cambia.
pub fn describe_choice(row: &adw::ComboRow) {
    let say = |row: &adw::ComboRow| {
        let chosen = row.selected_item().and_downcast::<gtk::StringObject>().map(|s| s.string()).unwrap_or_default();
        describe(row, &chosen);
    };
    say(row);
    row.connect_selected_item_notify(say);
}

/// Una fila con una casilla que no coge el teclado: la que está marcada es la fila.
pub fn follow_check(row: &adw::ActionRow, check: &gtk::CheckButton) {
    let say = |row: &adw::ActionRow, check: &gtk::CheckButton| {
        row.update_state(&[State::Checked(if check.is_active() { gtk::AccessibleTristate::True } else { gtk::AccessibleTristate::False })]);
    };
    say(row, check);
    check.connect_toggled(glib::clone!(
        #[weak]
        row,
        move |check| say(&row, check)
    ));
}
