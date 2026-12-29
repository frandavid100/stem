//! Lo que se teclea y lo que se ve, frente a lo que guarda el motor: idioma de las fórmulas,
//! decimales y fechas de la región.
use crate::{functions_es::NAMES, local};
use gridcraft_core::{CellRef, Region, parse};
use gridcraft_engine::formula::{self, FormulaLocale, ParseError, lexer};
use gridcraft_model::Workbook;

fn english_name(local: &str) -> Option<&'static str> {
    NAMES.iter().find(|(_, es)| formula::same_name(es, local)).map(|(en, _)| *en)
}

/// El nombre de una función como se enseña en este idioma.
pub fn local_name(english: &str, locale: FormulaLocale) -> &str {
    if locale != FormulaLocale::Es {
        return english;
    }
    NAMES.iter().find(|(en, _)| en.eq_ignore_ascii_case(english)).map_or(english, |(_, es)| es)
}

/// Cambia los nombres de función de `body` (sin `=`) y deja el resto como está.
fn rename(body: &str, locale: FormulaLocale, name: impl Fn(&str) -> Option<String>) -> String {
    let Ok(tokens) = lexer::tokenize_locale(body, locale) else { return body.to_string() };
    let (mut out, mut from) = (String::new(), 0);
    for token in tokens {
        if !matches!(token.tok, lexer::Tok::Func(_)) {
            continue;
        }
        let Some(text) = body.get(token.start..token.end) else { continue };
        let bare = text.trim_end_matches('(').trim_end();
        if let Some(new) = name(bare) {
            out.push_str(&body[from..token.start]);
            out.push_str(&new);
            from = token.start + bare.len();
        }
    }
    out.push_str(&body[from..]);
    out
}

/// Una fórmula guardada (`=SUM(A1,B2)`), como se edita aquí (`=SUMA(A1;B2)`).
pub fn display(text: &str, locale: FormulaLocale, wb: &Workbook, sheet: usize) -> String {
    let Some(body) = text.strip_prefix('=').filter(|_| locale != FormulaLocale::En) else { return text.to_string() };
    let known = |name: &str| wb.name(name, sheet).is_some() || wb.table(name).is_some();
    let shown = formula::parse(body).and_then(|e| formula::print_input(&e, locale, known));
    match shown {
        Ok(shown) => {
            let shown = rename(&shown, locale, |n| Some(local_name(n, locale).to_string()));
            format!("={}", if locale == FormulaLocale::Es { local::formula_to_spanish(&shown) } else { shown })
        }
        Err(_) => text.to_string(),
    }
}

/// «enero 2027», «enero de 2027» y «15 de enero», escritos como los entiende el motor, que ya sabe
/// leer «15 de enero de 2027».
fn month_date(text: &str, region: &Region) -> Option<String> {
    let words: Vec<&str> = text.split_whitespace().filter(|w| *w != "de" && *w != "del").collect();
    let &[a, b] = words.as_slice() else { return None };
    let digits = |w: &str, len: std::ops::RangeInclusive<usize>| len.contains(&w.len()) && w.bytes().all(|b| b.is_ascii_digit());
    let is = region.month_from_name(a).is_some() && digits(b, 4..=4) || digits(a, 1..=2) && region.month_from_name(b).is_some();
    is.then(|| format!("{a}-{b}"))
}

/// Lo tecleado, como lo entiende el motor. El error es de una fórmula que no se puede leer.
pub fn canonical(
    text: &str,
    locale: FormulaLocale,
    region: &Region,
    wb: &Workbook,
    sheet: usize,
    cell: CellRef,
) -> Result<String, ParseError> {
    let is_text = wb.sheet(sheet).is_some_and(|sh| wb.styles.get(sh.style_id(cell)).num_fmt.as_str() == "@");
    if is_text || text.starts_with('\'') {
        return Ok(text.to_string());
    }
    if let Some(value) = local::typed(text).filter(|_| locale == FormulaLocale::Es) {
        return Ok(value.to_string());
    }
    let date = month_date(text, region);
    let text = date.as_deref().unwrap_or(text);
    if let Some(typed) = parse::canonical_typed_input(text, wb.date_system, region) {
        return Ok(typed);
    }
    if !text.starts_with('=') {
        // `-A1` y `+A1` son fórmulas; si no se pueden leer, son texto.
        if parse::starts_formula(text) && text.parse::<f64>().is_err() {
            return Ok(canonical(&format!("={text}"), locale, region, wb, sheet, cell).unwrap_or_else(|_| format!("'{text}")));
        }
        return Ok(text.to_string());
    }
    let known = |name: &str| wb.name(name, sheet).is_some() || wb.table(name).is_some();
    let body = if locale == FormulaLocale::Es { rename(&local::formula_from_spanish(text[1..].trim()), locale, |n| english_name(n).map(str::to_string)) } else { text[1..].to_string() };
    // Como Excel, cierra los paréntesis que falten al final.
    let expr = formula::parse_closing_parens(&format!("={body}"), |t| formula::parse_input(t, locale, known))?;
    Ok(format!("={}", formula::print(&expr)))
}

