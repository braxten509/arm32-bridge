//! Converting a game: one APK, or a bundle of several APKs, into one that runs on a 64-bit-only phone.
//!
//! Used by `main.rs`. It finds out what native code the game has, reads the libraries, lists the phone
//! functions the bridge lacks (`report_missing`), applies the known game fixes, and hands each APK to `rewrite.rs`.
//! It also uses `bundle.rs`, `fixes.rs` and `dex.rs`.
//!
//! Main parts, in order: what native code the files hold (`Bits`), `convert()` for a single APK,
//! `convert_bundle()` for a bundle, and the helpers they share (the bridge files, the game data copy, the
//! known fixes and the missing-function report).

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::cli::Options;
use crate::rewrite::{dex_files, rewrite, Bridge, BundleContext, Native, BRIDGE_FILE};
use crate::{bundle, dex, fixes, offline, Failure};

/// 32-bit ARM library folders, the better one first.
const ARM32_ABIS: [&str; 2] = ["armeabi-v7a", "armeabi"];
/// Four-byte magic prefix of every ELF binary (`\x7fELF`).
const ELF_MAGIC: &[u8; 4] = b"\x7fELF";

/// Files read from one 32-bit ABI folder (or recovered from an already-converted APK).
struct AbiFiles {
    libraries: Vec<(String, Vec<u8>)>,
    data_files: Vec<(String, Vec<u8>)>,
    existing_settings: String,
    existing_offline_pack: Option<Vec<u8>>,
}

/// The library file name if `name` is a library directly in lib/<abi>/.
pub fn library_in(abi: &str, name: &str) -> Option<String> {
    name.strip_prefix(&format!("lib/{abi}/"))
        .filter(|file| file.ends_with(".so") && !file.contains('/'))
        .map(String::from)
}

/// What native code a set of file names (one APK, or every piece of a bundle) has:
/// 64 for any 64-bit ARM library, else the best 32-bit ARM folder, else none.
pub enum Bits {
    SixtyFour,
    ThirtyTwo(&'static str),
    None,
}

pub fn bits<'a>(names: impl Iterator<Item = &'a String> + Clone) -> Bits {
    if names.clone().any(|name| library_in("arm64-v8a", name).is_some()) {
        return Bits::SixtyFour;
    }
    match ARM32_ABIS
        .into_iter()
        .find(|abi| names.clone().any(|name| library_in(abi, name).is_some()))
    {
        Some(abi) => Bits::ThirtyTwo(abi),
        None => Bits::None,
    }
}

/// True when `bytes` begins with the ELF magic header (`\x7fELF`).
///
/// Non-ELF `.so` blobs (like anti-cheat/asset data files packed in `lib/<abi>/`) are copied verbatim,
/// while any ELF file continues through `report_missing` so truncated or wrong-architecture ELFs are
/// still reported as errors rather than silently treated as data.
fn has_elf_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(ELF_MAGIC)
}

/// True when an APK or bundle already holds Game Bridge's 32-bit bridge library under `abi`.
fn is_bridged_converted<'a>(abi: &str, names: impl Iterator<Item = &'a String> + Clone) -> bool {
    names
        .clone()
        .any(|name| library_in(abi, name).as_deref() == Some(BRIDGE_FILE))
}

