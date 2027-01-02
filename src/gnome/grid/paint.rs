//! Pintado de la hoja: rejilla, celdas, bordes, selección y cabeceras.
use super::*;
use stem::{
    core::{Value, addr::col_to_letters},
    engine::{calc, cf, display},
    glide::Edges,
    look::{self, Look, Rgb},
    model::{BorderLine, BorderStyle, Color, Font, GradientPath, HAlign, RichText, Underline, VAlign, VertAlign},
    spelling::Checked,
};

thread_local! {
    /// Si un número que no cabe se ve como «####», o cortado.
    pub static HASHES: Cell<bool> = const { Cell::new(true) };
}

/// Todo lo que distingue un texto ya compuesto de otro.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct TextKey {
    text: String,
    font: String,
    size: i32,
    bold: bool,
    italic: bool,
    underline: u8,
    strike: bool,
    /// Ancho en unidades de Pango, o -1 en una sola línea.
    wrap: i32,
    align: u8,
    para: Para,
    /// Los tramos con formato propio. Si hay alguno, cubren todo el texto.
    spans: Vec<Span>,
}

/// Cómo se reparten las líneas de un párrafo. Lo que vale 0 queda como en un texto normal.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(super) struct Para {
    /// Lo que entra la primera línea, o el resto si es negativo, en unidades de Pango.
    pub indent: i32,
    /// La altura de cada línea, en milésimas de la normal.
    pub height: i32,
    /// Hueco añadido entre líneas, en unidades de Pango.
    pub spread: i32,
}

/// Un trozo de texto dentro de una celda, hasta el byte `end`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Span {
    pub end: u32,
    pub font: String,
    pub size: i32,
    pub bold: bool,
    pub italic: bool,
    pub underline: u8,
    pub strike: bool,
    pub vert: VertAlign,
    pub color: Option<Rgb>,
}

impl TextKey {
    /// Texto que no es de una celda: gráficos, formas y avisos.
    pub fn plain(text: String, size: i32, bold: bool) -> TextKey {
        TextKey { text, font: PLAIN.into(), size, bold, italic: false, underline: 0, strike: false, wrap: -1, align: 0, para: Para::default(), spans: Vec::new() }
    }
    pub fn family(&mut self, font: &str, italic: bool) {
        self.font = font.into();
        self.italic = italic;
    }
    /// Un párrafo de una forma, con sus tramos.
    pub fn paragraph(text: String, font: &str, size: i32, spans: Vec<Span>, para: Para) -> TextKey {
        TextKey { font: font.into(), para, spans, ..TextKey::plain(text, size, false) }
    }
    pub fn wrapped(&mut self, width: i32, align: u8) {
        (self.wrap, self.align) = (width, align);
    }
}

const PLAIN: &str = if cfg!(windows) {
    "Segoe UI"
} else if cfg!(target_os = "macos") {
    "Helvetica Neue"
} else {
    "Adwaita Sans, Cantarell, sans-serif"
};

pub(super) struct Palette {
    pub dark: bool,
    pub accent: gdk::RGBA,
    pub paper: gdk::RGBA,
    pub ink: gdk::RGBA,
    line: gdk::RGBA,
    head: gdk::RGBA,
    pub head_text: gdk::RGBA,
    head_line: gdk::RGBA,
}

pub(super) fn rgba(c: Rgb, alpha: f32) -> gdk::RGBA {
    gdk::RGBA::new(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, alpha)
}

impl Palette {
    pub fn color(&self, c: Rgb) -> gdk::RGBA {
        rgba(if self.dark { look::darken(c) } else { c }, 1.0)
    }
}

fn underline(line: Underline) -> u8 {
    match line {
        Underline::None => 0,
        Underline::Double | Underline::DoubleAccounting => 2,
        _ => 1,
    }
}

/// Los formatos de un trozo del texto, contados desde su principio.
fn spans_from(spans: &[Span], from: usize, to: usize) -> Vec<Span> {
    let (from, to) = (from as u32, to as u32);
    let inside = spans.iter().filter(|s| s.end > from).map(|s| Span { end: s.end.min(to) - from, ..s.clone() });
    let mut list: Vec<Span> = inside.collect();
    list.dedup_by_key(|s| s.end);
    list
}

fn span_attributes(spans: &[Span]) -> pango::AttrList {
    let attrs = pango::AttrList::new();
    let mut start = 0;
    for s in spans {
        let add = |mut a: pango::Attribute| {
            a.set_start_index(start);
            a.set_end_index(s.end);
            attrs.insert(a);
        };
        // Los índices van con un tamaño y una altura parecidos a los de Excel.
        let (size, rise) = match s.vert {
            VertAlign::Baseline => (s.size, 0),
            VertAlign::Superscript => (s.size * 2 / 3, s.size / 3),
            VertAlign::Subscript => (s.size * 2 / 3, -s.size / 7),
        };
        add(pango::AttrString::new_family(&family(&s.font)).into());
        add(pango::AttrSize::new_size_absolute(size).into());
        add(pango::AttrInt::new_rise(rise).into());
        add(pango::AttrInt::new_weight(if s.bold { pango::Weight::Bold } else { pango::Weight::Normal }).into());
        add(pango::AttrInt::new_style(if s.italic { pango::Style::Italic } else { pango::Style::Normal }).into());
        add(pango::AttrInt::new_underline([pango::Underline::None, pango::Underline::Single, pango::Underline::Double][s.underline as usize]).into());
        add(pango::AttrInt::new_strikethrough(s.strike).into());
        if let Some(c) = s.color {
            let [r, g, b] = c.map(|v| v as u16 * 257);
            add(pango::AttrColor::new_foreground(r, g, b).into());
        }
        start = s.end;
    }
    attrs
}

/// Celdas a cada lado que pueden asomar su texto en la zona visible.
const OVERFLOW: u32 = 20;
const MAX_SHOWN: usize = 4000;
const PAD: f64 = 2.5;

/// Colores de los rangos de una fórmula que se está escribiendo.
pub(super) const REFERENCE_COLORS: [Rgb; 6] =
    [[0x1c, 0x71, 0xd8], [0xc6, 0x46, 0x00], [0x81, 0x3d, 0x9c], [0x26, 0xa2, 0x69], [0xc0, 0x1c, 0x28], [0x98, 0x6a, 0x44]];

struct Painted {
    cell: CellRef,
    area: Rect,
    look: Look,
}

/// Lo que comparten todas las piezas de una zona.
struct Pane<'a> {
    s: &'a gtk::Snapshot,
    g: &'a Geometry,
    p: &'a Palette,
    wb: &'a Workbook,
    si: usize,
    sh: &'a Sheet,
    rows: (u32, u32),
    cols: (u32, u32),
}

impl Pane<'_> {
    fn range(&self) -> RangeRef {
        RangeRef::new(CellRef::new(self.rows.0, self.cols.0), CellRef::new(self.rows.1, self.cols.1))
    }
    fn shown_rows(&self) -> impl Iterator<Item = u32> + '_ {
        self.g.lines.rows.visible(self.rows.0, self.rows.1)
    }
    fn shown_cols(&self) -> impl Iterator<Item = u32> + '_ {
        self.g.lines.cols.visible(self.cols.0, self.cols.1)
    }
}

impl Grid {
    pub(super) fn palette(&self) -> Palette {
        let dark = adw::StyleManager::default().is_dark();
        let white = |v: f32, a: f32| gdk::RGBA::new(v, v, v, a);
        let paper = if dark { look::darken([255; 3]) } else { [255; 3] };
        let ink = if dark { look::darken([0; 3]) } else { [0; 3] };
        Palette {
            dark,
            accent: self.color(),
            paper: rgba(paper, 1.0),
            ink: rgba(ink, 1.0),
            line: if dark { white(1.0, 0.10) } else { white(0.0, 0.12) },
            head: if dark { white(0.19, 1.0) } else { white(0.965, 1.0) },
            head_text: if dark { white(1.0, 0.75) } else { white(0.0, 0.65) },
            head_line: if dark { white(1.0, 0.14) } else { white(0.0, 0.14) },
        }
    }

