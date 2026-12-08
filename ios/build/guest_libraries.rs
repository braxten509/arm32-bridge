//! Builds the 32-bit SQLite library from the same amalgamation as the host.
//! Cargo supplies the source directory, and the Android NDK supplies the guest compiler.
//! The iPhone runner maps the resulting ELF and uses its exports for Mach-O imports.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::process::Command;

/// Builds an ARM32 SQLite shared library with a private copy of its internal state.
pub fn build() {
    println!("cargo:rerun-if-changed=build/guest_libraries.rs");
    for variable in ["NDK", "GUEST32_SQLITE_CC", "GUEST32_SQLITE_OUT"] {
        println!("cargo:rerun-if-env-changed={variable}");
    }
    let source =
        PathBuf::from(std::env::var_os("DEP_SQLITE3_INCLUDE").expect("bundled SQLite source")).join("sqlite3.c");
    println!("cargo:rerun-if-changed={}", source.display());
    let library = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory")).join("guest_sqlite.so");
    let mut hasher = std::hash::DefaultHasher::new();
    std::fs::read(&source).unwrap().hash(&mut hasher);
    include_bytes!("guest_libraries.rs").hash(&mut hasher);
    let cache = std::env::var_os("GUEST32_SQLITE_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").expect("HOME"))
                .join(format!(".cache/gamebridge/guest32-sqlite/out-{:016x}", hasher.finish()))
        });
    let artifact = cache.join("guest_sqlite.so");
    if artifact.is_file() {
        println!("cargo:rerun-if-changed={}", artifact.display());
        std::fs::copy(artifact, library).expect("copy cached 32-bit SQLite");
        return;
    }
    let compiler = std::env::var_os("GUEST32_SQLITE_CC").map(PathBuf::from).or_else(|| {
        let compiler = super::ndk_tools().join("armv7a-linux-androideabi21-clang");
        compiler.is_file().then_some(compiler)
    });
    let Some(compiler) = compiler else {
        println!("cargo:warning=32-bit SQLite disabled: install the Android NDK or set GUEST32_SQLITE_CC");
        std::fs::write(library, []).expect("write placeholder for unavailable guest SQLite");
        return;
    };
    let mut command = Command::new(compiler);
    command
        .args([
            "-shared",
            "-fPIC",
            "-O2",
            "-Wl,-Bsymbolic,-soname,libsqlite3.so",
            "-DSQLITE_ENABLE_COLUMN_METADATA",
            "-DSQLITE_ENABLE_FTS3",
            "-DSQLITE_ENABLE_FTS3_PARENTHESIS",
            "-DSQLITE_ENABLE_FTS5",
            "-DSQLITE_ENABLE_RTREE",
        ])
        .arg(source)
        .args(["-lm", "-ldl", "-o"])
        .arg(&library);
    super::run(command, "building the 32-bit SQLite library");
    if std::fs::create_dir_all(&cache).is_ok() {
        let temporary = cache.join(format!("guest_sqlite.{}.tmp", std::process::id()));
        std::fs::copy(&library, &temporary).expect("cache 32-bit SQLite");
        std::fs::rename(temporary, artifact).expect("publish cached 32-bit SQLite");
    }
}