/// Reads an already-converted 32-bit APK's original `*-arm32.so` libraries, non-ELF data files,
/// settings file, and legacy offline pack while skipping old bridge and stand-in copies.
fn read_bridged_libraries<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    abi: &str,
    standin_names: &std::collections::HashSet<String>,
) -> Result<AbiFiles, Failure> {
    let names: Vec<String> = archive.file_names().map(String::from).collect();
    let mut libraries = Vec::new();
    let mut data_files = Vec::new();
    let mut existing_settings = String::new();
    let mut existing_offline_pack = None;
    for name in &names {
        let Some(file) = library_in(abi, name) else {
            continue;
        };
        if file == BRIDGE_FILE || standin_names.contains(&file) {
            continue;
        }
        let mut bytes = Vec::new();
        archive.by_name(name)?.read_to_end(&mut bytes)?;
        if file == fixes::SETTINGS_FILE {
            existing_settings = String::from_utf8_lossy(&bytes).into_owned();
        } else if file == offline::PACK_FILE {
            existing_offline_pack = Some(bytes);
        } else if let Some(stem) = file.strip_suffix("-arm32.so") {
            libraries.push((format!("{stem}.so"), bytes));
        } else {
            data_files.push((file, bytes));
        }
    }
    Ok(AbiFiles {
        libraries,
        data_files,
        existing_settings,
        existing_offline_pack,
    })
}

fn collect_standin_names<'a>(abi: &str, names: impl Iterator<Item = &'a String>) -> std::collections::HashSet<String> {
    names
        .filter_map(|name| library_in(abi, name))
        .filter_map(|file| file.strip_suffix("-arm32.so").map(|stem| format!("{stem}.so")))
        .collect()
}