    pub(super) fn layout(&self, key: TextKey) -> pango::Layout {
        let mut cache = self.imp().layouts.borrow_mut();
        if let Some(layout) = cache.get(&key) {
            return layout.clone();
        }
        if cache.len() > 6000 {
            cache.clear();
        }
        let layout = self.create_pango_layout(Some(&key.text));
        let mut font = pango::FontDescription::new();
        font.set_family(&family(&key.font));
        font.set_absolute_size(key.size as f64);
        if key.bold {
            font.set_weight(pango::Weight::Bold);
        }
        if key.italic {
            font.set_style(pango::Style::Italic);
        }
        layout.set_font_description(Some(&font));
        if !key.spans.is_empty() {
            layout.set_attributes(Some(&span_attributes(&key.spans)));
        } else if key.underline > 0 || key.strike {
            let attrs = pango::AttrList::new();
            if key.underline > 0 {
                attrs.insert(pango::AttrInt::new_underline(if key.underline == 2 { pango::Underline::Double } else { pango::Underline::Single }));
            }
            if key.strike {
                attrs.insert(pango::AttrInt::new_strikethrough(true));
            }
            layout.set_attributes(Some(&attrs));
        }
        if key.wrap >= 0 {
            layout.set_width(key.wrap);
            // Una palabra partida no lleva guion: parecería que está escrito en la celda.
            let attrs = layout.attributes().unwrap_or_default();
            attrs.insert(pango::AttrInt::new_insert_hyphens(false));
            layout.set_attributes(Some(&attrs));
            // Una palabra que no cabe por un par de píxeles ocupa el margen antes que partirse: la letra
            // de aquí no mide exactamente lo mismo que la del programa que ajustó la columna.
            layout.set_wrap(pango::WrapMode::Word);
            let wide = layout.size().0;
            if wide > key.wrap && wide <= key.wrap + key.size / 8 {
                layout.set_width(wide);
            } else {
                layout.set_wrap(pango::WrapMode::WordChar);
            }
        }
        layout.set_alignment(match key.align {
            1 => pango::Alignment::Center,
            2 => pango::Alignment::Right,
            _ => pango::Alignment::Left,
        });
        // 3 es justificado; 4, distribuido, que justifica también la última línea.
        if key.align >= 3 {
            layout.set_justify(true);
            layout.set_justify_last_line(key.align == 4);
        }
        layout.set_indent(key.para.indent);
        layout.set_spacing(key.para.spread);
        if key.para.height > 0 {
            layout.set_line_spacing(key.para.height as f32 / 1000.0);
        }
        cache.insert(key, layout.clone());
        layout
    }

    /// Una tira de espacios que no cabe pasa a la línea siguiente por donde se acaba el sitio, como en
    /// Excel: hay quien coloca así el texto. Pango no la parte, y se llevaría la palabra de delante y
    /// escribiría la de detrás fuera de la celda. Un salto ocupa lo mismo que el espacio al que
    /// sustituye, así que los formatos siguen en su sitio.
    fn break_spaces(&self, key: &mut TextKey) {
        const RUN: &str = "    ";
        if key.wrap < 0 || !key.text.contains(RUN) {
            return;
        }
        let mut from = 0;
        while let Some(start) = key.text[from..].find(RUN).map(|i| from + i) {
            let end = key.text[start..].find(|c| c != ' ').map_or(key.text.len(), |i| start + i);
            from = end;
            // Lo que ocupa la última línea hasta los espacios, y con ellos.
            let line = key.text[..start].rfind('\n').map_or(0, |i| i + 1);
            let before = self.layout(TextKey { align: 0, spans: spans_from(&key.spans, line, start), text: key.text[line..start].to_string(), ..key.clone() });
            let used = before.index_to_pos((start - line) as i32).x().max(0);
            let one = self.layout(TextKey { align: 0, wrap: -1, spans: spans_from(&key.spans, start, start + 1), text: " ".into(), ..key.clone() }).size().0.max(1);
            let fit = ((key.wrap - used) / one).max(0) as usize;
            if fit < end - start {
                key.text.replace_range(start + fit..start + fit + 1, "\n");
                from = start + fit + 1;
            }
        }
    }

    fn text_key(text: String, st: &stem::model::Style, z: f64) -> TextKey {
        TextKey {
            text,
            font: st.font.name.clone(),
            size: (st.font.size as f64 * 96.0 / 72.0 * z * pango::SCALE as f64) as i32,
            bold: st.font.bold,
            italic: st.font.italic,
            underline: underline(st.font.underline),
            strike: st.font.strike,
            wrap: -1,
            align: 0,
            para: Para::default(),
            spans: Vec::new(),
        }
    }

    /// Los tramos de un texto con varios formatos. `write` dice cómo queda cada trozo en pantalla.
    fn spans(rich: &RichText, look: &Look, wb: &Workbook, p: &Palette, z: f64, write: impl Fn(&str) -> String) -> Vec<Span> {
        let own = &look.style.font;
        // Un formato condicional se impone al de cada tramo, como en Excel.
        let over = look.cf.as_ref().and_then(|l| l.style.as_ref()).map(|s| &s.font);
        let mut end = 0;
        let span = |(text, run): (&str, &stem::model::TextRun)| {
            let f: &Font = run.font.as_ref().unwrap_or(own);
            end += in_font(&f.name, write(text)).len() as u32;
            let color = if over.is_some_and(|o| o.color != Color::Auto) { None } else { f.color.resolve(&wb.theme) };
            Span {
                end,
                font: f.name.clone(),
                size: (f.size as f64 * 96.0 / 72.0 * z * pango::SCALE as f64) as i32,
                bold: f.bold || over.is_some_and(|o| o.bold),
                italic: f.italic || over.is_some_and(|o| o.italic),
                underline: underline(f.underline).max(over.map_or(0, |o| underline(o.underline))),
                strike: f.strike || over.is_some_and(|o| o.strike),
                vert: f.vert,
                color: color.map(|c| if p.dark { look::darken(c) } else { c }),
            }
        };
        rich.spans().into_iter().map(span).collect()
    }

    fn heading(&self, text: String, bold: bool) -> pango::Layout {
        self.layout(TextKey::plain(text, 12 * pango::SCALE, bold))
    }

    pub(super) fn paint(&self, s: &gtk::Snapshot) {
        self.imp().underlined.borrow_mut().clear();
        let p = self.palette();
        let (w, h) = (self.width() as f64, self.height() as f64);
        s.append_color(&p.paper, &rect(0.0, 0.0, w, h));
        let Some(doc) = self.doc() else { return };
        let doc = doc.borrow();
        let g = self.geometry_of(&doc);
        let (wb, si, sh) = (doc.wb(), doc.sheet_index(), doc.sheet());
        let offset = self.glide(&g, &doc);
        for (area, rows, cols) in g.panes() {
            s.push_clip(&area);
            let pane = Pane { s, g: &g, p: &p, wb, si, sh, rows, cols };
            self.paint_pane(&pane);
            self.paint_objects(s, &g, &p, wb, si, sh, &area);
            self.paint_selection(&pane, &doc, offset);
            s.pop();
        }
        let (fw, fh) = g.frozen_size();
        // Una línea más marcada donde acaban los paneles inmovilizados.
        let edge = gdk::RGBA::new(p.ink.red(), p.ink.green(), p.ink.blue(), 0.35);
        if g.frozen.1 > 0 {
            s.append_color(&edge, &rect(g.head.0 + fw - 1.0, g.head.1, 1.0, h));
        }
        if g.frozen.0 > 0 {
            s.append_color(&edge, &rect(g.head.0, g.head.1 + fh - 1.0, w, 1.0));
        }
        if g.head != (0.0, 0.0) {
            self.paint_headings(s, &g, &p, &doc);
            self.paint_outline(s, &g, &p);
        }
    }

    /// La esquina superior izquierda de una hoja, en pequeño, para el panel lateral.
    pub fn thumbnail(&self, index: usize, width: f64, height: f64) -> Option<gdk::Paintable> {
        let doc = self.doc()?;
        let doc = doc.try_borrow().ok()?;
        let (wb, sh) = (doc.wb(), doc.wb().sheet(index)?);
        let lines = Rc::new(Lines::new(wb, index, sh));
        // Una tabla estrecha se ve más grande; una ancha enseña solo su comienzo.
        let used = sh.used_range().map_or(0.0, |r| lines.cols.start(r.end.col + 1));
        let z = (width / used.max(1.0)).clamp(0.28, 0.45);
        let g = Geometry { lines, z, head: (0.0, 0.0), gutter: (0.0, 0.0), scroll: (0.0, 0.0), frozen: (0, 0), size: (width, height) };
        let s = gtk::Snapshot::new();
        let p = self.palette();
        s.append_color(&p.paper, &rect(0.0, 0.0, width, height));
        let imp = self.imp();
        // La hoja pequeña no enseña la selección y calcula aparte su formato condicional.
        let object = imp.object.take();
        let cf = imp.cf.take();
        for (area, rows, cols) in g.panes() {
            s.push_clip(&area);
            self.paint_pane(&Pane { s: &s, g: &g, p: &p, wb, si: index, sh, rows, cols });
            self.paint_objects(&s, &g, &p, wb, index, sh, &area);
            s.pop();
        }
        imp.cf.replace(cf);
        imp.object.set(object);
        s.to_paintable(Some(&gtk::graphene::Size::new(width as f32, height as f32)))
    }

