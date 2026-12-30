//! Los textos del código están en inglés, y su traducción, en `po/es.po`, incluido en el ejecutable.
use posy_ui::i18n::Catalog;

static TEXTS: Catalog = Catalog::new(&[("es", include_str!("../po/es.po"))]);

/// Si la interfaz sale en español, que es también el idioma de las funciones.
pub fn is_spanish() -> bool {
    TEXTS.text("New Workbook") != "New Workbook"
}

/// La región de números y fechas (`es-ES`), que puede ser distinta del idioma. Las variables
/// mandan también en Windows y macOS, aunque allí no suele haberlas.
pub fn region_tag() -> String {
    let value = ["LC_ALL", "LC_NUMERIC", "LANG"]
        .iter()
        .find_map(|v| std::env::var(v).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(crate::system::region);
    value.split(['.', '@']).next().unwrap_or_default().replace('_', "-")
}

pub fn tr(id: &str) -> String {
    TEXTS.text(id).to_string()
}

/// `tr` con huecos: `fill("Sort {name}", &[("name", "A")])`.
pub fn fill(id: &str, values: &[(&str, &str)]) -> String {
    posy_ui::i18n::fill(TEXTS.text(id), values)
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

#[cfg(test)]
mod tests {
    #[test]
    fn everything_is_translated() {
        assert_eq!(super::TEXTS.untranslated("es", concat!(env!("CARGO_MANIFEST_DIR"), "/src"), "t"), [""; 0]);
    }
}
