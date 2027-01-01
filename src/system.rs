//! Lo que Windows y macOS dicen de otra forma que Linux: el idioma, la región y dónde están los
//! archivos que acompañan al programa.
use gridcraft_core::region;
use std::sync::OnceLock;

/// La región elegida en el sistema, o nada en Linux, donde está en las variables de entorno.
pub fn region() -> String {
    static TAG: OnceLock<String> = OnceLock::new();
    let find = || {
        let tag = imp::region();
        // El sistema puede dar una que el motor no conoce, como `es-ES_tradnl` o `en-ES`.
        if tag.is_empty() { tag } else { region::lookup(&tag).tag.to_string() }
    };
    TAG.get_or_init(find).clone()
}

/// Hay que llamarla lo primero, antes de que nada lea el entorno.
pub fn prepare() {
    #[cfg(any(windows, target_os = "macos"))]
    {
        if std::env::var_os("LANGUAGE").is_none() {
            let list = languages(&imp::languages());
            if !list.is_empty() {
                set("LANGUAGE", &list);
            }
        }
        imp::prepare();
    }
}

/// De GLib y no de Rust: en Windows, las bibliotecas en C solo ven los cambios hechos así.
#[cfg(any(windows, target_os = "macos"))]
fn set(name: &str, value: &str) {
    if let Err(e) = gtk::glib::setenv(name, value, true) {
        eprintln!("stem: {name}: {e}");
    }
}

/// `es-ES`, `en-GB` → `es_ES:es:en_GB:en`, como lo espera gettext.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn languages(tags: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let mut parts = tag.split('-');
        let Some(language) = parts.next().filter(|l| !l.is_empty()) else { continue };
        // `zh-Hant-TW`: la escritura no cabe en estos nombres.
        let country = parts.find(|p| p.len() == 2 || p.len() == 3 && p.bytes().all(|b| b.is_ascii_digit()));
        for name in country.map(|c| format!("{language}_{c}")).into_iter().chain([language.to_string()]) {
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out.join(":")
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    pub fn region() -> String {
        String::new()
    }
}

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Globalization::{GetUserDefaultLocaleName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

    pub fn region() -> String {
        let mut name = [0u16; 85];
        let len = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
        String::from_utf16_lossy(&name[..(len.max(1) - 1) as usize])
    }

    /// El idioma de Windows, que puede no ser el de la región.
    pub fn languages() -> Vec<String> {
        let (mut count, mut size) = (0, 0);
        unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, std::ptr::null_mut(), &mut size) };
        let mut list = vec![0u16; size as usize];
        if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, list.as_mut_ptr(), &mut size) } == 0 {
            return Vec::new();
        }
        list.split(|c| *c == 0).filter(|l| !l.is_empty()).map(String::from_utf16_lossy).collect()
    }

    /// Las bibliotecas encuentran solas lo que hay al lado del programa.
    pub fn prepare() {}
}

#[cfg(target_os = "macos")]
pub use imp::use_bundled_texts;

#[cfg(target_os = "macos")]
mod imp {
    use super::set;
    use std::{
        ffi::{CString, c_char},
        path::Path,
        process::Command,
    };

    fn default(domain: &str, key: &str) -> String {
        let out = Command::new("/usr/bin/defaults").args(["read", domain, key]).output();
        out.ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
    }

    /// `es_ES`, o `en_US@rg=eszzzz` con la región aparte del idioma.
    pub fn region() -> String {
        let locale = default("-g", "AppleLocale");
        let (base, extra) = locale.trim().split_once('@').unwrap_or((locale.trim(), ""));
        let chosen = extra.split(';').find_map(|e| e.strip_prefix("rg=")).and_then(|r| r.get(..2));
        match (chosen, base.split('_').next()) {
            // Los números van con el país, no con el idioma.
            (Some(country), Some(language)) => format!("{language}-{}", country.to_uppercase()),
            _ => base.replace('_', "-"),
        }
    }

