//! El icono y la versión que enseña Windows en el ejecutable. En los demás sistemas no hace nada.
use std::{env, fs, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=packaging/windows");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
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