/// Un rango nombrado en una fórmula que se está escribiendo: dónde está en el texto (bytes), en
/// qué hoja y qué celdas.
pub struct Mention {
    pub start: usize,
    pub end: usize,
    pub sheet: Option<String>,
    pub range: gridcraft_core::RangeRef,
}

pub fn mentions(text: &str, locale: FormulaLocale) -> Vec<Mention> {
    use lexer::Tok;
    let Some(body) = text.strip_prefix('=') else { return Vec::new() };
    // Una fórmula a medias puede no tener cierre de comillas: entonces no se marca nada.
    let Ok(tokens) = lexer::tokenize_locale(body, locale) else { return Vec::new() };
    let (mut out, mut i): (Vec<Mention>, usize) = (Vec::new(), 0);
    let mut sheet: Option<(String, usize)> = None;
    while i < tokens.len() {
        match &tokens[i].tok {
            Tok::Sheet(name, _) => sheet = Some((name.clone(), tokens[i].start)),
            Tok::Word(_) | Tok::Number(_) => {
                let start = tokens[i].start;
                let mut end = tokens[i].end;
                if matches!(tokens.get(i + 1), Some(t) if t.tok == Tok::Colon)
                    && matches!(tokens.get(i + 2), Some(t) if matches!(t.tok, Tok::Word(_) | Tok::Number(_)))
                {
                    end = tokens[i + 2].end;
                    i += 2;
                }
                let of = sheet.take();
                if let Some(range) = gridcraft_core::RangeRef::parse(&body[start..end].replace('$', "")) {
                    let from = of.as_ref().map_or(start, |s| s.1);
                    out.push(Mention { start: from + 1, end: end + 1, sheet: of.map(|s| s.0), range });
                }
            }
            _ => sheet = None,
        }
        i += 1;
    }
    out
}

/// Funciones cuyo nombre empieza así, con su firma, para completar lo que se escribe.
pub fn completions(prefix: &str, locale: FormulaLocale) -> Vec<(String, &'static str)> {
    let prefix = prefix.to_uppercase();
    let mut out: Vec<_> = gridcraft_engine::functions::all()
        .iter()
        .map(|f| (local_name(f.name, locale).to_string(), f.signature))
        .filter(|(name, _)| name.starts_with(&prefix))
        .collect();
    out.sort();
    out.truncate(8);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enter(text: &str) -> Result<String, ParseError> {
        canonical(text, FormulaLocale::Es, gridcraft_core::region::lookup("es-ES"), &Workbook::new(), 0, CellRef::new(9, 9))
    }

    #[test]
    fn months_written_with_spaces_are_dates() {
        for (typed, stored) in [("enero 2027", "Jan-2027"), ("Enero de 2027", "Jan-2027"), ("ene 2027", "Jan-2027"), ("15 de enero", "15-Jan"), ("3 mar", "3-mar")] {
            assert_eq!(enter(typed).unwrap(), stored);
        }
        for text in ["mayo 1", "enero 27", "enero", "2027 enero", "3 mayores", "Hotel de 2027"] {
            assert_eq!(enter(text).unwrap(), text);
        }
    }

    #[test]
    fn spanish_formulas_are_stored_in_english_and_come_back() {
        for (es, en) in [
            ("=SUMA(A1:A3;1,5)", "=SUM(A1:A3,1.5)"),
            ("=SI.ERROR(BUSCARX(A1;B:B;C:C);\"no\")", "=IFERROR(XLOOKUP(A1,B:B,C:C),\"no\")"),
            ("=SI(Y(A1>1;NO(B1));VERDADERO;FALSO)", "=IF(AND(A1>1,NOT(B1)),TRUE,FALSE)"),
            ("=AÑO(HOY())", "=YEAR(TODAY())"),
            ("=SI.ERROR(A1;#N/D)", "=IFERROR(A1,#N/A)"),
        ] {
            assert_eq!(enter(es).unwrap(), en);
            assert_eq!(display(en, FormulaLocale::Es, &Workbook::new(), 0), es);
        }
    }

    #[test]
    fn ranges_in_a_formula_are_found() {
        let text = "=SUMA(A1:B2;'Hoja 2'!$C$3)+5";
        let found = mentions(text, FormulaLocale::Es);
        let seen: Vec<_> = found.iter().map(|m| (&text[m.start..m.end], m.sheet.as_deref(), m.range.a1())).collect();
        assert_eq!(seen, [("A1:B2", None, "A1:B2".into()), ("'Hoja 2'!$C$3", Some("Hoja 2"), "C3".into())]);
    }

    #[test]
    fn typed_values_follow_the_region() {
        assert_eq!(enter("1.234,5").unwrap(), "1,234.5");
        assert_eq!(enter("25/9/2026").unwrap(), "9/25/2026");
        assert_eq!(enter("hola").unwrap(), "hola");
        assert_eq!(enter("=SUMA(1;2").unwrap(), "=SUM(1,2)");
        assert!(enter("=SUMA(1;;*").is_err());
    }

    #[test]
    fn no_spanish_name_hides_another_function() {
        for (en, es) in NAMES {
            if en != es && gridcraft_engine::functions::lookup(es).is_some() {
                assert!(NAMES.iter().any(|(e, l)| e == es && l != e), "{es} es a la vez {en} y otra función");
            }
        }
    }
}
