//! Catálogo gettext (`po/es.po`) incluido en el ejecutable. Los textos del código están en inglés.
use std::{collections::HashMap, sync::OnceLock};

static CATALOG: OnceLock<HashMap<String, String>> = OnceLock::new();
static SPANISH: OnceLock<bool> = OnceLock::new();

/// El idioma de la interfaz, como lo decide gettext: LANGUAGE, LC_ALL, LC_MESSAGES y LANG.
pub fn is_spanish() -> bool {
    *SPANISH.get_or_init(|| {
        ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty()))
            .is_some_and(|v| v.starts_with("es"))
    })
}

/// La región de números y fechas (`es-ES`), que puede ser distinta del idioma.
pub fn region_tag() -> String {
    let value = ["LC_ALL", "LC_NUMERIC", "LANG"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default();
    value.split(['.', '@']).next().unwrap_or_default().replace('_', "-")
}

fn unquote(line: &str) -> String {
    let body = line.trim().trim_start_matches('"');
    let body = body.strip_suffix('"').unwrap_or(body);
    body.replace("\\n", "\n").replace("\\\"", "\"").replace("\\\\", "\\")
}

fn parse(po: &str) -> HashMap<String, String> {
    let (mut out, mut id, mut text, mut in_text) = (HashMap::new(), String::new(), String::new(), false);
    for line in po.lines().chain([""]) {
        if let Some(rest) = line.strip_prefix("msgid ") {
            (id, in_text) = (unquote(rest), false);
            text.clear();
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            (text, in_text) = (unquote(rest), true);
        } else if line.starts_with('"') {
            if in_text { &mut text } else { &mut id }.push_str(&unquote(line));
        } else if line.is_empty() && !id.is_empty() && !text.is_empty() {
            out.insert(std::mem::take(&mut id), std::mem::take(&mut text));
        }
    }
    out
}

pub fn spanish_catalog() -> &'static HashMap<String, String> {
    CATALOG.get_or_init(|| parse(include_str!("../po/es.po")))
}

pub fn tr(id: &str) -> String {
    if !is_spanish() {
        return id.to_string();
    }
    spanish_catalog().get(id).cloned().unwrap_or_else(|| id.to_string())
}

/// `tr` con huecos: `fill("Sort {name}", &[("name", "A")])`.
pub fn fill(id: &str, values: &[(&str, &str)]) -> String {
    values.iter().fold(tr(id), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
}

#[macro_export]
macro_rules! t {
    ($id:literal) => {
        $crate::i18n::tr($id)
    };
    ($id:literal, $($k:ident = $v:expr),+) => {
        $crate::i18n::fill($id, &[$((stringify!($k), &$v.to_string())),+])
    };
}
