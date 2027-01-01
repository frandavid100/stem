//! Lo que flota sobre la hoja: gráficos, imágenes y formas.
use super::paint::{Palette, Para, Span, TextKey, in_font, rgba};
use super::*;
use gridcraft_chart::{HAlign, Measure, Prim, VAlign};
use gridcraft_xlsx::{Figure, FigureGradientShape, FigurePaint, LineSpacing, MetafileDrawing, MetafileShape, MetafileText, PictureFrame, Segment, ShadowImage, ShapeFont, ShapeRun, ShapeText};
use gtk::cairo;
use gtk::graphene::Point;
use stem::model::{Anchor, Chart, Color, Comment, GroupPart, Image, KeptObject, NoteBox, NoteCorner, ObjKind, Shape, ShapeKind, ShapeTextAlign, ShapeTextAnchor, VertAlign, sheet::StackedAt};

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct ChartKey {
    sheet: u64,
    id: u32,
    part: Option<(usize, usize)>,
    size: (u32, u32),
    zoom: u32,
    dark: bool,
}

struct PangoMeasure<'a>(&'a Grid, &'a str);
impl Measure for PangoMeasure<'_> {
    fn text_width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let (_, r) = self.0.text_in(self.1, text, size, bold).pixel_extents();
        r.width() as f32
    }
}

/// Los puntos RGBA de una imagen, con su ancho y su alto.
pub type Pixels = (Vec<u8>, [u32; 2]);

/// Hasta dónde se busca la sombra de un objeto que no se ve, en píxeles.
const SHADOW_REACH: f32 = 60.0;

pub(super) const HANDLE: f64 = 9.0;
/// Lo que deja libre a los lados el texto de una forma, y el de un control.
const PAD: f32 = 6.0;
const CONTROL_PAD: f32 = 2.0;

pub(super) fn anchor_rect(g: &Geometry, a: &Anchor) -> Rect {
    rect(g.x(a.cell.col) + a.dx as f64 * g.z, g.y(a.cell.row) + a.dy as f64 * g.z, a.width as f64 * g.z, a.height as f64 * g.z)
}

/// Los ocho tiradores de un objeto, con el sentido en que mueve cada uno.
pub(super) fn handles(r: &Rect) -> [((i8, i8), Rect); 8] {
    let (x, y, w, h) = (r.x() as f64, r.y() as f64, r.width() as f64, r.height() as f64);
    [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)].map(|(dx, dy): (i8, i8)| {
        let (cx, cy) = (x + w * (dx as f64 + 1.0) / 2.0, y + h * (dy as f64 + 1.0) / 2.0);
        ((dx, dy), rect(cx - HANDLE / 2.0, cy - HANDLE / 2.0, HANDLE, HANDLE))
    })
}

/// Una línea horizontal o vertical no tiene alto o ancho, y también se ve.
fn visible(r: &Rect, area: &Rect) -> bool {
    r.inset_r(-1.0, -1.0).intersection(area).is_some()
}

/// `color` mezclado con blanco (`shade` positivo) o con negro (negativo), como las caras de un cubo.
fn shaded(color: [u8; 3], shade: f32) -> [u8; 3] {
    let to = if shade > 0.0 { 255.0 } else { 0.0 };
    color.map(|v| (f32::from(v) + (to - f32::from(v)) * shade.abs()).round() as u8)
}

/// Lo que se puede elegir en la hoja además de las celdas, de abajo arriba.
fn selectable(sh: &Sheet) -> Vec<(ObjRef, Anchor)> {
    let stacked = sh.stacked().into_iter().filter_map(|at| match at {
        StackedAt::Image(i) => sh.images.get(i).map(|o| (ObjRef::new(ObjKind::Image, o.id), o.anchor)),
        StackedAt::Shape(i) => sh.shapes.get(i).and_then(|o| Some((sh.object_ref(o.id)?, o.anchor))),
        StackedAt::Chart(i) => sh.charts.get(i).map(|o| (ObjRef::new(ObjKind::Chart, o.id), o.anchor)),
        StackedAt::Kept(_) => None,
    });
    stacked.chain(sh.slicers.iter().map(|o| (ObjRef::new(ObjKind::Slicer, o.id), o.anchor))).collect()
}

impl Grid {
    fn chart_layout(&self, text: &str, size: f32, bold: bool) -> pango::Layout {
        self.layout(TextKey::plain(text.to_string(), (size * pango::SCALE as f32) as i32, bold))
    }

    /// Como `chart_layout`, con la letra que pide el archivo.
    fn text_in(&self, font: &str, text: &str, size: f32, bold: bool) -> pango::Layout {
        let mut key = TextKey::plain(text.to_string(), (size * pango::SCALE as f32) as i32, bold);
        key.family(font, false);
        self.layout(key)
    }

    /// El objeto que hay en un punto, el de más arriba primero.
    pub(super) fn object_at(&self, x: f64, y: f64) -> Option<(ObjRef, Rect)> {
        let g = self.geometry()?;
        if x < g.head.0 || y < g.head.1 {
            return None;
        }
        self.read(|d| {
            let sh = d.sheet();
            let pressed = |o: &ObjRef, r: &Rect| match (o.kind == ObjKind::Shape).then(|| stem::shapes::find(d, o.id)).flatten() {
                Some(shape) => self.shape_has(shape, r, g.z, x, y),
                None => r.expand_contains(x, y),
            };
            selectable(sh).into_iter().rev().map(|(o, a)| (o, anchor_rect(&g, &a))).find(|(o, r)| pressed(o, r))
        })
        .flatten()
    }

    /// Elige el gráfico, la imagen o la forma siguiente, o la anterior, de arriba abajo en la hoja.
    /// Sin ninguno elegido, el primero.
    pub(super) fn step_object(&self, back: bool) {
        let now = self.selected_object();
        let to = self.read(|d| {
            let mut all = selectable(d.sheet());
            all.sort_by_key(|(_, a)| (a.cell.row, a.cell.col));
            let count = all.len();
            let to = match all.iter().position(|(o, _)| Some(*o) == now) {
                Some(i) => (i + if back { count - 1 } else { 1 }) % count,
                None => 0,
            };
            all.get(to).map(|(o, _)| *o)
        });
        if let Some(object) = to.flatten() {
            self.show_object(object);
        }
    }

