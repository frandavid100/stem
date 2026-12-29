//! Escribir archivos sin poder perder el que había: ni con el disco lleno, ni si algo se corta.
use std::{
    fs::{self, File, OpenOptions, Permissions},
    io::{self, ErrorKind, Read, Seek, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, fchown},
    path::Path,
};

/// Escribe un archivo nuevo al lado y, cuando está completo, lo pone en el sitio del otro. Sigue
/// los enlaces simbólicos y conserva los permisos.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    match replace(&target, bytes) {
        // Sin sitio, el original se queda como está. Escribir encima lo dejaría a medias.
        Err(e) if matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded | ErrorKind::FileTooLarge | ErrorKind::ReadOnlyFilesystem) || e.raw_os_error() == Some(EIO) => Err(e),
        // La carpeta puede no admitir archivos nuevos, como a veces en el portal de Flatpak.
        Err(_) => overwrite(&target, bytes),
        done => done,
    }
}

const EIO: i32 = 5;

fn replace(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let old = match fs::symlink_metadata(target) {
        // Un enlace a un archivo que aún no existe se escribe a través de él. Y sustituir uno con
        // varios nombres separaría los demás.
        Ok(m) if !m.is_file() || m.nlink() > 1 => return Err(ErrorKind::Unsupported.into()),
        Ok(m) => {
            // Uno de solo lectura no se sustituye, aunque la carpeta lo permita.
            OpenOptions::new().write(true).open(target)?;
            Some(m)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    // Corto, para que quepa aunque el nombre sea de los más largos.
    let short: String = name.chars().take(40).collect();
    let temporary = target.with_file_name(format!(".{short}.{}.tmp", std::process::id()));
    let _ = fs::remove_file(&temporary);
    let mut file = OpenOptions::new().write(true).create_new(true).mode(if old.is_some() { 0o600 } else { 0o666 }).open(&temporary)?;
    let done = (|| {
        if let Some(old) = &old {
            let new = file.metadata()?;
            if (new.uid(), new.gid()) != (old.uid(), old.gid()) {
                fchown(&file, Some(old.uid()), Some(old.gid()))?;
            }
            file.set_permissions(Permissions::from_mode(old.mode() & 0o7777))?;
        }
        file.write_all(bytes)?;
        sync(&file)?;
        fs::rename(&temporary, target)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&temporary);
    } else if let Some(folder) = target.parent().and_then(|p| File::open(p).ok()) {
        let _ = folder.sync_all();
    }
    done
}

/// Escribe sobre el mismo archivo. Antes de tocar lo que hay, reserva el sitio que falta; si aun
/// así falla, vuelve a poner lo de antes.
fn overwrite(target: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(target)?;
    let mut old = Vec::new();
    file.read_to_end(&mut old)?;
    let mut put = |content: &[u8], from: usize| {
        file.seek(io::SeekFrom::Start(from as u64))?;
        file.write_all(&content[from..])?;
        file.set_len(content.len() as u64)?;
        sync(&file)
    };
    let done = if bytes.len() > old.len() { put(bytes, old.len()) } else { Ok(()) }.and_then(|()| put(bytes, 0));
    if done.is_err() {
        put(&old, 0)?;
    }
    done
}

/// Hay sistemas de archivos que no saben hacerlo; no por eso ha fallado la escritura.
fn sync(file: &File) -> io::Result<()> {
    file.sync_all().or_else(|e| if matches!(e.kind(), ErrorKind::Unsupported | ErrorKind::InvalidInput) { Ok(()) } else { Err(e) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{os::unix::fs::symlink, path::PathBuf};

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("stem-disco-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn links_and_permissions_survive() {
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

    #[test]
    fn a_read_only_file_is_not_replaced() {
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
