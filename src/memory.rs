//! Un libro enorme puede pedir varios GB. Sin memoria bastante, el sistema cerraría la aplicación
//! con todos sus libros: es mejor decirlo antes. Los libros corrientes no se miran.
use crate::model::Workbook;

/// Lo que ocupa un libro abierto por cada byte de sus hojas sin comprimir. Medido: 10 con una hoja
/// de 574 MB, y 14 con seis millones de números sin formato.
const OPEN: u64 = 15;
/// Lo mismo en un ODS, que gasta más letras en cada celda. Medido con los 68 mayores que teníamos, de
/// 100 a 860 MB: entre 2 y 4, y 7,5 el que más.
const OPEN_ODS: u64 = 8;
/// Lo que hace falta además por cada celda mientras se guarda.
const SAVE: u64 = 300;
const SMALL: u64 = 100 << 20;

pub fn can_open(bytes: &[u8]) -> bool {
    let (size, each) = sheets(bytes);
    enough(size, each, free())
}

pub fn can_save(wb: &Workbook) -> bool {
    let cells: usize = wb.sheets.iter().map(|s| s.cells.len()).sum();
    let need = cells as u64 * SAVE;
    need < 5 * SMALL || free().is_none_or(|free| need < free)
}

fn enough(size: u64, each: u64, free: Option<u64>) -> bool {
    size < SMALL || free.is_none_or(|free| size.saturating_mul(each) < free)
}

/// Los bytes de las hojas sin comprimir, y lo que ocupará abierto cada uno. Lo que no es un ZIP cuenta entero, y lo cifrado, que por
/// fuera no dice cuánto tiene, como si se comprimiera a la octava parte.
fn sheets(bytes: &[u8]) -> (u64, u64) {
    let len = bytes.len() as u64;
    let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes)) else {
        return (if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) { len.saturating_mul(8) } else { len }, OPEN);
    };
    let (mut size, mut each) = (0u64, OPEN);
    for i in 0..zip.len() {
        if let Ok(file) = zip.by_index_raw(i)
            && let Ok(name) = file.name()
            && (name.starts_with("xl/worksheets/") || name == "content.xml")
        {
            if name == "content.xml" {
                each = OPEN_ODS;
            }
            size = size.saturating_add(file.size());
        }
    }
    (size, each)
}

/// La memoria que queda sin cerrar nada, en bytes.
#[cfg(target_os = "linux")]
fn free() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find_map(|l| l.strip_prefix("MemAvailable:"))?;
    line.split_whitespace().next()?.parse::<u64>().ok()?.checked_mul(1024)
}

#[cfg(windows)]
fn free() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    (unsafe { GlobalMemoryStatusEx(&mut status) } != 0).then_some(status.ullAvailPhys)
}

/// macOS no dice cuánta puede liberar: comprime la de las demás aplicaciones. Se cuenta toda la
/// del equipo, que es lo que ningún libro puede pasar.
#[cfg(target_os = "macos")]
fn free() -> Option<u64> {
    let (mut total, mut size) = (0u64, size_of::<u64>());
    let found = unsafe { libc::sysctlbyname(c"hw.memsize".as_ptr(), (&raw mut total).cast(), &mut size, std::ptr::null_mut(), 0) };
    (found == 0).then_some(total)
}

/// Los bloques grandes se piden y se devuelven al sistema de uno en uno. Si no se le dice nada, glibc
/// sube ese límite solo, hasta 32 MB, la primera vez que se suelta uno: desde entonces los mezcla con
/// los pequeños, y el hueco que dejan no vuelve. Se llama al arrancar, antes de crear otros hilos.
pub fn prepare() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        const M_TRIM_THRESHOLD: i32 = -1;
        const M_MMAP_THRESHOLD: i32 = -3;
        const LARGE: i32 = 256 << 10;
        unsafe extern "C" {
            fn mallopt(param: i32, value: i32) -> i32;
        }
        // SAFETY: mallopt solo cambia los ajustes de malloc.
        unsafe {
            mallopt(M_MMAP_THRESHOLD, LARGE);
            mallopt(M_TRIM_THRESHOLD, LARGE);
        }
    }
}

/// Devuelve al sistema lo que glibc se guarda después de soltarlo: abrir un libro grande usa varios
/// hilos, y cada uno se queda con lo que necesitó. Se hace aparte, porque tarda unos milisegundos.
pub fn release_unused() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: malloc_trim no pide nada y se puede llamar desde cualquier hilo.
        let _ = std::thread::Builder::new().name("stem-memory".into()).spawn(|| unsafe { malloc_trim(0) });
    }
}

/// Un bloque de la zona de memoria de este hilo. Al soltarlo, desde cualquier otro, glibc devuelve lo
/// que quede libre al final de esa zona. `malloc_trim` devuelve los huecos del medio, pero ese final
/// solo lo recorta en la zona del hilo principal: tras calcular un libro grande quedaban ahí 40 MB.
pub struct Anchor {
    _block: Vec<u8>,
}

impl Anchor {
    pub fn here() -> Anchor {
        // Por debajo de 64 KB glibc no mira si sobra memoria; desde `LARGE`, el bloque va aparte.
        Anchor { _block: Vec::with_capacity(128 << 10) }
    }
}

/// Devuelve al sistema las páginas de unos datos que van dentro del programa y ya no se usan.
pub fn forget(data: &'static [u8]) {
    #[cfg(target_os = "linux")]
    {
        unsafe extern "C" {
            fn madvise(from: *mut std::ffi::c_void, size: usize, advice: i32) -> i32;
        }
        const DONT_NEED: i32 = 4;
        // Solo páginas enteras, de hasta 64 KB: en las de los bordes hay otros datos.
        const PAGE: usize = 1 << 16;
        let (from, to) = (data.as_ptr() as usize, data.as_ptr() as usize + data.len());
        let (from, to) = (from.next_multiple_of(PAGE), to / PAGE * PAGE);
        if from < to {
            // SAFETY: son datos constantes del ejecutable: al volver a leerlos salen de su archivo.
            unsafe { madvise(from as *mut _, to - from, DONT_NEED) };
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = data;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_huge_workbook_is_refused_and_only_without_memory() {
        let gb = 1 << 30;
        assert!(enough(50 << 20, OPEN, Some(0)));
        assert!(enough(574 << 20, OPEN, Some(9 * gb)));
        assert!(!enough(574 << 20, OPEN, Some(4 * gb)));
        assert!(enough(574 << 20, OPEN, None));
        assert!(free().is_some_and(|f| f > 0));
        assert_eq!(sheets(b"a;b"), (3, OPEN));
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
        zip.start_file("content.xml", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, b"<a/>").unwrap();
        assert_eq!(sheets(&zip.finish().unwrap().into_inner()), (4, OPEN_ODS));
    }
}
