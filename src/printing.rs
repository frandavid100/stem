//! El papel de las hojas que no dicen el suyo.
use crate::i18n;

fn place(variable: &str) -> String {
    let set = |v: &str| std::env::var(v).ok().filter(|v| !v.is_empty());
    let value = set("LC_ALL").or_else(|| set(variable)).unwrap_or_else(i18n::region_tag);
    let value = value.split(['.', '@']).next().unwrap_or_default().to_string();
    value.rsplit(['_', '-']).next().unwrap_or_default().to_uppercase()
}

/// Dónde se usa a diario el papel Carta y no el A4, según Unicode (CLDR), como en Leaf.
const LETTER: [&str; 14] = ["BZ", "CA", "CL", "CO", "CR", "GT", "MX", "NI", "PA", "PH", "PR", "SV", "US", "VE"];

/// El papel de un libro nuevo, y el de una hoja que no dice el suyo.
pub fn usual_paper() -> &'static str {
    if LETTER.contains(&place("LC_PAPER").as_str()) { "Letter" } else { "A4" }
}
