//! Qué se imprime y cómo queda cada hoja en el papel. El motor reparte las páginas y hace el PDF.
use crate::{core::RangeRef, i18n, t};
use gridcraft_engine::cmd::print::{PrintOptions, SheetLayout, join_header_footer, layouts, printed_workbook, render_pdf, split_header_footer};
use gridcraft_model::{Orientation, PrintSettings, Workbook};
use serde_json::Value as Json;
use std::{borrow::Cow, sync::Arc};

/// Lo que se manda a la impresora o a un PDF.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Sheet,
    Cells(Vec<RangeRef>),
    /// Una hoja que es solo un gráfico, por su nombre.
    Chart(String),
    Workbook,
}

/// Más páginas no las hace el motor.
pub const MOST_PAGES: usize = gridcraft_engine::cmd::print::MAX_PAGES;

/// Un libro tal como estaba al pedirlo, para poder hacer el PDF aparte.
pub struct Job {
    pub wb: Arc<Workbook>,
    pub title: String,
    pub path: String,
    pub what: What,
}

pub struct Pdf {
    pub bytes: Vec<u8>,
    /// Faltan páginas, porque el libro tiene más de las que caben.
    pub cut: bool,
}

fn pages<'a>(wb: &'a Workbook, what: &What) -> (Cow<'a, Workbook>, Vec<SheetLayout>) {
    let options = PrintOptions {
        all_sheets: matches!(what, What::Chart(_) | What::Workbook),
        ranges: if let What::Cells(ranges) = what { ranges.clone() } else { Vec::new() },
        ..Default::default()
    };
    let wb = printed_workbook(wb, &options);
    let mut list = layouts(&wb, &options);
    if let What::Chart(name) = what {
        list.retain(|page| wb.sheet(page.sheet).is_some_and(|s| s.name == *name));
    }
    (wb, list)
}

impl Job {
    pub fn pdf(&self) -> Result<Pdf, String> {
        let (wb, list) = pages(&self.wb, &self.what);
        let count: usize = list.iter().map(|l| l.pages.len()).sum();
        if count == 0 {
            return Err(t!("There is nothing to print"));
        }
        let made = render_pdf(&wb, &list, &self.title, &self.path).map_err(|e| i18n::tr(&e.to_string()))?;
        Ok(Pdf { bytes: made.bytes, cut: count >= MOST_PAGES })
    }
}

/// El área de impresión que no es un solo rango, como se lee: varios, o una tabla.
pub fn kept_area(wb: &Workbook, sheet: usize) -> Option<String> {
    let name = wb.print_area_name(sheet)?;
    let parts = name.formula.trim_start_matches('=').split(',').map(|part| part.rsplit('!').next().unwrap_or_default().trim_end_matches(')').replace('$', ""));
    Some(parts.collect::<Vec<_>>().join(", "))
}

/// Las páginas que ocuparía la hoja activa con otros ajustes, y sin el área del archivo si `drop`.
pub fn count(wb: &Arc<Workbook>, settings: &PrintSettings, drop: bool) -> usize {
    let mut wb = (**wb).clone();
    let active = wb.active_sheet();
    if let Some(sheet) = wb.sheet_mut(active) {
        sheet.print = settings.clone();
    }
    if drop {
        wb.drop_print_area_name(active);
    }
    pages(&wb, &What::Sheet).1.iter().map(|l| l.pages.len()).sum()
}

/// Cómo se reparte la hoja en el papel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Actual,
    /// Todas las columnas en el ancho de una página, y las filas en las que hagan falta.
    Columns,
    Page,
    Percent,
    /// Otra cosa que ya traía el archivo.
    Kept,
}

impl Fit {
    pub fn of(settings: &PrintSettings) -> Fit {
        match settings.fit_to {
            Some((1, 1)) => Fit::Page,
            Some((1, 0)) => Fit::Columns,
            None | Some((0, 0)) if settings.scale == 100 => Fit::Actual,
            None | Some((0, 0)) => Fit::Percent,
            Some(_) => Fit::Kept,
        }
    }

    /// `percent` solo cuenta con `Percent`.
    pub fn apply(self, settings: &mut PrintSettings, percent: u16) {
        if self == Fit::Kept || self != Fit::Percent && self == Fit::of(settings) {
            return;
        }
        settings.fit_to = match self {
            Fit::Columns => Some((1, 0)),
            Fit::Page => Some((1, 1)),
            _ => None,
        };
        match self {
            Fit::Actual => settings.scale = 100,
            Fit::Percent => settings.scale = percent.clamp(10, 400),
            _ => {}
        }
    }
}

/// Los márgenes de Excel: izquierda, derecha, arriba, abajo, encabezado y pie, en pulgadas.
pub const MARGINS: [[f32; 6]; 3] = [[0.7, 0.7, 0.75, 0.75, 0.3, 0.3], [0.25, 0.25, 0.75, 0.75, 0.3, 0.3], [1.0, 1.0, 1.0, 1.0, 0.5, 0.5]];

