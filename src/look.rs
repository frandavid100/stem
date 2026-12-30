//! El aspecto final de una celda: estilo propio, tabla y formato condicional. Sigue a
//! `cell_paint.rs` de GridCraft (MIT/Apache-2.0), que solo existe dentro de su interfaz.
use crate::local;
use gridcraft_core::{CellRef, Value};
use gridcraft_engine::{cf::{CfCache, CfLook}, display, numfmt, tables};
use gridcraft_model::{BorderLine, Color, HAlign, PatternType, Sheet, Style, Underline, Workbook};

pub type Rgb = [u8; 3];

pub struct Look {
    pub style: Style,
    pub fill: Option<Rgb>,
    /// El relleno es un degradado o una trama de líneas: `fill` es solo su color aproximado.
    pub textured: bool,
    /// `None`: el color automático del texto.
    pub color: Option<Rgb>,
    pub cf: Option<CfLook>,
}

pub fn look(wb: &Workbook, si: usize, sh: &Sheet, c: CellRef, cache: &mut CfCache) -> Look {
    let mut style = wb.styles.get(sh.style_id(c)).clone();
    if let Some(t) = sh.table_at(c) {
        style = tables::table_cell_shown_style(wb, si, t, cache.table_edges(sh, t), c);
    }
    let cf = cache.look(wb, si, c);
    if let Some(st) = cf.as_ref().and_then(|l| l.style.as_ref()) {
        if st.fill.pattern != PatternType::None {
            style.fill = st.fill;
        }
        if st.font.color != Color::Auto {
            style.font.color = st.font.color;
        }
        style.font.bold |= st.font.bold;
        style.font.italic |= st.font.italic;
        style.font.strike |= st.font.strike;
        if st.font.underline != Underline::None {
            style.font.underline = st.font.underline;
        }
        if st.num_fmt.as_str() != "General" {
            style.num_fmt = st.num_fmt.clone();
        }
        let (d, s) = (&mut style.borders, &st.borders);
        for (dst, src) in [(&mut d.left, s.left), (&mut d.right, s.right), (&mut d.top, s.top), (&mut d.bottom, s.bottom)] {
            if !src.is_none() {
                *dst = src;
            }
        }
    }
    let mut fill = match style.fill.pattern {
        PatternType::None => None,
        PatternType::Solid => style.fill.fg.resolve(&wb.theme),
        _ => {
            // Los grises son puntos tan juntos que se ven como la mezcla de sus dos colores.
            let fg = style.fill.fg.resolve(&wb.theme).unwrap_or([0; 3]);
            let bg = style.fill.bg.resolve(&wb.theme).unwrap_or([255; 3]);
            let share = style.fill.pattern.share();
            Some(std::array::from_fn(|i| (fg[i] as f32 * share + bg[i] as f32 * (1.0 - share)).round() as u8))
        }
    };
    if let Some(rgb) = cf.as_ref().and_then(|l| l.scale_fill) {
        fill = Some(rgb);
    }
    let scaled = cf.as_ref().is_some_and(|l| l.scale_fill.is_some());
    let textured = !scaled && (style.fill.gradient.is_some() || style.fill.pattern.hatch().is_some());
    let color = style.font.color.resolve(&wb.theme);
    Look { style, fill, textured, color, cf }
}

pub fn border_color(line: &BorderLine, wb: &Workbook) -> Rgb {
    line.color.resolve(&wb.theme).unwrap_or([0; 3])
}

pub struct Shown {
    pub text: String,
    pub color: Option<Rgb>,
    pub numeric: bool,
    /// Carácter que rellena el hueco de la celda (`*` en un formato) y su posición.
    pub repeat: Option<(char, usize)>,
}

/// El principio de un número que no cabe, con «…» para que se note que está cortado. `fits` dice si
/// un texto cabe.
pub fn cut(text: &str, fits: impl Fn(&str) -> bool) -> String {
    let mut kept = text;
    while let Some((at, _)) = kept.char_indices().next_back() {
        // Acabar en un separador no dice nada.
        kept = kept[..at].trim_end_matches(['.', ',', '/', ':', ' ', '\u{a0}', '\u{202f}', '-']);
        let shown = format!("{kept}…");
        if fits(&shown) {
            return shown;
        }
    }
    "…".into()
}

/// El texto de una celda; los números en formato General se estrechan a lo que cabe.
pub fn shown(wb: &Workbook, sh: &Sheet, c: CellRef, v: &Value, st: &Style, width: f64, digit: f64) -> Shown {
    let plain = |text: String, numeric| Shown { text, color: None, numeric, repeat: None };
    if sh.show_formulas && let Some(f) = sh.cell(c).and_then(|x| x.formula.as_ref()) {
        return plain(format!("={}", f.text), false);
    }
    if !sh.show_zeros && v.as_f64() == Some(0.0) {
        return plain(String::new(), false);
    }
    let code = st.num_fmt.as_str();
    if code == "General" && let Value::Number(n) = v {
        let max = (width / digit).floor().max(1.0) as usize;
        let text = numfmt::format_general_fit_in(*n, max.min(11), wb.region).unwrap_or_else(|| "#".repeat(max));
        return plain(text, true);
    }
    if let Some(text) = local::value(v) {
        return plain(text.to_string(), false);
    }
    let f = display::format(v, code, wb);
    Shown { text: f.text, color: f.color.and_then(|c| c.rgb()), numeric: f.numeric, repeat: f.fill }
}

pub fn halign(st: &Style, v: &Value, numeric: bool) -> HAlign {
    match st.align.h {
        HAlign::General => match v {
            Value::Number(_) => HAlign::Right,
            Value::Bool(_) | Value::Error(_) => HAlign::Center,
            _ if numeric => HAlign::Right,
            _ => HAlign::Left,
        },
        h => h,
    }
}

/// Un color del libro sobre fondo oscuro: se invierte la luminosidad y se conserva el tono, como
/// hace Leaf con la página. El contraste entre texto y relleno se mantiene.
pub fn darken(c: Rgb) -> Rgb {
    let [r, g, b] = c.map(|v| v as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    let l = 0.15 + (1.0 - l) * 0.85;
    let k = (1.0 - (2.0 * l - 1.0).abs()) * s * 0.85;
    let x = k * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (k, x, 0.0),
        1 => (x, k, 0.0),
        2 => (0.0, k, x),
        3 => (0.0, x, k),
        4 => (x, 0.0, k),
        _ => (k, 0.0, x),
    };
    [r, g, b].map(|v| ((v + l - k / 2.0).clamp(0.0, 1.0) * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::cut;

    #[test]
    fn a_number_that_does_not_fit_says_it_is_cut() {
        let to = |n: usize| move |text: &str| text.chars().count() <= n;
        assert_eq!(cut("1.284.350,75", to(8)), "1.284.3…");
        assert_eq!(cut("1.284.350,75", to(7)), "1.284…");
        assert_eq!(cut("28/01/2026", to(4)), "28…");
        assert_eq!(cut("-5", to(1)), "…");
        assert_eq!(cut("12", to(0)), "…");
    }
}
