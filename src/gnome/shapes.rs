//! Las opciones de una forma: relleno, contorno y tamaño.
use super::{hear, ui::Ui};
use adw::prelude::*;
use gtk::{gdk, glib};
use std::rc::Rc;
use stem::{
    model::Color,
    printing::in_inches,
    shapes::{self, Look},
    t,
};

/// Si lleva color, y cuál.
struct ColorRow {
    row: adw::ActionRow,
    on: gtk::Switch,
    button: gtk::ColorDialogButton,

}

impl ColorRow {
    fn new(title: String, color: Option<[u8; 3]>, other: [u8; 3]) -> ColorRow {
        let button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::builder().with_alpha(false).title(&title).build()));
        let [r, g, b] = color.unwrap_or(other).map(|v| f32::from(v) / 255.0);
        button.set_rgba(&gdk::RGBA::new(r, g, b, 1.0));
        button.set_valign(gtk::Align::Center);
        button.update_property(&[gtk::accessible::Property::Label(&title)]);
        let on = gtk::Switch::builder().active(color.is_some()).valign(gtk::Align::Center).build();
        on.update_property(&[gtk::accessible::Property::Label(&title)]);
        on.bind_property("active", &button, "sensitive").sync_create().build();
        let row = adw::ActionRow::builder().title(title).activatable_widget(&on).build();
        row.add_suffix(&button);
        row.add_suffix(&on);
        ColorRow { row, on, button }
    }

    fn read(&self) -> Option<[u8; 3]> {
        let c = self.button.rgba();
        self.on.is_active().then(|| [c.red(), c.green(), c.blue()].map(|v| (v * 255.0).round() as u8))
    }
}

/// Un número que, si no se toca, se queda como estaba aunque tenga más decimales.
struct NumberRow {
    row: adw::SpinRow,
    unit: f64,
    shown: f64,
    before: f64,
}

impl NumberRow {
    /// `unit`, cuántas de las que se enseñan son una de las que se guardan.
    fn new(title: String, before: f64, unit: f64, (min, max, step): (f64, f64, f64), digits: u32) -> NumberRow {
        let row = adw::SpinRow::with_range(min, max.max(before * unit), step);
        hear::name_number(&row);
        row.set_digits(digits);
        row.set_title(&title);
        row.set_value(before * unit);
        NumberRow { shown: row.value(), row, unit, before }
    }

    fn read(&self) -> f64 {
        if self.row.value() == self.shown { self.before } else { self.row.value() / self.unit }
    }
}

pub fn options(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    page.grid.commit(false);
    let Some(shape) = page.grid.selected_shape().filter(shapes::can_change) else { return };
    let (before, accent) = {
        let doc = page.doc.borrow();
        (shapes::look(&doc, &shape), Color::Theme(4, 0).resolve(&doc.wb().theme).unwrap_or([68, 114, 196]))
    };
    let inside = shapes::has_inside(&shape);
    let fill = ColorRow::new(t!("Fill"), before.fill, accent);
    let line = ColorRow::new(t!("Outline"), before.line, [0; 3]);
    let thickness = NumberRow::new(t!("Thickness (pt)"), before.thickness, 1.0, (0.25, 100.0, 0.25), 2);
    // 96 píxeles por pulgada.
    let (unit, name) = if in_inches() { (1.0 / 96.0, t!("in")) } else { (2.54 / 96.0, t!("cm")) };
    let size = |title: String, v: f64| NumberRow::new(format!("{title} ({name})"), v, unit, (if inside { 0.1 } else { 0.0 }, 100.0, 0.1), 2);
    let (width, height) = (size(t!("Width"), before.width), size(t!("Height"), before.height));
    let rotation = NumberRow::new(t!("Rotation (degrees)"), before.rotation, 1.0, (0.0, 359.0, 1.0), 0);

    let looks = adw::PreferencesGroup::new();
    if inside {
        looks.add(&fill.row);
    }
    looks.add(&line.row);
    looks.add(&thickness.row);
    line.on.bind_property("active", &thickness.row, "sensitive").sync_create().build();
    let place = adw::PreferencesGroup::new();
    [&width, &height, &rotation].iter().for_each(|n| place.add(&n.row));
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).width_request(340).build();
    content.append(&looks);
    content.append(&place);

    let dialog = adw::AlertDialog::builder().heading(t!("Shape Options")).extra_child(&content).build();
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("save", &t!("OK"))]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_focus(Some(if inside { &fill.row } else { &line.row }));
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        if dialog.choose_future(Some(&ui.window)).await != "save" {
            return;
        }

        let new = Look {
            fill: fill.read(),
            line: line.read(),
            thickness: thickness.read(),
            width: width.read(),
            height: height.read(),
            rotation: rotation.read(),
        };
        let result = page.doc.borrow_mut().set_shape_look(shape.id, &before, &new);
        ui.finish(&page, result.map(|()| serde_json::Value::Null));
    });
}
