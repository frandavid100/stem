//! Escribir archivos sin poder perder el que había: ni con el disco lleno, ni si algo se corta.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read, Seek, Write},
    path::Path,
};

/// El archivo se ha quedado a medias y no se ha podido volver a poner lo que tenía.
#[derive(Debug)]
pub struct Damaged(io::Error);

impl std::fmt::Display for Damaged {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for Damaged {}

pub fn is_damaged(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<Damaged>())
}

/// Escribe un archivo nuevo al lado y, cuando está completo, lo pone en el sitio del otro. Sigue
/// los enlaces simbólicos y conserva los permisos.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_or(path, bytes, || ())
}

/// Como `write`. `before_overwriting` se llama si no hay más remedio que escribir sobre el propio
/// archivo, antes de tocarlo: un apagón en ese momento lo dejaría a medias.
pub fn write_or(path: &Path, bytes: &[u8], before_overwriting: impl FnOnce()) -> io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    match replace(&target, bytes) {
        Err(Failure::Impossible) => {
            if target.exists() {
                before_overwriting();
            }
            overwrite(&target, bytes)
        }
        Err(Failure::Error(e)) => Err(e),
        Ok(()) => Ok(()),
    }
}

/// EIO; en Windows, ERROR_IO_DEVICE, porque ahí el 5 es que no hay permiso.
const BROKEN_DISK: i32 = if cfg!(windows) { 1117 } else { 5 };

/// Así contestan también las carpetas de red a las que no les queda sitio.
pub fn is_broken(e: &io::Error) -> bool {
    e.raw_os_error() == Some(BROKEN_DISK)
}

enum Failure {
    /// Este archivo no se puede sustituir por otro, pero quizá sí escribir sobre él.
    Impossible,
    /// El original se queda como está: escribir encima lo dejaría a medias.
    Error(io::Error),
}

/// Un fallo al preparar el cambio. La carpeta puede no admitir archivos nuevos, como a veces en el
/// portal de Flatpak; pero sin sitio o sin conexión tampoco se podría escribir encima.
fn preparing(e: io::Error) -> Failure {
    use ErrorKind::*;
    let hopeless = matches!(
        e.kind(),
        StorageFull | QuotaExceeded | FileTooLarge | ReadOnlyFilesystem | NotConnected | ConnectionReset | ConnectionAborted | BrokenPipe | TimedOut | HostUnreachable | NetworkUnreachable | NetworkDown | StaleNetworkFileHandle
    );
    if hopeless || is_broken(&e) { Failure::Error(e) } else { Failure::Impossible }
}

