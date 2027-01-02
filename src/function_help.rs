//! Qué hace cada función y qué argumentos pide, para enseñarlo al escribir una fórmula y en la
//! lista de todas. El motor lo trae en inglés; en español está en `data/`.
use crate::formula_text::local_name;
use gridcraft_engine::{cmd::formulas, formula::FormulaLocale, functions::params};
use std::sync::LazyLock;

const TEXTS: &str = include_str!("../data/function-help-es.txt");
const ARGUMENTS: &str = include_str!("../data/function-arguments-es.txt");
const ARGUMENT_TEXTS: &str = include_str!("../data/argument-help-es.txt");

fn line(data: &'static str, key: &str) -> Option<&'static str> {
    data.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('|'))
}

/// Una función, como la describe el motor.
pub struct Function {
    pub name: String,
    category: String,
    signature: String,
    description: String,
}

/// Todas, también las que el motor calcula aparte (`SUBTOTAL`, `LET`…).
pub static FUNCTIONS: LazyLock<Vec<Function>> = LazyLock::new(|| {
    let text = |f: &serde_json::Value, key: &str| f[key].as_str().unwrap_or_default().to_string();
    let read = |f| Function { name: text(&f, "name"), category: text(&f, "category"), signature: text(&f, "signature"), description: text(&f, "description") };
    formulas::function_list().into_iter().map(read).collect()
});

/// Un trozo de la firma de una función; `current` es el argumento que se está escribiendo.
#[derive(Debug, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    pub current: bool,
}

pub struct Help {
    pub signature: Vec<Part>,
    pub text: String,
}

fn argument(name: &str, locale: FormulaLocale) -> String {
    if locale != FormulaLocale::Es {
        return name.to_string();
    }
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    line(ARGUMENTS, name).map(str::to_string).or_else(|| line(ARGUMENTS, base).map(|es| format!("{es}{}", &name[base.len()..]))).unwrap_or_else(|| name.to_string())
}

/// La firma, con los argumentos repetidos que hagan falta para enseñar el que toca.
fn signature(f: &Function, at: Option<usize>, locale: FormulaLocale) -> Vec<Part> {
    let spec = params::Params::parse(&f.signature);
    let fields = spec.fields(at.map_or(0, |at| at + 1));
    let separator = if locale == FormulaLocale::Es { "; " } else { ", " };
    let plain = |text: String| Part { text, current: false };
    let mut out = vec![plain(format!("{}(", local_name(&f.name, locale)))];
    let mut skipped = false;
    let (repeat_end, tail) = spec.repeat.map_or((usize::MAX, 0), |(start, len)| (start + len, spec.params.len() - start - len));
    let last_repeated = fields.len() - tail.min(fields.len());
    let run = spec.repeat.map_or(0, |(_, len)| len);
    for (i, p) in fields.iter().enumerate() {
        if i > 0 && !skipped {
            out.push(plain(separator.to_string()));
        }
        // De muchos argumentos iguales se enseñan los primeros y los últimos.
        if i >= repeat_end && i + 2 * run < last_repeated {
            if !skipped {
                out.push(plain("…".to_string()));
                out.push(plain(separator.to_string()));
            }
            skipped = true;
            continue;
        }
        skipped = false;
        let name = argument(&p.name, locale);
        out.push(Part { text: if p.optional { format!("[{name}]") } else { name }, current: at == Some(i) });
        if spec.repeat.is_some() && i + 1 == last_repeated {
            out.push(plain(format!("{separator}…")));
        }
    }
    out.push(plain(")".to_string()));
    out
}

fn text(f: &'static Function, locale: FormulaLocale) -> &'static str {
    Some(&f.name).filter(|_| locale == FormulaLocale::Es).and_then(|name| line(TEXTS, name)).unwrap_or(&f.description)
}

fn find(name: &str, locale: FormulaLocale) -> Option<&'static Function> {
    let name = name.to_uppercase();
    let all = &*FUNCTIONS;
    all.iter().find(|f| local_name(&f.name, locale) == name).or_else(|| all.iter().find(|f| f.name == name))
}

/// Lo que hace una función, por su nombre en el idioma de las fórmulas.
pub fn about(name: &str, locale: FormulaLocale) -> Option<&'static str> {
    find(name, locale).map(|f| text(f, locale))
}

