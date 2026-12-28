//! Packs our builds of Swift's open libraries into Game Bridge.
//!
//! Called by `parts/base/build.rs`. Takes the libraries `swift_libraries/build.sh` made on a Mac from the
//! folder `IOS_SWIFT_LIBRARIES` names, or from its usual place; none are kept in Git. Without
//! them the build goes on, and games that expect Swift on the phone can't start.
//!
//! Main parts, in order: `build`, and the list of libraries for `src/loader/swift_libraries.rs`.

use std::fmt::Write;
use std::path::{Path, PathBuf};

const FOLDER_SETTING: &str = "IOS_SWIFT_LIBRARIES";
/// Where `build.sh` puts them, inside the home folder.
const BUILT_FOLDER: &str = ".cache/gamebridge/swift-libraries";
/// `ios/` as seen from the base part's build: a folder given without its full path counts from there.
const LAYER_FOLDER: &str = "../..";
/// Half the size of the files; the highest level saves little more and takes far longer.
const PACK_LEVEL: u8 = 8;

/// Writes the packed libraries and a list of them, which the loader takes in.
///
/// The list is empty when they are not `wanted`: the engine for 32-bit games holds Unicorn, whose
/// license does not go together with theirs.
pub fn build(wanted: bool) {
    println!("cargo:rerun-if-changed=../../build/swift_libraries.rs");
    println!("cargo:rerun-if-env-changed={FOLDER_SETTING}");
    println!("cargo:rerun-if-env-changed=HOME");
    let folder = std::env::var_os(FOLDER_SETTING)
        .filter(|folder| !folder.is_empty())
        .map(|folder| Path::new(LAYER_FOLDER).join(folder))
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").expect("HOME")).join(BUILT_FOLDER));
    println!("cargo:rerun-if-changed={}", folder.display());
    let output = PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo output directory"));
    if !wanted {
        std::fs::write(output.join("swift_libraries.rs"), list(&[], &output)).expect("write an empty list");
        return;
    }
    let mut files: Vec<PathBuf> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|file| file.extension().is_some_and(|extension| extension == "dylib"))
        .collect();
    files.sort();
    if files.is_empty() {
        println!("cargo:warning=Swift's libraries left out: see ios/swift_libraries/README.md");
    }
    std::fs::write(output.join("swift_libraries.rs"), list(&files, &output))
        .expect("write the list of Swift libraries");
}

/// Packs each file and returns the Rust list of (name, size, packed bytes).
fn list(files: &[PathBuf], output: &Path) -> String {
    let mut text = String::from("&[\n");
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        let name = file
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a plain library name");
        let bytes = std::fs::read(file).expect("read a Swift library");
        let packed = output.join(name).with_extension("packed");
        std::fs::write(&packed, miniz_oxide::deflate::compress_to_vec(&bytes, PACK_LEVEL))
            .expect("write a packed library");
        writeln!(text, "    ({name:?}, {}, include_bytes!({packed:?})),", bytes.len()).expect("write to text");
    }
    text + "]\n"
}
