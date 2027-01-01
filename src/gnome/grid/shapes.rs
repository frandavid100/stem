//! Las formas en la hoja: escribir dentro de ellas, y las líneas, que se cogen por sus dos extremos.
use super::objects::{HANDLE, anchor_rect, handles};
use super::paint::family;
use super::*;
use gridcraft_xlsx::{ShapeFont, figure, shape_text};
use serde_json::{Value as Json, json};
use stem::{
    model::{Color, ObjKind, Shape, ShapeTextAlign, VAlign},
    shapes, t,
};

/// El texto de una forma mientras se escribe en ella.
pub(super) struct Writing {
    id: u32,
    original: String,
    /// El zoom con el que se compusieron las letras.
    zoom: f64,
    /// Las viñetas, que no son parte del texto: dónde empieza su párrafo, a qué distancia van y su color.
    bullets: Vec<(gtk::TextMark, pango::Layout, f32, gdk::RGBA)>,
}

/// Lo cerca que hay que pulsar de una línea para cogerla.
const REACH: f32 = 6.0;
/// Una línea casi recta se pone recta.
const STRAIGHT: f32 = 5.0;

thread_local! {
    static WRITER_CSS: gtk::CssProvider = {
        let css = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }
        css
    };
}

/// Una letra de `points` puntos en la hoja, sin contar el tamaño de letra del sistema.
fn font(name: &str, points: f32, bold: bool, italic: bool, zoom: f64) -> pango::FontDescription {
    let mut font = pango::FontDescription::new();
    font.set_family(&family(name));
    font.set_absolute_size(f64::from(points) * 4.0 / 3.0 * zoom * f64::from(pango::SCALE));
    font.set_weight(if bold { pango::Weight::Bold } else { pango::Weight::Normal });
    font.set_style(if italic { pango::Style::Italic } else { pango::Style::Normal });
    font
}

/// Un extremo de la línea: el lado del rectángulo en el que está.
fn ends(down: bool) -> [(i8, i8); 2] {
    if down { [(-1, -1), (1, 1)] } else { [(-1, 1), (1, -1)] }
}

fn corner(r: &Rect, (x, y): (i8, i8)) -> [f32; 2] {
    [if x < 0 { r.x() } else { r.x() + r.width() }, if y < 0 { r.y() } else { r.y() + r.height() }]
}