/// La función en la que está el cursor, con el argumento que toca. `before` es la fórmula hasta ahí;
/// el número es dónde empieza el nombre, en caracteres.
pub fn inside(before: &str, locale: FormulaLocale) -> Option<(usize, Help)> {
    if !before.starts_with('=') {
        return None;
    }
    let separator = if locale == FormulaLocale::Es { ';' } else { ',' };
    // Cada paréntesis abierto: el nombre que lleva delante, dónde empieza y las comas que van.
    let mut open: Vec<(String, usize, usize)> = Vec::new();
    let (mut quote, mut braces, mut brackets) = (None, 0usize, 0usize);
    let (mut word, mut start) = (String::new(), 0);
    for (i, c) in before.chars().enumerate() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        if c.is_alphanumeric() || matches!(c, '.' | '_') {
            if word.is_empty() {
                start = i;
            }
            word.push(c);
            continue;
        }
        match c {
            '"' => quote = Some(c),
            '\'' if brackets == 0 => quote = Some(c),
            '[' => brackets += 1,
            ']' => brackets = brackets.saturating_sub(1),
            '{' => braces += 1,
            '}' => braces = braces.saturating_sub(1),
            '(' => open.push((std::mem::take(&mut word), start, 0)),
            ')' => drop(open.pop()),
            c if c == separator && braces == 0 && brackets == 0 => {
                if let Some(call) = open.last_mut() {
                    call.2 += 1;
                }
            }
            _ => {}
        }
        word.clear();
    }
    // Un paréntesis sin nombre solo agrupa: se sigue dentro de la función de fuera.
    let (name, start, at) = open.iter().rev().find(|(name, ..)| !name.is_empty())?;
    let f = find(name, locale)?;
    let spec = params::Params::parse(&f.signature);
    let param = spec.fields(at + 1).get(*at).map(|p| p.base().to_string()).filter(|p| !p.is_empty());
    let help = param.and_then(|p| if locale == FormulaLocale::Es { line(ARGUMENT_TEXTS, &format!("{}|{p}", f.name)) } else { params::describe(&f.name, &p) });
    Some((*start, Help { signature: signature(f, Some(*at), locale), text: help.unwrap_or_else(|| text(f, locale)).to_string() }))
}

pub struct Entry {
    pub name: String,
    pub signature: String,
    pub text: &'static str,
    pub category: String,
    search: String,
}

impl Entry {
    /// Cuánto se parece a lo que se busca (menos es mejor), o nada si no tiene que ver.
    pub fn matches(&self, search: &str) -> Option<u8> {
        let search = fold(search);
        let name = fold(&self.name);
        let words = || search.split_whitespace();
        if name.starts_with(search.trim()) {
            Some(u8::from(name != search.trim()))
        } else if words().all(|w| name.contains(w)) {
            Some(2)
        } else {
            words().all(|w| self.search.contains(w)).then_some(3)
        }
    }
}

/// Sin mayúsculas ni tildes.
fn fold(text: &str) -> String {
    text.to_lowercase().chars().map(|c| match c { 'á' => 'a', 'é' => 'e', 'í' => 'i', 'ó' => 'o', 'ú' | 'ü' => 'u', c => c }).collect()
}

/// Lo que se encuentra en la lista: todo menos lo que Stem no puede calcular. Las funciones que
/// solo están por los libros antiguos van al final.
fn section(f: &Function) -> Option<usize> {
    Some(match f.category.as_str() {
        _ if matches!(f.name.as_str(), "WEBSERVICE" | "FILTERXML") => return None,
        "MathTrig" => 0,
        "Logical" => 1,
        "Text" | "Web" => 2,
        "DateTime" => 3,
        "Lookup" => 4,
        "Statistical" => 5,
        "Financial" | "AddIn" => 6,
        "Information" => 7,
        "Database" => 8,
        "Engineering" => 9,
        "Compatibility" => 10,
        _ => return None,
    })
}

