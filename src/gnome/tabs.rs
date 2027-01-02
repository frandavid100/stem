//! La pieza de posy-ui (`src/tabs.rs`, 0a68002), tal cual: su versión entera trae además los comentarios
//! y el panel de la 0.2. En la 0.2 se usa la de la biblioteca.
//!
//! Arrastrar pestañas sin que la app se cierre. libadwaita (de la 1.5 a la 1.10, al menos) se cierra
//! si mientras se arrastra una se abre o se cierra otra, si su barra deja de verse, si se cierra una
//! cuando otra aún se coloca, o si la que se saca de un tirón se busca en un lugar que ya no existe.
//! Aquí se suelta a tiempo, y no se empieza a arrastrar otra hasta que todo está quieto. Los clics
//! funcionan igual.
//!
//! [`watch`] en cada barra, [`close`] para cerrar y [`change_view`] si la barra cambia de ventana.
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk::{PropagationPhase, StateFlags, glib, prelude::*};

/// Lo que dura abrir o cerrar una pestaña, con margen.
const CHANGE: Duration = Duration::from_millis(600);

thread_local! {
    static BARS: RefCell<Vec<glib::WeakRef<adw::TabBar>>> = const { RefCell::new(vec![]) };
}

/// Cuida de una barra mientras exista. Una sola vez, al crearla.
pub fn watch(bar: &adw::TabBar) {
    BARS.with_borrow_mut(|bars| {
        bars.retain(|bar| bar.upgrade().is_some());
        bars.push(bar.downgrade());
    });
    // El último cambio de pestañas que aún no se ha asentado: mientras, no se empieza a arrastrar.
    let change = Rc::new(Cell::new(None::<u64>));
    let busy = change.clone();
    let press = gtk::GestureClick::new();
    // Con cualquier botón y también con el dedo.
    press.set_button(0);
    press.set_propagation_phase(PropagationPhase::Capture);
    press.connect_pressed(move |press, _, x, y| {
        let Some(bar) = press.widget().and_downcast::<adw::TabBar>() else { return };
        allow(&bar, busy.get().is_none() && may_drag(&bar, x, y));
    });
    bar.add_controller(press);

    let connected: RefCell<Option<(adw::TabView, [glib::SignalHandlerId; 2])>> = RefCell::default();
    let count = Rc::new(Cell::new(0));
    let changed = move |bar: &adw::TabBar| {
        count.set(count.get() + 1);
        change.set(Some(count.get()));
        when_settled(bar, &change, count.get());
    };
    let follow = move |bar: &adw::TabBar| {
        // Las de otra vista también pueden ser menos.
        changed(bar);
        if let Some((view, ids)) = connected.take() {
            ids.into_iter().for_each(|id| view.disconnect(id));
        }
        connected.replace(bar.view().map(|view| {
            let ids = ["page-attached", "page-detached"].map(|signal| {
                let changed = changed.clone();
                view.connect_closure(
                    signal,
                    false,
                    glib::closure_local!(
                        #[watch]
                        bar,
                        move |view: adw::TabView, _: adw::TabPage, _: i32| {
                            if !view.is_transferring_page() {
                                hold(bar);
                            }
                            changed(bar);
                        }
                    ),
                )
            });
            (view, ids)
        }));
    };
    follow(bar);
    bar.connect_view_notify(follow);
}

/// En lugar de `view.close_page_finish`, que con una pestaña que se está arrastrando cierra la app.
/// Dice si se ha cerrado: mientras se preguntaba si guardar, puede haberse ido a otra ventana.
pub fn close(view: &adw::TabView, page: &adw::TabPage, confirm: bool) -> bool {
    let place = || (0..view.n_pages()).find(|i| view.nth_page(*i) == *page);
    if place().is_none() {
        return false;
    }
    if confirm {
        let bars = BARS.with_borrow(|bars| bars.iter().filter_map(glib::WeakRef::upgrade).collect::<Vec<_>>());
        bars.iter().filter(|bar| bar.view().as_ref() == Some(view)).for_each(hold);
        // Si la de al lado aún se está colocando tras arrastrarla, la barra usaría memoria ya liberada.
        // Al soltarla puede haber cambiado de lugar.
        if let Some(at) = place() {
            in_its_place(view, at);
        }
    }
    view.close_page_finish(page, confirm);
    confirm
}