fn replace(target: &Path, bytes: &[u8]) -> Result<(), Failure> {
    let old = match fs::symlink_metadata(target) {
        // Un enlace a un archivo que aún no existe se escribe a través de él. Y sustituir uno con
        // varios nombres separaría los demás.
        Ok(m) if !m.is_file() || system::names(target, &m) > 1 => return Err(Failure::Impossible),
        Ok(m) => {
            // Uno de solo lectura no se sustituye, aunque la carpeta lo permita.
            match OpenOptions::new().write(true).open(target) {
                // Las carpetas de red de GNOME no dejan abrir así ninguno.
                Err(e) if e.kind() == ErrorKind::Unsupported && system::can_write(target) => {}
                other => drop(other.map_err(preparing)?),
            }
            Some(m)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(preparing(e)),
    };
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    // Corto, para que quepa aunque el nombre sea de los más largos.
    let short: String = name.chars().take(40).collect();
    let temporary = target.with_file_name(format!(".{short}.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let mut file = system::create(&temporary, old.is_some()).map_err(preparing)?;
    let done = (|| {
        if let Some(old) = &old {
            system::same_owner(&file, old, target).map_err(preparing)?;
        }
        file.write_all(bytes).and_then(|()| sync(&file)).map_err(Failure::Error)?;
        // Windows no sustituye un archivo que sigue abierto.
        drop(file);
        if !complete(&temporary, bytes) {
            return Err(Failure::Error(io::Error::from_raw_os_error(BROKEN_DISK)));
        }
        system::swap(&temporary, target, old.is_some()).map_err(preparing)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&temporary);
    } else if let Some(folder) = target.parent().and_then(|p| File::open(p).ok()) {
        let _ = folder.sync_all();
    }
    done
}

/// En una carpeta de red, lo que falla al cerrar el archivo no se sabe si no se mira.
fn complete(path: &Path, bytes: &[u8]) -> bool {
    fs::metadata(path).is_ok_and(|m| m.len() == bytes.len() as u64) || fs::read(path).is_ok_and(|found| found == bytes)
}

/// Escribe sobre el mismo archivo. Antes de tocar lo que hay, reserva el sitio que falta; si aun
/// así falla, vuelve a poner lo de antes.
fn overwrite(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = match OpenOptions::new().read(true).write(true).create(true).truncate(false).open(target) {
        Err(e) if e.kind() == ErrorKind::Unsupported => return rewrite(target, bytes),
        other => other?,
    };
    let mut old = Vec::new();
    file.read_to_end(&mut old)?;
    let time = file.metadata().and_then(|m| m.modified());
    let mut put = |content: &[u8], from: usize| {
        file.seek(io::SeekFrom::Start(from as u64))?;
        file.write_all(&content[from..])?;
        file.set_len(content.len() as u64)?;
        sync(&file)
    };
    let done = if bytes.len() > old.len() { put(bytes, old.len()) } else { Ok(()) }.and_then(|()| put(bytes, 0));
    if let Err(e) = done {
        if put(&old, 0).is_err() && fs::read(target).ok().as_ref() != Some(&old) {
            return Err(io::Error::other(Damaged(e)));
        }
        // Ha quedado como estaba: que no parezca cambiado por otro programa.
        let _ = time.and_then(|time| file.set_modified(time));
        return Err(e);
    }
    Ok(())
}

/// Lo mismo donde un archivo solo se puede escribir entero, como en las carpetas de red de GNOME.
/// Lo escrito se vuelve a leer, porque ahí los fallos pueden no verse.
fn rewrite(target: &Path, bytes: &[u8]) -> io::Result<()> {
    if !system::can_write(target) {
        return Err(ErrorKind::PermissionDenied.into());
    }
    let old = fs::read(target)?;
    let put = |content: &[u8]| {
        let mut file = OpenOptions::new().write(true).truncate(true).open(target)?;
        file.write_all(content)?;
        sync(&file)?;
        drop(file);
        if fs::read(target)? == content { Ok(()) } else { Err(io::Error::from_raw_os_error(BROKEN_DISK)) }
    };
    put(bytes).or_else(|e| {
        // Puede haber fallado antes de tocarlo.
        if fs::read(target).is_ok_and(|now| now == old) || put(&old).is_ok() { Err(e) } else { Err(io::Error::other(Damaged(e))) }
    })
}

/// Hay sistemas de archivos que no saben hacerlo; no por eso ha fallado la escritura.
fn sync(file: &File) -> io::Result<()> {
    // En macOS, ENOTTY y ENOTSUP: es lo que contestan muchas carpetas de red.
    let cannot = |e: &io::Error| matches!(e.kind(), ErrorKind::Unsupported | ErrorKind::InvalidInput) || cfg!(target_os = "macos") && matches!(e.raw_os_error(), Some(25 | 45));
    file.sync_all().or_else(|e| if cannot(&e) { Ok(()) } else { Err(e) })
}

#[cfg(unix)]
mod system {
    use std::{
        fs::{self, File, Metadata, OpenOptions, Permissions},
        io,
        os::unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown},
        },
        path::Path,
    };

    /// Cuántos nombres tiene el archivo.
    pub fn names(_: &Path, m: &Metadata) -> u64 {
        m.nlink()
    }

    pub fn can_write(path: &Path) -> bool {
        std::ffi::CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| unsafe { libc::access(path.as_ptr(), libc::W_OK) } == 0)
    }

    /// Mientras se escribe el que va a sustituir a otro, nadie más puede leerlo.
    pub fn create(path: &Path, replaces: bool) -> io::Result<File> {
        OpenOptions::new().write(true).create_new(true).mode(if replaces { 0o600 } else { 0o666 }).open(path)
    }

    pub fn same_owner(file: &File, old: &Metadata, _target: &Path) -> io::Result<()> {
        let new = file.metadata()?;
        if (new.uid(), new.gid()) != (old.uid(), old.gid()) {
            fchown(file, Some(old.uid()), Some(old.gid()))?;
        }
        #[cfg(target_os = "macos")]
        keep_extras(file, _target);
        // Una carpeta de red puede enseñar unos permisos que no deja cambiar.
        match file.set_permissions(Permissions::from_mode(old.mode() & 0o7777)) {
            Err(e) if e.kind() == io::ErrorKind::Unsupported => Ok(()),
            done => done,
        }
    }

    /// Las etiquetas del Finder y los permisos por usuario van aparte del contenido. Si el disco no
    /// los admite, se guarda igual.
    #[cfg(target_os = "macos")]
    fn keep_extras(file: &File, target: &Path) {
        use std::os::fd::AsRawFd;
        if let Ok(old) = File::open(target) {
            unsafe { libc::fcopyfile(old.as_raw_fd(), file.as_raw_fd(), std::ptr::null_mut(), libc::COPYFILE_ACL | libc::COPYFILE_XATTR) };
        }
    }

    pub fn swap(new: &Path, target: &Path, _: bool) -> io::Result<()> {
        fs::rename(new, target)
    }
}

