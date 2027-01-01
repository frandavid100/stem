//! La ortografía de los textos de un libro. Los diccionarios de español y de inglés van en el
//! programa; los de otros idiomas son los del sistema.
use crate::document::{self, Document};
use gridcraft_core::CellRef;
use gridcraft_model::{Workbook, sheet::Visibility};
use spellbook::Dictionary;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    sync::Arc,
};

/// Palabras que se enseñan a la vez.
const LIMIT: usize = 200;
/// Palabras distintas que bastan para reconocer un idioma.
const SAMPLE: usize = 400;
/// Con menos, una hoja sigue el idioma del libro.
const ENOUGH: usize = 20;
const SUGGESTIONS: usize = 5;

const BUNDLED: [(&str, &str, &str); 3] = [
    ("es_ES", include_str!("../data/dictionaries/es_ES.aff"), include_str!("../data/dictionaries/es_ES.dic")),
    ("en_US", include_str!("../data/dictionaries/en_US.aff"), include_str!("../data/dictionaries/en_US.dic")),
    ("en_GB", include_str!("../data/dictionaries/en_GB.aff"), include_str!("../data/dictionaries/en_GB.dic")),
];

/// Una palabra que no está en el diccionario.
#[derive(Clone, Debug, PartialEq)]
pub struct Misspelling {
    pub word: String,
    /// La primera celda en la que sale.
    pub sheet: usize,
    pub cell: CellRef,
    /// Lo que dice esa celda.
    pub text: String,
    /// En cuántas celdas sale.
    pub cells: usize,
    pub suggestions: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    pub words: Vec<Misspelling>,
    /// Las que no caben en la lista.
    pub more: usize,
    /// Hay textos, pero en un idioma para el que no hay diccionario.
    pub unknown: bool,
}

/// Las palabras de un texto que se pueden comprobar, con su sitio en bytes. Quedan fuera las siglas,
/// los códigos y las direcciones.
fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    for chunk in text.split_inclusive(char::is_whitespace) {
        let start = at;
        at += chunk.len();
        let inner_dot = chunk.trim().trim_end_matches(|c: char| !c.is_alphanumeric()).char_indices().any(|(i, c)| c == '.' && chunk[i + 1..].starts_with(char::is_alphanumeric));
        if inner_dot || chunk.contains(['@', '\\', '_']) || chunk.contains("://") || chunk.matches('/').count() > 1 {
            continue;
        }
        let part = |c: char| c.is_alphanumeric() || matches!(c, '\'' | '’') || ('\u{300}'..='\u{36f}').contains(&c);
        let mut from = None;
        for (i, c) in chunk.char_indices().chain([(chunk.len(), ' ')]) {
            match (part(c), from) {
                (true, None) => from = Some(i),
                (false, Some(f)) => {
                    from = None;
                    let word = chunk[f..i].trim_matches(['\'', '’']);
                    let f = f + chunk[f..i].find(word).unwrap_or(0);
                    let capitals = word.chars().skip(1).any(char::is_uppercase);
                    if word.chars().count() > 1 && !capitals && !word.contains(char::is_numeric) {
                        out.push(start + f..start + f + word.len());
                    }
                }
                _ => {}
            }
        }
    }
    out
}

fn latin(word: &str) -> bool {
    word.chars().all(|c| c < '\u{250}' || c == '’' || ('\u{1e00}'..='\u{1eff}').contains(&c) || ('\u{300}'..='\u{36f}').contains(&c))
}

fn folders() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os("DICPATH").iter().flat_map(std::env::split_paths).collect();
    if let Some(home) = std::env::var_os("HOME") {
        out.push(PathBuf::from(home).join("Library/Spelling"));
    }
    out.extend(["/usr/share/hunspell", "/usr/share/myspell/dicts", "/Library/Spelling"].map(PathBuf::from));
    out
}