    pub(super) fn object_rect(&self, o: ObjRef) -> Option<Rect> {
        let g = self.geometry()?;
        self.read(|d| d.sheet().object_anchor(o)).flatten().map(|a| anchor_rect(&g, &a))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_objects(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, wb: &Workbook, si: usize, sh: &Sheet, area: &Rect) {
        // Los grupos, los objetos incrustados y los controles del archivo se ven, pero no se pueden
        // seleccionar ni pulsar.
        let kept = |index: usize, object: &KeptObject| {
            for (i, part) in object.placed().enumerate() {
                match part.as_ref() {
                    GroupPart::Image(o) => self.paint_image(s, g, p, wb, o, area),
                    GroupPart::Shape(o) => self.paint_shape(s, g, p, wb, o, if object.over || object.slicer.is_some() { CONTROL_PAD } else { PAD }, area),
                    GroupPart::Chart(o) => self.paint_chart(s, g, p, wb, si, o, Some((index, i)), area),
                }
            }
        };
        // De abajo arriba, como están puestos unos sobre otros.
        for at in sh.stacked() {
            match at {
                StackedAt::Image(i) => self.paint_image(s, g, p, wb, &sh.images[i], area),
                // El texto que se está escribiendo lo enseña el editor.
                StackedAt::Shape(i) if self.is_written(sh.shapes[i].id) => {
                    self.imp().bare.set(true);
                    self.paint_shape(s, g, p, wb, &sh.shapes[i], PAD, area);
                    self.imp().bare.set(false);
                }
                StackedAt::Shape(i) => self.paint_shape(s, g, p, wb, &sh.shapes[i], PAD, area),
                StackedAt::Chart(i) => self.paint_chart(s, g, p, wb, si, &sh.charts[i], None, area),
                StackedAt::Kept(i) => kept(i, &sh.kept_objects[i]),
            }
        }
        for slicer in &sh.slicers {
            self.placeholder(s, p, &anchor_rect(g, &slicer.anchor), &slicer.caption);
        }
        for control in &sh.controls {
            stem::engine::control_look::shapes(control).iter().for_each(|o| self.paint_shape(s, g, p, wb, o, CONTROL_PAD, area));
        }
        sh.kept_objects.iter().enumerate().filter(|(_, o)| o.over).for_each(|(i, o)| kept(i, o));
        sh.comments.iter().filter(|(_, c)| c.visible && !c.threaded).for_each(|(cell, c)| self.paint_note(s, g, p, *cell, c, area));
        if let Some(object) = self.imp().object.get()
            && let Some(anchor) = sh.object_anchor(object)
        {
            let r = self.dragged_object().unwrap_or_else(|| anchor_rect(g, &anchor));
            let grips = if let Some(down) = self.line_slope(object) {
                self.paint_line_frame(s, &r, down != self.turned_over(), &p.accent)
            } else {
                s.append_border(&gsk::RoundedRect::from_rect(r, 0.0), &[1.5; 4], &[p.accent; 4]);
                handles(&r).map(|(_, h)| h).into()
            };
            for h in grips {
                let round = gsk::RoundedRect::from_rect(h, HANDLE as f32 / 2.0);
                s.push_rounded_clip(&round);
                s.append_color(&p.paper, &h);
                s.pop();
                s.append_border(&round, &[2.0; 4], &[p.accent; 4]);
            }
        }
    }

    /// Una nota que el archivo deja siempre a la vista, en su sitio y con una línea hasta su celda.
    fn paint_note(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, cell: CellRef, note: &Comment, area: &Rect) {
        let z = g.z as f32;
        let corner = |c: &NoteCorner| {
            let col = (i64::from(cell.col) + c.col).clamp(0, i64::from(MAX_COLS) - 1) as u32;
            let row = (i64::from(cell.row) + c.row).clamp(0, i64::from(MAX_ROWS) - 1) as u32;
            (g.x(col) as f32 + c.col_px as f32 * z, g.y(row) as f32 + c.row_px as f32 * z)
        };
        // Sin sitio propio, el que les da Excel.
        let usual = NoteBox {
            from: NoteCorner { col: 1, col_px: 15, row: 0, row_px: 2 },
            to: NoteCorner { col: 3, col_px: 15, row: 4, row_px: 16 },
            size_pt: None,
        };
        let at = note.note_box.as_ref().unwrap_or(&usual);
        let ((x0, y0), (x1, y1)) = (corner(&at.from), corner(&at.to));
        let r = Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0));
        let tip = (g.x(cell.col + 1) as f32, g.y(cell.row) as f32);
        let all = r.union(&Rect::new(tip.0, tip.1, 1.0, 1.0));
        if !visible(&all, area) {
            return;
        }
        let line = p.color([0x80; 3]);
        let path = gsk::PathBuilder::new();
        path.move_to(tip.0, tip.1);
        path.line_to(tip.0.clamp(r.x(), r.x() + r.width()), r.y() + (7.0 * z).min(r.height() / 2.0));
        s.append_stroke(&path.to_path(), &gsk::Stroke::new(1.0), &line);
        s.append_color(&p.color([0xFF, 0xFF, 0xE1]), &r);
        s.append_border(&gsk::RoundedRect::from_rect(r, 0.0), &[1.0; 4], &[line; 4]);
        let size = (9.0 * 4.0 / 3.0 * z * pango::SCALE as f32) as i32;
        let text = super::note_text(note);
        // La primera línea de una nota de Excel es su autor.
        let author = text.lines().next().filter(|l| !note.author.is_empty() && l.trim() == format!("{}:", note.author.trim())).map_or(0, str::len);
        let span = |end: usize, bold: bool| Span {
            end: end as u32,
            font: "Tahoma".into(),
            size,
            bold,
            italic: false,
            underline: 0,
            strike: false,
            vert: VertAlign::Baseline,
            color: None,
        };
        let spans = [(author, true), (text.len(), false)].into_iter().filter(|(end, _)| *end > 0).map(|(end, bold)| span(end, bold)).collect();
        let mut key = TextKey::paragraph(text, "Tahoma", size, spans, Para::default());
        let pad = 4.0 * z;
        key.wrapped(((r.width() - pad * 2.0).max(4.0) * pango::SCALE as f32) as i32, 0);
        s.push_clip(&r);
        s.save();
        s.translate(&Point::new(r.x() + pad, r.y() + pad / 2.0));
        s.append_layout(&self.layout(key), &p.ink);
        s.restore();
        s.pop();
    }

    fn paint_image(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, wb: &Workbook, image: &Image, area: &Rect) {
        let r = anchor_rect(g, &image.anchor);
        let frame = gridcraft_xlsx::picture_frame(image);
        let reach = -SHADOW_REACH * g.z as f32;
        if !visible(&r.inset_r(reach, reach), area) && frame.is_none_or(|f| f.rotation == 0.0) {
            return;
        }
        let key = Arc::as_ptr(&image.data) as usize;
        let read = || (Arc::downgrade(&image.data), gdk::Texture::from_bytes(&glib::Bytes::from(image.data.as_slice())).ok());
        let texture = self.imp().textures.borrow_mut().entry(key).or_insert_with(read).1.clone();
        // Sin sombra, que es lo normal, no hace falta mirar si la imagen tiene partes transparentes.
        if let Some(shadow) = gridcraft_xlsx::picture_shadow(&wb.theme, image, None) {
            let mut pixels = self.imp().pixels.borrow_mut();
            pixels.retain(|_, (data, _)| data.strong_count() > 0);
            let made = || (Arc::downgrade(&image.data), texture.as_ref().and_then(transparent));
            let clear = pixels.entry(key).or_insert_with(made).1.as_ref();
            let shadow = clear.and_then(|(rgba, size)| gridcraft_xlsx::picture_shadow(&wb.theme, image, Some((rgba, *size)))).unwrap_or(shadow);
            s.save();
            s.translate(&Point::new(r.x() + r.width() / 2.0, r.y() + r.height() / 2.0));
            s.rotate(frame.as_ref().map_or(0.0, |f| f.rotation));
            s.translate(&Point::new(-r.width() / 2.0, -r.height() / 2.0));
            self.paint_shadow(s, g.z as f32, wb, &shadow);
            s.restore();
        }
        let place = |draw: &dyn Fn(&Rect)| match &frame {
            Some(frame) => paint_framed(s, frame, &r, g.z as f32, draw),
            None => draw(&r),
        };
        if let Some(texture) = texture {
            place(&|r| match self.reduced(key, image, &texture, r) {
                Some(small) => s.append_scaled_texture(&small, gsk::ScalingFilter::Trilinear, r),
                None => s.append_scaled_texture(&texture, gsk::ScalingFilter::Trilinear, r),
            });
        } else if let Some(drawing) = gridcraft_xlsx::metafile(image) {
            place(&|r| {
                // Suelen ser líneas negras sin fondo: de noche no se verían.
                if p.dark {
                    s.append_color(&gdk::RGBA::WHITE, r);
                }
                let size = (key, r.width().to_bits(), r.height().to_bits());
                let mut drawings = self.imp().drawings.borrow_mut();
                if drawings.len() > 200 {
                    drawings.clear();
                }
                let made = || (Arc::downgrade(&image.data), self.metafile_node(&drawing, r.width(), r.height()));
                if let Some(node) = &drawings.entry(size).or_insert_with(made).1 {
                    s.save();
                    s.translate(&Point::new(r.x(), r.y()));
                    s.append_node(node);
                    s.restore();
                }
            });
        } else {
            self.placeholder(s, p, &r, &image.alt);
        }
    }

    /// La imagen al tamaño en que se ve. Cuando dibuja GTK por sí mismo, en cada fotograma convierte
    /// los colores de la imagen entera y la reduce: con una foto, desplazarse costaba diez veces más.
    fn reduced(&self, key: usize, image: &Image, texture: &gdk::Texture, r: &Rect) -> Option<gdk::MemoryTexture> {
        let scale = self.scale_factor() as f32;
        let [w, h] = [r.width(), r.height()].map(|v| (v * scale).round().max(1.0));
        // Al tamaño que tiene, o ampliada, no hay nada que ahorrar.
        if !stem::graphics::draws_itself() || w * h * 2.0 > texture.width() as f32 * texture.height() as f32 {
            return None;
        }
        let mut reduced = self.imp().reduced.borrow_mut();
        // Al ampliar y reducir la hoja se pasa por muchos tamaños.
        if reduced.len() >= 40 {
            reduced.clear();
        }
        reduced.retain(|_, (data, _)| data.strong_count() > 0);
        let made = || (Arc::downgrade(&image.data), reduce(texture, w as i32, h as i32).ok());
        reduced.entry((key, w as i32, h as i32)).or_insert_with(made).1.clone()
    }

    /// La sombra de un objeto cuya esquina ya es el origen, antes de pintarlo a él.
    fn paint_shadow(&self, s: &gtk::Snapshot, z: f32, wb: &Workbook, shadow: &Rc<ShadowImage>) {
        let Some([r, g, b]) = shadow.color.resolve(&wb.theme) else { return };
        let mut shadows = self.imp().shadows.borrow_mut();
        shadows.retain(|_, (shadow, _)| shadow.strong_count() > 0);
        let texture = &shadows
            .entry(Rc::as_ptr(shadow) as usize)
            .or_insert_with(|| {
                let points: Vec<u8> = shadow.alpha.iter().flat_map(|a| [r, g, b, *a]).collect();
                let (w, h) = (shadow.width as i32, shadow.height as i32);
                (Rc::downgrade(shadow), gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(points), shadow.width as usize * 4))
            })
            .1;
        let [x, y, w, h] = shadow.place.map(|v| v * z);
        s.append_scaled_texture(texture, gsk::ScalingFilter::Linear, &Rect::new(x, y, w, h));
    }

    /// `part` es el lugar de un gráfico que está en un grupo: ahí los números se pueden repetir.
    #[allow(clippy::too_many_arguments)]
    fn paint_chart(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, wb: &Workbook, si: usize, chart: &Chart, part: Option<(usize, usize)>, area: &Rect) {
        let r = anchor_rect(g, &chart.anchor);
        let Some(sh) = wb.sheet(si).filter(|_| visible(&r, area)) else { return };
        let key = ChartKey {
            sheet: sh.uid.get(),
            id: chart.id,
            part,
            size: (chart.anchor.width.to_bits(), chart.anchor.height.to_bits()),
            zoom: (g.z * 100.0) as u32,
            dark: p.dark,
        };
        let cached = self.imp().charts.borrow().get(&key).cloned();
        let node = cached.or_else(|| {
            let font = stem::engine::chart_font(wb, si, chart);
            let size = (chart.anchor.width, chart.anchor.height);
            // Con el aspecto que trae el archivo, mientras no se edite.
            let mut prims = stem::engine::chart_prims(wb, si, chart, size, &PangoMeasure(self, &font));
            if wb.region.decimal != '.' {
                localize(&mut prims, &gridcraft_chart::resolve(wb, si, chart), wb.region);
            }
            let inner = gtk::Snapshot::new();
            self.paint_prims(&inner, p, &prims, g.z as f32, Some(&font));
            let over = gridcraft_xlsx::chart_shapes(sh, chart);
            if !over.is_empty() {
                // Los textos, flechas e imágenes que lleva encima, desde su esquina.
                inner.translate(&Point::new(-g.x(0) as f32, -g.y(0) as f32));
                let all = Rect::new(-1e6, -1e6, 2e6, 2e6);
                for part in over.iter() {
                    match part {
                        GroupPart::Image(o) => self.paint_image(&inner, g, p, wb, o, &all),
                        GroupPart::Shape(o) => self.paint_shape(&inner, g, p, wb, o, PAD, &all),
                        GroupPart::Chart(_) => {}
                    }
                }
            }
            let node = inner.to_node()?;
            self.imp().charts.borrow_mut().insert(key, node.clone());
            Some(node)
        });
        if let Some(node) = node {
            s.save();
            s.translate(&Point::new(r.x().round(), r.y().round()));
            s.append_node(node);
            s.restore();
        }
    }

    /// Un dibujo EMF o WMF, del tamaño que se pide.
    fn metafile_node(&self, drawing: &MetafileDrawing, w: f32, h: f32) -> Option<gsk::RenderNode> {
        let s = gtk::Snapshot::new();
        let (sx, sy) = (w / drawing.width, h / drawing.height);
        s.push_clip(&Rect::new(0.0, 0.0, w, h));
        s.scale(sx, sy);
        let scale = sx.min(sy).max(1e-6);
        let color = |[r, g, b, a]: [u8; 4]| rgba([r, g, b], f32::from(a) / 255.0);
        for item in &drawing.items {
            s.save();
            if let Some([l, t, r, b]) = item.clip {
                s.push_clip(&Rect::new(l, t, r - l, b - t));
            }
            match &item.shape {
                MetafileShape::Path { path, even_odd, fill, stroke, dash } => {
                    let path = outline(path, 1.0);
                    if let Some(fill) = fill {
                        s.append_fill(&path, if *even_odd { gsk::FillRule::EvenOdd } else { gsk::FillRule::Winding }, &color(*fill));
                    }
                    if let Some((line, width)) = stroke {
                        // La línea más fina que hay, sea cual sea la escala.
                        let stroke = gsk::Stroke::new(width.max(0.7 / scale));
                        if dash.iter().sum::<f32>() * scale > 1.0 && dash.iter().all(|v| *v >= 0.0) {
                            stroke.set_dash(dash);
                        }
                        s.append_stroke(&path, &stroke, &color(*line));
                    }
                }
                MetafileShape::Bitmap { width, height, rgba, transform } => {
                    let (row, rows) = (*width as usize * 4, *height as usize);
                    let (w, h) = (*width as f32, *height as f32);
                    let [a, b, c, d, e, f] = *transform;
                    // En un cuadrado de 1 por 1, GSK reduciría el mapa de bits a un solo punto.
                    if row > 0 && rows > 0 && rgba.len() >= row * rows && apply(&s, [a / w, b / w, c / h, d / h, e, f]) {
                        let bytes = glib::Bytes::from(&rgba[..row * rows]);
                        let texture = gdk::MemoryTexture::new(*width as i32, *height as i32, gdk::MemoryFormat::R8g8b8a8, &bytes, row);
                        s.append_scaled_texture(&texture, gsk::ScalingFilter::Trilinear, &Rect::new(0.0, 0.0, w, h));
                    }
                }
                MetafileShape::Text(text) => {
                    if apply(&s, text.transform) {
                        self.paint_metafile_text(&s, text, sy, &color);
                    }
                }
            }
            if item.clip.is_some() {
                s.pop();
            }
            s.restore();
        }
        s.pop();
        s.to_node()
    }

    /// El texto se compone a su tamaño en pantalla, `zoom` veces el del dibujo.
    fn paint_metafile_text(&self, s: &gtk::Snapshot, t: &MetafileText, zoom: f32, color: &dyn Fn([u8; 4]) -> gdk::RGBA) {
        let size = t.size * zoom;
        if !(size > 0.1 && size < 4000.0) {
            return;
        }
        let mut key = TextKey::plain(t.text.clone(), (size * pango::SCALE as f32) as i32, t.bold);
        key.family(&t.family, t.italic);
        let layout = self.layout(key);
        let (own, height) = layout.pixel_size();
        if own <= 0 {
            return;
        }
        let own = own as f32;
        let width = t.width.map(|w| w * zoom).filter(|w| *w > 0.0).unwrap_or(own);
        let baseline = layout.baseline() as f32 / pango::SCALE as f32;
        s.scale(1.0 / zoom, 1.0 / zoom);
        s.translate(&Point::new(-width * t.align, t.valign.map_or(-baseline, |v| -(height as f32) * v)));
        // Letras más estrechas o más anchas, para que el texto ocupe lo que ocupaba.
        s.scale(width / own, 1.0);
        if let Some(back) = t.background {
            s.append_color(&color(back), &Rect::new(0.0, 0.0, own, height as f32));
        }
        s.append_layout(&layout, &color(t.color));
        if t.underline {
            s.append_color(&color(t.color), &Rect::new(0.0, baseline + size * 0.1, own, (size * 0.06).max(0.7)));
        }
    }

    /// Algo que el motor conserva pero Stem todavía no dibuja.
    fn placeholder(&self, s: &gtk::Snapshot, p: &Palette, r: &Rect, text: &str) {
        let gray = gdk::RGBA::new(0.5, 0.5, 0.5, 0.6);
        s.append_color(&p.paper, r);
        s.append_border(&gsk::RoundedRect::from_rect(*r, 4.0), &[1.0; 4], &[gray; 4]);
        s.push_clip(r);
        s.save();
        s.translate(&gtk::graphene::Point::new(r.x() + 8.0, r.y() + 6.0));
        s.append_layout(&self.chart_layout(text, 13.0, true), &p.ink);
        s.restore();
        s.pop();
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_shape(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, wb: &Workbook, shape: &Shape, pad: f32, area: &Rect) {
        let r = anchor_rect(g, &shape.anchor);
        let reach = -SHADOW_REACH * g.z as f32;
        if !visible(&r.inset_r(reach, reach), area) && shape.rotation == 0.0 {
            return;
        }
        let f = &shape.format;
        let color = |c: &Color| c.resolve(&wb.theme).map(|c| p.color(c));
        let (w, h) = (r.width(), r.height());
        s.save();
        s.translate(&gtk::graphene::Point::new(r.x() + w / 2.0, r.y() + h / 2.0));
        s.rotate(shape.rotation);
        s.translate(&gtk::graphene::Point::new(-w / 2.0, -h / 2.0));
        if let Some(shadow) = gridcraft_xlsx::shape_shadow(&wb.theme, shape) {
            self.paint_shadow(s, g.z as f32, wb, &shadow);
        }
        let path = gsk::PathBuilder::new();
        let local = Rect::new(0.0, 0.0, w, h);
        let mut closed = true;
        match shape.kind {
            ShapeKind::Rectangle | ShapeKind::TextBox => path.add_rect(&local),
            ShapeKind::RoundedRectangle => path.add_rounded_rect(&gsk::RoundedRect::from_rect(local, w.min(h) / 6.0)),
            ShapeKind::Ellipse => {
                // Cuatro curvas de Bézier: la aproximación habitual de una elipse.
                let (cx, cy, k) = (w / 2.0, h / 2.0, 0.5523);
                path.move_to(cx, 0.0);
                path.cubic_to(cx + cx * k, 0.0, w, cy - cy * k, w, cy);
                path.cubic_to(w, cy + cy * k, cx + cx * k, h, cx, h);
                path.cubic_to(cx - cx * k, h, 0.0, cy + cy * k, 0.0, cy);
                path.cubic_to(0.0, cy - cy * k, cx - cx * k, 0.0, cx, 0.0);
                path.close();
            }
            ShapeKind::Triangle => {
                path.move_to(w / 2.0, 0.0);
                path.line_to(w, h);
                path.line_to(0.0, h);
                path.close();
            }
            ShapeKind::Line | ShapeKind::Arrow => {
                closed = false;
                path.move_to(0.0, 0.0);
                path.line_to(w, h);
                if shape.kind == ShapeKind::Arrow {
                    let angle = h.atan2(w);
                    let size = 9.0 * g.z as f32;
                    for turn in [2.6_f32, -2.6] {
                        path.move_to(w, h);
                        path.line_to(w + size * (angle + turn).cos(), h + size * (angle + turn).sin());
                    }
                }
            }
            ShapeKind::Ink => {
                closed = false;
                for (i, point) in shape.text.split(';').enumerate() {
                    let Some((x, y)) = point.split_once(',') else { continue };
                    let (Ok(x), Ok(y)) = (x.trim().parse::<f32>(), y.trim().parse::<f32>()) else { continue };
                    let (x, y) = (x * g.z as f32, y * g.z as f32);
                    if i == 0 { path.move_to(x, y) } else { path.line_to(x, y) }
                }
            }
            ShapeKind::Icon | ShapeKind::WordArt | ShapeKind::Equation => closed = false,
        }
        let figure = gridcraft_xlsx::figure(shape);
        let path = path.to_path();
        if figure.is_none() && closed && !f.no_fill && let Some(fill) = color(&shape.fill) {
            s.append_fill(&path, gsk::FillRule::Winding, &fill);
        }
        let width = f.stroke_width_pt().map_or(1.0, |w| w as f32 * 4.0 / 3.0) * g.z as f32;
        let drawn = !matches!(shape.kind, ShapeKind::Icon | ShapeKind::WordArt | ShapeKind::Equation);
        if let Some(figure) = &figure {
            self.paint_figure(s, g.z as f32, p, wb, shape, figure, width);
        } else if drawn && !f.no_line && width > 0.0 {
            s.append_stroke(&path, &gsk::Stroke::new(width), &color(&shape.line).unwrap_or(p.ink));
        }
        // En una forma aplastada, sin ancho o sin alto, Excel no enseña el texto.
        let written = !self.imp().bare.get() && !matches!(shape.kind, ShapeKind::Ink | ShapeKind::Icon) && w.min(h) >= 0.5;
        if written && let Some(text) = gridcraft_xlsx::shape_text(shape) {
            let inside = figure.as_ref().map_or([0.0, 0.0, w, h], |f| f.text.map(|v| v * g.z as f32));
            // El texto puede ir de lado, o derecho en una figura girada.
            let [x, y, w, h] = inside;
            s.save();
            s.translate(&Point::new(x + w / 2.0, y + h / 2.0));
            s.rotate(text.turn);
            let (w, h) = if text.sideways { (h, w) } else { (w, h) };
            self.paint_shape_text(s, g.z as f32, p, wb, &text, [-w / 2.0, -h / 2.0, w, h]);
            s.restore();
        } else if written && !shape.text.is_empty() {
            let boxed = shape.kind == ShapeKind::TextBox;
            let size = f.font_size.unwrap_or(if shape.kind == ShapeKind::WordArt { 36.0 } else { 11.0 }) * 4.0 / 3.0 * g.z as f32;
            let tight = pad == CONTROL_PAD;
            let pad = pad * g.z as f32;
            let [left, top, w, h] = figure.as_ref().map_or([0.0, 0.0, w, h], |f| f.text.map(|v| v * g.z as f32));
            let text = in_font(f.font.as_deref().unwrap_or_default(), shape.text.clone());
            let mut key = TextKey::plain(text, (size * pango::SCALE as f32) as i32, f.bold);
            key.family(f.font.as_deref().unwrap_or("Calibri"), f.italic);
            key.wrapped(
                ((w - pad * 2.0).max(4.0) * pango::SCALE as f32) as i32,
                match f.align {
                    Some(ShapeTextAlign::Left) => 0,
                    Some(ShapeTextAlign::Center) => 1,
                    Some(ShapeTextAlign::Right) => 2,
                    None => u8::from(!boxed),
                },
            );
            // La etiqueta de una casilla suele ir muy justa: una palabra sola no se parte.
            let label = tight && f.align == Some(ShapeTextAlign::Left) && !shape.text.trim().contains(' ');
            if label {
                key.wrapped(-1, 0);
            }
            let layout = self.layout(key);
            let height = layout.pixel_size().1 as f32;
            let y = match f.anchor {
                Some(ShapeTextAnchor::Top) => pad * 0.6,
                Some(ShapeTextAnchor::Bottom) => h - height - pad * 0.6,
                Some(ShapeTextAnchor::Middle) => (h - height) / 2.0,
                None if boxed => pad * 0.6,
                None => (h - height) / 2.0,
            };
            s.push_clip(&if label { local.inset_r(-pad * 2.0, 0.0) } else { local });
            s.save();
            s.translate(&gtk::graphene::Point::new(left + pad, top + y.max(0.0)));
            s.append_layout(&layout, &f.text_color.as_ref().and_then(color).unwrap_or(p.ink));
            s.restore();
            s.pop();
        }
        s.restore();
    }

    /// El texto de una forma como lo tiene su archivo: cada párrafo con sus márgenes y su viñeta, y
    /// cada trozo con su letra.
    fn paint_shape_text(&self, s: &gtk::Snapshot, z: f32, p: &Palette, wb: &Workbook, text: &ShapeText, [x, y, w, h]: [f32; 4]) {
        let units = |px: f32| (px * pango::SCALE as f32) as i32;
        // De puntos a píxeles.
        let pt = z * 4.0 / 3.0;
        let [left, top, right, bottom] = text.insets.map(|v| v * z);
        let (x, y, w, h) = (x + left, y + top, (w - left - right).max(1.0), (h - top - bottom).max(0.0));
        let made = |runs: &[ShapeRun], para: Para| {
            let mut all = String::new();
            let mut spans = Vec::new();
            for run in runs {
                // Un salto de línea no empieza otro párrafo.
                all.push_str(&run.text.replace('\r', "").replace('\n', "\u{2028}"));
                let font = match &run.font {
                    ShapeFont::Minor => &wb.theme.minor_font,
                    ShapeFont::Major => &wb.theme.major_font,
                    ShapeFont::Named(name) => name,
                };
                spans.push(Span {
                    end: all.len() as u32,
                    font: font.clone(),
                    size: units(run.size * pt).max(1),
                    bold: run.bold,
                    italic: run.italic,
                    underline: u8::from(run.underline),
                    strike: run.strike,
                    vert: if run.rise > 0.0 { VertAlign::Superscript } else if run.rise < 0.0 { VertAlign::Subscript } else { VertAlign::Baseline },
                    color: Some(run.color.and_then(|c| c.resolve(&wb.theme)).unwrap_or([0; 3])).map(|c| if p.dark { stem::look::darken(c) } else { c }),
                });
            }
            // De un párrafo vacío cuenta la altura.
            let (font, size) = spans.first().map_or(("Calibri".to_string(), units(11.0 * pt)), |s| (s.font.clone(), s.size));
            TextKey::paragraph(all, &font, size, spans, para)
        };
        let mut placed = Vec::new();
        let mut at = 0.0;
        for (i, para) in text.paragraphs.iter().enumerate() {
            let margin = para.margin * z;
            let first = (margin + para.indent * z).max(0.0);
            let bullet = para.bullet.as_ref().map(|b| self.layout(made(std::slice::from_ref(b), Para::default())));
            let start = bullet.as_ref().map_or(first, |b| margin.max(first + b.pixel_size().0 as f32));
            let size = para.runs.iter().map(|r| r.size).fold(1.0, f32::max);
            let height = match para.spacing {
                LineSpacing::Times(v) => v,
                LineSpacing::Points(v) => v / (size * 1.2),
            };
            let height = if height == 1.0 { 0 } else { (height * 1000.0).max(1.0) as i32 };
            let mut key = made(&para.runs, Para { indent: units(start - margin), height, spread: 0 });
            let align = match para.align {
                ShapeTextAlign::Left => 0,
                ShapeTextAlign::Center => 1,
                ShapeTextAlign::Right => 2,
            };
            key.wrapped(if text.wrap { units((w - margin).max(1.0)) } else { -1 }, align);
            let layout = self.layout(key);
            let (wide, tall) = layout.pixel_size();
            let shift = match align {
                _ if text.wrap => 0.0,
                1 => (w - margin - wide as f32) / 2.0,
                2 => w - margin - wide as f32,
                _ => 0.0,
            };
            if i > 0 {
                at += para.before * pt;
            }
            let left = x + margin + shift;
            if let Some(bullet) = bullet {
                let letter = layout.index_to_pos(0).x() as f32 / pango::SCALE as f32;
                let drop = (layout.baseline() - bullet.baseline()) as f32 / pango::SCALE as f32;
                placed.push((bullet, left + letter - (start - first), at + drop));
            }
            placed.push((layout, left, at));
            at += tall as f32 + para.after * pt;
        }
        let from = match text.anchor {
            ShapeTextAnchor::Top => y,
            ShapeTextAnchor::Middle => y + (h - at) / 2.0,
            ShapeTextAnchor::Bottom => y + h - at,
        };
        for (layout, x, at) in placed {
            s.save();
            s.translate(&Point::new(x, from + at));
            s.append_layout(&layout, &p.ink);
            s.restore();
        }
    }

    /// Una forma como la dibuja su archivo, sin el texto. Ya está puesta en su sitio y girada.
    #[allow(clippy::too_many_arguments)]
    fn paint_figure(&self, s: &gtk::Snapshot, z: f32, p: &Palette, wb: &Workbook, shape: &Shape, figure: &Figure, width: f32) {
        let color = |c: [u8; 3], alpha: f32| p.color(c).with_alpha(alpha.clamp(0.0, 1.0));
        let at = |[x, y]: [f32; 2]| Point::new(x * z, y * z);
        let line_like = figure.parts.iter().all(|part| matches!(part.paint, FigurePaint::None | FigurePaint::Line));
        let line = shape.line.resolve(&wb.theme).map(|c| color(c, figure.line_alpha)).or(line_like.then_some(p.ink)).filter(|_| !shape.format.no_line && width > 0.0);
        let fill = shape.fill.resolve(&wb.theme).filter(|_| !shape.format.no_fill);
        let stroke = gsk::Stroke::new(width.max(0.01));
        let dash: Vec<f32> = figure.dash.iter().map(|v| v * z).collect();
        // Con trazos de menos de un píxel no se vería más que una línea seguida, y tardaría mucho.
        if dash.iter().sum::<f32>() > 1.0 && dash.iter().all(|v| *v >= 0.0) {
            stroke.set_dash(&dash);
        }
        for part in &figure.parts {
            let path = outline(&part.path, z);
            let rule = if part.even_odd { gsk::FillRule::EvenOdd } else { gsk::FillRule::Winding };
            match (part.paint, &figure.gradient) {
                (FigurePaint::None, _) => {}
                (FigurePaint::Line, _) => {
                    if let Some(line) = &line {
                        s.append_fill(&path, rule, line);
                    }
                }
                (FigurePaint::Fill(shade), None) => {
                    if let Some(fill) = fill {
                        s.append_fill(&path, rule, &color(shaded(fill, shade), figure.fill_alpha));
                    }
                }
                (FigurePaint::Fill(shade), Some(gradient)) => {
                    let mut stops: Vec<gsk::ColorStop> = gradient
                        .stops
                        .iter()
                        .filter_map(|(at, c, alpha)| Some(gsk::ColorStop::new(at.clamp(0.0, 1.0), color(shaded(c.resolve(&wb.theme)?, shade), *alpha))))
                        .collect();
                    stops.sort_by(|a, b| a.offset().total_cmp(&b.offset()));
                    let (Some(last), Some(bounds)) = (stops.last().cloned(), path.bounds()) else { continue };
                    s.push_fill(&path, rule);
                    match gradient.shape {
                        FigureGradientShape::Linear { from, to } if stops.len() > 1 && from != to => {
                            s.append_linear_gradient(&bounds, &at(from), &at(to), &stops);
                        }
                        FigureGradientShape::Radial { center, radius: [rx, ry] } if stops.len() > 1 && rx > 0.0 && ry > 0.0 => {
                            s.append_radial_gradient(&bounds, &at(center), rx * z, ry * z, 0.0, 1.0, &stops);
                        }
                        _ => s.append_color(last.color(), &bounds),
                    }
                    s.pop();
                }
            }
            if part.stroke && let Some(line) = &line {
                s.append_stroke(&path, &stroke, line);
            }
        }
    }

    /// Pinta lo que devuelve el motor de gráficos, multiplicado por `z`.
    pub(super) fn paint_prims(&self, s: &gtk::Snapshot, p: &Palette, prims: &[Prim], z: f32, font: Option<&str>) {
        let color = |c: &[u8; 4]| {
            let base = if p.dark { stem::look::darken([c[0], c[1], c[2]]) } else { [c[0], c[1], c[2]] };
            rgba(base, c[3] as f32 / 255.0)
        };
        let polyline = |pts: &[[f32; 2]], close: bool| {
            let path = gsk::PathBuilder::new();
            for (i, [x, y]) in pts.iter().enumerate() {
                if i == 0 { path.move_to(x * z, y * z) } else { path.line_to(x * z, y * z) }
            }
            if close {
                path.close();
            }
            path.to_path()
        };
        let draw = |path: &gsk::Path, fill: Option<&[u8; 4]>, stroke: &Option<([u8; 4], f32)>| {
            if let Some(fill) = fill {
                s.append_fill(path, gsk::FillRule::EvenOdd, &color(fill));
            }
            if let Some((c, w)) = stroke {
                s.append_stroke(path, &gsk::Stroke::new((w * z).max(0.5)), &color(c));
            }
        };
        for prim in prims {
            match prim {
                Prim::Rect { x, y, w, h, fill, stroke, radius } => {
                    let r = Rect::new(x * z, y * z, w * z, h * z);
                    if *radius <= 0.0 && stroke.is_none() {
                        if let Some(fill) = fill {
                            s.append_color(&color(fill), &r);
                        }
                        continue;
                    }
                    let path = gsk::PathBuilder::new();
                    path.add_rounded_rect(&gsk::RoundedRect::from_rect(r, radius * z));
                    draw(&path.to_path(), fill.as_ref(), stroke);
                }
                Prim::Line { pts, color: c, width, dash } => {
                    if pts.len() < 2 {
                        continue;
                    }
                    let stroke = gsk::Stroke::new((width * z).max(0.5));
                    stroke.set_line_join(gsk::LineJoin::Round);
                    if *dash {
                        stroke.set_dash(&[4.0 * z, 3.0 * z]);
                    }
                    // Una serie de miles de valores pasa muchas veces por cada columna de puntos de la pantalla.
                    let thinned = if *dash { None } else { stem::graphics::thin(pts, 0.5 / (z * self.scale_factor() as f32)) };
                    s.append_stroke(&polyline(thinned.as_deref().unwrap_or(pts), false), &stroke, &color(c));
                }
                Prim::Polygon { pts, fill, stroke } => {
                    if pts.len() > 2 {
                        draw(&polyline(pts, true), Some(fill), stroke);
                    }
                }
                Prim::Wedge { cx, cy, r_outer, r_inner, a0, a1, fill, stroke } => {
                    let at = |r: f32, a: f32| [cx + r * a.sin(), cy - r * a.cos()];
                    let steps = (((a1 - a0).abs() / 0.03).ceil() as usize).clamp(2, 400);
                    let angle = |i: usize| a0 + (a1 - a0) * i as f32 / steps as f32;
                    let mut pts: Vec<[f32; 2]> = (0..=steps).map(|i| at(*r_outer, angle(i))).collect();
                    if *r_inner > 0.0 {
                        pts.extend((0..=steps).rev().map(|i| at(*r_inner, angle(i))));
                    } else if (a1 - a0).abs() < std::f32::consts::TAU - 0.001 {
                        pts.push([*cx, *cy]);
                    }
                    draw(&polyline(&pts, true), Some(fill), stroke);
                }
                Prim::Circle { cx, cy, r, fill, stroke } => {
                    let path = gsk::PathBuilder::new();
                    path.add_circle(&gtk::graphene::Point::new(cx * z, cy * z), r * z);
                    draw(&path.to_path(), fill.as_ref(), stroke);
                }
                Prim::Text { x, y, text, size, color: c, bold, align, valign, rotation } => {
                    let layout = font.map_or_else(|| self.chart_layout(text, size * z, *bold), |font| self.text_in(font, text, size * z, *bold));
                    let (w, h) = layout.pixel_size();
                    let dx = match align {
                        HAlign::Left => 0.0,
                        HAlign::Center => -w as f32 / 2.0,
                        HAlign::Right => -w as f32,
                    };
                    let dy = match valign {
                        VAlign::Top => 0.0,
                        VAlign::Middle => -h as f32 / 2.0,
                        VAlign::Bottom => -h as f32,
                    };
                    s.save();
                    s.translate(&gtk::graphene::Point::new(x * z, y * z));
                    if *rotation != 0.0 {
                        s.rotate(rotation.to_degrees());
                    }
                    s.translate(&gtk::graphene::Point::new(dx, dy));
                    s.append_layout(&layout, &color(c));
                    s.restore();
                }
            }
        }
    }
}