    fn paint_pane(&self, pane: &Pane) {
        let (g, sh, s) = (pane.g, pane.sh, pane.s);
        let range = pane.range();
        let near = RangeRef::new(
            CellRef::new(range.start.row, range.start.col.saturating_sub(OVERFLOW)),
            CellRef::new(range.end.row, (range.end.col + OVERFLOW).min(MAX_COLS - 1)),
        );
        let merges: Vec<RangeRef> = sh.merges.iter().filter(|m| m.intersects(&near)).copied().collect();
        if sh.show_gridlines {
            let (x0, x1) = (g.x(range.start.col), g.x_end(range.end.col));
            let (y0, y1) = (g.y(range.start.row), g.y_end(range.end.row));
            for col in pane.shown_cols() {
                s.append_color(&pane.p.line, &rect(g.x_end(col) - 1.0, y0, 1.0, y1 - y0));
            }
            for row in pane.shown_rows() {
                s.append_color(&pane.p.line, &rect(x0, g.y_end(row) - 1.0, x1 - x0, 1.0));
            }
        }
        let mut cf = self.imp().cf.borrow_mut();
        // Fondos. Una celda combinada se pinta una vez, en su primera celda visible.
        let mut cells = Vec::new();
        let cols: Vec<u32> = pane.shown_cols().collect();
        for row in pane.shown_rows() {
            for &col in &cols {
                let c = CellRef::new(row, col);
                let merge = merges.iter().find(|m| m.contains(c));
                let (area, cell) = match merge {
                    Some(m) => {
                        let first_col = cols.iter().find(|c| **c >= m.start.col).copied();
                        let first_row = g.lines.rows.visible(m.start.row.max(range.start.row), range.end.row).next();
                        if first_col != Some(col) || first_row != Some(row) {
                            continue;
                        }
                        (g.rect(*m), m.start)
                    }
                    None => (g.rect(RangeRef::cell(c)), c),
                };
                let look = look::look(pane.wb, pane.si, sh, cell, &mut cf);
                if let Some(fill) = look.fill {
                    // Tapa también las líneas de la izquierda y de arriba, que son de sus vecinas.
                    let r = rect(area.x() as f64 - 1.0, area.y() as f64 - 1.0, area.width() as f64 + 1.0, area.height() as f64 + 1.0);
                    if look.textured {
                        let origin = (area.x() as f64 - g.lines.cols.start(cell.col) * g.z, area.y() as f64 - g.lines.rows.start(cell.row) * g.z);
                        paint_texture(pane, &look.style.fill, &r, origin);
                    } else {
                        s.append_color(&pane.p.color(fill), &r);
                    }
                } else if merge.is_some() {
                    let r = rect(area.x() as f64, area.y() as f64, area.width() as f64 - 1.0, area.height() as f64 - 1.0);
                    s.append_color(&pane.p.paper, &r);
                }
                cells.push(Painted { cell, area, look });
            }
        }
        // Textos que empiezan fuera y asoman aquí.
        let empty = |c: CellRef| sh.value_ref(c).is_none_or(Value::is_empty) && !merges.iter().any(|m| m.contains(c));
        let mut outside = Vec::new();
        for row in pane.shown_rows() {
            // Un texto cruza la línea de los paneles inmovilizados solo si no se ha desplazado la hoja.
            let same_side = |c: &u32| g.scroll.0 == 0.0 || (*c < g.frozen.1) == (range.start.col < g.frozen.1);
            let left = (range.start.col.saturating_sub(OVERFLOW)..range.start.col).rev().filter(same_side).find(|c| !empty(CellRef::new(row, *c)));
            let right = (range.end.col + 1..=(range.end.col + OVERFLOW).min(MAX_COLS - 1)).filter(same_side).find(|c| !empty(CellRef::new(row, *c)));
            for col in [left, right].into_iter().flatten() {
                let cell = CellRef::new(row, col);
                if sh.col_width(col) > 0.0 && sh.merge_at(cell).is_none() {
                    outside.push(Painted { cell, area: g.rect(RangeRef::cell(cell)), look: look::look(pane.wb, pane.si, sh, cell, &mut cf) });
                }
            }
        }
        for c in cells.iter().chain(&outside) {
            self.paint_cell(pane, c, &empty);
        }
        for c in &cells {
            self.paint_edges(pane, c, &merges, &mut cf);
        }
        drop(cf);
        for spark in sh.sparklines.iter().filter(|k| range.contains(k.cell)) {
            let values: Vec<Option<f64>> = match calc::evaluate(pane.wb, pane.si, spark.cell, &spark.source) {
                Value::Array(a) => a.data.iter().map(Value::as_f64).collect(),
                v => vec![v.as_f64()],
            };
            let c = spark.color.resolve(&pane.wb.theme).unwrap_or([0x1c, 0x71, 0xd8]);
            let r = g.rect(RangeRef::cell(spark.cell));
            let (w, h) = ((r.width() - 6.0).max(1.0), (r.height() - 6.0).max(1.0));
            let prims = gridcraft_chart::render_sparkline(spark.kind, &values, [c[0], c[1], c[2], 255], spark.markers, w, h);
            s.save();
            s.translate(&gtk::graphene::Point::new(r.x() + 3.0, r.y() + 3.0));
            self.paint_prims(s, pane.p, &prims, 1.0, None);
            s.restore();
        }
        for (cell, active) in filter_buttons(sh) {
            if range.contains(cell) {
                self.paint_filter_button(pane, cell, active);
            }
        }
    }

