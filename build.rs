//! El icono y la versión que enseña Windows en el ejecutable, y un ejecutable más pequeño en Linux.
use std::{env, fs, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows");
    let system = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if system == "linux" && env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
        // Las direcciones que hay que ajustar al abrirlo, en 15 kB en vez de 1,2 MB (glibc 2.36 o posterior).
        println!("cargo:rustc-link-arg-bins=-Wl,-z,pack-relative-relocs");
    }
    if system != "windows" {
        return;
    }
    let out = env::var("OUT_DIR").unwrap();
    let sequence = fs::read_to_string("packaging/windows/sequence.txt").unwrap();
    let version = format!("{}-windows.{}", env::var("CARGO_PKG_VERSION").unwrap(), sequence.trim());
    let (script, object) = (Path::new(&out).join("stem.rc"), Path::new(&out).join("stem-icon.o"));
    fs::write(&script, fs::read_to_string("packaging/windows/stem.rc").unwrap().replace("@VERSION@", &version)).unwrap();
    let done = Command::new("windres").arg("-i").arg(&script).args(["-O", "coff", "-o"]).arg(&object).status().expect("hace falta windres, de MinGW");
    assert!(done.success(), "no se ha podido preparar el icono de Windows");
    println!("cargo:rustc-link-arg-bins={}", object.display());
}
