//! Lo que flota sobre la hoja: gráficos, imágenes y formas.
use super::paint::{Palette, TextKey, rgba};
use super::*;
use gridcraft_chart::{HAlign, Measure, Prim, VAlign};
use gridcraft_xlsx::{Figure, FigureGradientShape, FigurePaint, PictureFrame, Segment};
use gtk::graphene::Point;
use stem::model::{Anchor, Chart, Color, GroupPart, Image, ObjKind, Shape, ShapeKind, ShapeTextAlign, ShapeTextAnchor};

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct ChartKey {
    sheet: u64,
    id: u32,
    part: Option<usize>,
    size: (u32, u32),
    zoom: u32,
    dark: bool,
}

struct PangoMeasure<'a>(&'a Grid);
impl Measure for PangoMeasure<'_> {
    fn text_width(&self, text: &str, size: f32, bold: bool) -> f32 {
        let (_, r) = self.0.chart_layout(text, size, bold).pixel_extents();
        r.width() as f32
    }
}

pub(super) const HANDLE: f64 = 9.0;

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

impl Grid {
    fn chart_layout(&self, text: &str, size: f32, bold: bool) -> pango::Layout {
        self.layout(TextKey::plain(text.to_string(), (size * pango::SCALE as f32) as i32, bold))
    }

    /// El objeto que hay en un punto, el de más arriba primero.
    pub(super) fn object_at(&self, x: f64, y: f64) -> Option<(ObjRef, Rect)> {
        let g = self.geometry()?;
        if x < g.head.0 || y < g.head.1 {
            return None;
        }
        self.read(|d| {
            let sh = d.sheet();
            let mut all: Vec<(ObjRef, Anchor)> = Vec::new();
            all.extend(sh.images.iter().map(|o| (ObjRef::new(ObjKind::Image, o.id), o.anchor)));
            all.extend(sh.shapes.iter().filter_map(|o| Some((sh.object_ref(o.id)?, o.anchor))));
            all.extend(sh.charts.iter().map(|o| (ObjRef::new(ObjKind::Chart, o.id), o.anchor)));
            all.extend(sh.slicers.iter().map(|o| (ObjRef::new(ObjKind::Slicer, o.id), o.anchor)));
            all.into_iter().rev().map(|(o, a)| (o, anchor_rect(&g, &a))).find(|(_, r)| r.expand_contains(x, y))
        })
        .flatten()
    }

    pub(super) fn object_rect(&self, o: ObjRef) -> Option<Rect> {
        let g = self.geometry()?;
        self.read(|d| d.sheet().object_anchor(o)).flatten().map(|a| anchor_rect(&g, &a))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn paint_objects(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, wb: &Workbook, si: usize, sh: &Sheet, area: &Rect) {
        // Los grupos del archivo se ven, pero no se pueden seleccionar.
        for (i, part) in sh.kept_objects.iter().flat_map(|o| o.placed()).enumerate() {
            match part.as_ref() {
                GroupPart::Image(o) => self.paint_image(s, g, p, o, area),
                GroupPart::Shape(o) => self.paint_shape(s, g, p, wb, o, area),
                GroupPart::Chart(o) => self.paint_chart(s, g, p, wb, si, o, Some(i), area),
            }
        }
        sh.images.iter().for_each(|o| self.paint_image(s, g, p, o, area));
        sh.shapes.iter().for_each(|o| self.paint_shape(s, g, p, wb, o, area));
        sh.charts.iter().for_each(|o| self.paint_chart(s, g, p, wb, si, o, None, area));
        for slicer in &sh.slicers {
            self.placeholder(s, p, &anchor_rect(g, &slicer.anchor), &slicer.caption);
        }
        for control in &sh.controls {
            self.placeholder(s, p, &anchor_rect(g, &control.anchor), if control.text.is_empty() { &control.name } else { &control.text });
        }
        if let Some(object) = self.imp().object.get()
            && let Some(anchor) = sh.object_anchor(object)
        {
            let r = self.dragged_object().unwrap_or_else(|| anchor_rect(g, &anchor));
            s.append_border(&gsk::RoundedRect::from_rect(r, 0.0), &[1.5; 4], &[p.accent; 4]);
            for (_, h) in handles(&r) {
                let round = gsk::RoundedRect::from_rect(h, HANDLE as f32 / 2.0);
                s.push_rounded_clip(&round);
                s.append_color(&p.paper, &h);
                s.pop();
                s.append_border(&round, &[2.0; 4], &[p.accent; 4]);
            }
        }
    }

    fn paint_image(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, image: &Image, area: &Rect) {
        let r = anchor_rect(g, &image.anchor);
        let frame = gridcraft_xlsx::picture_frame(image);
        if !visible(&r, area) && frame.is_none_or(|f| f.rotation == 0.0) {
            return;
        }
        let key = Arc::as_ptr(&image.data) as usize;
        let texture = self
            .imp()
            .textures
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| gdk::Texture::from_bytes(&glib::Bytes::from(image.data.as_slice())).ok())
            .clone();
        match texture {
            Some(t) if let Some(frame) = &frame => paint_framed(s, &t, frame, &r, g.z as f32),
            Some(t) => s.append_scaled_texture(&t, gsk::ScalingFilter::Trilinear, &r),
            None => self.placeholder(s, p, &r, &image.alt),
        }
    }

