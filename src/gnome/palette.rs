//! Elegir un color: los del tema del libro, con sus tonos, o cualquier otro.
use super::ui::Ui;
use adw::prelude::*;
use gtk::glib;
use serde_json::{Value as Json, json};
use std::{cell::RefCell, rc::Rc};
use stem::{look, model::Color, t};

/// Índices del tema en el orden en que los enseña Excel.
const THEME: [u8; 10] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9];
const TINTS: [i16; 5] = [0, 800, 400, -250, -500];

pub struct Palette {
    pub root: gtk::Box,
    colors: Rc<RefCell<Vec<look::Rgb>>>,
    grid: gtk::Grid,
}

type Pick = Rc<dyn Fn(Json)>;

fn hex(c: look::Rgb) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn swatch(index: usize, colors: &Rc<RefCell<Vec<look::Rgb>>>) -> gtk::Button {
    let area = gtk::DrawingArea::builder().content_width(20).content_height(20).build();
    let colors = colors.clone();
    area.set_draw_func(move |_, cr, w, h| {
        let [r, g, b] = colors.borrow().get(index).copied().unwrap_or([255; 3]).map(|v| v as f64 / 255.0);
        let (w, h, radius) = (w as f64, h as f64, 4.0);
        cr.new_sub_path();
        for (x, y, a) in [(w - radius, radius, -90.0_f64), (w - radius, h - radius, 0.0), (radius, h - radius, 90.0), (radius, radius, 180.0)] {
            cr.arc(x, y, radius - 0.5, a.to_radians(), (a + 90.0).to_radians());
        }
        cr.close_path();
        cr.set_source_rgb(r, g, b);
        let _ = cr.fill_preserve();
        cr.set_source_rgba(0.5, 0.5, 0.5, 0.45);
        cr.set_line_width(1.0);
        let _ = cr.stroke();
    });
    let button = gtk::Button::builder().child(&area).build();
    button.add_css_class("flat");
    button.add_css_class("swatch");
    button
}

impl Palette {
    /// `automatic` es el nombre de la opción sin color («Automático» o «Sin relleno»).
    pub fn new(ui: &Rc<Ui>, automatic: String, pick: impl Fn(Json) + 'static) -> Palette {
        let pick: Pick = Rc::new(pick);
        let colors = Rc::new(RefCell::new(Vec::new()));
        let root = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let grid = gtk::Grid::builder().column_spacing(0).row_spacing(0).halign(gtk::Align::Center).build();
        for (row, tint) in TINTS.iter().enumerate() {
            for (col, theme) in THEME.iter().enumerate() {
                let button = swatch(row * THEME.len() + col, &colors);
                let (pick, theme, tint) = (pick.clone(), *theme, *tint);
                button.connect_clicked(move |b| {
                    pick(json!({"theme": theme, "tint": tint as f64 / 1000.0}));
                    close(b);
                });
                grid.attach(&button, col as i32, row as i32, 1, 1);
            }
        }
        let none = gtk::Button::builder().label(automatic).hexpand(true).build();
        none.add_css_class("flat");
        none.connect_clicked(glib::clone!(
            #[strong]
            pick,
            move |b| {
                pick(json!("auto"));
                close(b);
            }
        ));
        let other = gtk::Button::builder().label(t!("Other Color…")).hexpand(true).build();
        other.add_css_class("flat");
        let weak = Rc::downgrade(ui);
        other.connect_clicked(move |b| {
            close(b);
            let Some(ui) = weak.upgrade() else { return };
            let pick = pick.clone();
            let dialog = gtk::ColorDialog::builder().with_alpha(false).build();
            glib::spawn_future_local(async move {
                if let Ok(c) = dialog.choose_rgba_future(Some(&ui.window), None).await {
                    pick(json!(hex([c.red(), c.green(), c.blue()].map(|v| (v * 255.0).round() as u8))));
                }
            });
        });
        let last = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        last.append(&none);
        last.append(&other);
        root.append(&grid);
        root.append(&last);
        Palette { root, colors, grid }
    }

    /// Toma los colores del tema de este libro.
    pub fn update(&self, wb: &stem::model::Workbook) {
        let new: Vec<_> = TINTS.iter().flat_map(|tint| THEME.map(|i| Color::Theme(i, *tint).resolve(&wb.theme).unwrap_or([0; 3]))).collect();
        if *self.colors.borrow() != new {
            self.colors.replace(new);
            let mut child = self.grid.first_child();
            while let Some(button) = child {
                if let Some(area) = button.first_child() {
                    area.queue_draw();
                }
                child = button.next_sibling();
            }
        }
    }
}

pub fn close(inside: &impl IsA<gtk::Widget>) {
    if let Some(popover) = inside.ancestor(gtk::Popover::static_type()).and_downcast::<gtk::Popover>() {
        popover.popdown();
    }
}