/// Los idiomas que se pueden comprobar: primero los de quien usa el programa.
fn languages() -> Vec<String> {
    let mut all: Vec<String> = BUNDLED.iter().map(|(name, ..)| name.to_string()).collect();
    let mut found: Vec<String> = folders()
        .iter()
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flatten()
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "dic") && p.with_extension("aff").is_file())
        .filter_map(|p| Some(p.file_stem()?.to_str()?.to_string()))
        .filter(|name| !name.starts_with("hyph") && !name.starts_with("th_"))
        .collect();
    found.sort();
    all.extend(found);
    let mut seen = HashSet::new();
    all.retain(|name| seen.insert(name.clone()));
    let mine: Vec<String> = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .flat_map(|v| v.split(':').map(|l| l.split(['.', '@']).next().unwrap_or_default().to_string()).collect::<Vec<_>>())
        .chain([crate::i18n::region_tag().replace('-', "_")])
        .collect();
    all.sort_by_key(|name| mine.iter().position(|l| l == name).unwrap_or(mine.len()));
    all
}

/// Lee un diccionario del sistema, que puede venir en una codificación antigua.
fn read(path: &std::path::Path, encoding: Option<&'static encoding_rs::Encoding>) -> Option<(String, &'static encoding_rs::Encoding)> {
    let bytes = std::fs::read(path).ok()?;
    let encoding = encoding.unwrap_or_else(|| {
        let set = bytes.split(|b| *b == b'\n').find_map(|l| l.strip_prefix(b"SET "));
        let name = set.map(|s| String::from_utf8_lossy(s).trim().to_lowercase()).unwrap_or_default();
        let name = name.strip_prefix("iso8859").map_or(name.clone(), |n| format!("iso-8859{n}"));
        encoding_rs::Encoding::for_label(name.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252)
    });
    Some((encoding.decode(&bytes).0.into_owned(), encoding))
}

/// Un diccionario. Ocupa varios MB, y leerlo tarda unas centésimas de segundo.
fn dictionary(name: &str) -> Option<Arc<Dictionary>> {
    let parsed = match BUNDLED.iter().find(|(n, ..)| *n == name) {
        Some((_, aff, dic)) => Dictionary::new(aff, dic),
        None => folders().iter().find_map(|dir| {
            let (aff, encoding) = read(&dir.join(format!("{name}.aff")), None)?;
            let (dic, _) = read(&dir.join(format!("{name}.dic")), Some(encoding))?;
            Some(Dictionary::new(&aff, &dic))
        })?,
    };
    parsed.ok().map(Arc::new)
}

fn knows(dictionary: &Dictionary, word: &str) -> bool {
    // Las abreviaturas están con su punto, que a menudo no se escribe.
    dictionary.check(word) || dictionary.check(&format!("{word}.")) || word.contains('’') && dictionary.check(&word.replace('’', "'"))
}

/// Palabras para reconocer el idioma: mejor las que no parecen nombres propios.
#[derive(Default)]
struct Sample<'a> {
    seen: HashSet<&'a str>,
    plain: Vec<&'a str>,
    capital: Vec<&'a str>,
}

impl<'a> Sample<'a> {
    fn add(&mut self, word: &'a str) {
        if self.plain.len() < SAMPLE && word.chars().count() > 2 && self.seen.insert(word) {
            if word.starts_with(char::is_lowercase) || !latin(word) { self.plain.push(word) } else if self.capital.len() < SAMPLE { self.capital.push(word) }
        }
    }
    fn words(&self) -> &[&'a str] {
        if self.plain.len() >= ENOUGH || self.plain.len() >= self.capital.len() { &self.plain } else { &self.capital }
    }
}

/// Lo que conviene guardar de una comprobación para la siguiente. Los diccionarios, no: solo están
/// en memoria mientras se comprueba.
#[derive(Default)]
pub struct Checker {
    open: HashMap<String, Arc<Dictionary>>,
    /// Lo que se ha sugerido ya: buscarlo es lo que más tarda.
    suggested: HashMap<(String, String), Vec<String>>,
}