fn merge_settings(existing: &str, generated: &str) -> String {
    let mut lines: Vec<&str> = Vec::new();
    for line in existing.lines().chain(generated.lines()) {
        if !line.trim().is_empty() && !lines.contains(&line) {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

fn read_libraries<R: Read + Seek>(archive: &mut ZipArchive<R>, abi: &str) -> Result<AbiFiles, Failure> {
    let names: Vec<String> = archive.file_names().map(String::from).collect();
    let mut libraries = Vec::new();
    let mut data_files = Vec::new();
    for name in &names {
        if let Some(file) = library_in(abi, name) {
            let mut bytes = Vec::new();
            archive.by_name(name)?.read_to_end(&mut bytes)?;
            if has_elf_magic(&bytes) {
                libraries.push((file, bytes));
            } else {
                data_files.push((file, bytes));
            }
        }
    }
    Ok(AbiFiles {
        libraries,
        data_files,
        existing_settings: String::new(),
        existing_offline_pack: None,
    })
}

/// Ensures native library and non-ELF `.so` file names never collide with each other or with Game Bridge files.
fn check_native_name_collisions<'a>(
    library_names: impl IntoIterator<Item = &'a str>,
    data_names: impl IntoIterator<Item = &'a str>,
) -> Result<(), Failure> {
    let mut seen = std::collections::HashSet::new();
    for name in [BRIDGE_FILE, fixes::SETTINGS_FILE, offline::PACK_FILE] {
        seen.insert(name.to_string());
    }
    for library in library_names {
        if !seen.insert(library.to_string()) {
            return Err(Failure::Other(format!(
                "duplicate or reserved native library name: {library}"
            )));
        }
        if let Some(stem) = library.strip_suffix(".so") {
            let original = format!("{stem}-arm32.so");
            if !seen.insert(original) {
                return Err(Failure::Other(format!(
                    "native library {library} collides with another library's converted copy"
                )));
            }
        }
    }
    for file in data_names {
        if !seen.insert(file.to_string()) {
            return Err(Failure::Other(format!(
                "non-ELF file {file} collides with a native library or Game Bridge file name"
            )));
        }
    }
    Ok(())
}

/// The bridge and stand-in builds, read from the paths given.
struct Parts {
    bridge: Vec<u8>,
    standin: Vec<u8>,
}

impl Parts {
    fn read(options: &Options) -> Result<Parts, Failure> {
        let read = |path: &Path| std::fs::read(path).map_err(|problem| format!("read {}: {problem}", path.display()));
        Ok(Parts {
            bridge: read(&options.bridge)?,
            standin: read(&options.standin)?,
        })
    }
}

pub fn convert(options: &Options) -> Result<(), Failure> {
    println!("step Reading the game");
    let mut archive = ZipArchive::new(File::open(&options.input)?)?;
    let carries_game_data = std::fs::metadata(&options.input)?.len() > dex::PLAY_EXPANSION_APK_LIMIT;
    let names: Vec<String> = archive.file_names().map(String::from).collect();
    let already_bridged = is_bridged_converted(&options.abi, names.iter());
    let mut abi_files = if already_bridged {
        let standins = collect_standin_names(&options.abi, names.iter());
        println!("abi {}", options.abi);
        read_bridged_libraries(&mut archive, &options.abi, &standins)?
    } else {
        let abi = match bits(names.iter()) {
            Bits::SixtyFour => {
                let helper = read_pacer(options)?;
                println!("abi arm64-v8a");
                println!("step Adding the frame helper");
                let native = Native::Paced {
                    helper: Some(&helper),
                    loader: true,
                };
                return rewrite(
                    &mut archive,
                    &options.output,
                    options,
                    carries_game_data,
                    native,
                    &[],
                    &BundleContext::default(),
                );
            }
            Bits::None => return Err(Failure::No32),
            Bits::ThirtyTwo(abi) => abi,
        };
        println!("abi {abi}");
        read_libraries(&mut archive, abi)?
    };
    if abi_files.libraries.is_empty() {
        return Err(Failure::No32);
    }
    check_native_name_collisions(
        abi_files.libraries.iter().map(|(file, _)| file.as_str()),
        abi_files.data_files.iter().map(|(file, _)| file.as_str()),
    )?;

    println!("step Checking which phone functions the game needs");
    report_missing(&options.work, &abi_files.libraries)?;

    let applied = known_fixes(&mut abi_files.libraries);
    let combined_settings = merge_settings(&abi_files.existing_settings, &applied.settings);
    println!("step Swapping in the bridge");
    let parts = Parts::read(options)?;
    let bridge = Bridge {
        library: &parts.bridge,
        settings: &combined_settings,
        preserved_pack: abi_files.existing_offline_pack.as_deref(),
    };
    let native = Native::Bridged {
        bridge: Some(bridge),
        standin: &parts.standin,
        libraries: &abi_files.libraries,
        data_files: &abi_files.data_files,
    };
    rewrite(
        &mut archive,
        &options.output,
        options,
        carries_game_data,
        native,
        &[],
        &BundleContext::default(),
    )
}

/// The 64-bit frame helper, or Already64 when none was given.
fn read_pacer(options: &Options) -> Result<Vec<u8>, Failure> {
    let path = options.pacer.as_ref().ok_or(Failure::Already64)?;
    std::fs::read(path).map_err(|problem| Failure::Other(format!("read {}: {problem}", path.display())))
}

pub fn convert_bundle(options: &Options, mut bundle: bundle::Bundle) -> Result<(), Failure> {
    println!("step Reading the game");
    let carries_game_data = std::fs::metadata(&options.input)?.len() > dex::PLAY_EXPANSION_APK_LIMIT;
    let every_name: Vec<String> = bundle.pieces.iter().flat_map(|piece| piece.names()).collect();
    let already_bridged = is_bridged_converted(&options.abi, every_name.iter());
    let (abi, helper) = if already_bridged {
        (options.abi.as_str(), None)
    } else {
        match bits(every_name.iter()) {
            Bits::SixtyFour => ("arm64-v8a", Some(read_pacer(options)?)),
            Bits::None => return Err(Failure::No32),
            Bits::ThirtyTwo(abi) => (abi, None),
        }
    };
    println!("abi {abi}");
    // A piece of only libraries for other phones (config.x86.apk, or the old
    // armeabi when armeabi-v7a is there) can't be installed next to the converted one.
    bundle.pieces.retain(|piece| {
        let names = piece.names();
        let has_libraries = names
            .iter()
            .any(|name| name.starts_with("lib/") && name.ends_with(".so"));
        let keep = !has_libraries || piece.has_code() || names.iter().any(|name| library_in(abi, name).is_some());
        if !keep {
            println!("step Leaving out {} (made for other phones)", piece.name);
        }
        keep
    });
    let bundle_context = collect_bundle_context(&mut bundle)?;
    if let Some(helper) = &helper {
        println!("step Adding the frame helper");
        std::fs::create_dir_all(&options.output)?;
        let tables = resource_tables(&mut bundle);
        // The helper goes with the game's first 64-bit libraries, the loader with its Java code.
        let mut helper_added = false;
        for piece in bundle.pieces.iter_mut() {
            let has_libraries = piece.names().iter().any(|name| library_in(abi, name).is_some());
            let native = Native::Paced {
                helper: (!helper_added && has_libraries).then_some(helper.as_slice()),
                loader: piece.is_base(),
            };
            helper_added |= has_libraries;
            rewrite(
                &mut piece.archive,
                &options.output.join(&piece.name),
                options,
                carries_game_data,
                native,
                &tables,
                &bundle_context,
            )?;
            println!("piece {}", piece.name);
        }
        return copy_game_data(options, &bundle);
    }
    let standin_names = already_bridged.then(|| collect_standin_names(abi, every_name.iter()));
    let mut piece_files = Vec::new();
    for piece in &mut bundle.pieces {
        if let Some(standins) = &standin_names {
            piece_files.push(read_bridged_libraries(&mut piece.archive, abi, standins)?);
        } else {
            piece_files.push(read_libraries(&mut piece.archive, abi)?);
        }
    }

    let all_libraries: Vec<(String, Vec<u8>)> = piece_files
        .iter()
        .flat_map(|files| files.libraries.iter().cloned())
        .collect();
    if all_libraries.is_empty() {
        return Err(Failure::No32);
    }
    check_native_name_collisions(
        piece_files
            .iter()
            .flat_map(|files| files.libraries.iter().map(|(file, _)| file.as_str())),
        piece_files
            .iter()
            .flat_map(|files| files.data_files.iter().map(|(file, _)| file.as_str())),
    )?;
    println!("step Checking which phone functions the game needs");
    report_missing(&options.work, &all_libraries)?;

    let mut settings = String::new();
    let mut preserved_pack: Option<Vec<u8>> = None;
    for files in &mut piece_files {
        settings = merge_settings(&settings, &files.existing_settings);
        settings = merge_settings(&settings, &known_fixes(&mut files.libraries).settings);
        if preserved_pack.is_none() {
            preserved_pack = files.existing_offline_pack.clone();
        }
    }
    println!("step Swapping in the bridge");
    let parts = Parts::read(options)?;
    std::fs::create_dir_all(&options.output)?;
    let tables = resource_tables(&mut bundle);
    let mut bridge_added = false;
    for (piece, files) in bundle.pieces.iter_mut().zip(&piece_files) {
        let output = options.output.join(&piece.name);
        // The bridge goes in once, with the first 32-bit libraries; all pieces' libraries end up in one folder.
        let bridge = (!bridge_added && !files.libraries.is_empty()).then_some(Bridge {
            library: &parts.bridge,
            settings: &settings,
            preserved_pack: preserved_pack.as_deref(),
        });
        bridge_added |= bridge.is_some();
        let native = Native::Bridged {
            bridge,
            standin: &parts.standin,
            libraries: &files.libraries,
            data_files: &files.data_files,
        };
        rewrite(
            &mut piece.archive,
            &output,
            options,
            carries_game_data,
            native,
            &tables,
            &bundle_context,
        )?;
        println!("piece {}", piece.name);
    }
    copy_game_data(options, &bundle)
}

/// Collects Apache HTTP usage and cross-split class/interface hierarchies across every code piece.
fn collect_bundle_context(bundle: &mut bundle::Bundle) -> Result<BundleContext, Failure> {
    let mut uses_apache_http = false;
    let mut superclasses: HashMap<String, String> = HashMap::new();
    let mut interfaces: HashMap<String, Vec<String>> = HashMap::new();
    let mut base_can_pack_offline = false;
    for piece in &mut bundle.pieces {
        if !piece.has_code() {
            continue;
        }
        let dexes = dex_files(&mut piece.archive)?;
        if dex::uses_apache_http(&dexes) {
            uses_apache_http = true;
        }
        superclasses.extend(dex::collect_superclasses(&dexes));
        interfaces.extend(dex::collect_interfaces(&dexes));
        if piece.is_base() && crate::rewrite::dex_numbering_contiguous(piece.archive.file_names()) {
            base_can_pack_offline = true;
        }
    }
    Ok(BundleContext {
        uses_apache_http,
        superclasses,
        interfaces,
        allow_split_offline_shims: base_can_pack_offline,
    })
}

/// Every piece's resource table (for the icon: its pictures may be in another piece).
fn resource_tables(bundle: &mut bundle::Bundle) -> Vec<Vec<u8>> {
    bundle
        .pieces
        .iter_mut()
        .filter_map(|piece| {
            let mut bytes = Vec::new();
            piece
                .archive
                .by_name("resources.arsc")
                .ok()?
                .read_to_end(&mut bytes)
                .ok()?;
            Some(bytes)
        })
        .collect()
}

/// A bundle's game data, copied to obb/ in the output folder.
fn copy_game_data(options: &Options, bundle: &bundle::Bundle) -> Result<(), Failure> {
    if !bundle.game_data.is_empty() {
        println!("step Copying game data");
        let mut outer = ZipArchive::new(File::open(&options.input)?)?;
        for (index, relative) in &bundle.game_data {
            let target = options.output.join("obb").join(relative);
            if relative.split('/').any(|part| part == ".." || part.is_empty()) {
                return Err(Failure::Other(format!(
                    "game data file with an unsafe path: {relative}"
                )));
            }
            std::fs::create_dir_all(target.parent().unwrap())?;
            std::io::copy(&mut outer.by_index(*index)?, &mut File::create(&target)?)?;
            println!("obb {relative}");
        }
    }
    Ok(())
}

/// Applies the known fixes for particular games (fixes.rs) and reports them.
fn known_fixes(libraries: &mut [(String, Vec<u8>)]) -> fixes::Applied {
    let applied = fixes::apply(libraries);
    if !applied.report.is_empty() {
        println!("step Applying known fixes for this game");
    }
    for line in &applied.report {
        println!("{line}");
    }
    applied
}

/// Lists (`missing <name>`) the phone functions the libraries import that the
/// bridge has no handler for. The libraries are written to a scratch folder
/// so the loader finds the ones they need next to them.
fn report_missing(work: &Path, libraries: &[(String, Vec<u8>)]) -> Result<(), Failure> {
    if libraries.is_empty() {
        return Ok(());
    }
    let folder = work.join(format!("apk-convert-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    for (file, bytes) in libraries {
        std::fs::write(folder.join(file), bytes)?;
    }
    let paths: Vec<PathBuf> = libraries.iter().map(|(file, _)| folder.join(file)).collect();
    let result = arm32_bridge::android::system_calls::missing_imports(&paths);
    let _ = std::fs::remove_dir_all(&folder);
    for name in result? {
        println!("missing {name}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;

    const MINIMAL_TEST_ELF_BYTES: usize = 64;

    fn minimal_elf_bytes() -> Vec<u8> {
        let mut bytes = vec![0u8; MINIMAL_TEST_ELF_BYTES];
        bytes[..ELF_MAGIC.len()].copy_from_slice(ELF_MAGIC);
        bytes
    }

    #[test]
    fn partitions_elf_libraries_from_non_elf_data_files() {
        assert!(has_elf_magic(&minimal_elf_bytes()));
        assert!(!has_elf_magic(b"TARA\x00\x00\x00\x00"));
        assert!(!has_elf_magic(b"\x7fEL"));

        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer.start_file("lib/armeabi-v7a/libUE4.so", options).unwrap();
        writer.write_all(&minimal_elf_bytes()).unwrap();
        writer.start_file("lib/armeabi-v7a/libpickle.so", options).unwrap();
        writer.write_all(b"TARA-not-an-elf-blob").unwrap();
        let mut archive = ZipArchive::new(writer.finish().unwrap()).unwrap();

        let Ok(files) = read_libraries(&mut archive, "armeabi-v7a") else {
            panic!("reading synthetic test archive failed");
        };
        assert_eq!(files.libraries.len(), 1);
        assert_eq!(files.libraries[0].0, "libUE4.so");
        assert_eq!(files.data_files.len(), 1);
        assert_eq!(files.data_files[0].0, "libpickle.so");
        assert_eq!(files.data_files[0].1, b"TARA-not-an-elf-blob");
        assert!(check_native_name_collisions(["libUE4.so"], ["libpickle.so"]).is_ok());
        assert!(check_native_name_collisions(["libUE4.so"], ["libUE4-arm32.so"]).is_err());
        assert!(check_native_name_collisions(["libUE4.so"], [BRIDGE_FILE]).is_err());
        assert!(check_native_name_collisions(["libUE4.so"], ["libUE4.so"]).is_err());
        assert!(check_native_name_collisions(["libUE4.so", "libUE4.so"], []).is_err());
    }

    #[test]
    fn reads_already_bridged_apk_libraries_and_preserves_embedded_files() {
        let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        writer
            .start_file(format!("lib/arm64-v8a/{BRIDGE_FILE}"), options)
            .unwrap();
        writer.write_all(&minimal_elf_bytes()).unwrap();
        writer.start_file("lib/arm64-v8a/libUE4.so", options).unwrap();
        writer.write_all(&minimal_elf_bytes()).unwrap();
        writer.start_file("lib/arm64-v8a/libUE4-arm32.so", options).unwrap();
        writer.write_all(&minimal_elf_bytes()).unwrap();
        writer.start_file("lib/arm64-v8a/libgabriel.so", options).unwrap();
        writer.write_all(b"non-elf-xigncode-blob").unwrap();
        writer
            .start_file(format!("lib/arm64-v8a/{}", fixes::SETTINGS_FILE), options)
            .unwrap();
        writer.write_all(b"key_one=1\n").unwrap();
        writer
            .start_file(format!("lib/arm64-v8a/{}", offline::PACK_FILE), options)
            .unwrap();
        writer.write_all(b"old-offline-pack").unwrap();
        let mut archive = ZipArchive::new(writer.finish().unwrap()).unwrap();
        let names: Vec<String> = archive.file_names().map(String::from).collect();

        assert!(is_bridged_converted("arm64-v8a", names.iter()));
        let standin_names = collect_standin_names("arm64-v8a", names.iter());
        assert!(standin_names.contains("libUE4.so"));
        assert!(!standin_names.contains("libgabriel.so"));

        let Ok(extracted) = read_bridged_libraries(&mut archive, "arm64-v8a", &standin_names) else {
            panic!("reading bridged test archive failed");
        };
        assert_eq!(extracted.libraries.len(), 1);
        assert_eq!(extracted.libraries[0].0, "libUE4.so");
        assert_eq!(extracted.data_files.len(), 1);
        assert_eq!(extracted.data_files[0].0, "libgabriel.so");
        assert_eq!(extracted.data_files[0].1, b"non-elf-xigncode-blob");
        assert_eq!(extracted.existing_settings, "key_one=1\n");
        assert_eq!(
            extracted.existing_offline_pack.as_deref(),
            Some(b"old-offline-pack".as_slice())
        );

        assert_eq!(merge_settings("key_one=1\n", ""), "key_one=1\n");
        assert_eq!(
            merge_settings("key_one=1\n", "key_one=1\nkey_two=2\n"),
            "key_one=1\nkey_two=2\n"
        );
    }
}
