//! Copias de los libros sin guardar, para recuperarlos si Stem se cierra de golpe.
//!
//! Cada libro con cambios tiene su carpeta, bloqueada mientras está abierto. El sistema suelta el
//! bloqueo cuando el programa termina, de la manera que sea: lo que queda sin bloquear es lo que
//! hay que recuperar.
use crate::{document::{Document, OpenError}, model::Workbook};
use posy_disk as disk;
use gridcraft_engine::io;
use serde_json::{Value as Json, json};
use std::{
    fs::{self, File, TryLockError},
    io::Read,
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const LOCK: &str = "lock";
const INFO: &str = "info.json";
const NAMES: [&str; 2] = ["copy.xlsx", "copy.xlsm"];

/// Una copia que se puede recuperar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    /// El nombre que tenía el libro.
    pub name: String,
    /// Dónde estaba, si estaba en algún archivo.
    pub origin: Option<PathBuf>,
    /// Segundos desde 1970.
    pub saved_at: i64,
    /// Hace falta su contraseña para abrirla.
    pub locked: bool,
    /// Lo que le falta de su archivo, porque no cabía.
    cut: Vec<String>,
    file: PathBuf,
}

/// La copia de un libro abierto. Al soltarla se queda en el disco: hay que descartarla.
pub struct Copy {
    folder: PathBuf,
    /// El archivo abierto mantiene el bloqueo.
    _lock: File,
    writing: Mutex<()>,
    gone: AtomicBool,
}

/// La de Windows es la de los datos que no salen del equipo: ya es solo de quien la usa.
#[cfg(windows)]
pub fn root() -> PathBuf {
    gtk::glib::user_data_dir().join("stem").join("recovery")
}

/// Como en Leaf: en Flatpak, si no hay carpeta de estado, la de datos, que también se conserva.
#[cfg(not(windows))]
pub fn root() -> PathBuf {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_STATE_HOME")
        .or_else(|| var("FLATPAK_ID").and_then(|_| var("XDG_DATA_HOME")).map(|data| data.join("state")))
        .unwrap_or_else(|| var("HOME").unwrap_or_default().join(".local/state"))
        .join("stem/recovery")
}

impl Record {
    pub fn file(&self) -> &Path {
        &self.file
    }
}

impl Copy {
    #[cfg(test)]
    pub(crate) fn file(&self) -> PathBuf {
        copy_in(&self.folder).unwrap()
    }

    pub fn new(root: &Path) -> std::io::Result<Copy> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        // Son documentos de quien usa el equipo: nadie más puede leerlos.
        private().recursive(true).create(root)?;
        loop {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
            let folder = root.join(format!("{now:x}-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            match private().create(&folder) {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                other => other?,
            }
            let lock = File::create(folder.join(LOCK))?;
            // Otra ventana que limpie en este instante se la puede quedar: se prueba con otra.
            if lock.try_lock().is_ok() {
                return Ok(Copy { folder, _lock: lock, writing: Mutex::new(()), gone: AtomicBool::new(false) });
            }
        }
    }

    /// Guarda el libro. Se puede llamar desde otro hilo, y si falla queda la copia anterior.
    /// La de un libro con contraseña se cifra con ella.
    pub fn write(&self, wb: &Workbook, name: &str, origin: Option<&Path>, password: Option<&io::Password>, cut: &[String]) -> Result<(), String> {
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        if self.gone.load(Ordering::SeqCst) {
            return Ok(());
        }
        if !crate::memory::can_save(wb) {
            return Err("sin memoria para la copia".into());
        }
        let macros = name.rsplit('.').next().is_some_and(|e| e.eq_ignore_ascii_case("xlsm") || e.eq_ignore_ascii_case("xltm"));
        let file = self.folder.join(NAMES[macros as usize]);
        let mut bytes = io::save_file_bytes(wb, &file.to_string_lossy()).map_err(|e| e.to_string())?;
        if let Some(password) = password {
            bytes = io::encrypt(&bytes, password).map_err(|e| e.to_string())?;
        }
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let info = json!({"name": name, "origin": origin.map(|p| p.to_string_lossy()), "saved_at": time, "cut": cut});
        disk::write(&self.folder.join(INFO), info.to_string().as_bytes()).and_then(|()| disk::write(&file, &bytes)).map_err(|e| e.to_string())
    }