impl Checker {
    fn open(&mut self, name: &str) -> Option<Arc<Dictionary>> {
        if let Some(d) = self.open.get(name) {
            return Some(d.clone());
        }
        let d = dictionary(name)?;
        self.open.insert(name.to_string(), d.clone());
        Some(d)
    }

    /// El idioma que más palabras reconoce, si reconoce al menos la mitad. Los demás del sistema
    /// solo se abren si no basta con los del programa y los de quien lo usa.
    fn language(&mut self, sample: &[&str], languages: &[String]) -> Option<String> {
        let mut best: Option<(usize, String)> = None;
        for (i, name) in languages.iter().enumerate() {
            let sure = |best: &Option<(usize, String)>| best.as_ref().is_some_and(|(n, _)| n * 10 >= sample.len() * 7);
            if i >= BUNDLED.len() && !BUNDLED.iter().any(|(n, ..)| n == name) && sure(&best) {
                continue;
            }
            let Some(d) = self.open(name) else { continue };
            let known = sample.iter().filter(|w| knows(&d, w)).count();
            if known * 2 >= sample.len() && best.as_ref().is_none_or(|(n, _)| known > *n) {
                best = Some((known, name.clone()));
            }
        }
        best.map(|(_, name)| name)
    }

    /// Lo que hay que mirar en el libro. `ignored` son palabras que se dan por buenas.
    pub fn check(&mut self, wb: &Workbook, ignored: &HashSet<String>) -> Checked {
        let languages = languages();
        let texts: Vec<Vec<(CellRef, &str)>> = wb
            .sheets
            .iter()
            .map(|sheet| {
                if sheet.visibility != Visibility::Visible {
                    return Vec::new();
                }
                let mut texts: Vec<(CellRef, &str)> = sheet
                    .cells
                    .iter()
                    .filter(|(_, cell)| cell.formula.is_none())
                    .filter_map(|(c, cell)| match &cell.value {
                        gridcraft_core::Value::Text(t) => Some((c, t.as_ref())),
                        _ => None,
                    })
                    .collect();
                texts.sort_by_key(|(c, _)| (c.row, c.col));
                texts
            })
            .collect();
        let (mut whole, mut samples) = (Sample::default(), Vec::new());
        for sheet in &texts {
            let mut sample = Sample::default();
            for (_, text) in sheet {
                if sample.plain.len() >= SAMPLE {
                    break;
                }
                for at in words(text) {
                    sample.add(&text[at.clone()]);
                    whole.add(&text[at]);
                }
            }
            samples.push(sample);
        }
        let common = self.language(whole.words(), &languages).filter(|_| !whole.words().is_empty());
        let mut out = Checked { unknown: common.is_none() && !whole.words().is_empty(), ..Checked::default() };
        let mut places: HashMap<&str, usize> = HashMap::new();
        let mut spoken: HashMap<&str, (&str, Arc<Dictionary>)> = HashMap::new();
        let mut good: HashMap<(&str, &str), bool> = HashMap::new();
        let chosen: Vec<Option<String>> = samples.iter().map(|s| if s.words().len() >= ENOUGH { self.language(s.words(), &languages) } else { common.clone() }).collect();
        // Lo que se escribe igual en otro país no es una falta: «behaviour» y «behavior».
        let twins: HashMap<&str, Vec<Arc<Dictionary>>> = chosen
            .iter()
            .flatten()
            .map(|name| {
                let same = |other: &&str| *other != name && other.split('_').next() == name.split('_').next();
                (name.as_str(), BUNDLED.iter().map(|(other, ..)| *other).filter(same).filter_map(|other| self.open(other)).collect())
            })
            .collect();
        for ((i, sheet), language) in texts.iter().enumerate().zip(&chosen) {
            let Some((name, d)) = language.as_ref().and_then(|l| Some((l.as_str(), self.open.get(l)?.clone()))) else { continue };
            for (cell, text) in sheet {
                let mut here: Vec<&str> = Vec::new();
                for at in words(text) {
                    let word = &text[at];
                    if ignored.contains(word) || ignored.contains(&word.to_lowercase()) || here.contains(&word) || !latin(word) && latin(text.split(word).next().unwrap_or_default()) && BUNDLED.iter().any(|(n, ..)| *n == name) {
                        continue;
                    }
                    if *good.entry((name, word)).or_insert_with(|| knows(&d, word) || twins[name].iter().any(|d| knows(d, word))) {
                        continue;
                    }
                    here.push(word);
                    if let Some(at) = places.get(word) {
                        if let Some(m) = out.words.get_mut(*at) {
                            m.cells += 1;
                        }
                    } else {
                        places.insert(word, out.words.len());
                        spoken.insert(word, (name, d.clone()));
                        out.words.push(Misspelling { word: word.to_string(), sheet: i, cell: *cell, text: text.to_string(), cells: 1, suggestions: Vec::new() });
                    }
                }
            }
        }
        // Lo que empieza por mayúscula suele ser un nombre: va detrás.
        out.words.sort_by_key(|m| m.word.starts_with(char::is_uppercase));
        out.more = out.words.len().saturating_sub(LIMIT);
        out.words.truncate(LIMIT);
        for m in &mut out.words {
            let Some((name, d)) = spoken.get(m.word.as_str()) else { continue };
            m.suggestions = self.suggested.entry((name.to_string(), m.word.clone())).or_insert_with(|| suggest(d, &m.word)).clone();
        }
        self.open.clear();
        out
    }
}

