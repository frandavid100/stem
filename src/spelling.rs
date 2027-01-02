//! La ortografía de los textos de un libro. Los diccionarios de español y de inglés van en el
//! programa; los de otros idiomas son los del sistema.
use crate::document::{self, Document};
use gridcraft_core::CellRef;
use gridcraft_model::{Sheet, Workbook, sheet::Visibility};
use spellbook::Dictionary;
use std::{
    collections::{HashMap, HashSet},
    hash::{Hash, Hasher},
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
    /// En cuántas celdas sale.
    pub cells: usize,
    pub suggestions: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Checked {
    pub words: Vec<Misspelling>,
    /// Las que no caben en la lista.
    pub more: usize,
    /// Las de cada hoja, todas: con ellas se sabe qué subrayar.
    pub wrong: Vec<HashSet<String>>,
    /// El idioma de cada hoja, si hay diccionario para él.
    languages: Vec<Option<String>>,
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
    one_for_each(all, &mine)
}

/// Los paquetes del sistema traen el mismo idioma para cada país, veinte veces el español: de los
/// que no van en el programa basta el primero, y el del país de quien lo usa. El serbio en otro alfabeto es otro.
fn one_for_each(mut all: Vec<String>, mine: &[String]) -> Vec<String> {
    let language = |name: &str| name.split(['_', '-']).enumerate().filter(|(i, part)| *i == 0 || part.len() == 4).map(|(_, part)| part.to_lowercase()).collect::<Vec<_>>();
    let mut seen: HashSet<_> = BUNDLED.iter().map(|(name, ..)| language(name)).collect();
    all.retain(|name| BUNDLED.iter().any(|(own, ..)| own == name) || seen.insert(language(name)) || mine.contains(name));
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

fn latin(word: &str) -> bool {
    word.chars().all(|c| c < '\u{250}' || c == '’' || ('\u{1e00}'..='\u{1eff}').contains(&c) || ('\u{300}'..='\u{36f}').contains(&c))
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
            if !word.starts_with(char::is_uppercase) { self.plain.push(word) } else if self.capital.len() < SAMPLE { self.capital.push(word) }
        }
    }
    fn words(&self) -> &[&'a str] {
        if self.plain.len() >= ENOUGH || self.plain.len() >= self.capital.len() { &self.plain } else { &self.capital }
    }
}

/// Lo que conviene guardar de una comprobación para la siguiente. Los diccionarios, no: solo están
/// en memoria mientras hay palabras nuevas que buscar.
#[derive(Default)]
pub struct Checker {
    open: HashMap<String, Arc<Dictionary>>,
    /// Si está cada palabra que se ha buscado ya en cada idioma. Solo su huella: hay libros con
    /// cientos de miles.
    known: HashMap<u64, bool>,
    /// El idioma de cada hoja, con cuántas palabras tenía al reconocerlo. Sin nombre, el del libro.
    recognised: HashMap<String, (u32, Option<String>)>,
    /// Lo que se ha sugerido ya: buscarlo es lo que más tarda.
    suggested: HashMap<(String, String), Vec<String>>,
    read: bool,
}

impl Checker {
    /// Si la última vez hubo que leer algún diccionario.
    pub fn has_read(&self) -> bool {
        self.read
    }

    fn open(&mut self, name: &str) -> Option<Arc<Dictionary>> {
        if let Some(d) = self.open.get(name) {
            return Some(d.clone());
        }
        self.read = true;
        let d = dictionary(name)?;
        self.open.insert(name.to_string(), d.clone());
        Some(d)
    }

    /// El idioma que más palabras reconoce, si reconoce al menos la mitad. Se prueban primero los de
    /// quien usa el programa, y no se abren más si uno basta.
    fn recognise(&mut self, sheet: &str, sample: &[&str], languages: &[String]) -> Option<String> {
        if sample.is_empty() {
            return None;
        }
        // Se vuelve a mirar cuando hay el doble de palabras.
        let size = sample.len().ilog2();
        if let Some((_, language)) = self.recognised.get(sheet).filter(|(n, _)| *n == size) {
            return language.clone();
        }
        let mut best: Option<(usize, String)> = None;
        // Casi siempre, el del libro: así no se abren los demás para cada hoja.
        let common = self.recognised.get("").and_then(|(_, l)| l.clone());
        for name in common.iter().chain(languages.iter().filter(|l| Some(*l) != common.as_ref())) {
            let Some(d) = self.open(name) else { continue };
            let known = sample.iter().filter(|w| knows(&d, w)).count();
            if known * 2 >= sample.len() && best.as_ref().is_none_or(|(n, _)| known > *n) {
                best = Some((known, name.clone()));
            }
            // Los que no sirven no se guardan: hay equipos con decenas de diccionarios.
            let used = |l: &String| best.as_ref().is_some_and(|(_, b)| b == l) || self.recognised.values().any(|(_, r)| r.as_ref() == Some(l));
            self.open.retain(|l, _| used(l));
            if known * 5 >= sample.len() * 4 {
                break;
            }
        }
        let language = best.map(|(_, name)| name);
        self.recognised.insert(sheet.to_string(), (size, language.clone()));
        language
    }