    /// El libro se ha guardado o se ha descartado: la copia ya no hace falta.
    pub fn discard(&self) {
        self.gone.store(true, Ordering::SeqCst);
        // Si se está escribiendo, se espera, para que no vuelva a aparecer.
        let _one = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        remove(&self.folder);
    }
}

fn private() -> fs::DirBuilder {
    #[allow(unused_mut)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
}

/// Las copias que nadie tiene abiertas, de la más reciente a la más antigua.
pub fn list(root: &Path) -> Vec<Record> {
    let mut records: Vec<Record> = fs::read_dir(root).into_iter().flatten().flatten().filter_map(|entry| look(&entry.path())).collect();
    records.sort_by(|a, b| b.saved_at.cmp(&a.saved_at).then_with(|| a.id.cmp(&b.id)));
    records
}

fn look(folder: &Path) -> Option<Record> {
    let lock = File::open(folder.join(LOCK)).ok()?;
    // Compartido: mirar a la vez desde dos ventanas no hace que parezca en uso.
    lock.try_lock_shared().ok()?;
    let Some(file) = copy_in(folder) else {
        // Se cerró antes de terminar la primera copia: no hay nada que recuperar.
        let _ = lock.unlock();
        if lock.try_lock().is_ok() {
            remove(folder);
        }
        return None;
    };
    read(folder, file)
}

fn copy_in(folder: &Path) -> Option<PathBuf> {
    NAMES.iter().map(|n| folder.join(n)).find(|f| f.is_file())
}

fn read(folder: &Path, file: PathBuf) -> Option<Record> {
    let info: Json = fs::read(folder.join(INFO)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    Some(Record {
        id: folder.file_name()?.to_str()?.to_string(),
        name: info["name"].as_str().unwrap_or("copy.xlsx").to_string(),
        origin: info["origin"].as_str().map(PathBuf::from),
        saved_at: info["saved_at"].as_i64().unwrap_or_default(),
        locked: encrypted(&file),
        cut: info["cut"].as_array().into_iter().flatten().filter_map(|part| Some(part.as_str()?.to_string())).collect(),
        file,
    })
}

/// Un libro cifrado no es un zip, sino un archivo compuesto de los de antes.
fn encrypted(file: &Path) -> bool {
    let mut start = [0; 4];
    File::open(file).and_then(|mut f| f.read_exact(&mut start)).is_ok() && start == [0xd0, 0xcf, 0x11, 0xe0]
}

/// Se queda con una copia suelta, para abrirla o borrarla. `None`: ya la tiene otra ventana.
fn take(root: &Path, id: &str) -> Option<(Record, Copy)> {
    let folder = root.join(Path::new(id).file_name()?);
    let lock = File::open(folder.join(LOCK)).ok()?;
    for _ in 0..20 {
        match lock.try_lock() {
            Ok(()) => {
                let record = read(&folder, copy_in(&folder)?)?;
                return Some((record, Copy { folder, _lock: lock, writing: Mutex::new(()), gone: AtomicBool::new(false) }));
            }
            // Quizá solo la está mirando otra ventana.
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(25)),
            Err(TryLockError::Error(_)) => return None,
        }
    }
    None
}

/// Abre una copia como libro sin guardar. La copia sigue en el disco y pasa a ser la del libro
/// abierto, así que otro cierre de golpe tampoco lo pierde.
pub fn recover(root: &Path, id: &str, password: Option<&str>) -> Result<(Document, Copy), OpenError> {
    let (record, copy) = take(root, id).ok_or_else(|| OpenError::Other(crate::t!("It is open in another window or no longer exists.")))?;
    let mut doc = Document::recovered(&record.file, record.name, record.origin, password)?;
    doc.cut = record.cut;
    Ok((doc, copy))
}

/// El libro de una copia, solo para enseñarlo.
pub fn preview(record: &Record) -> Option<Document> {
    Document::recovered(&record.file, record.name.clone(), None, None).ok()
}

pub fn discard(root: &Path, id: &str) {
    if let Some((_, copy)) = take(root, id) {
        copy.discard();
    }
}

/// Primero la copia y al final el bloqueo: si se corta a medias, no queda nada a medio borrar.
fn remove(folder: &Path) {
    for name in NAMES.iter().chain([&INFO]) {
        let _ = fs::remove_file(folder.join(name));
    }
    let _ = fs::remove_dir_all(folder);
}
