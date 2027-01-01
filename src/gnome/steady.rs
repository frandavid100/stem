//! Arrastrar pestañas sin que la app se cierre, como en Petal. libadwaita pierde de vista la que se
//! arrastra si mientras tanto se abre, se cierra o se lleva a otra ventana una más: en cuanto pasa,
//! se suelta, y no se empieza a arrastrar otra hasta que las pestañas están quietas. Los clics
//! funcionan igual.
use adw::prelude::*;
use gtk::{PropagationPhase, glib};
use std::cell::Cell;

/// Lo que dura abrir o cerrar una pestaña, con margen, en microsegundos.
const CHANGE: i64 = 600_000;

thread_local! {
    /// Hasta cuándo no se empieza a arrastrar.
    static UNTIL: Cell<i64> = const { Cell::new(0) };
}

/// Al pulsar en la barra, decide si se puede arrastrar desde ahí.
pub fn watch(bar: &adw::TabBar) {
    let press = gtk::GestureClick::new();
    press.set_propagation_phase(PropagationPhase::Capture);
    press.connect_pressed(|press, _, _, _| {
        let Some(bar) = press.widget().and_downcast::<adw::TabBar>() else { return };
        let ready = glib::monotonic_time() > UNTIL.get();
        each_drag(bar.upcast_ref(), &|drag| drag.set_propagation_phase(if ready { PropagationPhase::Bubble } else { PropagationPhase::None }));
        if ready {
            forget_place(&bar);
        }
    });
    bar.add_controller(press);
}

/// Se abre o se cierra una pestaña: lo que se estuviera arrastrando se suelta.
pub fn hold(bar: &adw::TabBar) {
    UNTIL.set(glib::monotonic_time() + CHANGE);
    each_drag(bar.upcast_ref(), &|drag| {
        drag.reset();
        drag.set_propagation_phase(PropagationPhase::None);
    });
}

/// La barra recuerda en qué lugar quedó la última que se arrastró y, si la siguiente sale de un tirón,
/// la busca allí, aunque ya no haya tantas. Decirle que la primera está la primera no mueve nada.
fn forget_place(bar: &adw::TabBar) {
    if let Some(view) = bar.view().filter(|v| v.n_pages() > v.n_pinned_pages()) {
        let first = view.n_pinned_pages();
        view.emit_by_name::<()>("page-reordered", &[&view.nth_page(first), &first]);
    }
}

/// Los gestos de arrastrar que trae la barra.
fn each_drag(widget: &gtk::Widget, act: &impl Fn(&gtk::GestureDrag)) {
    if widget.type_().name() == "AdwTabBox" {
        for drag in widget.observe_controllers().iter::<glib::Object>().flatten() {
            if let Ok(drag) = drag.downcast::<gtk::GestureDrag>() {
                act(&drag);
            }
        }
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        each_drag(&widget, act);
        child = widget.next_sibling();
    }
}
