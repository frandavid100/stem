//! Lo que GridCraft todavía no conserva al guardar un libro de Excel. Se mira en el archivo
//! original, porque el modelo ya no lo tiene. Cada punto se retira cuando el motor lo arregle.
use std::io::Read;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Varios formatos dentro de una celda: se queda uno.
    MixedText,
    GroupedShapes,
    Slicers,
    PivotTables,
    /// Formatos que solo se importan: hay que guardar en otro archivo.
    ImportOnly,
}

impl Risk {
    pub fn describe(self) -> String {
        match self {
            Risk::MixedText => crate::t!("Text with several formats in one cell"),
            Risk::GroupedShapes => crate::t!("Grouped shapes"),
            Risk::Slicers => crate::t!("Slicers"),
            Risk::PivotTables => crate::t!("Some pivot tables"),
            Risk::ImportOnly => crate::t!("The original file format"),
        }
    }
}

/// Más de esto no se lee: ninguna parte legítima de los libros probados se acerca.
const PART_LIMIT: u64 = 512 * 1024 * 1024;

fn has_mixed_text(xml: &str) -> bool {
    // Un tramo con formato propio dentro de una cadena (`<r><rPr>…`), con o sin prefijo.
    xml.contains("<rPr>") || xml.contains(":rPr>")
}

pub fn find(bytes: &[u8]) -> Vec<Risk> {
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else { return Vec::new() };
    let names: Vec<String> = (0..zip.len()).filter_map(|i| zip.name_for_index(i)?.ok().map(|n| n.into_owned())).collect();
    let mut found = Vec::new();
    let mut add = |r| {
        if !found.contains(&r) {
            found.push(r);
        }
    };
    for name in &names {
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("xl/slicers/") || lower.starts_with("xl/timelines/") {
            add(Risk::Slicers);
        } else if lower.starts_with("xl/pivottables/") && lower.ends_with(".xml") {
            add(Risk::PivotTables);
        }
        let text = lower.ends_with("sharedstrings.xml") || lower.starts_with("xl/worksheets/sheet");
        let drawing = lower.starts_with("xl/drawings/drawing");
        if !lower.ends_with(".xml") || !(text || drawing) {
            continue;
        }
        let Ok(part) = zip.by_name(name) else { continue };
        let mut xml = Vec::new();
        if part.take(PART_LIMIT).read_to_end(&mut xml).is_err() {
            continue;
        }
        let xml = String::from_utf8_lossy(&xml);
        if text && has_mixed_text(&xml) {
            add(Risk::MixedText);
        }
        if drawing && xml.contains(":grpSp>") {
            add(Risk::GroupedShapes);
        }
    }
    found
}
