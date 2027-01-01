//! Lo que se ve del límite de la celda activa: el botón de su lista y el mensaje de su autor.
use super::*;
use stem::limits;

impl Grid {
    /// La celda activa y el botón que despliega su lista, a su derecha, como en Excel.
    pub(super) fn list_button(&self, g: &Geometry, d: &Document) -> Option<(CellRef, Rect)> {
        if self.is_editing() || self.imp().object.get().is_some() {
            return None;
        }
        let cell = d.selection().active;
        limits::list_at(d.sheet(), cell)?;
        let r = g.rect(d.sheet().merge_at(cell).unwrap_or(RangeRef::cell(cell)));
        let size = (r.height() as f64 - 4.0).clamp(10.0, 18.0);
        let end = (r.x() + r.width()) as f64;
        // Más allá del tirador de relleno; por dentro si fuera no hay sitio.
        let x = if end + 6.0 + size <= g.size.0 { end + 6.0 } else { end.min(g.size.0) - size - 6.0 };
        Some((cell, rect(x, (r.y() + r.height()) as f64 - size - 3.0, size, size)))
    }

    pub(super) fn setup_hint(&self) {
        let hint = &self.imp().hint;
        hint.add_css_class("cell-hint");
        hint.set_wrap(true);
        hint.set_xalign(0.0);
        hint.set_max_width_chars(40);
        hint.set_can_target(false);
        hint.set_visible(false);
        hint.set_parent(self);
    }

    pub(super) fn show_hint(&self) {
        let hint = &self.imp().hint;
        let text = self.read(|d| {
            let (title, text) = limits::hint(d.sheet(), d.selection().active)?;
            let (title, text) = (glib::markup_escape_text(title), glib::markup_escape_text(text));
            Some(match (title.is_empty(), text.is_empty()) {
                (true, _) => text.to_string(),
                (_, true) => format!("<b>{title}</b>"),
                _ => format!("<b>{title}</b>\n{text}"),
            })
        });
        let text = text.flatten().filter(|_| self.imp().object.get().is_none());
        if let Some(text) = &text {
            hint.set_markup(text);
        }
        if hint.is_visible() != text.is_some() {
            hint.set_visible(text.is_some());
        }
        self.queue_allocate();
    }

    /// Debajo de su celda, o encima si no cabe. Con la celda fuera de la vista no se enseña.
    pub(super) fn place_hint(&self) {
        let hint = &self.imp().hint;
        if !hint.is_visible() {
            return;
        }
        let Some((g, cell)) = self.geometry().zip(self.read(|d| d.selection().active)) else { return };
        let r = g.rect(self.merged(cell));
        let (x, y, bottom) = (r.x() as f64, r.y() as f64, (r.y() + r.height()) as f64);
        let (_, width, ..) = hint.measure(gtk::Orientation::Horizontal, -1);
        let width = width.min(self.width() - 12).max(1);
        let (_, height, ..) = hint.measure(gtk::Orientation::Vertical, width);
        let out = bottom <= g.head.1 || y >= g.size.1 || x + r.width() as f64 <= g.head.0 || x >= g.size.0;
        hint.set_opacity(if out { 0.0 } else { 1.0 });
        let below = bottom + 8.0;
        let top = if below + height as f64 > g.size.1 && y - 8.0 - height as f64 > g.head.1 { y - 8.0 - height as f64 } else { below };
        let left = x.max(g.head.0 + 4.0).min((g.size.0 - width as f64 - 6.0).max(0.0));
        hint.size_allocate(&gtk::Allocation::new(left as i32, top as i32, width, height), -1);
    }
}