/// Aplica `x' = a·x + c·y + e`, `y' = b·x + d·y + f`. GSK no reconoce que una matriz es plana y no
/// la pintaría, así que va por partes. Falso si lo aplasta todo.
fn apply(s: &gtk::Snapshot, [a, b, c, d, e, f]: [f32; 6]) -> bool {
    let wide = a.hypot(b);
    let high = (a * d - b * c) / wide;
    if !(wide > 0.0 && high.is_finite() && high != 0.0 && e.is_finite() && f.is_finite()) {
        return false;
    }
    let lean = (a * c + b * d) / wide / high;
    let mut t = gsk::Transform::new().translate(&Point::new(e, f));
    if b != 0.0 || a < 0.0 {
        t = t.rotate(b.atan2(a).to_degrees());
    }
    if lean != 0.0 {
        t = t.skew(lean.atan().to_degrees(), 0.0);
    }
    s.transform(Some(&t.scale(wide, high)));
    true
}

/// El trazado de una figura, multiplicado por `z`.
fn outline(steps: &[Segment], z: f32) -> gsk::Path {
    let path = gsk::PathBuilder::new();
    for step in steps {
        match step {
            Segment::Move([x, y]) => path.move_to(x * z, y * z),
            Segment::Line([x, y]) => path.line_to(x * z, y * z),
            Segment::Cubic(a, b, c) => path.cubic_to(a[0] * z, a[1] * z, b[0] * z, b[1] * z, c[0] * z, c[1] * z),
            Segment::Close => path.close(),
        }
    }
    path.to_path()
}

