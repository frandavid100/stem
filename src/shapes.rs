//! Las formas y los cuadros de texto de la hoja: lo que se puede cambiar en ellos y cómo insertarlos.
use crate::document::Document;
use gridcraft_model::{Color, Fill, HAlign, Shape, ShapeKind, ShapeTextAlign, ShapeTextAnchor, Style, Theme, Underline, VAlign};
use gridcraft_xlsx::{Figure, FigurePaint, Segment, ShapeEdit, ShapeFont, edit_shape, shape_is_line, shape_text};
use serde_json::{Value as Json, json};

/// Las que se pueden insertar, como en Leaf; el cuadro de texto va aparte.
pub const KINDS: [&str; 6] = ["arrow", "line", "rectangle", "roundedRectangle", "ellipse", "blockArrow"];

pub fn find(doc: &Document, id: u32) -> Option<&Shape> {
    doc.sheet().shapes.iter().find(|s| s.id == id)
}

/// Lo que se dibuja a mano, los iconos y los textos decorativos solo se mueven.
pub fn can_change(shape: &Shape) -> bool {
    !matches!(shape.kind, ShapeKind::Ink | ShapeKind::Icon | ShapeKind::WordArt | ShapeKind::Equation)
}

/// Una línea no tiene dentro donde escribir ni que rellenar.
pub fn has_inside(shape: &Shape) -> bool {
    can_change(shape) && !shape_is_line(shape)
}

/// El formato de una celda que se vería como el texto de la forma, para enseñarlo en la barra.
pub fn style(shape: &Shape) -> Style {
    let mut style = Style::default();
    let f = &shape.format;
    let written = shape_text(shape).or_else(|| {
        // Una forma vacía también tiene letra: la de lo que se escriba.
        let edit = ShapeEdit { text: Some("x".into()), ..Default::default() };
        shape_text(&edit_shape(shape, &Theme::default(), &edit)?)
    });
    let runs = || written.iter().flat_map(|t| &t.paragraphs).flat_map(|p| &p.runs);
    let first = runs().find(|r| !r.text.trim().is_empty()).or_else(|| runs().next());
    style.font.bold = first.map_or(f.bold, |r| r.bold);
    style.font.italic = first.map_or(f.italic, |r| r.italic);
    style.font.underline = if first.is_some_and(|r| r.underline) { Underline::Single } else { Underline::None };
    style.font.strike = first.is_some_and(|r| r.strike);
    style.font.size = first.map(|r| r.size).or(f.font_size).unwrap_or(11.0);
    style.font.color = first.and_then(|r| r.color).or(f.text_color).unwrap_or(Color::Auto);
    if let Some(name) = first.and_then(|r| if let ShapeFont::Named(name) = &r.font { Some(name) } else { None }).or(f.font.as_ref()) {
        style.font.name = name.clone();
    }
    if !f.no_fill && shape.fill != Color::Auto {
        style.fill = Fill::solid(shape.fill);
    }
    let boxed = shape.kind == ShapeKind::TextBox;
    let align = written.as_ref().and_then(|t| t.paragraphs.first()).map(|p| p.align).or(f.align);
    style.align.h = match align {
        Some(ShapeTextAlign::Left) => HAlign::Left,
        Some(ShapeTextAlign::Center) => HAlign::Center,
        Some(ShapeTextAlign::Right) => HAlign::Right,
        None if boxed => HAlign::Left,
        None => HAlign::Center,
    };
    style.align.v = match f.anchor {
        Some(ShapeTextAnchor::Top) => VAlign::Top,
        Some(ShapeTextAnchor::Middle) => VAlign::Center,
        Some(ShapeTextAnchor::Bottom) => VAlign::Bottom,
        None if boxed => VAlign::Top,
        None => VAlign::Center,
    };
    style
}