    pub fn languages() -> Vec<String> {
        // En Ajustes del Sistema se puede elegir un idioma solo para Stem.
        let own = default("io.github.frandavid100.stem", "AppleLanguages");
        let list = if own.is_empty() { default("-g", "AppleLanguages") } else { own };
        list.split('"').skip(1).step_by(2).map(str::to_string).collect()
    }

    /// Dentro de `Stem.app` nada está donde se compiló, y al abrirla desde el Finder no hay entorno.
    pub fn prepare() {
        if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|v| std::env::var_os(v).is_none_or(|v| v.is_empty())) {
            let name = format!("{}.UTF-8", super::region().replace('-', "_"));
            let known = Path::new("/usr/share/locale").join(&name).is_dir();
            set("LANG", if known { &name } else { "en_US.UTF-8" });
        }
        let Some(resources) = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("Resources"))) else { return };
        let share = resources.join("share");
        if !share.is_dir() {
            return;
        }
        set("XDG_DATA_DIRS", &format!("{}:/usr/local/share:/usr/share", share.display()));
        set("GSETTINGS_SCHEMA_DIR", &share.join("glib-2.0/schemas").to_string_lossy());
        set("GIO_MODULE_DIR", &resources.join("lib/gio/modules").to_string_lossy());
        set("GTK_EXE_PREFIX", &resources.to_string_lossy());
        set("GTK_DATA_PREFIX", &resources.to_string_lossy());
        image_loaders(&resources);
    }

    /// Los textos de GTK y libadwaita. Ellas buscan donde se compilaron, así que hay que decirles
    /// el sitio después de que arranquen.
    pub fn use_bundled_texts() {
        #[link(name = "intl")]
        unsafe extern "C" {
            fn libintl_bindtextdomain(domain: *const c_char, folder: *const c_char) -> *mut c_char;
        }
        let folder = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("Resources/share/locale")));
        let Some(folder) = folder.filter(|f| f.is_dir()).and_then(|f| CString::new(f.into_os_string().into_encoded_bytes()).ok()) else { return };
        for domain in [c"gtk40", c"libadwaita", c"glib20"] {
            unsafe { libintl_bindtextdomain(domain.as_ptr(), folder.as_ptr()) };
        }
    }

    /// GdkPixbuf pide rutas completas, que dependen de dónde esté la aplicación.
    fn image_loaders(resources: &Path) {
        let folder = resources.join("lib/gdk-pixbuf/loaders");
        let Ok(list) = std::fs::read_to_string(resources.join("lib/gdk-pixbuf/loaders.cache.in")) else { return };
        let Some(cache) = std::env::home_dir().map(|h| h.join("Library/Caches/io.github.frandavid100.stem")) else { return };
        let file = cache.join("loaders.cache");
        let list = list.replace("@LOADERS@", &folder.to_string_lossy());
        let ready = std::fs::read_to_string(&file).is_ok_and(|old| old == list);
        if ready || std::fs::create_dir_all(&cache).is_ok() && crate::disk::write(&file, list.as_bytes()).is_ok() {
            set("GDK_PIXBUF_MODULE_FILE", &file.to_string_lossy());
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn language_lists_are_the_ones_of_gettext() {
        let list = |tags: &[&str]| super::languages(&tags.iter().map(|t| t.to_string()).collect::<Vec<_>>());
        assert_eq!(list(&["es-ES", "en-GB", "es"]), "es_ES:es:en_GB:en");
        assert_eq!(list(&["zh-Hant-TW", "es-419"]), "zh_TW:zh:es_419:es");
        assert_eq!(list(&[]), "");
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_system_says_its_region_and_languages() {
        assert!(super::region().contains('-'), "{:?}", super::region());
        assert!(!super::languages(&super::imp::languages()).is_empty() || cfg!(target_os = "macos"));
    }
}