/// La imagen en `w` por `h` puntos, como la reduce GTK.
fn reduce(texture: &gdk::Texture, w: i32, h: i32) -> Result<gdk::MemoryTexture, cairo::Error> {
    let (width, height) = (texture.width(), texture.height());
    // Los colores en el orden de cairo.
    let mut points = vec![0; width as usize * height as usize * 4];
    texture.download(&mut points, width as usize * 4);
    let whole = cairo::ImageSurface::create_for_data(points, cairo::Format::ARgb32, width, height, width * 4)?;
    let mut small = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h)?;
    {
        let cr = cairo::Context::new(&small)?;
        cr.scale(w as f64 / width as f64, h as f64 / height as f64);
        cr.set_source_surface(&whole, 0.0, 0.0)?;
        cr.source().set_filter(cairo::Filter::Good);
        cr.source().set_extend(cairo::Extend::Pad);
        cr.paint()?;
    }
    small.flush();
    let stride = small.stride() as usize;
    let format = if cfg!(target_endian = "little") { gdk::MemoryFormat::B8g8r8a8Premultiplied } else { gdk::MemoryFormat::A8r8g8b8Premultiplied };
    let bytes = glib::Bytes::from(&small.data().map_err(|_| cairo::Error::SurfaceTypeMismatch)?[..]);
    Ok(gdk::MemoryTexture::new(w, h, format, &bytes, stride))
}