    fn paint_cell(&self, pane: &Pane, c: &Painted, empty: &dyn Fn(CellRef) -> bool) {
        let (g, sh, s, z) = (pane.g, pane.sh, pane.s, pane.g.z);
        let st = &c.look.style;
        let v = sh.value(c.cell);
        let (x0, y0) = (c.area.x() as f64, c.area.y() as f64);
        let (w, h) = (c.area.width() as f64, c.area.height() as f64);
        let mut left = x0;
        if let Some(l) = &c.look.cf {
            if let Some(bar) = &l.data_bar {
// Lisa y suave, sin el degradado, el borde ni el eje que pueda traer el archivo.
                let room = (w - 5.0).max(0.0);
                let long = room * (bar.end - bar.start).max(0.0) as f64;
                let color = pane.p.color(bar.color);
                s.append_color(&gdk::RGBA::new(color.red(), color.green(), color.blue(), 0.55), &rect(x0 + 2.0 + room * bar.start as f64, y0 + 2.0, long, h - 5.0));
            }
            if let Some((set, index)) = &l.icon {
                // Puntos de color y no los dibujos de Excel: David los prefiere, por limpios.
                let steps = cf::icon_count(set).max(2) as f32 - 1.0;
                let t = *index as f32 / steps;
                let icon = if t < 0.34 { [0xc0, 0x1c, 0x28] } else if t < 0.67 { [0xe5, 0xa5, 0x0a] } else { [0x2e, 0xc2, 0x7e] };
                let size = 10.0 * z;
                let r = gsk::RoundedRect::from_rect(rect(x0 + 3.0, y0 + (h - size) / 2.0, size, size), size as f32 / 2.0);
                s.push_rounded_clip(&r);
                s.append_color(&rgba(icon, 1.0), r.bounds());
                s.pop();
                left += 15.0 * z;
            }
            if l.hide_value {
                return;
            }
        }
        if v.is_empty() && !(sh.show_formulas && sh.cell(c.cell).is_some_and(|x| x.formula.is_some())) {
            return;
        }
        let right = x0 + w - 1.0 - sh.filter_button_space(c.cell) as f64 * z;
        let room = right - left - 2.0 * PAD * z;
        // Excel redondea a píxeles el ancho de las cifras, y con él el de las columnas: lo que cabe
        // con ese redondeo se escribe entero, aunque aquí haya que estrechar un poco la letra.
        let slack = stem::model::digit_slack(&st.font) as f64;
        let digit = self.layout(Self::text_key("0".repeat(10), st, z)).pixel_size().0.max(1) as f64 / 10.0;
        let digit = if digit <= stem::model::digit_width(&st.font) as f64 * z * slack * 1.02 { digit / slack } else { digit };
        let mut shown = look::shown(pane.wb, sh, c.cell, &v, st, room, digit);
        let hashes = HASHES.get() || st.align.rotation != 0;
        if !hashes && st.num_fmt.as_str() == "General" && shown.text.starts_with('#') && let Value::Number(n) = v {
            shown.text = stem::engine::numfmt::format_general_fit_in(n, 11, pane.wb.region).unwrap_or(shown.text);
        }
        // Nadie lee más de esto en una celda, y componer un texto enorme bloquea la ventana.
        if let Some((end, _)) = shown.text.char_indices().nth(MAX_SHOWN) {
            shown.text.truncate(end);
        }
        if shown.text.is_empty() {
            return;
        }
        let rich = sh.cell(c.cell).and_then(|x| x.rich_text()).filter(|r| r.text.starts_with(&shown.text));
        let spans = |write: &dyn Fn(&str) -> String| rich.map_or_else(Vec::new, |r| Self::spans(r, &c.look, pane.wb, pane.p, z, write));
        // Las letras de Wingdings y parecidas, como lo que dibujan.
        let shown_len = shown.text.len();
        let drawn = |write: &dyn Fn(&str) -> String, text: String| match rich {
            Some(r) if r.text.len() == shown_len => r.spans().into_iter().map(|(text, run)| in_font(&run.font.as_ref().unwrap_or(&st.font).name, write(text))).collect(),
            _ => in_font(&st.font.name, text),
        };
        let color = shown.color.or(c.look.color).map_or(pane.p.ink, |c| pane.p.color(c));
        let align = look::halign(st, &v, shown.numeric);
        let indent = st.align.indent as f64 * 9.0 * z;
        let vertical = |height: f64| match st.align.v {
            VAlign::Top | VAlign::Justify => y0 + z,
            VAlign::Center | VAlign::Distributed => y0 + (h - height) / 2.0,
            VAlign::Bottom => y0 + h - height - 0.5 * z,
        };
        let turn = st.align.rotation;
        if turn == 0 && st.align.wraps() && display::cell_can_wrap(pane.wb, sh, c.cell, &v) {
            let mut key = Self::text_key(drawn(&str::to_string, shown.text), st, z);
            key.spans = spans(&str::to_string);
            key.wrap = ((room - indent).max(4.0) * pango::SCALE as f64) as i32;
            key.align = match align {
                HAlign::Center | HAlign::CenterAcross => 1,
                HAlign::Right => 2,
                HAlign::Justify => 3,
                HAlign::Distributed => 4,
                _ => 0,
            };
            self.break_spaces(&mut key);
            let mut layout = self.layout(key.clone());
            let mut height = layout.pixel_size().1 as f64;
            let (gaps, spare) = (layout.line_count() - 1, h - 2.0 * z - height);
            if matches!(st.align.v, VAlign::Justify | VAlign::Distributed) && gaps > 0 && spare > 0.0 {
                key.para.spread = (spare / gaps as f64 * pango::SCALE as f64) as i32;
                layout = self.layout(key.clone());
                height = layout.pixel_size().1 as f64;
            }
            // Lo que no cabe se corta por abajo, no por arriba.
            let y = if height > h { y0 } else { vertical(height) };
            let x = left + PAD * z + if align == HAlign::Right { 0.0 } else { indent };
            if key.align >= 3 {
                // En una línea de una sola palabra, Pango separaría las letras: esa va sin repartir.
                let loose = self.layout(TextKey { align: u8::from(key.align == 4), ..key.clone() });
                let mut lines = layout.iter();
                loop {
                    let (from, to) = lines.line_yrange();
                    let one = lines.line_readonly().is_none_or(|l| {
                        let start = l.start_index().max(0) as usize;
                        !key.text.get(start..start + l.length().max(0) as usize).is_some_and(|t| t.trim().contains(' '))
                    });
                    let scale = pango::SCALE as f64;
                    let band = rect(x0, y.round() + from as f64 / scale, w, (to - from) as f64 / scale);
                    if let Some(clip) = band.intersection(&c.area) {
                        self.draw_text(s, if one { &loose } else { &layout }, x, y, &color, &clip);
                    }
                    if !lines.next_line() {
                        return;
                    }
                }
            }
            self.draw_text(s, &layout, x, y, &color, &c.area);
            self.paint_mistakes(pane, c, &layout, (x, y), &c.area);
            return;
        }
        // En vertical, cada letra va en su línea.
        let write = |text: &str| if turn == 255 { text.chars().flat_map(|c| [c, '\n']).collect() } else { text.replace(['\n', '\r'], "") };
        let mut line = drawn(&write, write(&shown.text));
        if turn == 255 {
            line.pop();
        }
        let mut key = Self::text_key(line.clone(), st, z);
        key.spans = spans(&write);
        let mut layout = self.layout(key.clone());
        let mut width = layout.pixel_size().0 as f64;
        // Lo que rellena la celda se repite tantas veces como quepa entero.
        if turn == 0 && st.align.h == HAlign::Fill && key.spans.is_empty() && width > 0.0 && width * 2.0 <= room {
            key.text = line.repeat(((room / width) as usize).min(500));
            layout = self.layout(key.clone());
            width = layout.pixel_size().0 as f64;
        }
        let number = shown.numeric || matches!(v, Value::Number(_));
        // El mismo hueco que al imprimir, para que la hoja y el papel digan lo mismo.
        let fit = room + 2.0 * z;
        let nearly = number && st.align.h != HAlign::Fill && width > room + 1.5 && width <= fit * slack + 1.5 * z;
        let shrink = st.align.shrink && !st.align.wraps();
        if turn == 0 && width > room && (shrink || nearly) {
            let ratio = if shrink { room.max(1.0) / width * 0.97 } else { (fit / width).min(1.0) };
            let less = |size: i32| (size as f64 * ratio).max(pango::SCALE as f64) as i32;
            key.size = less(key.size);
            key.spans.iter_mut().for_each(|s| s.size = less(s.size));
            layout = self.layout(key.clone());
            width = layout.pixel_size().0 as f64;
        } else if turn == 0 && number && width > room + 1.5 && st.align.h != HAlign::Fill {
            if hashes {
                let hash = self.layout(Self::text_key("#".into(), st, z)).pixel_size().0.max(1) as f64;
                key.text = "#".repeat((room / hash).floor().max(1.0) as usize);
            } else {
                key.spans.clear();
                key.text = look::cut(&line, |text| self.layout(TextKey { text: text.into(), ..key.clone() }).pixel_size().0 as f64 <= room + 1.5);
            }
            layout = self.layout(key.clone());
            width = layout.pixel_size().0 as f64;
        } else if let Some((ch, at)) = shown.repeat.filter(|(_, at)| line.is_char_boundary(*at)) {
            // Se mide una tira: el ancho de un solo espacio, redondeado a píxeles, dejaba el símbolo de
            // la moneda a distinta distancia del borde en cada fila.
            let one = self.layout(Self::text_key(ch.to_string().repeat(50), st, z)).pixel_size().0.max(1) as f64 / 50.0;
            let n = (((room - width) / one).floor().max(0.0) as usize).min(400);
            key.text.insert_str(at, &ch.to_string().repeat(n));
            layout = self.layout(key.clone());
            width = layout.pixel_size().0 as f64;
        }
        let height = layout.pixel_size().1 as f64;
        if turn != 0 && turn != 255 {
            let angle = -(turn as f64);
            let (sin, cos) = angle.to_radians().sin_cos();
            let corners = [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)].map(|(x, y)| (x * cos - y * sin, x * sin + y * cos));
            let min = corners.iter().fold((f64::MAX, f64::MAX), |m, c| (m.0.min(c.0), m.1.min(c.1)));
            let max = corners.iter().fold((f64::MIN, f64::MIN), |m, c| (m.0.max(c.0), m.1.max(c.1)));
            let (tw, th) = (max.0 - min.0, max.1 - min.1);
            let x = match align {
                HAlign::Center | HAlign::CenterAcross | HAlign::Distributed => x0 + (w - tw) / 2.0,
                HAlign::Right => x0 + w - PAD * z - tw - indent,
                _ => x0 + PAD * z + indent,
            };
            let y = match st.align.v {
                VAlign::Top => y0 + PAD * z,
                VAlign::Bottom => y0 + h - PAD * z - th,
                _ => y0 + (h - th) / 2.0,
            };
            s.push_clip(&c.area);
            s.save();
            s.translate(&gtk::graphene::Point::new((x - min.0) as f32, (y - min.1) as f32));
            s.rotate(angle as f32);
            s.append_layout(&layout, &color);
            s.restore();
            s.pop();
            return;
        }
        // Un texto que no cabe sigue sobre las celdas vacías de al lado, como en Excel.
        let (mut from, mut to) = (x0, right);
        let merged = sh.merge_at(c.cell).is_some();
        let (row, col) = (c.cell.row, c.cell.col);
        let mut across = col;
        if align == HAlign::CenterAcross && !merged {
            while across + 1 < MAX_COLS && across < pane.cols.1 + OVERFLOW {
                let next = CellRef::new(row, across + 1);
                if !empty(next) || pane.wb.styles.get(sh.style_id(next)).align.h != HAlign::CenterAcross {
                    break;
                }
                across += 1;
            }
            to = g.x_end(across);
        }
        let spills = !merged && across == col && !shown.numeric && matches!(v, Value::Text(_)) && width + PAD * z > to - x0 - indent;
        if spills {
            if matches!(align, HAlign::Left | HAlign::Center | HAlign::Justify) {
                let mut next = col + 1;
                while to - left < width + indent + 2.0 * PAD * z && next < MAX_COLS && next <= pane.cols.1 + OVERFLOW && empty(CellRef::new(row, next)) {
                    to = g.x_end(next);
                    next += 1;
                }
            }
            if matches!(align, HAlign::Right | HAlign::Center) {
                let mut next = col;
                while right - from < width + indent + 2.0 * PAD * z && next > 0 && next + OVERFLOW > pane.cols.0 && empty(CellRef::new(row, next - 1)) {
                    next -= 1;
                    from = g.x(next);
                }
            }
            // Borra las líneas de la rejilla que atraviesa.
            if c.look.fill.is_none() && sh.show_gridlines {
                if to > right {
                    s.append_color(&pane.p.paper, &rect(right - 1.0, y0, to - right, h - 1.0));
                }
                if from < x0 {
                    s.append_color(&pane.p.paper, &rect(from, y0, x0 - from, h - 1.0));
                }
            }
        }
        let x = match align {
            HAlign::CenterAcross => (from + to - width) / 2.0,
            HAlign::Center | HAlign::Distributed => (left + right - width) / 2.0,
            HAlign::Right => right - PAD * z - width - indent,
            _ => left + PAD * z + indent,
        };
        let y = vertical(height).max(y0.min(vertical(height) + height));
        let (y, clip) = (if height > h { y0 + h - height } else { y }, rect(from, y0, to - from, h));
        self.draw_text(s, &layout, x, y, &color, &clip);
        if turn == 0 {
            self.paint_mistakes(pane, c, &layout, (x, y), &clip);
        }
    }

    /// Subraya las faltas de ortografía, o deja de hacerlo.
    pub fn underline(&self, wrong: Option<Rc<Checked>>) {
        if let Some(wrong) = &wrong
            && self.imp().wrong.borrow().as_ref().is_some_and(|w| w.wrong == wrong.wrong)
        {
            return drop(self.imp().wrong.replace(Some(wrong.clone())));
        }
        if self.imp().wrong.replace(wrong.clone()).is_some() || wrong.is_some() {
            self.queue_draw();
        }
    }

    /// La falta que está subrayada en ese punto.
    pub fn underlined_at(&self, x: f64, y: f64) -> Option<String> {
        let point = gtk::graphene::Point::new(x as f32, y as f32);
        self.imp().underlined.borrow().iter().find(|(r, _)| r.contains_point(&point)).map(|(_, word)| word.clone())
    }

    /// Una línea roja en zigzag debajo de cada falta, como en Leaf.
    fn paint_mistakes(&self, pane: &Pane, c: &Painted, layout: &pango::Layout, (x, y): (f64, f64), clip: &Rect) {
        let wrong = self.imp().wrong.borrow();
        // La hoja pequeña no lleva cabeceras, ni faltas.
        let Some(wrong) = wrong.as_ref().filter(|_| pane.g.head.1 > 0.0).and_then(|w| w.wrong.get(pane.si)).filter(|w| !w.is_empty()) else { return };
        if pane.sh.cell(c.cell).is_none_or(|cell| cell.formula.is_some()) || stem::spelling::is_reported(pane.sh, c.cell) {
            return;
        }
        let (text, scale) = (layout.text(), pango::SCALE as f64);
        let (x, y) = (x.round(), y.round());
        let wave = 2.0 * (pane.g.z.clamp(0.7, 1.6));
        for at in stem::spelling::mistakes(&text, wrong) {
            let (a, b) = (layout.index_to_pos(at.start as i32), layout.index_to_pos(at.end as i32));
            // Una palabra partida entre dos líneas se subraya hasta el final de la primera.
            let end = if b.y() == a.y() { b.x() as f64 / scale } else { layout.pixel_size().0 as f64 };
            let from = x + a.x() as f64 / scale;
            let mut line = layout.iter();
            while line.index() + line.line_readonly().map_or(0, |l| l.length()) <= at.start as i32 && line.next_line() {}
            let base = y + line.baseline() as f64 / scale;
            let (to, top) = (x + end, base + 1.0);
            let path = gsk::PathBuilder::new();
            path.move_to(from as f32, (top + wave) as f32);
            let mut at_x = from;
            let mut up = true;
            while at_x < to {
                at_x = (at_x + wave).min(to);
                path.line_to(at_x as f32, if up { top } else { top + wave } as f32);
                up = !up;
            }
            pane.s.push_clip(clip);
            pane.s.append_stroke(&path.to_path(), &gsk::Stroke::new(1.0), &rgba([0xe0, 0x1b, 0x24], 1.0));
            pane.s.pop();
            let area = rect(from, y + a.y() as f64 / scale, to - from, a.height() as f64 / scale + wave);
            self.imp().underlined.borrow_mut().push((area, text[at].to_string()));
        }
    }

    fn draw_text(&self, s: &gtk::Snapshot, layout: &pango::Layout, x: f64, y: f64, color: &gdk::RGBA, clip: &Rect) {
        s.push_clip(clip);
        s.save();
        s.translate(&gtk::graphene::Point::new(x.round() as f32, y.round() as f32));
        s.append_layout(layout, color);
        s.restore();
        s.pop();
    }

    fn paint_edges(&self, pane: &Pane, c: &Painted, merges: &[RangeRef], cf: &mut CfCache) {
        let (g, s) = (pane.g, pane.s);
        let b = c.look.style.borders;
        let (x0, y0) = (c.area.x() as f64, c.area.y() as f64);
        let (x1, y1) = (x0 + c.area.width() as f64, y0 + c.area.height() as f64);
        let edge = |line: BorderLine, x0, y0, x1, y1| {
            if !line.is_none() {
                paint_line(s, &pane.p.color(look::border_color(&line, pane.wb)), line.style, x0, y0, x1, y1);
            }
        };
        if let Some(m) = merges.iter().find(|m| m.start == c.cell) {
            // El contorno de una celda combinada está repartido entre las celdas de su orilla.
            for col in g.lines.cols.visible(m.start.col.max(pane.cols.0), m.end.col.min(pane.cols.1)) {
                let mut at = |row| look::look(pane.wb, pane.si, pane.sh, CellRef::new(row, col), cf).style.borders;
                let (top, bottom) = (at(m.start.row).top, at(m.end.row).bottom);
                edge(top, g.x(col), y0, g.x_end(col), y0);
                edge(bottom, g.x(col), y1, g.x_end(col), y1);
            }
            for row in g.lines.rows.visible(m.start.row.max(pane.rows.0), m.end.row.min(pane.rows.1)) {
                let mut at = |col| look::look(pane.wb, pane.si, pane.sh, CellRef::new(row, col), cf).style.borders;
                let (l, r) = (at(m.start.col).left, at(m.end.col).right);
                edge(l, x0, g.y(row), x0, g.y_end(row));
                edge(r, x1, g.y(row), x1, g.y_end(row));
            }
        } else {
            edge(b.top, x0, y0, x1, y0);
            edge(b.bottom, x0, y1, x1, y1);
            edge(b.left, x0, y0, x0, y1);
            edge(b.right, x1, y0, x1, y1);
        }
        for (line, from, to) in [(b.diag_down, y0, y1), (b.diag_up, y1, y0)] {
            if !line.is_none() {
                let path = gsk::PathBuilder::new();
                path.move_to(x0 as f32, from as f32);
                path.line_to(x1 as f32, to as f32);
                s.append_stroke(&path.to_path(), &gsk::Stroke::new(line.style.width()), &pane.p.color(look::border_color(&line, pane.wb)));
            }
        }
        if let Some(comment) = pane.sh.comments.get(&c.cell) {
            let size = 6.0 * g.z.max(0.7);
            let path = gsk::PathBuilder::new();
            path.move_to((x1 - 1.0 - size) as f32, y0 as f32);
            path.line_to((x1 - 1.0) as f32, y0 as f32);
            path.line_to((x1 - 1.0) as f32, (y0 + size) as f32);
            path.close();
            let color = if comment.threaded { [0x91, 0x41, 0xac] } else { [0xe0, 0x1b, 0x24] };
            s.append_fill(&path.to_path(), gsk::FillRule::Winding, &rgba(color, 1.0));
        }
    }

    fn paint_filter_button(&self, pane: &Pane, cell: CellRef, active: bool) {
        self.paint_arrow(pane, filter_button_rect(pane.g, pane.sh, cell), active);
    }

    /// Un botón de la hoja que despliega algo.
    fn paint_arrow(&self, pane: &Pane, r: Rect, active: bool) {
        let shape = gsk::RoundedRect::from_rect(r, 4.0);
        pane.s.push_rounded_clip(&shape);
        let color = if active { pane.p.accent } else { pane.p.head };
        pane.s.append_color(&color, &r);
        pane.s.pop();
        let path = gsk::PathBuilder::new();
        let (cx, cy, u) = (r.x() + r.width() / 2.0, r.y() + r.height() / 2.0, r.width() / 5.0);
        path.move_to(cx - u, cy - u * 0.5);
        path.line_to(cx, cy + u * 0.6);
        path.line_to(cx + u, cy - u * 0.5);
        let ink = if active { pane.p.paper } else { pane.p.ink };
        pane.s.append_stroke(&path.to_path(), &gsk::Stroke::new(1.5), &ink);
    }

    /// Lo que le falta al borde de la selección para llegar a su sitio en este fotograma.
    fn glide(&self, g: &Geometry, doc: &Document) -> Edges {
        let imp = self.imp();
        let mut glide = imp.glide.borrow_mut();
        let Some(clock) = self.frame_clock().filter(|_| imp.object.get().is_none()) else {
            glide.hide();
            return [0.0; 4];
        };
        let (sheet, selection) = (doc.sheet(), doc.selection());
        // Con varios rangos, el borde más marcado es el de la celda activa.
        let range = match selection.ranges.as_slice() {
            [range] => *range,
            _ => self.merged_in(sheet, selection.active),
        };
        // Al editar, el editor ya está en la celda y el borde no puede llegar tarde.
        let animate = posy_ui::animates(self) && imp.edit.borrow().is_none() && !imp.dragged.get();
        let view = [g.head.0, g.head.1, g.size.0, g.size.1];
        let offset = glide.frame((sheet.uid.get(), range), edges(&g.rect(range)), view, clock.frame_time(), animate, |a, b| a.0 == b.0);
        if glide.is_moving() && !imp.gliding.replace(true) {
            self.add_tick_callback(|grid, _| {
                grid.queue_draw();
                let moving = grid.imp().glide.borrow().is_moving();
                grid.imp().gliding.set(moving);
                if moving { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
        offset
    }

    /// El borde de la selección va todavía de camino a su celda.
    pub fn is_gliding(&self) -> bool {
        self.imp().glide.borrow().is_moving()
    }

    /// El editor crece más que su celda y tapa el borde de la selección: lleva el suyo alrededor.
    pub(super) fn paint_editor_border(&self, s: &gtk::Snapshot) {
        let editor = &self.imp().editor;
        let Some(r) = editor.compute_bounds(self).filter(|_| editor.opacity() > 0.0) else { return };
        let shape = gsk::RoundedRect::from_rect(rect(r.x() as f64 - 1.0, r.y() as f64 - 1.0, r.width() as f64 + 2.0, r.height() as f64 + 2.0), 2.0);
        s.append_border(&shape, &[2.0; 4], &[self.palette().accent; 4]);
    }

    fn paint_selection(&self, pane: &Pane, doc: &Document, offset: Edges) {
        let (g, s, p) = (pane.g, pane.s, pane.p);
        let (fw, fh) = g.frozen_size();
        // Una celda que ha quedado detrás de los paneles inmovilizados no se marca encima de ellos.
        let behind = |r: &RangeRef| {
            (pane.cols.1 < g.frozen.1 && r.start.col >= g.frozen.1 && g.x(r.start.col) < g.head.0 + fw)
                || (pane.rows.1 < g.frozen.0 && r.start.row >= g.frozen.0 && g.y(r.start.row) < g.head.1 + fh)
        };
        let moving = offset != [0.0; 4];
        let shifted = |r: &Rect| {
            let [x0, y0, x1, y1] = edges(r);
            rect(x0 + offset[0], y0 + offset[1], x1 + offset[2] - x0 - offset[0], y1 + offset[3] - y0 - offset[1])
        };
        let outline = |r: &Rect, color: &gdk::RGBA, width: f32| {
            let shape = gsk::RoundedRect::from_rect(rect(r.x() as f64 - 1.0, r.y() as f64 - 1.0, r.width() as f64 + 1.0, r.height() as f64 + 1.0), 2.0);
            s.append_border(&shape, &[width; 4], &[*color; 4]);
        };
        if self.imp().object.get().is_none() {
            let selection = doc.selection();
            let active = g.rect(self.merged_in(pane.sh, selection.active));
            let tint = gdk::RGBA::new(p.accent.red(), p.accent.green(), p.accent.blue(), 0.13);
            let single = selection.ranges.len() == 1;
            for range in selection.ranges.iter().filter(|r| (single && moving) || !behind(r)) {
                let place = g.rect(*range);
                let r = if single { shifted(&place) } else { place };
                if !(single && place == active) {
                    // Todo menos la celda activa, que se queda con su color.
                    let hole = range.contains(selection.active).then_some(&active);
                    for part in around(&r, hole) {
                        s.append_color(&tint, &part);
                    }
                }
                outline(&r, &p.accent, if single { 2.0 } else { 1.0 });
            }
            if !single && (moving || !behind(&self.merged_in(pane.sh, selection.active))) {
                outline(&shifted(&active), &p.accent, 2.0);
            }
            if single && self.imp().edit.borrow().is_none() && (moving || !behind(&selection.ranges[0])) {
                let handle = handle_at(&shifted(&g.rect(selection.ranges[0])));
                let r = gsk::RoundedRect::from_rect(handle, 4.0);
                s.push_rounded_clip(&r);
                s.append_color(&p.paper, &handle);
                s.pop();
                let inner = rect(handle.x() as f64 + 1.0, handle.y() as f64 + 1.0, handle.width() as f64 - 2.0, handle.height() as f64 - 2.0);
                s.push_rounded_clip(&gsk::RoundedRect::from_rect(inner, 3.0));
                s.append_color(&p.accent, &inner);
                s.pop();
            }
        }
        if let Some((_, r)) = self.list_button(g, doc).filter(|(c, _)| !behind(&RangeRef::cell(*c))) {
            self.paint_arrow(pane, r, false);
            // Sobre una celda vacía, el gris del botón casi no se distingue.
            s.push_rounded_clip(&gsk::RoundedRect::from_rect(r, 4.0));
            s.append_color(&gdk::RGBA::new(p.ink.red(), p.ink.green(), p.ink.blue(), 0.1), &r);
            s.pop();
        }
        let dashed = |r: &Rect, color: &gdk::RGBA| {
            let path = gsk::PathBuilder::new();
            path.add_rect(&rect(r.x() as f64 - 0.5, r.y() as f64 - 0.5, r.width() as f64, r.height() as f64));
            let stroke = gsk::Stroke::new(1.5);
            stroke.set_dash(&[5.0, 4.0]);
            s.append_stroke(&path.to_path(), &stroke, color);
        };
        if let Some((uid, ranges)) = self.imp().copied.borrow().as_ref()
            && *uid == pane.sh.uid.get()
        {
            ranges.iter().filter(|r| !behind(r)).for_each(|r| dashed(&g.rect(*r), &p.accent));
        }
        if let Some(target) = self.fill_target() {
            dashed(&g.rect(target), &p.accent);
        }
        for (i, range) in self.mentioned(doc).into_iter().filter(|(_, r)| !behind(r)) {
            let color = p.color(REFERENCE_COLORS[i % REFERENCE_COLORS.len()]);
            let r = g.rect(range);
            s.append_color(&gdk::RGBA::new(color.red(), color.green(), color.blue(), 0.10), &r);
            outline(&r, &color, 1.5);
        }
    }

    fn merged_in(&self, sh: &Sheet, c: CellRef) -> RangeRef {
        sh.merge_at(c).unwrap_or(RangeRef::cell(c))
    }

    fn paint_headings(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette, doc: &Document) {
        let (w, h) = g.size;
        // Las letras y los números van por dentro de las franjas de los grupos.
        let (left, top) = g.gutter;
        let (wide, high) = (g.head.0 - left, g.head.1 - top);
        s.append_color(&p.head, &rect(0.0, 0.0, w, g.head.1));
        s.append_color(&p.head, &rect(0.0, 0.0, g.head.0, h));
        let ranges = &doc.selection().ranges;
        let tint = gdk::RGBA::new(p.accent.red(), p.accent.green(), p.accent.blue(), 0.18);
        let strong = gdk::RGBA::new(p.accent.red(), p.accent.green(), p.accent.blue(), 0.38);
        let show = self.imp().object.get().is_none();
        // Donde hay columnas o filas ocultas, la línea que separa las letras o los números es doble.
        // Las de un grupo cerrado ya las señala su botón.
        let hidden = |index: &LineIndex, line: u32| {
            index.start(line + 1) <= index.start(line) && !g.lines.outline.closes(std::ptr::eq(index, &g.lines.rows), line)
        };
        let mark = gdk::RGBA::new(p.ink.red(), p.ink.green(), p.ink.blue(), 0.6);
        for (area, rows, cols) in g.panes() {
            let (ax, ay) = (area.x() as f64, area.y() as f64);
            s.push_clip(&rect(ax, top, area.width() as f64, high));
            for col in g.lines.cols.visible(cols.0, cols.1) {
                let (x0, x1) = (g.x(col), g.x_end(col));
                let on = show && ranges.iter().any(|r| r.start.col <= col && col <= r.end.col);
                let whole = on && ranges.iter().any(|r| r.is_full_cols() && r.start.col <= col && col <= r.end.col);
                if on {
                    s.append_color(if whole { &strong } else { &tint }, &rect(x0, top, x1 - x0, high));
                }
                if col + 1 < MAX_COLS && hidden(&g.lines.cols, col + 1) {
                    s.append_color(&mark, &rect(x1 - 3.0, top + 3.0, 1.5, high - 6.0));
                } else {
                    s.append_color(&p.head_line, &rect(x1 - 1.0, top + 5.0, 1.0, high - 10.0));
                }
                if col > 0 && hidden(&g.lines.cols, col - 1) {
                    s.append_color(&mark, &rect(x0 + 1.0, top + 3.0, 1.5, high - 6.0));
                }
                let layout = self.heading(col_to_letters(col), on);
                let (tw, th) = layout.pixel_size();
                let color = if on { p.ink } else { p.head_text };
                if x1 - x0 > 6.0 {
                    self.draw_text(s, &layout, x0 + (x1 - x0 - tw as f64) / 2.0, top + (high - th as f64) / 2.0, &color, &rect(x0, top, x1 - x0, high));
                }
            }
            s.pop();
            s.push_clip(&rect(left, ay, wide, area.height() as f64));
            for row in g.lines.rows.visible(rows.0, rows.1) {
                let (y0, y1) = (g.y(row), g.y_end(row));
                let on = show && ranges.iter().any(|r| r.start.row <= row && row <= r.end.row);
                let whole = on && ranges.iter().any(|r| r.is_full_rows() && r.start.row <= row && row <= r.end.row);
                if on {
                    s.append_color(if whole { &strong } else { &tint }, &rect(left, y0, wide, y1 - y0));
                }
                if row + 1 < MAX_ROWS && hidden(&g.lines.rows, row + 1) {
                    s.append_color(&mark, &rect(left + 5.0, y1 - 3.0, wide - 10.0, 1.5));
                } else {
                    s.append_color(&p.head_line, &rect(left + 8.0, y1 - 1.0, wide - 16.0, 1.0));
                }
                if row > 0 && hidden(&g.lines.rows, row - 1) {
                    s.append_color(&mark, &rect(left + 5.0, y0 + 1.0, wide - 10.0, 1.5));
                }
                let layout = self.heading((row + 1).to_string(), on);
                let (tw, th) = layout.pixel_size();
                let color = if on { p.ink } else { p.head_text };
                if y1 - y0 > 6.0 {
                    self.draw_text(s, &layout, left + (wide - tw as f64) / 2.0, y0 + (y1 - y0 - th as f64) / 2.0, &color, &rect(left, y0, wide, y1 - y0));
                }
            }
            s.pop();
        }
        s.append_color(&p.head_line, &rect(0.0, g.head.1 - 1.0, w, 1.0));
        s.append_color(&p.head_line, &rect(g.head.0 - 1.0, 0.0, 1.0, h));
    }
}

/// La hoja y el rango que señala el borde de la selección.
pub(super) type Target = (u64, RangeRef);

fn edges(r: &Rect) -> Edges {
    [r.x(), r.y(), r.x() + r.width(), r.y() + r.height()].map(f64::from)
}

/// `text` como lo dibuja una letra de símbolos, o tal cual si `font` es una letra normal.
pub(super) fn in_font(font: &str, text: String) -> String {
    stem::model::symbol_text(font, &text).unwrap_or(text)
}

/// Un degradado o una trama de líneas. `origin` es donde queda la celda A1: así las líneas de una
/// celda siguen en la de al lado.
fn paint_texture(pane: &Pane, fill: &stem::model::Fill, r: &Rect, origin: (f64, f64)) {
    let (s, theme) = (pane.s, &pane.wb.theme);
    let (x, y, w, h) = (r.x(), r.y(), r.width(), r.height());
    if let Some(gradient) = &fill.gradient {
        let color = |c: Rgb| pane.p.color(c);
        if let GradientPath::Linear(degrees) = gradient.path {
            // Como en `color_at`: va de esquina a esquina de la celda, también si no es cuadrada.
            let (sin, cos) = f32::from(degrees).to_radians().sin_cos();
            let long = sin.abs() + cos.abs();
            let (gx, gy) = (cos / (w * long), sin / (h * long));
            let half = 0.5 / (gx * gx + gy * gy);
            let at = |side: f32| gtk::graphene::Point::new(x + w / 2.0 + gx * half * side, y + h / 2.0 + gy * half * side);
            let mut stops: Vec<gsk::ColorStop> =
                gradient.stops.iter().flatten().map(|(at, c)| gsk::ColorStop::new((f32::from(*at) / 1000.0).clamp(0.0, 1.0), color(c.resolve(theme).unwrap_or([255; 3])))).collect();
            stops.sort_by(|a, b| a.offset().total_cmp(&b.offset()));
            if stops.len() > 1 {
                s.append_linear_gradient(r, &at(-1.0), &at(1.0), &stops);
                return;
            }
        }
        let inner = match gradient.path {
            GradientPath::From(inner) => inner.map(|v| f32::from(v) / 1000.0),
            GradientPath::Linear(_) => [0.0; 4],
        };
        // Un rectángulo dentro de otro, del borde al centro.
        let [left, top, right, bottom] = inner;
        let steps = (w.max(h) as usize / 2).clamp(1, 100);
        for step in (0..=steps).rev() {
            let t = step as f32 / steps as f32;
            let (l, r, u, d) = (left * (1.0 - t), right + (1.0 - right) * t, top * (1.0 - t), bottom + (1.0 - bottom) * t);
            // Un punto de su orilla dice el color.
            let c = if right < 1.0 { gradient.color_at(r, (top + bottom) / 2.0, theme) } else if left > 0.0 { gradient.color_at(l, (top + bottom) / 2.0, theme) } else if bottom < 1.0 { gradient.color_at(0.5, d, theme) } else { gradient.color_at(0.5, u, theme) };
            s.append_color(&color(c), &Rect::new(x + w * l, y + h * u, w * (r - l), h * (d - u)));
        }
        return;
    }
    let Some(hatch) = fill.pattern.hatch() else { return };
    s.append_color(&pane.p.color(fill.bg.resolve(theme).unwrap_or([255; 3])), r);
    let step = (4.0 * pane.g.z as f32).max(2.0);
    let width = f32::from(hatch.width) * step / 4.0;
    let path = gsk::PathBuilder::new();
    let first = |start: f32, origin: f64| origin as f32 + ((start - origin as f32) / step).floor() * step;
    let count = |length: f32| ((length / step) as usize + 2).min(2000);
    let mut line = |x0: f32, y0: f32, x1: f32, y1: f32| {
        path.move_to(x0, y0);
        path.line_to(x1, y1);
    };
    if hatch.horizontal {
        for i in 0..count(h) {
            let at = (first(y, origin.1) + i as f32 * step).round() + width / 2.0;
            line(x, at, x + w, at);
        }
    }
    if hatch.vertical {
        for i in 0..count(w) {
            let at = (first(x, origin.0) + i as f32 * step).round() + width / 2.0;
            line(at, y, at, y + h);
        }
    }
    if hatch.up {
        for i in 0..count(w + h) {
            let sum = first(x + y, origin.0 + origin.1) + i as f32 * step;
            line(sum - y, y, sum - y - h, y + h);
        }
    }
    if hatch.down {
        for i in 0..count(w + h) {
            let gap = first(x - y - h, origin.0 - origin.1) + i as f32 * step;
            line(gap + y, y, gap + y + h, y + h);
        }
    }
    // A cuatro píxeles por el borde de la celda, las diagonales quedan más juntas entre sí.
    let width = if hatch.up || hatch.down { width * std::f32::consts::FRAC_1_SQRT_2 } else { width };
    s.push_clip(r);
    s.append_stroke(&path.to_path(), &gsk::Stroke::new(width), &pane.p.color(fill.fg.resolve(theme).unwrap_or([0; 3])));
    s.pop();
}

/// La letra con la que se ve `name`. Si no está ni tiene equivalente, el sistema pone DejaVu Sans,
/// mucho más ancha que las de Excel: los números dejarían de caber en sus columnas.
pub(super) fn family(name: &str) -> Rc<str> {
    thread_local!(static KNOWN: RefCell<HashMap<String, Rc<str>>> = RefCell::default());
    if let Some(known) = KNOWN.with_borrow(|k| k.get(name).cloned()) {
        return known;
    }
    const LAST: &str = "DejaVu Sans";
    let context = gtk::Label::new(None).pango_context();
    let loaded = |name: &str| {
        let mut wanted = pango::FontDescription::new();
        wanted.set_family(name);
        context.load_font(&wanted).and_then(|f| f.describe().family())
    };
    let installed = |name: &str| loaded(name).is_some_and(|f| f.eq_ignore_ascii_case(name));
    // Windows y macOS no buscan equivalentes: o está esa misma, o se elige una de las suyas.
    let found = |name: &str| if cfg!(target_os = "linux") { loaded(name).is_some_and(|f| f != LAST) } else { installed(name) };
    let others: &[&str] = if cfg!(windows) {
        &["Segoe UI", "Arial"]
    } else if cfg!(target_os = "macos") {
        &["Helvetica Neue", "Helvetica", "Arial"]
    } else {
        &["Adwaita Sans", "Inter", "Cantarell", "Liberation Sans"]
    };
    // Estas no tienen equivalente en el sistema, o pone una más ancha. Estas otras cuadran con sus anchos.
    const ALIKE: [(&str, &[&str]); 3] = [
        ("Carlito", &["Aptos", "Aptos Narrow", "Aptos Display", "Calibri Light", "Arial Narrow", "Gill Sans MT"]),
        (
            "Liberation Sans",
            &["Tahoma", "MS Sans Serif", "Microsoft Sans Serif", "Helv", "Geneva", "Univers", "Segoe UI", "System", "Trebuchet MS", "Arial Bold", "Arial MT", "Arial (W1)", "Arial Cyr", "Arial Unicode MS"],
        ),
        (LAST, &["Verdana", "MS Reference Sans Serif"]),
    ];
    let alike = ALIKE.iter().find(|(_, all)| all.iter().any(|f| f.eq_ignore_ascii_case(name))).map(|(like, _)| *like);
    // Windows no trae Carlito, pero sí Calibri, que mide lo mismo.
    let alike = alike.map(|like| if like == "Carlito" && !installed(like) { "Calibri" } else { like });
    let alike = alike.filter(|like| !installed(name) && installed(like));
    let shown = if let Some(like) = alike { like } else if name.starts_with(LAST) || found(name) { name } else { others.iter().copied().find(|f| found(f)).unwrap_or(name) };
    let shown: Rc<str> = shown.into();
    KNOWN.with_borrow_mut(|k| k.insert(name.to_string(), shown.clone()));
    shown
}

/// Lo que ocupa un texto en la hoja, en píxeles sin zoom: con esto ajusta el motor los anchos.
pub fn text_width(text: &str, font: &Font, exact: bool) -> f32 {
    thread_local!(static LAYOUT: pango::Layout = gtk::Label::new(None).create_pango_layout(None));
    let approximate = || stem::engine::cmd::format::approx_text_width(text, font.size, font.bold);
    if !gtk::is_initialized_main_thread() {
        return approximate();
    }
    // Un texto larguísimo tarda mucho en componerse; con muchos distintos basta un ancho de sobra.
    if !exact || text.len() > 400 {
        return approximate() * 1.35;
    }
    LAYOUT.with(|layout| {
        let mut description = pango::FontDescription::new();
        description.set_family(&family(&font.name));
        description.set_absolute_size(font.size as f64 * 96.0 / 72.0 * pango::SCALE as f64);
        description.set_weight(if font.bold { pango::Weight::Bold } else { pango::Weight::Normal });
        description.set_style(if font.italic { pango::Style::Italic } else { pango::Style::Normal });
        layout.set_font_description(Some(&description));
        layout.set_text(text);
        layout.pixel_size().0 as f32
    })
}

/// `r` sin el hueco `hole`, en hasta cuatro piezas.
fn around(r: &Rect, hole: Option<&Rect>) -> Vec<Rect> {
    let Some(hole) = hole else { return vec![*r] };
    let (x0, y0, x1, y1) = (r.x(), r.y(), r.x() + r.width(), r.y() + r.height());
    let (hx0, hy0) = (hole.x().max(x0), hole.y().max(y0));
    let (hx1, hy1) = ((hole.x() + hole.width()).min(x1), (hole.y() + hole.height()).min(y1));
    [
        Rect::new(x0, y0, x1 - x0, hy0 - y0),
        Rect::new(x0, hy1, x1 - x0, y1 - hy1),
        Rect::new(x0, hy0, hx0 - x0, hy1 - hy0),
        Rect::new(hx1, hy0, x1 - hx1, hy1 - hy0),
    ]
    .into_iter()
    .filter(|r| r.width() > 0.0 && r.height() > 0.0)
    .collect()
}

/// Un borde horizontal o vertical, centrado en la línea entre dos celdas.
fn paint_line(s: &gtk::Snapshot, color: &gdk::RGBA, style: BorderStyle, x0: f64, y0: f64, x1: f64, y1: f64) {
    let horizontal = (y1 - y0).abs() < 0.5;
    let piece = |from: f64, to: f64, offset: f64, w: f64| {
        let r = if horizontal { rect(from - 1.0, y0 + offset, to - from + 1.0, w) } else { rect(x0 + offset, from - 1.0, w, to - from + 1.0) };
        s.append_color(color, &r);
    };
    let (from, to) = if horizontal { (x0, x1) } else { (y0, y1) };
    let w = style.width() as f64;
    let (on, off) = match style {
        BorderStyle::Double => {
            piece(from, to, -2.0, 1.0);
            piece(from, to, 0.0, 1.0);
            return;
        }
        BorderStyle::Hair | BorderStyle::Dotted => (1.0, 1.0),
        BorderStyle::Dashed | BorderStyle::MediumDashed => (3.0, 2.0),
        BorderStyle::DashDot | BorderStyle::MediumDashDot | BorderStyle::DashDotDot | BorderStyle::MediumDashDotDot | BorderStyle::SlantDashDot => (5.0, 2.0),
        _ => {
            piece(from, to, -((w + 1.0) / 2.0).floor(), w);
            return;
        }
    };
    let mut at = from;
    while at < to {
        let end = (at + on).min(to);
        let r = if horizontal { rect(at, y0 - 1.0, end - at, w) } else { rect(x0 - 1.0, at, w, end - at) };
        s.append_color(color, &r);
        at += on + off;
    }
}

pub(super) fn handle_rect(g: &Geometry, r: RangeRef) -> Rect {
    handle_at(&g.rect(r))
}

fn handle_at(area: &Rect) -> Rect {
    rect((area.x() + area.width()) as f64 - 5.0, (area.y() + area.height()) as f64 - 5.0, 9.0, 9.0)
}

pub(super) fn filter_buttons(sh: &Sheet) -> Vec<(CellRef, bool)> {
    let mut out = Vec::new();
    if let Some(af) = &sh.autofilter {
        for col in af.range.start.col..=af.range.end.col {
            let on = af.criteria.iter().any(|(o, _)| af.range.start.col + o == col);
            out.push((CellRef::new(af.range.start.row, col), on));
        }
    }
    for t in sh.tables.iter().filter(|t| t.filter_button && t.header_row) {
        for col in t.range.start.col..=t.range.end.col {
            let cell = CellRef::new(t.range.start.row, col);
            if !out.iter().any(|(c, _)| *c == cell) {
                out.push((cell, t.filter.iter().any(|(o, _)| t.range.start.col + o == col)));
            }
        }
    }
    out
}

pub(super) fn filter_button_rect(g: &Geometry, sh: &Sheet, cell: CellRef) -> Rect {
    let r = g.rect(RangeRef::cell(cell));
    let pad = 2.0 * g.z;
    let size = (r.height() as f64 - 4.0).clamp(10.0, 18.0).min((sh.filter_button_space(cell) as f64 * g.z - pad).max(0.0));
    rect((r.x() + r.width()) as f64 - size - pad, (r.y() + r.height()) as f64 - size - pad, size, size)
}