/// Cuál de `MARGINS` son estos, si son alguno. Los archivos los guardan a veces redondeados.
pub fn margins_named(margins: &[f32; 6]) -> Option<usize> {
    MARGINS.iter().position(|m| m.iter().zip(margins).take(4).all(|(a, b)| (a - b).abs() < 0.006))
}

/// Lo que hay que pedirle al motor para pasar de unos ajustes a otros, o nada si son iguales. Con
/// `drop`, el área que se conservaba del archivo deja su sitio a la nueva o se quita.
pub fn changes(from: &PrintSettings, to: &PrintSettings, drop: bool) -> Option<Json> {
    let mut p = serde_json::Map::new();
    let mut set = |key: &str, value: Json| {
        p.insert(key.into(), value);
    };
    if from.orientation != to.orientation {
        set("orientation", if to.orientation == Orientation::Landscape { "landscape" } else { "portrait" }.into());
    }
    if from.paper != to.paper {
        set("paper", to.paper.as_str().into());
    }
    if from.margins != to.margins {
        for (key, value) in ["left", "right", "top", "bottom", "header", "footer"].iter().zip(to.margins) {
            set(key, value.into());
        }
    }
    if (from.fit_to, from.scale) != (to.fit_to, to.scale) {
        // El motor quita el ajuste a páginas al recibir la escala, y por eso va una cosa o la otra.
        match to.fit_to {
            Some((wide, tall)) => {
                set("fitWidth", wide.into());
                set("fitHeight", tall.into());
            }
            None => set("scale", to.scale.into()),
        }
    }
    if from.print_area != to.print_area || drop {
        set("printArea", to.print_area.map(|r| r.a1()).unwrap_or_default().into());
    }
    if from.title_rows != to.title_rows {
        set("titleRows", to.title_rows.map(|(a, b)| RangeRef::rows(a, b).a1()).unwrap_or_default().into());
    }
    if from.title_cols != to.title_cols {
        set("titleCols", to.title_cols.map(|(a, b)| RangeRef::cols(a, b).a1()).unwrap_or_default().into());
    }
    if from.header != to.header {
        set("header", to.header.as_str().into());
    }
    if from.footer != to.footer {
        set("footer", to.footer.as_str().into());
    }
    (!p.is_empty()).then_some(Json::Object(p))
}

/// Las filas o columnas de un texto como «1:2», «A:B», «2» o «B».
pub fn lines(text: &str, columns: bool) -> Option<(u32, u32)> {
    let text = text.trim().replace('$', "").to_uppercase();
    let (a, b) = text.split_once(':').unwrap_or((&text, &text));
    let (a, b) = (a.trim(), b.trim());
    let right = |s: &str| !s.is_empty() && s.chars().all(|c| if columns { c.is_ascii_alphabetic() } else { c.is_ascii_digit() });
    if !right(a) || !right(b) {
        return None;
    }
    let r = RangeRef::parse(&format!("{a}:{b}"))?;
    Some(if columns { (r.start.col, r.end.col) } else { (r.start.row, r.end.row) })
}

/// Lo que se puede poner en un encabezado, con el código que usa el archivo.
pub fn fields() -> [(char, String); 6] {
    [('P', t!("Page Number")), ('N', t!("Number of Pages")), ('A', t!("Sheet Name")), ('F', t!("File Name")), ('D', t!("Date")), ('T', t!("Time"))]
}

/// Cómo se ve ese código mientras se escribe.
pub fn field(code: char) -> Option<String> {
    let name = match code {
        'P' => t!("Number"),
        'N' => t!("Total"),
        'A' => t!("Sheet"),
        'F' => t!("File"),
        'Z' => t!("Folder"),
        'D' => t!("Date"),
        'T' => t!("Time"),
        'G' => t!("Image"),
        _ => return None,
    };
    Some(format!("[{name}]"))
}

/// Un trozo de encabezado: texto, un dato o un código de letra, tamaño o color, que no se enseña.
enum Piece {
    Text(char),
    Field(char),
    Look(String),
}

fn pieces(raw: &str) -> Vec<Piece> {
    let chars: Vec<char> = raw.chars().collect();
    let (mut list, mut i) = (Vec::new(), 0);
    while i < chars.len() {
        if chars[i] != '&' {
            list.push(Piece::Text(chars[i]));
            i += 1;
            continue;
        }
        let Some(&code) = chars.get(i + 1) else { break };
        let rest = &chars[i + 2..];
        let more = match code {
            '&' => {
                list.push(Piece::Text('&'));
                i += 2;
                continue;
            }
            '"' => rest.iter().position(|c| *c == '"').map_or(rest.len(), |p| p + 1),
            'K' | 'k' => rest.len().min(6),
            '0'..='9' => rest.iter().take_while(|c| c.is_ascii_digit()).count(),
            _ => 0,
        };
        let code = code.to_ascii_uppercase();
        list.push(if field(code).is_some() { Piece::Field(code) } else { Piece::Look(chars[i..i + 2 + more].iter().collect()) });
        i += 2 + more;
    }
    list
}

fn shown(raw: &str) -> String {
    pieces(raw).into_iter().fold(String::new(), |mut text, piece| {
        match piece {
            Piece::Text(c) => text.push(c),
            Piece::Field(code) => text += &field(code).unwrap_or_default(),
            Piece::Look(_) => {}
        }
        text
    })
}