fn suggest(dictionary: &Dictionary, word: &str) -> Vec<String> {
    let mut out = Vec::new();
    dictionary.suggest(word, &mut out);
    out.sort_by_cached_key(|s| (sound(word) != sound(s), distance(word, s)));
    out.truncate(SUGGESTIONS);
    out
}

/// Letras que hay que quitar, poner, cambiar o cruzar para pasar de una palabra a otra.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows: Vec<Vec<usize>> = vec![(0..=b.len()).collect()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let mut best = (rows[i - 1][j] + 1).min(row[j - 1] + 1).min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

/// Una palabra como suena, más o menos: casi todas las faltas suenan igual que lo que se quería
/// escribir. En español, «viages» y «otel»; una letra de más o una tilde, en cualquier idioma.
fn sound(word: &str) -> String {
    let word = word.to_lowercase().replace("ll", "y").replace("qu", "k");
    let mut out = String::new();
    let mut letters = word.chars().peekable();
    while let Some(c) = letters.next() {
        let soft = letters.peek().is_some_and(|n| "eiéí".contains(*n));
        let c = match c {
            'h' | '\'' | '’' | '\u{300}'..='\u{36f}' => continue,
            'á' | 'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'v' => 'b',
            'g' if soft => 'j',
            'z' => 's',
            'c' if soft => 's',
            'c' => 'k',
            c => c,
        };
        if !out.ends_with(c) {
            out.push(c);
        }
    }
    out
}