/// Todas las funciones, por temas.
pub fn all(locale: FormulaLocale) -> Vec<Entry> {
    use crate::t;
    let titles = [
        t!("Math"),
        t!("Logic"),
        t!("Text"),
        t!("Date and Time"),
        t!("Lookup"),
        t!("Statistics"),
        t!("Finance"),
        t!("Information"),
        t!("Databases"),
        t!("Engineering"),
        t!("Compatibility with Older Files"),
    ];
    let mut out: Vec<(usize, Entry)> = FUNCTIONS
        .iter()
        .filter_map(|f| {
            let section = section(f)?;
            let name = local_name(&f.name, locale).to_string();
            let text = text(f, locale);
            let signature = signature(f, None, locale).into_iter().map(|p| p.text).collect();
            Some((section, Entry { search: fold(&format!("{name} {} {text} {}", f.name, titles[section])), name, signature, text, category: titles[section].clone() }))
        })
        .collect();
    out.sort_by(|a, b| (a.0, &a.1.name).cmp(&(b.0, &b.1.name)));
    out.into_iter().map(|(_, e)| e).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(before: &str, locale: FormulaLocale) -> String {
        inside(before, locale).map_or(String::new(), |(_, h)| h.signature.iter().map(|p| if p.current { format!("*{}*", p.text) } else { p.text.clone() }).collect())
    }

    #[test]
    fn the_argument_being_written_is_found() {
        use FormulaLocale::{En, Es};
        for (before, locale, hint) in [
            ("=SUM(", En, "SUM(*number1*, [number2], …)"),
            ("=SUM(1,2,3,4,5,", En, "SUM(number1, [number2], …, [number5], [*number6*], …)"),
            ("=SUMA(1,5;", Es, "SUMA(número1; [*número2*]; …)"),
            ("=SI(Y(A1;\"a;(\");", Es, "SI(condición; [*valor_si_verdadero*]; [valor_si_falso])"),
            ("=VLOOKUP((1+2", En, "VLOOKUP(*lookup_value*, table_array, col_index_num, [range_lookup])"),
            ("=SUM('It (is)'!A1,{1,2,3}", En, "SUM(number1, [*number2*], …)"),
            ("=COUNTIFS(A:A,1,B:B,", En, "COUNTIFS(criteria_range1, criteria1, [criteria_range2], [*criteria2*], …)"),
            ("=LET(x,1,x", En, "LET(name1, value1, …, *calculation*)"),
            ("=SUM(1)", En, ""),
            ("=(1+", En, ""),
            ("=NADA(", Es, ""),
            ("SUM(", En, ""),
        ] {
            let hint: String = hint.replace("[*", "*[").replace("*]", "]*");
            assert_eq!(shown(before, locale), hint, "{before}");
        }
        assert_eq!(inside("=1+SI(", Es).unwrap().0, 3);
    }

    /// Todo lo que trae el motor tiene su texto en español, y los textos no sobran.
    #[test]
    fn every_function_is_explained_in_spanish() {
        let all = &*FUNCTIONS;
        for f in all {
            assert!(line(TEXTS, &f.name).is_some_and(|t| t.ends_with('.')), "{}", f.name);
            for p in params::Params::parse(&f.signature).params {
                assert!(line(ARGUMENTS, p.base()).is_some() || line(ARGUMENTS, &p.name).is_some(), "{} {}", f.name, p.name);
            }
        }
        assert_eq!(TEXTS.lines().count(), all.len());
        for (function, param) in params::described() {
            assert!(line(ARGUMENT_TEXTS, &format!("{function}|{param}")).is_some(), "{function} {param}");
        }
        assert_eq!(ARGUMENT_TEXTS.lines().count(), params::described().count());
    }

    #[test]
    fn spanish_names_are_not_repeated() {
        let mut names: Vec<_> = FUNCTIONS.iter().map(|f| local_name(&f.name, FormulaLocale::Es)).collect();
        names.sort();
        let all = names.len();
        names.dedup();
        assert_eq!(names.len(), all);
    }

    #[test]
    fn functions_are_found_by_what_they_do() {
        let all = all(FormulaLocale::Es);
        let best = |search: &str| {
            let mut found: Vec<_> = all.iter().filter_map(|e| Some((e.matches(search)?, e.name.as_str()))).collect();
            found.sort_by_key(|f| f.0);
            found.into_iter().map(|f| f.1).collect::<Vec<_>>()
        };
        assert_eq!(best("suma")[0], "SUMA");
        assert!(best("vlookup").contains(&"BUSCARV"));
        assert!(best("ultimo dia mes").contains(&"FIN.MES"));
        assert!(best("xyzzy").is_empty());
    }
}