/// La orden que hace a la forma lo que `id` haría a las celdas. Nada si no es un cambio de formato
/// que tenga una forma.
pub fn same_for_shape(shape: &Shape, id: &str, params: &Json) -> Option<Json> {
    if !has_inside(shape) {
        return None;
    }
    let now = style(shape).font;
    let on = |is: bool| params["on"].as_bool().unwrap_or(!is);
    let mut change = match id {
        "home.bold" => json!({"bold": on(now.bold)}),
        "home.italic" => json!({"italic": on(now.italic)}),
        "home.underline" => json!({"underline": on(now.underline != Underline::None)}),
        "home.strikethrough" => json!({"strike": on(now.strike)}),
        "home.fontName" => json!({"font": params["name"]}),
        "home.fontSize" => json!({"size": params["size"]}),
        "home.fontColor" => json!({"color": params["color"]}),
        "home.fillColor" => json!({"fill": params["color"]}),
        "home.alignLeft" => json!({"align": "left"}),
        "home.alignCenter" => json!({"align": "center"}),
        "home.alignRight" => json!({"align": "right"}),
        "home.alignTop" => json!({"anchor": "top"}),
        "home.alignMiddle" => json!({"anchor": "middle"}),
        "home.alignBottom" => json!({"anchor": "bottom"}),
        _ => return None,
    };
    change["id"] = shape.id.into();
    Some(change)
}

/// Lo que se elige en las opciones de una forma. Medidas en píxeles de la hoja.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub fill: Option<[u8; 3]>,
    pub line: Option<[u8; 3]>,
    /// En puntos.
    pub thickness: f64,
    pub width: f64,
    pub height: f64,
    /// En grados, como las agujas del reloj.
    pub rotation: f64,
}

pub fn look(doc: &Document, shape: &Shape) -> Look {
    let theme = &doc.wb().theme;
    let f = &shape.format;
    Look {
        fill: shape.fill.resolve(theme).filter(|_| !f.no_fill),
        line: shape.line.resolve(theme).or(shape_is_line(shape).then_some([0; 3])).filter(|_| !f.no_line),
        thickness: f.stroke_width_pt().unwrap_or(0.75),
        width: shape.anchor.width.into(),
        height: shape.anchor.height.into(),
        rotation: shape.rotation.into(),
    }
}

fn hex(color: Option<[u8; 3]>) -> Json {
    color.map_or(json!("none"), |[r, g, b]| json!(format!("#{r:02X}{g:02X}{b:02X}")))
}

impl Document {
    /// Cambia solo lo que es distinto entre `old` y `new`, en un paso.
    pub fn set_shape_look(&mut self, id: u32, old: &Look, new: &Look) -> Result<(), String> {
        let (mut edit, mut place) = (json!({}), json!({}));
        if new.fill != old.fill {
            edit["fill"] = hex(new.fill);
        }
        if new.line != old.line {
            edit["line"] = hex(new.line);
        }
        if new.thickness != old.thickness {
            edit["lineWidth"] = new.thickness.into();
        }
        for (name, old, new) in [("width", old.width, new.width), ("height", old.height, new.height), ("rotation", old.rotation, new.rotation)] {
            if new != old {
                place[name] = new.into();
            }
        }
        self.change_shape(id, "Format Shape", edit, place)
    }

    /// Mueve una línea o le da la vuelta, o las dos cosas: al llevar un extremo al otro lado del otro.
    pub fn move_line(&mut self, id: u32, place: Json, (across, down): (bool, bool)) -> Result<(), String> {
        let flips = [("horizontal", across), ("vertical", down)].into_iter().filter(|(_, on)| *on).map(|(way, _)| ("shape.edit", json!({"id": id, "flip": way})));
        let steps = std::iter::once(("object.move", with_id(place, id))).chain(flips).collect();
        self.in_one_step("Move Object", steps).map(|_| ())
    }

    fn change_shape(&mut self, id: u32, label: &str, edit: Json, place: Json) -> Result<(), String> {
        let steps = [("shape.edit", edit), ("object.move", place)];
        let steps: Vec<_> = steps.into_iter().filter(|(_, p)| p.as_object().is_some_and(|p| !p.is_empty())).map(|(command, p)| (command, with_id(p, id))).collect();
        if steps.is_empty() { Ok(()) } else { self.in_one_step(label, steps).map(|_| ()) }
    }