    /// `part` es el lugar de un gráfico que está en un grupo: ahí los números se pueden repetir.
    #[allow(clippy::too_many_arguments)]
    fn paint_chart(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, wb: &Workbook, si: usize, chart: &Chart, part: Option<usize>, area: &Rect) {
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
            let data = gridcraft_chart::resolve(wb, si, chart);
            let mut prims = gridcraft_chart::render(chart, &data, chart.anchor.width, chart.anchor.height, &PangoMeasure(self));
            localize(&mut prims, &data, wb.region);
            let inner = gtk::Snapshot::new();
            self.paint_prims(&inner, p, &prims, g.z as f32);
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

    fn paint_shape(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, wb: &Workbook, shape: &Shape, area: &Rect) {
        let r = anchor_rect(g, &shape.anchor);
        if !visible(&r, area) && shape.rotation == 0.0 {
            return;
        }
        let f = &shape.format;
        let color = |c: &Color| c.resolve(&wb.theme).map(|c| p.color(c));
        let (w, h) = (r.width(), r.height());
        s.save();
        s.translate(&gtk::graphene::Point::new(r.x() + w / 2.0, r.y() + h / 2.0));
        s.rotate(shape.rotation);
        s.translate(&gtk::graphene::Point::new(-w / 2.0, -h / 2.0));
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
        if !matches!(shape.kind, ShapeKind::Ink | ShapeKind::Icon) && !shape.text.is_empty() {
            let boxed = shape.kind == ShapeKind::TextBox;
            let size = f.font_size.unwrap_or(if shape.kind == ShapeKind::WordArt { 36.0 } else { 11.0 }) * 4.0 / 3.0 * g.z as f32;
            let pad = 6.0 * g.z as f32;
            let [left, top, w, h] = figure.as_ref().map_or([0.0, 0.0, w, h], |f| f.text.map(|v| v * g.z as f32));
            let mut key = TextKey::plain(shape.text.clone(), (size * pango::SCALE as f32) as i32, f.bold);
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
            let layout = self.layout(key);
            let height = layout.pixel_size().1 as f32;
            let y = match f.anchor {
                Some(ShapeTextAnchor::Top) => pad * 0.6,
                Some(ShapeTextAnchor::Bottom) => h - height - pad * 0.6,
                Some(ShapeTextAnchor::Middle) => (h - height) / 2.0,
                None if boxed => pad * 0.6,
                None => (h - height) / 2.0,
            };
            s.push_clip(&local);
            s.save();
            s.translate(&gtk::graphene::Point::new(left + pad, top + y.max(0.0)));
            s.append_layout(&layout, &f.text_color.as_ref().and_then(color).unwrap_or(p.ink));
            s.restore();
            s.pop();
        }
        s.restore();
    }

    /// Una forma como la dibuja su archivo, sin el texto. Ya está puesta en su sitio y girada.
    #[allow(clippy::too_many_arguments)]
    fn paint_figure(&self, s: &gtk::Snapshot, z: f32, p: &Palette, wb: &Workbook, shape: &Shape, figure: &Figure, width: f32) {
        let color = |c: [u8; 3], alpha: f32| p.color(c).with_alpha(alpha.clamp(0.0, 1.0));
        let at = |[x, y]: [f32; 2]| Point::new(x * z, y * z);
        let line_like = figure.parts.iter().all(|part| matches!(part.paint, FigurePaint::None | FigurePaint::Line));
        let line = shape.line.resolve(&wb.theme).map(|c| color(c, figure.line_alpha)).or(line_like.then_some(p.ink)).filter(|_| !shape.format.no_line && width > 0.0);
        let fill = shape.fill.resolve(&wb.theme).filter(|_| !shape.format.no_fill);
        let stroke = gsk::Stroke::new(width);
        let dash: Vec<f32> = figure.dash.iter().map(|v| v * z).collect();
        // Con trazos de menos de un píxel no se vería más que una línea seguida, y tardaría mucho.
        if dash.iter().sum::<f32>() > 1.0 && dash.iter().all(|v| *v >= 0.0) {
            stroke.set_dash(&dash);
        }
        for part in &figure.parts {
            let path = gsk::PathBuilder::new();
            for step in &part.path {
                match step {
                    Segment::Move([x, y]) => path.move_to(x * z, y * z),
                    Segment::Line([x, y]) => path.line_to(x * z, y * z),
                    Segment::Cubic(a, b, c) => path.cubic_to(a[0] * z, a[1] * z, b[0] * z, b[1] * z, c[0] * z, c[1] * z),
                    Segment::Close => path.close(),
                }
            }
            let path = path.to_path();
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
    pub(super) fn paint_prims(&self, s: &gtk::Snapshot, p: &Palette, prims: &[Prim], z: f32) {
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
                    s.append_stroke(&polyline(pts, false), &stroke, &color(c));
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
                    let layout = self.chart_layout(text, size * z, *bold);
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

/// Una imagen recortada, girada, volteada o transparente, en el sitio `r` de su ancla.
fn paint_framed(s: &gtk::Snapshot, texture: &gdk::Texture, frame: &PictureFrame, r: &Rect, z: f32) {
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
    s.append_scaled_texture(texture, gsk::ScalingFilter::Trilinear, &Rect::new(x - left * whole_w, y - top * whole_h, whole_w, whole_h));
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
        if text.contains(|c: char| c.is_ascii_digit()) && !text.contains(char::is_alphabetic) && !text.contains(['/', ':']) && !names.contains(&&*text) {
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
