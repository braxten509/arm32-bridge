//! Converting a game: one APK, or a bundle of several APKs, into one that runs on a 64-bit-only phone.
//!
//! Used by `main.rs`. It finds out what native code the game has, reads the libraries, lists the phone
//! functions the bridge lacks (`report_missing`), applies the known game fixes, and hands each APK to `rewrite.rs`.
//! It also uses `bundle.rs`, `fixes.rs` and `dex.rs`.
//!
//! Main parts, in order: what native code the files hold (`Bits`), `convert()` for a single APK,
//! `convert_bundle()` for a bundle, and the helpers they share (the bridge files, the game data copy, the
//! known fixes and the missing-function report).

use std::fs::File;
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use zip::ZipArchive;

use crate::cli::Options;
use crate::rewrite::{dex_files, rewrite, Bridge, Native};
use crate::{bundle, dex, fixes, Failure};

/// 32-bit ARM library folders, the better one first.
const ARM32_ABIS: [&str; 2] = ["armeabi-v7a", "armeabi"];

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

fn read_libraries<R: Read + Seek>(archive: &mut ZipArchive<R>, abi: &str) -> Result<Vec<(String, Vec<u8>)>, Failure> {
    let names: Vec<String> = archive.file_names().map(String::from).collect();
    let mut libraries = Vec::new();
    for name in &names {
        if let Some(file) = library_in(abi, name) {
            let mut bytes = Vec::new();
            archive.by_name(name)?.read_to_end(&mut bytes)?;
            libraries.push((file, bytes));
        }
    }
    Ok(libraries)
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
                false,
            );
        }
        Bits::None => return Err(Failure::No32),
        Bits::ThirtyTwo(abi) => abi,
    };
    let mut libraries = read_libraries(&mut archive, abi)?;
    println!("abi {abi}");

    println!("step Checking which phone functions the game needs");
    report_missing(&options.work, &libraries)?;

    let applied = known_fixes(&mut libraries);
    println!("step Swapping in the bridge");
    let parts = Parts::read(options)?;
    let bridge = Bridge {
        library: &parts.bridge,
        settings: &applied.settings,
    };
    let native = Native::Bridged {
        bridge: Some(bridge),
        standin: &parts.standin,
        libraries: &libraries,
    };
    rewrite(
        &mut archive,
        &options.output,
        options,
        carries_game_data,
        native,
        &[],
        false,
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
    let (abi, helper) = match bits(every_name.iter()) {
        Bits::SixtyFour => ("arm64-v8a", Some(read_pacer(options)?)),
        Bits::None => return Err(Failure::No32),
        Bits::ThirtyTwo(abi) => (abi, None),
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
    let bundle_apache_http = bundle_uses_apache_http(&mut bundle)?;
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
                bundle_apache_http,
            )?;
            println!("piece {}", piece.name);
        }
        return copy_game_data(options, &bundle);
    }
    let mut libraries = Vec::new();
    for piece in &mut bundle.pieces {
        libraries.push(read_libraries(&mut piece.archive, abi)?);
    }

    println!("step Checking which phone functions the game needs");
    report_missing(&options.work, &libraries.concat())?;

    let mut settings = String::new();
    for libraries in &mut libraries {
        settings.push_str(&known_fixes(libraries).settings);
    }
    println!("step Swapping in the bridge");
    let parts = Parts::read(options)?;
    std::fs::create_dir_all(&options.output)?;
    let tables = resource_tables(&mut bundle);
    let mut bridge_added = false;
    for (piece, libraries) in bundle.pieces.iter_mut().zip(&libraries) {
        let output = options.output.join(&piece.name);
        // The bridge goes in once, with the first 32-bit libraries; all pieces' libraries end up in one folder.
        let bridge = (!bridge_added && !libraries.is_empty()).then_some(Bridge {
            library: &parts.bridge,
            settings: &settings,
        });
        bridge_added |= bridge.is_some();
        let native = Native::Bridged {
            bridge,
            standin: &parts.standin,
            libraries,
        };
        rewrite(
            &mut piece.archive,
            &output,
            options,
            carries_game_data,
            native,
            &tables,
            bundle_apache_http,
        )?;
        println!("piece {}", piece.name);
    }
    copy_game_data(options, &bundle)
}

/// True when any piece in `bundle` has dex code referencing `org.apache.http.*`.
fn bundle_uses_apache_http(bundle: &mut bundle::Bundle) -> Result<bool, Failure> {
    for piece in &mut bundle.pieces {
        if piece.has_code() && dex::uses_apache_http(&dex_files(&mut piece.archive)?) {
            return Ok(true);
        }
    }
    Ok(false)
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