/// Los puntos de una imagen, si deja ver algo de lo que tiene detrás.
fn transparent(texture: &gdk::Texture) -> Option<Pixels> {
    let size = [texture.width() as u32, texture.height() as u32];
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let row = size[0] as usize * 4;
    let points: Vec<u8> = bytes.chunks(stride).take(size[1] as usize).flat_map(|line| &line[..row]).copied().collect();
    points.chunks_exact(4).any(|p| p[3] < 250).then_some((points, size))
}

/// Una imagen recortada, girada, volteada o transparente, en el sitio `r` de su ancla.
fn paint_framed(s: &gtk::Snapshot, frame: &PictureFrame, r: &Rect, z: f32, draw: &dyn Fn(&Rect)) {
    let center = (r.x() + r.width() / 2.0, r.y() + r.height() / 2.0);
    s.save();
    s.translate(&Point::new(center.0, center.1));
    s.rotate(frame.rotation);
    s.scale(if frame.flip_h { -1.0 } else { 1.0 }, if frame.flip_v { -1.0 } else { 1.0 });
    s.translate(&Point::new(-r.width() / 2.0, -r.height() / 2.0));
    let [x, y, w, h] = frame.place.map(|v| v * z);
    let [left, top, right, bottom] = frame.shown;
    let (whole_w, whole_h) = (w / (right - left), h / (bottom - top));
    s.push_opacity(f64::from(frame.alpha));
    s.push_clip(&Rect::new(x, y, w, h));
    draw(&Rect::new(x - left * whole_w, y - top * whole_h, whole_w, whole_h));
    s.pop();
    s.pop();
    s.restore();
}