/// En lugar de `bar.set_view`, cuando la barra ya tenía otra. Oculta, acaba antes sus animaciones: si
/// no, la de una pestaña que se cierra sigue con lo que aquí se libera.
pub fn change_view(bar: &adw::TabBar, view: &adw::TabView) {
    let seen = bar.get_visible();
    bar.set_visible(false);
    bar.set_view(Some(view));
    bar.set_visible(seen);
}

/// Suelta lo que se estuviera arrastrando.
fn hold(bar: &adw::TabBar) {
    each_drag(bar.upcast_ref(), &|drag| drag.reset());
    allow(bar, false);
}

/// Acabado el cambio, olvida el lugar de la última que se arrastró y deja arrastrar. No se hace al
/// pulsar: hasta el siguiente fotograma, la barra no sabría cuál se ha pulsado.
fn when_settled(bar: &adw::TabBar, change: &Rc<Cell<Option<u64>>>, this: u64) {
    let (bar, change) = (bar.downgrade(), change.clone());
    glib::timeout_add_local(CHANGE, move || {
        let Some(bar) = bar.upgrade().filter(|_| change.get() == Some(this)) else { return glib::ControlFlow::Break };
        // Si se ha sacado, está en el aire; al soltarla llega otro cambio.
        if bar.view().is_some_and(|view| view.is_transferring_page()) {
            return glib::ControlFlow::Continue;
        }
        forget_place(&bar);
        change.set(None);
        glib::ControlFlow::Break
    });
}

fn allow(bar: &adw::TabBar, yes: bool) {
    let phase = if yes { PropagationPhase::Bubble } else { PropagationPhase::None };
    each_drag(bar.upcast_ref(), &|drag| drag.set_propagation_phase(phase));
}

/// Si cada pestaña lleva dentro su propia barra, solo se arrastra la que está a la vista: la de otra
/// pasaría a verse en su barra, y esta dejaría de verse con el arrastre a medias.
fn may_drag(bar: &adw::TabBar, x: f64, y: f64) -> bool {
    if !bar.view().is_some_and(|view| bar.is_ancestor(&view)) {
        return true;
    }
    let mut at = bar.pick(x, y, gtk::PickFlags::DEFAULT);
    while let Some(widget) = at.filter(|w| w != bar) {
        if widget.css_name() == "tab" {
            return widget.state_flags().contains(StateFlags::SELECTED);
        }
        at = widget.parent();
    }
    false
}

/// La barra recuerda en qué lugar quedó la última que se arrastró y, si la siguiente sale de un tirón,
/// la busca allí, aunque ya no haya tantas. Decirle que una está donde está no mueve nada; mejor una
/// que no esté a la vista, porque a esa se desplazaría la barra.
fn forget_place(bar: &adw::TabBar) {
    let Some(view) = bar.view() else { return };
    let chosen = view.selected_page();
    let free = || view.n_pinned_pages()..view.n_pages();
    if let Some(i) = free().find(|i| Some(view.nth_page(*i)) != chosen).or(free().next()) {
        in_its_place(&view, i);
    }
}

/// Le dice a la barra que una pestaña está donde está. No mueve nada, pero acaba lo que tuviera a medias.
fn in_its_place(view: &adw::TabView, at: i32) {
    view.emit_by_name::<()>("page-reordered", &[&view.nth_page(at), &at]);
}

/// Los gestos de arrastrar que trae la barra: uno para las fijadas y otro para las demás.
fn each_drag(widget: &gtk::Widget, act: &impl Fn(&gtk::GestureDrag)) {
    if widget.type_().name() == "AdwTabBox" {
        for drag in widget.observe_controllers().iter::<glib::Object>().flatten() {
            if let Ok(drag) = drag.downcast::<gtk::GestureDrag>() {
                act(&drag);
            }
        }
        return;
    }
    let mut child = widget.first_child();
    while let Some(widget) = child {
        each_drag(&widget, act);
        child = widget.next_sibling();
    }
}