impl Grid {
    pub(super) fn setup_writer(&self) {
        let writer = &self.imp().writer;
        writer.add_css_class("shape-writer");
        writer.set_visible(false);
        writer.set_wrap_mode(gtk::WrapMode::WordChar);
        writer.set_accepts_tab(false);
        writer.set_parent(self);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |_, key, _, state| {
                let ctrl = crate::gnome::key_state(key, state).contains(gdk::ModifierType::CONTROL_MASK);
                let id = match key.to_lower() {
                    gdk::Key::Escape | gdk::Key::Tab | gdk::Key::KP_Tab | gdk::Key::ISO_Left_Tab if !ctrl => {
                        grid.commit(false);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::b if ctrl => "home.bold",
                    gdk::Key::i if ctrl => "home.italic",
                    gdk::Key::u if ctrl => "home.underline",
                    _ => return glib::Propagation::Proceed,
                };
                let at = grid.writing_at();
                grid.commit(false);
                grid.run(id, json!({}));
                grid.write_in_shape(at);
                glib::Propagation::Stop
            }
        ));
        writer.add_controller(keys);
        let buffer = writer.buffer();
        buffer.connect_changed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_| grid.queue_allocate()
        ));
        // Lo que se escribe sigue con la letra de lo que tiene delante.
        let insert = glib::closure_local!(|buffer: gtk::TextBuffer, end: gtk::TextIter, text: &str, _: i32| {
            let mut start = end;
            start.backward_chars(text.chars().count() as i32);
            let mut near = start;
            let found = near.backward_char() || {
                near = end;
                !near.is_end()
            };
            if found {
                near.tags().iter().filter(|tag| !start.has_tag(*tag) || !end.has_tag(*tag)).for_each(|tag| buffer.apply_tag(tag, &start, &end));
            }
        });
        buffer.connect_closure("insert-text", true, insert);
    }

    /// La forma elegida.
    pub fn selected_shape(&self) -> Option<Shape> {
        let object = self.selected_object().filter(|o| o.kind == ObjKind::Shape)?;
        self.read(|d| shapes::find(d, object.id).cloned()).flatten()
    }

    /// La orden que cambia la forma elegida en lugar de las celdas.
    pub fn for_shape(&self, id: &str, params: &Json) -> Option<Json> {
        if !id.starts_with("home.") {
            return None;
        }
        shapes::same_for_shape(&self.selected_shape()?, id, params)
    }

    pub fn is_writing(&self) -> bool {
        self.imp().writing.borrow().is_some()
    }

    /// Por dónde va el cursor en el texto de la forma.
    pub fn writing_at(&self) -> Option<i32> {
        self.is_writing().then(|| self.imp().writer.buffer().cursor_position())
    }

    /// Lo que se escribe es de esta forma: su texto ya lo enseña el editor.
    pub(super) fn is_written(&self, id: u32) -> bool {
        self.imp().writing.borrow().as_ref().is_some_and(|w| w.id == id)
    }

    /// Escribe en la forma elegida, desde `at` o al final. Falso si no tiene texto.
    pub fn write_in_shape(&self, at: Option<i32>) -> bool {
        let imp = self.imp();
        if self.is_editing() && !self.commit(false) {
            return true;
        }
        let Some(shape) = self.selected_shape().filter(shapes::has_inside) else { return false };
        if self.read(|d| d.sheet().is_protected()).unwrap_or(true) {
            self.emit(Event::Error(t!("The cell or chart you're trying to change is on a protected sheet.")));
            return true;
        }
        self.set_copied(false);
        imp.writing.replace(Some(Writing { id: shape.id, original: shape.text.clone(), zoom: 0.0, bullets: Vec::new() }));
        let buffer = imp.writer.buffer();
        buffer.begin_irreversible_action();
        buffer.set_text(&shape.text);
        buffer.end_irreversible_action();
        self.style_writer(&shape);
        imp.writer.set_visible(true);
        let at = at.map_or_else(|| buffer.end_iter(), |at| buffer.iter_at_offset(at));
        buffer.place_cursor(&at);
        imp.writer.grab_focus();
        self.queue_allocate();
        self.queue_draw();
        self.emit(Event::Changed);
        true
    }

    /// Pone a cada trozo la letra que tiene en la forma.
    fn style_writer(&self, shape: &Shape) {
        let imp = self.imp();
        let palette = self.palette();
        let Some((zoom, theme)) = self.read(|d| (f64::from(d.sheet().zoom) / 100.0, d.wb().theme.clone())) else { return };
        if let Some(w) = imp.writing.borrow_mut().as_mut() {
            w.zoom = zoom;
        }
        let ink = |color: Option<Color>| color.and_then(|c| c.resolve(&theme)).map_or(palette.ink, |c| palette.color(c));
        let style = shapes::style(shape);
        let f = &style.font;
        let css = format!(
            "textview.shape-writer, textview.shape-writer text {{ font-family: \"{}\"; font-size: {}px; font-weight: {}; font-style: {}; color: {}; }}",
            family(&f.name).replace(['"', '\\', '\n'], ""),
            f64::from(f.size) * 4.0 / 3.0 * zoom,
            if f.bold { "bold" } else { "normal" },
            if f.italic { "italic" } else { "normal" },
            ink(Some(f.color)),
        );
        WRITER_CSS.with(|p| p.load_from_string(&css));
        imp.writer.set_justification(match style.align.h {
            stem::model::HAlign::Center => gtk::Justification::Center,
            stem::model::HAlign::Right => gtk::Justification::Right,
            _ => gtk::Justification::Left,
        });
        let buffer = imp.writer.buffer();
        let table = buffer.tag_table();
        let mut old = Vec::new();
        table.foreach(|tag| old.push(tag.clone()));
        old.iter().for_each(|tag| table.remove(tag));
        let mut bullets = Vec::new();
        let Some(text) = shape_text(shape) else { return };
        let add = |tag: &gtk::TextTag, from: i32, to: i32| {
            table.add(tag);
            buffer.apply_tag(tag, &buffer.iter_at_offset(from), &buffer.iter_at_offset(to));
        };
        let size = |text: &str| text.chars().filter(|c| *c != '\r').count() as i32;
        let named = |font: &ShapeFont| match font {
            ShapeFont::Minor => theme.minor_font.clone(),
            ShapeFont::Major => theme.major_font.clone(),
            ShapeFont::Named(name) => name.clone(),
        };
        let dark = |color: Option<Color>| ink(color.or(Some(Color::Rgb(0))));
        let mut at = 0;
        for p in &text.paragraphs {
            let start = at;
            if let Some(b) = &p.bullet {
                let layout = imp.writer.create_pango_layout(Some(&b.text));
                layout.set_font_description(Some(&font(&named(&b.font), b.size, b.bold, b.italic, zoom)));
                let x = ((p.margin + p.indent).max(0.0) * zoom as f32).round();
                bullets.push((buffer.create_mark(None, &buffer.iter_at_offset(start), true), layout, x, dark(b.color)));
            }
            for run in &p.runs {
                let tag = gtk::TextTag::new(None);
                tag.set_font_desc(Some(&font(&named(&run.font), run.size, run.bold, run.italic, zoom)));
                tag.set_underline(if run.underline { pango::Underline::Single } else { pango::Underline::None });
                tag.set_strikethrough(run.strike);
                tag.set_foreground_rgba(Some(&dark(run.color)));
                add(&tag, at, at + size(&run.text));
                at += size(&run.text);
            }
            // El salto de línea es del párrafo que acaba.
            at += 1;
            let tag = gtk::TextTag::new(None);
            tag.set_justification(match p.align {
                ShapeTextAlign::Left => gtk::Justification::Left,
                ShapeTextAlign::Center => gtk::Justification::Center,
                ShapeTextAlign::Right => gtk::Justification::Right,
            });
            tag.set_left_margin((f64::from(p.margin.max(0.0)) * zoom) as i32);
            add(&tag, start, at);
        }
        if let Some(w) = imp.writing.borrow_mut().as_mut() {
            w.bullets.drain(..).for_each(|(mark, ..)| buffer.delete_mark(&mark));
            w.bullets = bullets;
        }
    }

    /// Las viñetas de los párrafos que se están escribiendo.
    pub(super) fn paint_bullets(&self, s: &gtk::Snapshot) {
        let writer = &self.imp().writer;
        let (Some(w), Some(place)) = (&*self.imp().writing.borrow(), writer.compute_bounds(self)) else { return };
        for (mark, layout, x, color) in &w.bullets {
            let line = writer.iter_location(&writer.buffer().iter_at_mark(mark));
            let y = place.y() + (line.y() + line.height() - layout.pixel_size().1) as f32;
            s.save();
            s.translate(&gtk::graphene::Point::new(place.x() + x, y));
            s.append_layout(layout, color);
            s.restore();
        }
    }

    /// Coloca el editor en el hueco del texto de su forma.
    pub(super) fn place_writer(&self) {
        let imp = self.imp();
        let Some((id, zoom)) = imp.writing.borrow().as_ref().map(|w| (w.id, w.zoom)) else { return };
        let (Some(g), Some(shape)) = (self.geometry(), self.read(|d| shapes::find(d, id).cloned()).flatten()) else { return };
        if g.z != zoom {
            self.style_writer(&shape);
        }
        let r = anchor_rect(&g, &shape.anchor);
        let z = g.z as f32;
        let [x, y, w, h] = figure(&shape).map_or([0.0, 0.0, r.width(), r.height()], |f| f.text.map(|v| v * z));
        let text = shape_text(&shape);
        let [left, top, right, bottom] = text.map_or([9.6, 4.8, 9.6, 4.8], |t| t.insets).map(|v| v * z);
        let (x, y) = (r.x() + x + left, r.y() + y + top);
        let (width, room) = ((w - left - right).max(24.0) as i32, (h - top - bottom).max(0.0) as i32);
        let place = |y: i32, height: i32| {
            imp.writer.measure(gtk::Orientation::Horizontal, height);
            imp.writer.size_allocate(&gtk::Allocation::new(x.round() as i32, y, width, height), -1);
        };
        // GtkTextView no mide su alto para el ancho que se le pide, sino para el que ya tiene.
        if imp.writer.width() != width {
            place(y as i32, (g.size.1 as i32).max(1));
        }
        let height = imp.writer.measure(gtk::Orientation::Vertical, width).1;
        let free = (room - height).max(0);
        let down = match shapes::style(&shape).align.v {
            VAlign::Top => 0,
            VAlign::Bottom => free,
            _ => free / 2,
        };
        place(y.round() as i32 + down, height);
    }

    /// Guarda el texto de la forma y deja de escribir.
    pub(super) fn finish_writing(&self, keep: bool) {
        let imp = self.imp();
        let Some(writing) = imp.writing.take() else { return };
        let buffer = imp.writer.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        // El teclado pasa antes a la hoja: al esconderse, GTK se lo daría a otro.
        self.grab_focus();
        imp.writer.set_visible(false);
        if keep && text != writing.original {
            self.run("shape.edit", json!({"id": writing.id, "text": text.as_str()}));
        } else {
            self.report(Ok(()));
        }
    }

    /// Deshace lo último que se ha escrito en la forma. Falso si no queda nada.
    pub fn undo_writing(&self) -> bool {
        let buffer = self.imp().writer.buffer();
        let can = self.is_writing() && buffer.can_undo();
        if can {
            buffer.undo();
        }
        can
    }

    /// El editor de la forma tiene este punto.
    pub(super) fn in_writer(&self, x: f64, y: f64) -> bool {
        let writer = &self.imp().writer;
        writer.is_visible() && writer.compute_bounds(self).is_some_and(|r| r.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)))
    }

    /// Si se ha pulsado en la forma: sobre su línea, si solo es una línea.
    pub(super) fn shape_has(&self, shape: &Shape, r: &Rect, z: f64, x: f64, y: f64) -> bool {
        // El punto, como si la forma no estuviera girada.
        let (cx, cy) = (r.x() + r.width() / 2.0, r.y() + r.height() / 2.0);
        let (sin, cos) = (-shape.rotation).to_radians().sin_cos();
        let (dx, dy) = (x as f32 - cx, y as f32 - cy);
        let (x, y) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
        if !r.inset_r(-REACH, -REACH).contains_point(&gtk::graphene::Point::new(x, y)) {
            return false;
        }
        let z = z as f32;
        match shapes::strokes(shape, figure(shape).as_deref()) {
            Some(lines) => lines.iter().any(|l| shapes::distance([(x - r.x()) / z, (y - r.y()) / z], *l) * z <= REACH),
            None => r.inset_r(-3.0, -3.0).contains_point(&gtk::graphene::Point::new(x, y)),
        }
    }

    /// Si el objeto es una línea recta, `true` cuando baja de izquierda a derecha.
    pub(super) fn line_slope(&self, object: ObjRef) -> Option<bool> {
        if object.kind != ObjKind::Shape {
            return None;
        }
        self.read(|d| shapes::find(d, object.id).and_then(|s| shapes::slope(s, figure(s).as_deref()))).flatten()
    }

    /// Por dónde se coge un objeto: los dos extremos de una línea, o los ocho tiradores de lo demás.
    pub(super) fn grips(&self, object: ObjRef, r: &Rect) -> Vec<((i8, i8), Rect)> {
        let Some(down) = self.line_slope(object) else { return handles(r).into() };
        let at = |side| {
            let [x, y] = corner(r, side).map(f64::from);
            (side, rect(x - HANDLE / 2.0, y - HANDLE / 2.0, HANDLE, HANDLE))
        };
        ends(down).map(at).into()
    }

    /// Cómo queda una línea al llevar uno de sus extremos: su hueco, y si se cruza con el otro a lo
    /// ancho y a lo alto.
    pub(super) fn stretch_line(start: &Rect, side: (i8, i8), dx: f32, dy: f32) -> (Rect, (bool, bool)) {
        let [hx, hy] = corner(start, (-side.0, -side.1));
        let [x, y] = corner(start, side);
        let (mut x, mut y) = (x + dx, y + dy);
        if (x - hx).abs() < STRAIGHT && (y - hy).abs() > STRAIGHT {
            x = hx;
        } else if (y - hy).abs() < STRAIGHT && (x - hx).abs() > STRAIGHT {
            y = hy;
        }
        let over = |v: f32, held: f32, side: i8| (v - held) * f32::from(side) < 0.0;
        (Rect::new(x.min(hx), y.min(hy), (x - hx).abs(), (y - hy).abs()), (over(x, hx, side.0), over(y, hy, side.1)))
    }

    /// La línea que queda al soltar, mientras se arrastra, y sus dos extremos.
    pub(super) fn paint_line_frame(&self, s: &gtk::Snapshot, r: &Rect, down: bool, color: &gdk::RGBA) -> Vec<Rect> {
        let [a, b] = ends(down).map(|side| corner(r, side));
        if self.dragged_object().is_some() {
            let path = gsk::PathBuilder::new();
            path.move_to(a[0], a[1]);
            path.line_to(b[0], b[1]);
            s.append_stroke(&path.to_path(), &gsk::Stroke::new(1.5), color);
        }
        [a, b].map(|[x, y]| rect(f64::from(x) - HANDLE / 2.0, f64::from(y) - HANDLE / 2.0, HANDLE, HANDLE)).into()
    }
}