/// Cambia una palabra en todas las celdas que la tienen, en un solo paso que se puede deshacer.
/// Devuelve las celdas que no se han podido cambiar, y por qué la primera.
pub fn replace(doc: &mut Document, word: &str, with: &str) -> (usize, Option<String>) {
    let mut found = Vec::new();
    for (i, sheet) in doc.wb().sheets.iter().enumerate().filter(|(_, s)| s.visibility == Visibility::Visible) {
        for (cell, content) in sheet.cells.iter() {
            if content.formula.is_none() && matches!(&content.value, gridcraft_core::Value::Text(t) if t.contains(word)) {
                let text = document::edit_text(doc.wb(), i, cell);
                let places: Vec<_> = words(&text).into_iter().filter(|at| &text[at.clone()] == word).collect();
                let mut new = text.clone();
                for at in places.iter().rev() {
                    new.replace_range(at.clone(), with);
                }
                if !places.is_empty() {
                    found.push((i, cell, new));
                }
            }
        }
    }
    let (mut left, mut reason) = (0, None);
    let Ok(group) = doc.session.group_begin("Replace All") else { return (found.len(), None) };
    for (sheet, cell, text) in found {
        if let Err(e) = doc.enter(sheet, cell, &text, false, true) {
            left += 1;
            reason.get_or_insert(e);
        }
    }
    let _ = doc.session.group_end(group);
    (left, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(sheets: &[&[&str]]) -> Document {
        let mut doc = Document::blank("x".into());
        for (i, texts) in sheets.iter().enumerate() {
            if i > 0 {
                doc.run("home.insertSheet", serde_json::json!({})).unwrap();
            }
            for (row, text) in texts.iter().enumerate() {
                doc.enter(doc.sheet_index(), CellRef::new(row as u32, 0), text, false, false).unwrap();
            }
        }
        doc
    }

    fn check(doc: &Document) -> Checked {
        Checker::default().check(doc.wb(), &HashSet::new())
    }

    #[test]
    fn codes_and_addresses_are_not_words() {
        let found = |text: &str| words(text).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>();
        assert_eq!(found("Ventas (enero), «total»: el niño's"), ["Ventas", "enero", "total", "el", "niño's"]);
        assert!(found("IVA A4B iPhone x@y.com www.gnome.org C:\\uno\\dos informe.pdf http://uno/dos x 12kg").is_empty());
        assert_eq!(found("rojo/azul 'hola' fin."), ["rojo", "azul", "hola", "fin"]);
    }

    #[test]
    fn misspelled_words_are_found_in_the_language_of_the_book() {
        let doc = book(&[&["Ventas de febrrero", "Gastos de la oficina", "Total de febrrero", "Mes de mayo", "Unidades vendidas"]]);
        let checked = check(&doc);
        assert_eq!(checked.words.len(), 1, "{checked:?}");
        assert_eq!((checked.words[0].word.as_str(), checked.words[0].cells), ("febrrero", 2));
        assert_eq!(checked.words[0].suggestions[0], "febrero");
        let doc = book(&[&["Monthly sales report", "Office expences", "Total amount of units sold", "Delivery date"]]);
        let checked = check(&doc);
        assert_eq!(checked.words.iter().map(|w| w.word.as_str()).collect::<Vec<_>>(), ["expences"]);
    }

    #[test]
    fn what_sounds_the_same_is_suggested_first() {
        let dictionary = dictionary("es_ES").unwrap();
        for (wrong, right) in [("viages", "viajes"), ("otel", "hotel"), ("renobación", "renovación"), ("telefono", "teléfono"), ("febrrero", "febrero"), ("balor", "valor")] {
            assert_eq!(suggest(&dictionary, wrong).first().map(String::as_str), Some(right), "{:?}", suggest(&dictionary, wrong));
        }
    }

    #[test]
    fn other_languages_are_left_alone() {
        let doc = book(&[&["Umsatz nach Monat und Kunde", "Rechnung bezahlt", "Lieferung verspätet wegen schlechtem Wetter"]]);
        let checked = check(&doc);
        assert!(checked.words.is_empty() || std::path::Path::new("/usr/share/hunspell/de_DE.dic").exists(), "{checked:?}");
        assert!(!check(&Document::blank("x".into())).unknown);
    }

    #[test]
    fn fixing_a_word_changes_it_everywhere_and_is_undone_at_once() {
        let mut doc = book(&[&["Ventas de febrrero", "febrrero, marzo y febrrero", "febrreros"]]);
        assert_eq!(replace(&mut doc, "febrrero", "febrero"), (0, None));
        let text = |doc: &Document, row| document::edit_text(doc.wb(), 0, CellRef::new(row, 0));
        assert_eq!([0, 1, 2].map(|r| text(&doc, r)), ["Ventas de febrero", "febrero, marzo y febrero", "febrreros"]);
        doc.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(text(&doc, 1), "febrrero, marzo y febrrero");
    }
}