    /// Inserta una forma de [`KINDS`] o un cuadro de texto (`textBox`) en la celda activa.
    pub fn insert_shape(&mut self, kind: &str) -> Result<u32, String> {
        let (size, look) = match kind {
            "line" | "arrow" => ((144, 0), json!({"line": {"theme": 1}, "lineWidth": 1.5})),
            "textBox" => ((192, 72), json!({"fill": {"theme": 0}, "line": "#808080", "lineWidth": 0.75, "size": 11, "align": "left", "anchor": "top"})),
            _ => ((144, 96), json!({"lineWidth": 1, "size": 11, "color": {"theme": 0}, "align": "center", "anchor": "middle"})),
        };
        let insert = json!({"kind": kind, "width": size.0, "height": size.1});
        let done = self.in_one_step(if kind == "textBox" { "Insert Text Box" } else { "Insert Shape" }, vec![("insert.shape", insert), ("shape.edit", look)])?;
        Ok(done["shape"].as_u64().unwrap_or_default() as u32)
    }
}

fn with_id(mut params: Json, id: u32) -> Json {
    params["id"] = id.into();
    params["kind"] = "shape".into();
    params
}

/// Los tramos de una figura que es solo líneas, en píxeles de la hoja desde su esquina.
pub fn strokes(shape: &Shape, figure: Option<&Figure>) -> Option<Vec<[[f32; 2]; 2]>> {
    let Some(figure) = figure else {
        let (w, h) = (shape.anchor.width, shape.anchor.height);
        return matches!(shape.kind, ShapeKind::Line | ShapeKind::Arrow).then(|| vec![[[0.0, 0.0], [w, h]]]);
    };
    if !figure.parts.iter().all(|p| matches!(p.paint, FigurePaint::None | FigurePaint::Line)) {
        return None;
    }
    let mut all = Vec::new();
    for part in figure.parts.iter().filter(|p| p.stroke) {
        let (mut first, mut last) = ([0.0; 2], [0.0; 2]);
        for step in &part.path {
            let to = match step {
                Segment::Move(p) => {
                    (first, last) = (*p, *p);
                    continue;
                }
                Segment::Line(p) => *p,
                // Los puntos que guían la curva la siguen de cerca.
                Segment::Cubic(a, b, c) => {
                    let at = |t: f32| -> [f32; 2] {
                        let u = 1.0 - t;
                        std::array::from_fn(|i| u * u * u * last[i] + 3.0 * u * u * t * a[i] + 3.0 * u * t * t * b[i] + t * t * t * c[i])
                    };
                    let points: Vec<[f32; 2]> = (0..8).map(|i| at(i as f32 / 8.0)).collect();
                    all.extend(points.windows(2).map(|w| [w[0], w[1]]));
                    all.push([points[7], *c]);
                    last = *c;
                    continue;
                }
                Segment::Close => first,
            };
            all.push([last, to]);
            last = to;
        }
    }
    Some(all)
}

/// Si es una línea recta sin girar, `true` cuando baja de izquierda a derecha.
pub fn slope(shape: &Shape, figure: Option<&Figure>) -> Option<bool> {
    if !matches!(shape.kind, ShapeKind::Line | ShapeKind::Arrow) || shape.rotation != 0.0 {
        return None;
    }
    let [[x0, y0], [x1, y1]] = *strokes(shape, figure)?.first()?;
    Some((x1 - x0) * (y1 - y0) >= 0.0)
}

pub fn distance([x, y]: [f32; 2], [[x0, y0], [x1, y1]]: [[f32; 2]; 2]) -> f32 {
    let (dx, dy) = (x1 - x0, y1 - y0);
    let long = dx * dx + dy * dy;
    let t = if long > 0.0 { (((x - x0) * dx + (y - y0) * dy) / long).clamp(0.0, 1.0) } else { 0.0 };
    (x - x0 - t * dx).hypot(y - y0 - t * dy)
}
