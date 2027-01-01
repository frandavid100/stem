//! Los formatos de número que escribe uno mismo. El archivo los guarda a la americana (`#,##0.00`); aquí
//! se escriben con el separador decimal y las letras de la región, como en Excel (`#.##0,00`, `dd/mm/aaaa`).
use gridcraft_core::{Region, Value};
use gridcraft_model::{StyleId, Workbook};
use std::collections::{BTreeMap, HashMap};

/// Lo que puede tener Excel en un formato.
const LONGEST: usize = 255;
const COLORS: [(&str, &str); 8] = [("Black", "Negro"), ("Blue", "Azul"), ("Cyan", "Aguamarina"), ("Green", "Verde"), ("Magenta", "Fucsia"), ("Red", "Rojo"), ("White", "Blanco"), ("Yellow", "Amarillo")];

/// Un trozo del formato: lo que va entre comillas, entre corchetes o detrás de una barra no es lo mismo que lo demás.
enum Piece<'a> {
    /// Tal cual, con sus comillas o su barra.
    Literal(&'a str),
    /// Lo de dentro de unos corchetes.
    Bracket(&'a str),
    /// Letras seguidas.
    Word(&'a str),
    Other(char),
}

/// `None` si unas comillas o un corchete no se cierran, o falta lo que iba detrás de una barra.
fn pieces(code: &str) -> Option<Vec<Piece<'_>>> {
    let mut out = Vec::new();
    let mut rest = code;
    while let Some(c) = rest.chars().next() {
        let (piece, len) = match c {
            '"' => {
                let end = rest[1..].find('"')? + 2;
                (Piece::Literal(&rest[..end]), end)
            }
            '[' => {
                let end = rest.find(']')?;
                (Piece::Bracket(&rest[1..end]), end + 1)
            }
            '\\' | '_' | '*' => {
                let end = 1 + rest[1..].chars().next()?.len_utf8();
                (Piece::Literal(&rest[..end]), end)
            }
            _ if c.is_alphabetic() => {
                let special = ["AM/PM", "A/P"].into_iter().find(|s| rest.get(..s.len()).is_some_and(|t| t.eq_ignore_ascii_case(s)));
                let end = special.map_or_else(|| rest.find(|c: char| !c.is_alphabetic()).unwrap_or(rest.len()), str::len);
                // «mm AM/PM» sin el espacio.
                let end = if special.is_none() { ["AM/PM", "A/P"].iter().filter_map(|s| rest.to_ascii_uppercase().find(s).filter(|&i| i > 0 && i < end)).min().unwrap_or(end) } else { end };
                (Piece::Word(&rest[..end]), end)
            }
            _ => (Piece::Other(c), c.len_utf8()),
        };
        out.push(piece);
        rest = &rest[len..];
    }
    Some(out)
}

fn is_spanish(region: &Region) -> bool {
    region.tag.starts_with("es")
}

/// El decimal y el de miles, cambiados por los de la región o al revés. Solo si la región usa la coma
/// como decimal: un espacio o un apóstrofo de miles no se distinguirían de los que se escriben.
fn swap(c: char, region: &Region) -> char {
    match c {
        '.' if region.decimal == ',' => ',',
        ',' if region.decimal == ',' => '.',
        c => c,
    }
}

/// El formato guardado, como se escribe en esta región.
pub fn shown(code: &str, region: &Region) -> String {
    let Some(pieces) = pieces(code) else { return code.to_string() };
    let sections = pieces.split(|p| matches!(p, Piece::Other(';')));
    sections.map(|section| shown_section(section, region)).collect::<Vec<_>>().join(";")
}

fn shown_section(section: &[Piece], region: &Region) -> String {
    let mut out = String::new();
    for (i, piece) in section.iter().enumerate() {
        match piece {
            Piece::Literal(text) => out.push_str(text),
            Piece::Bracket(text) => out.push_str(&format!("[{}]", bracket(text, region, false))),
            Piece::Word(word) if is_spanish(region) && !is_half_day(word) => out.push_str(&word.replace('y', "a").replace('Y', "A")),
            Piece::Word(word) => out.push_str(word),
            Piece::Other(c) => out.push(separator(section, i, *c, region)),
        }
    }
    out
}

/// Tiene sitio para las cifras de un número, sin contar los decimales de los segundos.
fn has_digits(section: &[Piece]) -> bool {
    section.iter().enumerate().any(|(i, piece)| {
        let before = section[..i].iter().rev().find(|p| !matches!(p, Piece::Other('.' | ',' | '0')));
        let seconds = before.is_some_and(|p| matches!(p, Piece::Word(w) | Piece::Bracket(w) if w.ends_with(['s', 'S'])));
        matches!(piece, Piece::Other('0' | '#' | '?')) && !seconds
    })
}

/// En una fecha, una coma es una coma, salvo la de los decimales de los segundos.
fn separator(section: &[Piece], at: usize, c: char, region: &Region) -> char {
    if has_digits(section) || matches!(section.get(at + 1), Some(Piece::Other('0'))) { swap(c, region) } else { c }
}

fn is_half_day(word: &str) -> bool {
    word.contains('/')
}

fn bracket(text: &str, region: &Region, typed: bool) -> String {
    if text.starts_with(['<', '>', '=']) {
        return text.chars().map(|c| swap(c, region)).collect();
    }
    let color = COLORS.iter().find(|(en, es)| text.eq_ignore_ascii_case(en) || typed && text.to_lowercase() == es.to_lowercase());
    match color {
        Some((en, es)) => if typed || !is_spanish(region) { en } else { es }.to_string(),
        None => text.to_string(),
    }
}

/// Lo que se ha escrito, como se guarda, o `None` si no es un formato. Las palabras sueltas se ponen entre
/// comillas: sin ellas, Excel daría el archivo por dañado.
pub fn typed(text: &str, region: &Region) -> Option<String> {
    let pieces = pieces(text)?;
    let sections = || pieces.split(|p| matches!(p, Piece::Other(';')));
    if text.trim().is_empty() || sections().count() > 4 {
        return None;
    }
    let mut out = Vec::new();
    for section in sections() {
        // Con cifras, una letra suelta es texto («0 m» son metros), salvo en los segundos con decimales.
        let digits = has_digits(section);
        let eras = section.iter().any(|p| matches!(p, Piece::Bracket(b) if b.starts_with('$')));
        let mut code = String::new();
        for (i, piece) in section.iter().enumerate() {
            match piece {
                Piece::Literal(text) => code.push_str(text),
                Piece::Bracket(text) => code.push_str(&format!("[{}]", bracket(text, region, true))),
                Piece::Word(word) => {
                    let exponent = word.eq_ignore_ascii_case("e") && matches!(section.get(i + 1), Some(Piece::Other('+' | '-')));
                    let general = word.eq_ignore_ascii_case("general") || word.to_lowercase() == "estándar";
                    if general {
                        code.push_str("General");
                    } else if is_half_day(word) || digits && exponent {
                        code.push_str(word);
                    } else if let Some(date) = date_letters(word, region, eras).filter(|_| !digits) {
                        code.push_str(&date);
                    } else {
                        code.push_str(&format!("\"{word}\""));
                    }
                }
                Piece::Other(c) => code.push(separator(section, i, *c, region)),
            }
        }
        out.push(code);
    }
    // Dos palabras seguidas, en unas solas comillas.
    let code = out.join(";").replace("\" \"", " ");
    (code.chars().count() <= LONGEST).then_some(code)
}

fn date_letters(word: &str, region: &Region, eras: bool) -> Option<String> {
    let mut out = String::new();
    for c in word.chars() {
        match c.to_ascii_lowercase() {
            'd' | 'm' | 'y' | 'h' | 's' => out.push(c),
            'a' if is_spanish(region) => out.push(if c == 'a' { 'y' } else { 'Y' }),
            'e' | 'g' | 'b' | 'a' | 'r' if eras => out.push(c),
            _ => return None,
        }
    }
    Some(out)
}

/// Los formatos del libro que no están en `known`, del más usado al menos.
pub fn in_book(wb: &Workbook, known: &[String], most: usize) -> Vec<String> {
    let mut styles: HashMap<StyleId, usize> = HashMap::new();
    for (_, cell) in wb.sheets.iter().flat_map(|s| s.cells.iter()) {
        *styles.entry(cell.style).or_default() += 1;
    }
    let mut found: BTreeMap<&str, usize> = BTreeMap::new();
    for (style, n) in styles {
        let code = wb.styles.get(style).num_fmt.as_str();
        if !code.is_empty() && !known.iter().any(|k| k == code) {
            *found.entry(code).or_default() += n;
        }
    }
    let mut found: Vec<_> = found.into_iter().collect();
    found.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    found.into_iter().take(most).map(|(code, _)| code.to_string()).collect()
}

/// Formatos que no están en el menú, con un valor que los enseña bien.
pub fn examples() -> [(&'static str, Value); 6] {
    [
        ("00000", Value::Number(42.0)),
        ("#,##0;[Red]-#,##0", Value::Number(-1234.0)),
        ("0.0,,\" M\"", Value::Number(2_500_000.0)),
        ("yyyy-mm-dd", Value::Number(46388.0)),
        ("mmmm yyyy", Value::Number(46388.0)),
        ("[h]:mm", Value::Number(1.5)),
    ]
}

#[cfg(test)]
mod tests {
    use super::{examples, shown, typed};
    use gridcraft_core::Region;

    fn region(tag: &str) -> &'static Region {
        gridcraft_core::region::find(tag).unwrap()
    }

    #[test]
    fn a_format_is_written_as_in_the_region() {
        let (es, us) = (region("es-ES"), region("en-US"));
        for (code, here) in [
            ("#,##0.00", "#.##0,00"),
            ("dd/mm/yyyy", "dd/mm/aaaa"),
            ("h:mm AM/PM", "h:mm AM/PM"),
            ("[Red]-0.0%;[>=1.5]0", "[Rojo]-0,0%;[>=1,5]0"),
            ("General\" kg\"", "General\" kg\""),
            ("mm:ss.00", "mm:ss,00"),
            ("0.00E+00", "0,00E+00"),
            ("_-* #,##0.00\\ \"€\"_-;_-@_-", "_-* #.##0,00\\ \"€\"_-;_-@_-"),
            ("[$-F800]dddd, mmmm dd, yyyy", "[$-F800]dddd, mmmm dd, aaaa"),
        ] {
            assert_eq!(shown(code, es), here);
            assert_eq!(typed(here, es).as_deref(), Some(code));
            assert_eq!(shown(code, us), code);
            assert_eq!(typed(code, us).as_deref(), Some(code));
        }
        for (code, _) in examples() {
            assert_eq!(typed(&shown(code, es), es).as_deref(), Some(code));
        }
    }

    #[test]
    fn loose_words_become_text() {
        let es = region("es-ES");
        for (here, code) in [("0 kg", "0 \"kg\""), ("0 m", "0 \"m\""), ("0,5 días", "0.5 \"días\""), ("Estándar", "General"), ("0 por hora", "0 \"por hora\""), ("d \"de\" mmmm", "d \"de\" mmmm"), ("d de mmmm", "d \"de\" mmmm")] {
            assert_eq!(typed(here, es).as_deref(), Some(code), "{here}");
        }
    }

    #[test]
    fn the_formats_of_the_book_come_by_use() {
        let mut doc = crate::document::Document::blank("Prueba".into());
        for (range, code) in [("A1:A3", "0.0\" kg\""), ("B1", "mmm-yy"), ("C1:C9", "0%")] {
            doc.run("range.setValues", serde_json::json!({"range": range, "values": vec![[1]; 9]})).unwrap();
            doc.run("home.numberFormat", serde_json::json!({"range": range, "code": code})).unwrap();
        }
        let known = ["General", "0%"].map(String::from);
        assert_eq!(super::in_book(doc.wb(), &known, 5), ["0.0\" kg\"", "mmm-yy"]);
        assert_eq!(super::in_book(doc.wb(), &known, 1).len(), 1);
    }

    #[test]
    fn what_is_not_a_format_is_refused() {
        let es = region("es-ES");
        for text in ["", "0 \"kg", "[Rojo0", "0\\", "0;0;0;@;0"] {
            assert_eq!(typed(text, es), None, "{text}");
        }
        assert_eq!(typed(&"0".repeat(256), es), None);
    }
}