#[cfg(windows)]
mod system {
    use std::{
        fs::{self, File, Metadata, OpenOptions},
        io,
        os::windows::{ffi::OsStrExt, io::AsRawHandle},
        path::Path,
        ptr::null,
    };
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle, REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};

    /// Cuántos nombres tiene el archivo. Si no se puede saber, uno, que es lo corriente.
    pub fn names(path: &Path, _: &Metadata) -> u64 {
        let Ok(file) = File::open(path) else { return 1 };
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        let known = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0;
        if known { info.nNumberOfLinks.into() } else { 1 }
    }

    pub fn can_write(path: &Path) -> bool {
        fs::metadata(path).is_ok_and(|m| !m.permissions().readonly())
    }

    pub fn create(path: &Path, _: bool) -> io::Result<File> {
        OpenOptions::new().write(true).create_new(true).open(path)
    }

    /// De los permisos se encarga `swap`.
    pub fn same_owner(_: &File, _: &Metadata, _: &Path) -> io::Result<()> {
        Ok(())
    }

    /// `ReplaceFileW` conserva los permisos y atributos del que había; `rename` pondría los de la
    /// carpeta.
    pub fn swap(new: &Path, target: &Path, exists: bool) -> io::Result<()> {
        if !exists {
            return fs::rename(new, target);
        }
        let wide = |path: &Path| path.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
        let done = unsafe { ReplaceFileW(wide(target).as_ptr(), wide(new).as_ptr(), null(), REPLACEFILE_IGNORE_MERGE_ERRORS, null(), null()) };
        if done != 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        // Puede fallar después de haber quitado el de antes: entonces el nuevo es el único que hay.
        if !target.exists() { fs::rename(new, target) } else { Err(error) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("stem-disco-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn saving_replaces_the_file_and_leaves_nothing_else() {
        let folder = folder("sustituir");
        let path = folder.join("Año 2027 – cuentas.xlsx");
        for text in ["uno", "dos, más largo", ""] {
            write(&path, text.as_bytes()).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        // Con dos nombres, los dos siguen siendo el mismo archivo.
        let other = folder.join("otro");
        fs::hard_link(&path, &other).unwrap();
        write(&path, b"cuatro").unwrap();
        assert_eq!(fs::read(&other).unwrap(), b"cuatro");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2, "sin temporales");
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_attributes_survive_and_an_open_file_is_not_damaged() {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        const HIDDEN: u32 = 2;
        let folder = folder("windows");
        let path = folder.join("a");
        fs::write(&path, "uno").unwrap();
        assert!(std::process::Command::new("attrib").arg("+h").arg(&path).status().unwrap().success());
        write(&path, b"dos").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"dos");
        assert_ne!(fs::metadata(&path).unwrap().file_attributes() & HIDDEN, 0, "sigue oculto");
        // Excel no deja escribir en el libro que tiene abierto.
        let excel = OpenOptions::new().read(true).write(true).share_mode(1).open(&path).unwrap();
        assert!(write(&path, b"tres").is_err());
        drop(excel);
        assert_eq!(fs::read(&path).unwrap(), b"dos");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "sin temporales");
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        assert_eq!(write(&path, b"tres").unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&path).unwrap(), b"dos");
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finder_tags_survive() {
        let folder = folder("etiquetas");
        let path = folder.join("a");
        fs::write(&path, "uno").unwrap();
        let tag = |args: &[&str]| std::process::Command::new("xattr").args(args).arg(&path).output().unwrap();
        assert!(tag(&["-w", "com.apple.metadata:_kMDItemUserTags", "Rojo"]).status.success());
        write(&path, b"dos").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"dos");
        assert_eq!(tag(&["-p", "com.apple.metadata:_kMDItemUserTags"]).stdout, b"Rojo\n");
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn links_and_permissions_survive() {
        use std::{
            fs::Permissions,
            os::unix::fs::{MetadataExt, PermissionsExt, symlink},
        };
        let folder = folder("enlaces");
        let (real, link, hard) = (folder.join("real"), folder.join("enlace"), folder.join("otro"));
        fs::write(&real, "uno").unwrap();
        fs::set_permissions(&real, Permissions::from_mode(0o640)).unwrap();
        symlink("real", &link).unwrap();
        write(&link, b"dos").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!((fs::read(&real).unwrap(), fs::metadata(&real).unwrap().mode() & 0o777), (b"dos".to_vec(), 0o640));
        // Con dos nombres, los dos siguen siendo el mismo archivo.
        fs::hard_link(&real, &hard).unwrap();
        write(&real, b"cuatro").unwrap();
        assert_eq!(fs::read(&hard).unwrap(), b"cuatro");
        // Un enlace a un archivo que aún no existe lo crea.
        symlink("nuevo", folder.join("suelto")).unwrap();
        write(&folder.join("suelto"), b"tres").unwrap();
        assert_eq!(fs::read(folder.join("nuevo")).unwrap(), b"tres");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 5, "sin temporales");
        fs::remove_dir_all(folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_file_is_not_replaced() {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt};
        let folder = folder("lectura");
        let path = folder.join("a");
        fs::write(&path, "uno").unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o444)).unwrap();
        // El superusuario puede escribir en todo: ahí no hay nada que comprobar.
        if OpenOptions::new().write(true).open(&path).is_err() {
            assert_eq!(write(&path, b"dos").unwrap_err().kind(), ErrorKind::PermissionDenied);
            assert_eq!(fs::read(&path).unwrap(), b"uno");
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn overwriting_grows_and_shrinks() {
        let folder = folder("encima");
        let path = folder.join("a");
        for text in ["corto", "bastante más largo", "", "fin"] {
            overwrite(&path, text.as_bytes()).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
        }
        fs::remove_dir_all(folder).unwrap();
    }

    /// Con un disco pequeño de verdad: `STEM_DISCO=/carpeta/en/un/tmpfs cargo test`.
    #[test]
    fn a_full_disk_leaves_the_file_as_it_was() {
        let Some(disk) = std::env::var_os("STEM_DISCO").map(PathBuf::from) else { return };
        let (path, other) = (disk.join("a"), disk.join("b"));
        fs::write(&path, vec![1; 40_000]).unwrap();
        let big = vec![2; 64 << 20];
        for save in [write, overwrite] {
            assert_eq!(save(&path, &big).unwrap_err().kind(), ErrorKind::StorageFull);
            assert_eq!(fs::read(&path).unwrap(), vec![1; 40_000]);
        }
        assert!(write(&other, &big).is_err());
        assert!(!other.exists());
        assert_eq!(fs::read_dir(&disk).unwrap().count(), 1, "sin temporales");
    }
}