/// El texto corregido, con la letra que tenía al principio.
fn rewritten(raw: &str, text: &str) -> String {
    if text == shown(raw) {
        return raw.to_string();
    }
    if text.is_empty() {
        return String::new();
    }
    let looks: Vec<String> = pieces(raw).into_iter().map_while(|p| if let Piece::Look(code) = p { Some(code) } else { None }).collect();
    let mut out = looks.concat();
    // «&8» seguido de «2026» se leería como un tamaño de 82026.
    if looks.last().is_some_and(|l| l[1..].chars().all(|c| c.is_ascii_digit())) && text.starts_with(|c: char| c.is_ascii_digit()) {
        out.push(' ');
    }
    let names: Vec<(char, String)> = ['P', 'N', 'A', 'F', 'Z', 'D', 'T', 'G'].into_iter().filter_map(|c| Some((c, field(c)?))).collect();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if let Some((code, name)) = names.iter().find(|(_, name)| rest.starts_with(name.as_str())) {
            out.push('&');
            out.push(*code);
            rest = &rest[name.len()..];
            continue;
        }
        out.push(c);
        if c == '&' {
            out.push('&');
        }
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// La izquierda, el centro y la derecha de un encabezado o un pie, como se escriben.
pub fn header_texts(spec: &str) -> [String; 3] {
    split_header_footer(spec).map(|raw| shown(&raw))
}

/// El encabezado con esos textos. Lo que no cambia se queda como estaba en el archivo.
pub fn header(spec: &str, texts: &[String; 3]) -> String {
    if *texts == header_texts(spec) {
        return spec.to_string();
    }
    let raw = split_header_footer(spec);
    join_header_footer(&std::array::from_fn(|i| rewritten(&raw[i], &texts[i])))
}

/// Excel no admite más en un encabezado.
pub const LONGEST_HEADER: usize = 255;

fn place(variable: &str) -> String {
    let set = |v: &str| std::env::var(v).ok().filter(|v| !v.is_empty());
    let value = set("LC_ALL").or_else(|| set(variable)).unwrap_or_else(i18n::region_tag);
    let value = value.split(['.', '@']).next().unwrap_or_default().to_string();
    value.rsplit(['_', '-']).next().unwrap_or_default().to_uppercase()
}

/// Dónde se usa a diario el papel Carta y no el A4, según Unicode (CLDR), como en Leaf.
const LETTER: [&str; 14] = ["BZ", "CA", "CL", "CO", "CR", "GT", "MX", "NI", "PA", "PH", "PR", "SV", "US", "VE"];

/// El papel de un libro nuevo.
pub fn usual_paper() -> &'static str {
    if LETTER.contains(&place("LC_PAPER").as_str()) { "Letter" } else { "A4" }
}

/// Si las medidas se escriben en pulgadas.
pub fn in_inches() -> bool {
    place("LC_MEASUREMENT") == "US"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_keeps_its_letter_when_its_text_changes() {
        let spec = "&L&\"Arial,Bold\"&8Informe && más&C&P de &N&R&K01+049&A";
        let page = field('P').unwrap();
        let mut texts = header_texts(spec);
        assert_eq!(texts[0], "Informe & más");
        assert!(texts[1].starts_with(&page) && texts[2] == field('A').unwrap());
        assert_eq!(header(spec, &texts), spec);
        texts[0] = "2026 & 2027".into();
        assert_eq!(header(spec, &texts), "&L&\"Arial,Bold\"&8 2026 && 2027&C&P de &N&R&K01+049&A");
        texts[0].clear();
        texts[1] = format!("{page}/7");
        assert_eq!(header(spec, &texts), "&C&P/7&R&K01+049&A");
        // Sin sección, el texto va en el centro.
        assert_eq!(header_texts("Hola")[1], "Hola");
        assert_eq!(header("", &Default::default()), "");
    }

    #[test]
    fn rows_and_columns_are_read_as_people_write_them() {
        assert_eq!(lines("1:2", false), Some((0, 1)));
        assert_eq!(lines(" $3 ", false), Some((2, 2)));
        assert_eq!(lines("a:b", true), Some((0, 1)));
        for (text, columns) in [("A1", false), ("A:B", false), ("1:2", true), ("", false), ("1:", false), ("0:2", false)] {
            assert_eq!(lines(text, columns), None, "{text}");
        }
    }

    #[test]
    fn another_scale_is_told_apart_from_what_the_file_had() {
        let mut s = PrintSettings { fit_to: Some((2, 3)), scale: 80, ..Default::default() };
        assert_eq!(Fit::of(&s), Fit::Kept);
        Fit::Kept.apply(&mut s, 50);
        assert_eq!((s.fit_to, s.scale), (Some((2, 3)), 80));
        for fit in [Fit::Columns, Fit::Page, Fit::Actual, Fit::Percent] {
            fit.apply(&mut s, 50);
            assert_eq!(Fit::of(&s), fit);
        }
        assert_eq!(s.scale, 50);
    }
}