/// El motor de gráficos escribe los números de los ejes a la inglesa: aquí toman los separadores
/// de la región. Los nombres de categorías y series no se tocan.
fn localize(prims: &mut [Prim], data: &gridcraft_chart::ChartData, region: &stem::core::Region) {
    let (decimal, group) = (region.decimal, region.group);
    if decimal == '.' {
        return;
    }
    let names: Vec<&String> = data.categories.iter().chain(data.series.iter().map(|s| &s.name)).collect();
    for prim in prims {
        let Prim::Text { text, .. } = prim else { continue };
        // La ecuación de una línea de tendencia no lleva separador de miles, y su R², tampoco.
        if (text.starts_with("y = ") || text.starts_with("R² = ")) && !names.contains(&&*text) {
            *text = text.replace('.', &decimal.to_string());
        } else if text.contains(|c: char| c.is_ascii_digit()) && !text.contains(char::is_alphabetic) && !text.contains(['/', ':']) && !names.contains(&&*text) {
            *text = text.chars().map(|c| match c { '.' => decimal, ',' => group, c => c }).collect();
        }
    }
}

pub(super) trait Contains {
    fn expand_contains(&self, x: f64, y: f64) -> bool;
}
impl Contains for Rect {
    fn expand_contains(&self, x: f64, y: f64) -> bool {
        let (x, y) = (x as f32, y as f32);
        x >= self.x() - 3.0 && y >= self.y() - 3.0 && x <= self.x() + self.width() + 3.0 && y <= self.y() + self.height() + 3.0
    }
}