    /// Si una palabra está en el diccionario, o en el del mismo idioma en otro país: «behaviour» y
    /// «behavior» no son faltas.
    fn knows(&mut self, language: &str, word: &str) -> bool {
        // Una palabra en griego en un libro en español está en otro idioma, no mal escrita.
        if BUNDLED.iter().any(|(name, ..)| *name == language) && !latin(word) {
            return true;
        }
        let mut hasher = std::hash::DefaultHasher::new();
        (language, word).hash(&mut hasher);
        let key = hasher.finish();
        if let Some(known) = self.known.get(&key) {
            return *known;
        }
        let same = |other: &&str| *other != language && other.split('_').next() == language.split('_').next();
        let twins = BUNDLED.iter().map(|(other, ..)| *other).filter(same);
        let known = std::iter::once(language).chain(twins).any(|l| self.open(l).is_none_or(|d| knows(&d, word)));
        self.known.insert(key, known);
        known
    }

    /// Lo que hay que mirar en el libro. `ignored` son palabras que se dan por buenas. Con
    /// `suggesting`, busca también qué poner en su lugar, que es lo que más tarda.
    pub fn check(&mut self, wb: &Workbook, ignored: &HashSet<String>, suggesting: bool) -> Checked {
        self.read = false;
        let texts: Vec<Vec<(CellRef, &str)>> = wb
            .sheets
            .iter()
            .map(|sheet| {
                if sheet.visibility != Visibility::Visible {
                    return Vec::new();
                }
                // Por filas, que es como están.
                sheet.cells.iter().filter_map(|(c, cell)| Some((c, text(sheet, c, cell)?))).collect()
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
        // Un libro vacío o solo con números no necesita ningún diccionario.
        if whole.seen.is_empty() {
            self.open.clear();
            return Checked::default();
        }
        let languages = languages();
        let common = self.recognise("", whole.words(), &languages);
        let mut out = Checked::default();
        for (sheet, sample) in wb.sheets.iter().zip(&samples) {
            let own = sample.words().len() >= ENOUGH;
            out.languages.push(if own { self.recognise(&sheet.name, sample.words(), &languages) } else { common.clone() });
        }
        let mut places: HashMap<&str, usize> = HashMap::new();
        for (i, sheet) in texts.iter().enumerate() {
            let mut wrong = HashSet::new();
            let Some(language) = out.languages[i].clone() else {
                out.wrong.push(wrong);
                continue;
            };
            for (cell, text) in sheet {
                let mut here: Vec<&str> = Vec::new();
                for at in words(text) {
                    let word = &text[at];
                    if here.contains(&word) || self.knows(&language, word) || ignored.contains(word) || ignored.contains(&word.to_lowercase()) {
                        continue;
                    }
                    here.push(word);
                    if !wrong.contains(word) {
                        wrong.insert(word.to_string());
                    }
                    if let Some(at) = places.get(word) {
                        if let Some(m) = out.words.get_mut(*at) {
                            m.cells += 1;
                        }
                    } else {
                        places.insert(word, out.words.len());
                        if out.words.len() < LIMIT {
                            out.words.push(Misspelling { word: word.to_string(), sheet: i, cell: *cell, cells: 1, suggestions: Vec::new() });
                        } else {
                            places.insert(word, usize::MAX);
                            out.more += 1;
                        }
                    }
                }
            }
            out.wrong.push(wrong);
        }
        if suggesting {
            for i in 0..out.words.len() {
                let (sheet, word) = (out.words[i].sheet, out.words[i].word.clone());
                out.words[i].suggestions = self.suggestions(&out, sheet, &word);
            }
        }
        self.close();
        out
    }

    /// Suelta los diccionarios. Los que van en el programa se leyeron de su archivo, y se puede
    /// devolver también esa memoria: si hacen falta, el sistema los vuelve a leer.
    fn close(&mut self) {
        self.open.clear();
        if self.read {
            for (_, aff, dic) in BUNDLED {
                crate::memory::forget(aff.as_bytes());
                crate::memory::forget(dic.as_bytes());
            }
        }
    }

    /// Qué poner en lugar de una palabra de una hoja.
    pub fn suggest(&mut self, checked: &Checked, sheet: usize, word: &str) -> Vec<String> {
        let found = self.suggestions(checked, sheet, word);
        self.close();
        found
    }

    fn suggestions(&mut self, checked: &Checked, sheet: usize, word: &str) -> Vec<String> {
        let Some(language) = checked.languages.get(sheet).cloned().flatten() else { return Vec::new() };
        let key = (language, word.to_string());
        if let Some(found) = self.suggested.get(&key) {
            return found.clone();
        }
        let found = self.open(&key.0).map(|d| suggest(&d, word)).unwrap_or_default();
        self.suggested.insert(key, found.clone());
        found
    }
}

/// Una tabla dinámica escribe sus celdas: lo que esté mal se corrige en sus datos.
pub fn is_reported(sheet: &Sheet, cell: CellRef) -> bool {
    sheet.pivots.iter().any(|p| p.last_range.is_some_and(|r| r.contains(cell)))
}

/// Lo que dice una celda escrita a mano.
fn text<'a>(sheet: &Sheet, at: CellRef, cell: &'a gridcraft_model::Cell) -> Option<&'a str> {
    match &cell.value {
        gridcraft_core::Value::Text(t) if cell.formula.is_none() && !is_reported(sheet, at) => Some(t.as_ref()),
        _ => None,
    }
}

