//! Cargo build script for the iPhone layer: generates Objective-C method types and builds the 32-bit libraries.
//!
//! Invoked by Cargo when building the `gamebridge-ios` crate. Uses `build/method_types.rs` and
//! `build/source_scan.rs` for type encodings, `ios/guest32-cxx/build.sh` for the 32-bit C++ runtime and
//! `build/guest_libraries.rs` for the 32-bit SQLite. The 64-bit runtimes belong to the base part
//! (`ios/parts/base/build.rs`).
//!
//! Main parts, in order: `main`, `guest32_cxx` (32-bit C++ runtime build), and helpers for file listing,
//! command execution and finding the NDK's tools.

#[path = "build/guest_libraries.rs"]
mod guest_libraries;
#[path = "build/method_types.rs"]
mod method_types;
#[path = "build/source_scan.rs"]
mod source_scan;

use std::path::{Path, PathBuf};
use std::process::Command;

const DEFAULT_NDK_RELATIVE_PATH: &str = "Android/Sdk/ndk/30.0.16248370";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    method_types::generate();
    let is_arm64 = std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("aarch64");
    if is_arm64 && std::env::var_os("CARGO_FEATURE_GAMES_32_BIT").is_some() {
        guest32_cxx();
        guest_libraries::build();
    }
}

/// Ensures the 32-bit guest C++ runtime is built and exposes its paths to Cargo.
///
/// The 32-bit ARM library (see `guest32-cxx/README.md`) is a build output rather than a tracked
/// artifact. When missing, this runs `guest32-cxx/build.sh test` into a folder hashed from
/// `guest32-cxx/` so rule or glue edits trigger a fresh build without colliding across checkouts.
fn guest32_cxx() {
    println!("cargo:rerun-if-env-changed=GUEST32_CXX_OUT");
    let folder = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("guest32-cxx");
    println!("cargo:rerun-if-changed={}", folder.display());
    let output_folder = std::env::var("GUEST32_CXX_OUT").map(PathBuf::from).unwrap_or_else(|_| {
        let mut files = Vec::new();
        list_files(&folder, &mut files);
        files.sort();
        let mut hasher = std::hash::DefaultHasher::new();
        for file in &files {
            std::hash::Hash::hash(file.strip_prefix(&folder).unwrap(), &mut hasher);
            std::hash::Hash::hash(&std::fs::read(file).unwrap(), &mut hasher);
        }
        let cache_path = format!(
            ".cache/gamebridge/guest32-cxx/out-{:016x}",
            std::hash::Hasher::finish(&hasher)
        );
        PathBuf::from(std::env::var("HOME").unwrap()).join(cache_path)
    });
    let library_path = output_folder.join("libguest32cxx.so");
    if !library_path.exists()
        || !output_folder.join("test/libcxxtest.so").exists()
        || !output_folder.join("test/libgnutest.so").exists()
    {
        let mut command = Command::new("bash");
        command
            .arg(folder.join("build.sh"))
            .arg("test")
            .env("GUEST32_CXX_OUT", &output_folder);
        run(command, "building the 32-bit C++ runtime (guest32-cxx/build.sh test)");
    }
    println!("cargo:rerun-if-changed={}", library_path.display());
    println!("cargo:rustc-env=GUEST32_CXX_LIBRARY={}", library_path.display());
    println!("cargo:rustc-env=GUEST32_CXX_OUT_DIR={}", output_folder.display());
}

fn list_files(folder: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            list_files(&path, files);
        } else {
            files.push(path);
        }
    }
}

fn run(mut command: Command, description: &str) {
    let status = command
        .status()
        .unwrap_or_else(|error| panic!("{description}: could not start ({error})"));
    assert!(status.success(), "{description} failed: {command:?}");
}

fn ndk_tools() -> PathBuf {
    let ndk_root = std::env::var_os("NDK")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(DEFAULT_NDK_RELATIVE_PATH));
    ndk_root.join("toolchains/llvm/prebuilt/linux-x86_64/bin")
}
