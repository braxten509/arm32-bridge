//! Builds LLVM's libc++ for 64-bit iPhone games, to be joined with the older C++ runtime.
//!
//! Used by `../parts/base/build.rs`. Uses `../libcxx64/build.sh` (which compiles the library as Apple arm64
//! code into ELF objects and lists its C calls and names) and the parent's `run`.
//!
//! Main parts, in order: folder constants, `runtime_sources`, `build` and `Library`.

use std::path::{Path, PathBuf};
use std::process::Command;

const FOLDER: &str = "libcxx64";
/// Sources compiled like the older runtime's, inside `FOLDER`.
const RUNTIME_FOLDER: &str = "runtime";
/// Folders whose changes rebuild the library, from the iPhone layer's folder.
const WATCHED: &[&str] = &["libcxx64", "guest32-cxx/darwin-include", "guest32-cxx/fetch.sh"];

pub struct Library {
    /// The library's objects, as llc wrote them.
    pub objects: Vec<PathBuf>,
    /// C source of the jumps into Apple's C library and of the constructor runner.
    pub imports_source: PathBuf,
    /// Its names and the runtime additions', in `cxxrt/exports.txt`'s format.
    pub exports: String,
}

/// The files that are compiled with the older runtime's settings.
pub fn runtime_sources(ios_folder: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(ios_folder.join(FOLDER).join(RUNTIME_FOLDER))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "cc"))
        .collect()
}

/// Compiles libc++ into `output_folder` with `libcxx64/build.sh`.
pub fn build(ios_folder: &Path, output_folder: &Path) -> Library {
    for watched in WATCHED {
        println!("cargo:rerun-if-changed={}", ios_folder.join(watched).display());
    }
    let mut command = Command::new("bash");
    command.arg(ios_folder.join(FOLDER).join("build.sh")).arg(output_folder);
    super::run(command, "building libc++ (libcxx64/build.sh)");
    let objects = std::fs::read_dir(output_folder.join("obj"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "o"))
        .collect();
    let read = |path: PathBuf| std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path:?}: {error}"));
    Library {
        objects,
        imports_source: output_folder.join("imports.c"),
        exports: read(ios_folder.join(FOLDER).join("runtime_exports.txt")) + &read(output_folder.join("exports.txt")),
    }
}