/// Dónde están en un texto las palabras de `wrong`.
pub fn mistakes<'a>(text: &'a str, wrong: &'a HashSet<String>) -> impl Iterator<Item = Range<usize>> + 'a {
    words(text).into_iter().filter(|at| wrong.contains(&text[at.clone()]))
}

/// Las faltas de una celda.
pub fn mistakes_in(wb: &Workbook, checked: &Checked, sheet: usize, cell: CellRef) -> Vec<String> {
    let Some((wrong, text)) = checked.wrong.get(sheet).zip(wb.sheet(sheet).and_then(|s| text(s, cell, s.cells.get(cell)?))) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for at in mistakes(text, wrong) {
        if !out.iter().any(|w| *w == text[at.clone()]) {
            out.push(text[at].to_string());
        }
    }
    out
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

/// Cambia una palabra en todas las celdas que la tienen, o solo en una, en un solo paso que se puede deshacer.
/// Devuelve las celdas que no se han podido cambiar, y por qué la primera.
pub fn replace(doc: &mut Document, word: &str, with: &str, only: Option<(usize, CellRef)>) -> (usize, Option<String>) {
    let mut found = Vec::new();
    for (i, sheet) in doc.wb().sheets.iter().enumerate().filter(|(_, s)| s.visibility == Visibility::Visible) {
        for (cell, content) in sheet.cells.iter() {
            if only.is_none_or(|o| o == (i, cell)) && text(sheet, cell, content).is_some_and(|t| t.contains(word)) {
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
    let (_, left, reason) = doc.enter_all("Replace All", found);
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
        Checker::default().check(doc.wb(), &HashSet::new(), true)
    }

    #[test]
    fn codes_and_addresses_are_not_words() {
        let found = |text: &str| words(text).into_iter().map(|r| text[r].to_string()).collect::<Vec<_>>();
        assert_eq!(found("Ventas (enero), «total»: el niño's"), ["Ventas", "enero", "total", "el", "niño's"]);
        assert!(found("IVA A4B iPhone x@y.com www.gnome.org C:\\uno\\dos informe.pdf http://uno/dos x 12kg").is_empty());
        assert_eq!(found("rojo/azul 'hola' fin."), ["rojo", "azul", "hola", "fin"]);
    }

    #[test]
    fn a_language_is_not_tried_once_for_each_country() {
        let all = ["es_MX", "es_ES", "en_US", "en_GB", "es_AR", "de_DE", "de_AT", "en_AU", "sr", "sr_Latn_RS"].map(String::from);
        assert_eq!(one_for_each(all.to_vec(), &["es_MX".into()]), ["es_MX", "es_ES", "en_US", "en_GB", "de_DE", "sr", "sr_Latn_RS"]);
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
        // Lo que escribe una tabla dinámica no se corrige en ella.
        let mut wb = Workbook::clone(doc.wb());
        let range = gridcraft_core::RangeRef::new(CellRef::new(0, 0), CellRef::new(9, 0));
        wb.sheet_mut(0).unwrap().pivots.push(gridcraft_model::PivotTable { last_range: Some(range), ..Default::default() });
        assert!(Checker::default().check(&wb, &HashSet::new(), true).words.is_empty());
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
        assert!(check(&Document::blank("x".into())).words.is_empty());
    }

    #[test]
    fn fixing_a_word_changes_it_everywhere_and_is_undone_at_once() {
        let mut doc = book(&[&["Ventas de febrrero", "febrrero, marzo y febrrero", "febrreros"]]);
        assert_eq!(replace(&mut doc, "febrrero", "febrero", None), (0, None));
        let text = |doc: &Document, row| document::edit_text(doc.wb(), 0, CellRef::new(row, 0));
        assert_eq!([0, 1, 2].map(|r| text(&doc, r)), ["Ventas de febrero", "febrero, marzo y febrero", "febrreros"]);
        doc.run("edit.undo", serde_json::json!({})).unwrap();
        assert_eq!(text(&doc, 1), "febrrero, marzo y febrrero");
    }
}
