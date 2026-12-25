//! `--inspect`: what kind of game file this is and what it holds, without changing anything.
//!
//! Used by `main.rs` and by the phone app, which reads the printed lines. It prints the file kind, whether a
//! bundle carries game data, whether the game starts Google Play's expansion download, what native code it has
//! and whether it is built on a game engine. It uses `bundle.rs`, `dex.rs` and `needed.rs`.
//!
//! Main parts, in order: the engine library lists, `inspect()`, `report_code()`, the own-engine size rule
//! (`own_engine`, `java_size`), and the expansion download check.

use std::fs::File;
use std::io::{Read, Seek};
use std::path::Path;

use zip::ZipArchive;

use crate::convert::{bits, library_in, Bits};
use crate::rewrite::{BRIDGE_FILE, PACER_FILE};
use crate::{bundle, dex, needed};

/// `--inspect`: what kind of file it is and what native code it has, and for
/// a bundle optionally its base APK copied out.
pub fn inspect(input: &Path, base: Option<&Path>, work: &Path) -> Result<(), String> {
    let scratch = work.join(format!("apk-convert-pieces-{}", std::process::id()));
    let result = (|| {
        match bundle::open(input, &scratch)? {
            None => {
                let mut archive = ZipArchive::new(File::open(input).map_err(|problem| problem.to_string())?)
                    .map_err(|problem| problem.to_string())?;
                println!("kind apk");
                println!("download {}", yes_no(starts_download(&mut archive)));
                let names: Vec<String> = archive.file_names().map(String::from).collect();
                report_code(&names, |abi| own_engine(&mut archive, abi) > java_size(&mut archive));
            }
            Some(mut bundle) => {
                println!("kind bundle");
                println!("data {}", yes_no(!bundle.game_data.is_empty()));
                let piece = match bundle.pieces.iter().position(|piece| piece.has_code()) {
                    // The base, else (an unusual bundle) the first piece with code.
                    Some(first) => {
                        let base = (0..bundle.pieces.len())
                            .find(|&index| bundle.pieces[index].is_base())
                            .unwrap_or(first);
                        &mut bundle.pieces[base]
                    }
                    None => return Err("the bundle has no base APK".into()),
                };
                println!("download {}", yes_no(starts_download(&mut piece.archive)));
                if let Some(base) = base {
                    bundle::save(piece, base).map_err(|problem| format!("copy out {}: {problem}", piece.name))?;
                }
                let names: Vec<String> = bundle.pieces.iter().flat_map(|piece| piece.names()).collect();
                report_code(&names, |abi| {
                    let engine = bundle
                        .pieces
                        .iter_mut()
                        .map(|piece| own_engine(&mut piece.archive, abi))
                        .max()
                        .unwrap_or(0);
                    engine
                        > bundle
                            .pieces
                            .iter_mut()
                            .map(|piece| java_size(&mut piece.archive))
                            .sum()
                });
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    result
}

/// Libraries of game engines: an app built with one is a game even when its
/// manifest doesn't say so (Unity, Unreal, Godot, cocos2d-x, libGDX, Defold,
/// GameMaker, Solar2D, LÖVE). Only file names in lib/<abi>/ count.
fn is_engine_library(path: &str) -> bool {
    let Some(file) = path
        .strip_prefix("lib/")
        .and_then(|rest| rest.split_once('/'))
        .map(|(_, file)| file)
    else {
        return false;
    };
    let Some(stem) = file.strip_prefix("lib").and_then(|rest| rest.strip_suffix(".so")) else {
        return false;
    };
    matches!(
        stem,
        "unity" | "il2cpp" | "UE4" | "Unreal" | "godot_android" | "gdx" | "dmengine" | "yoyo" | "corona" | "love"
    ) || stem.starts_with("cocos2d")
}

/// Prints `bits`, `engine`, and any detected anti-tamper `blocker` for an APK's or a bundle's file
/// names. `own_engine` says whether the libraries of one ABI folder hold an engine of the app's own;
/// it only runs when no known engine is there.
fn report_code(names: &[String], own_engine: impl FnOnce(&str) -> bool) {
    let (bits, abi) = match bits(names.iter()) {
        Bits::SixtyFour => ("64", Some("arm64-v8a")),
        Bits::ThirtyTwo(abi) => ("32", Some(abi)),
        Bits::None => ("none", None),
    };
    println!("bits {bits}");
    let engine = names.iter().any(|name| is_engine_library(name)) || abi.is_some_and(own_engine);
    println!("engine {}", yes_no(engine));
    if let Some((summary, detail)) = detect_blocker(names.iter().map(String::as_str)) {
        println!("blocker {summary}|{detail}");
    }
}

/// Detects anti-cheat or APK-packer libraries under `lib/<abi>/` that reject re-signed or bridged apps.
pub fn detect_blocker<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<(&'static str, &'static str)> {
    let stems: Vec<&str> = names
        .into_iter()
        .filter_map(|path| path.strip_prefix("lib/")?.split_once('/').map(|(_, file)| file))
        .filter_map(|file| file.strip_suffix("-arm32.so").or_else(|| file.strip_suffix(".so")))
        .collect();
    if stems.contains(&"libxigncode") {
        return Some((
            "Blocked by XIGNCODE anti-cheat",
            "This game uses Wellbia XIGNCODE anti-cheat, which detects re-signed or bridged APKs and shuts the game down on startup.",
        ));
    }
    if stems.contains(&"libngsm") {
        return Some((
            "Blocked by Nexon anti-cheat (NGSM)",
            "This game uses Nexon Game Security (NGSM) anti-tamper protection, which rejects re-signed or bridged APKs and crashes on startup.",
        ));
    }
    if stems.contains(&"libAppGuard") || stems.contains(&"libappguard") {
        return Some((
            "Blocked by AppGuard anti-tamper",
            "This game uses AppGuard anti-tamper protection, which blocks re-signed or bridged APKs from starting.",
        ));
    }
    if stems
        .iter()
        .any(|stem| matches!(*stem, "libjiagu" | "libDexHelper" | "libSecShell" | "libtup"))
    {
        return Some((
            "Blocked by APK tamper protection",
            "This app uses a hardened APK packer that verifies the original signature and prevents Game Bridge from running it.",
        ));
    }
    None
}

/// Libraries a game's own engine draws with and plays sound through.
const GRAPHICS_LIBRARIES: [&str; 4] = ["libGLESv1_CM.so", "libGLESv2.so", "libGLESv3.so", "libvulkan.so"];
/// Android's own sound libraries, and the game sound libraries games ship next to their
/// engine (OpenAL Soft, FMOD), which load Android's while running.
const SOUND_LIBRARIES: [&str; 8] = [
    "libOpenSLES.so",
    "libaaudio.so",
    "libopenal.so",
    "libfmod.so",
    "libfmodL.so",
    "libfmodex.so",
    "libfmodevent.so",
    "libfmodstudio.so",
];
/// Libraries Game Bridge itself ships (in its app, and in the games it converts): never a game's engine.
const OWN_LIBRARIES: [&str; 5] = [
    BRIDGE_FILE,
    PACER_FILE,
    "libapkconvert.so",
    "libgamebridge_ios.so",
    "libgamebridge_ios_32bit.so",
];

/// The size of the biggest library in lib/<abi>/ that looks like a game engine of the app's own.
///
/// PvZ 2's libPVZ2.so is one. It asks for a sound library itself, and for a graphics library either itself or
/// by holding its name, which it may load while running (the Infinity Blade ports dlopen libGLESv2.so or the
/// ANGLE copy they ship). 0 if there is none.
///
/// Most ordinary apps leave drawing to Android's views or a web page and the sound to Android's players. The
/// size rule keeps out most of those that do it themselves: video calls do it in a part smaller than their Java
/// code, while a game's engine is most of the game.
fn own_engine<R: Read + Seek>(archive: &mut ZipArchive<R>, abi: &str) -> u64 {
    let names: Vec<String> = archive
        .file_names()
        .filter(|name| library_in(abi, name).is_some_and(|file| !OWN_LIBRARIES.contains(&file.as_str())))
        .map(String::from)
        .collect();
    names
        .iter()
        .filter_map(|name| {
            let mut file = archive.by_name(name).ok()?;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).ok()?;
            let needed = needed::needed(&bytes)?;
            (plays(&needed) && (draws(&needed) || names_graphics_library(&bytes))).then_some(bytes.len() as u64)
        })
        .max()
        .unwrap_or(0)
}

/// Whether a library's bytes hold a graphics library's file name as a whole text of its own
/// ("libGLESv2.so" or "/system/lib64/libGLESv2.so", ending in a zero byte), the way a name
/// handed to dlopen is stored.
fn names_graphics_library(bytes: &[u8]) -> bool {
    GRAPHICS_LIBRARIES.iter().any(|name| {
        let mut text = name.as_bytes().to_vec();
        text.push(0);
        bytes
            .windows(text.len())
            .enumerate()
            .any(|(start, window)| window == text.as_slice() && (start == 0 || matches!(bytes[start - 1], 0 | b'/')))
    })
}

/// The size of the app's Java code (its classes*.dex files, unpacked).
fn java_size<R: Read + Seek>(archive: &mut ZipArchive<R>) -> u64 {
    let dex_files: Vec<String> = archive
        .file_names()
        .filter(|name| name.starts_with("classes") && name.ends_with(".dex") && !name.contains('/'))
        .map(String::from)
        .collect();
    dex_files
        .iter()
        .filter_map(|name| archive.by_name(name).ok().map(|file| file.size()))
        .sum()
}

fn draws(needed: &[String]) -> bool {
    needed.iter().any(|name| GRAPHICS_LIBRARIES.contains(&name.as_str()))
}

fn plays(needed: &[String]) -> bool {
    needed.iter().any(|name| SOUND_LIBRARIES.contains(&name.as_str()))
}

fn yes_no(answer: bool) -> &'static str {
    if answer {
        "yes"
    } else {
        "no"
    }
}

/// Whether the game's own code starts Google Play's expansion-file download
/// (dex::starts_expansion_download) and doesn't fetch its data file itself (dex::fetches_own_data).
fn starts_download<R: Read + Seek>(archive: &mut ZipArchive<R>) -> bool {
    let dex_files: Vec<String> = archive
        .file_names()
        .filter(|name| name.starts_with("classes") && name.ends_with(".dex") && !name.contains('/'))
        .map(String::from)
        .collect();
    let (mut starts, mut fetches) = (false, false);
    for name in &dex_files {
        let mut bytes = Vec::new();
        if archive
            .by_name(name)
            .ok()
            .and_then(|mut file| file.read_to_end(&mut bytes).ok())
            .is_some()
        {
            starts = starts || dex::starts_expansion_download(&bytes);
            fetches = fetches || dex::fetches_own_data(&bytes);
        }
    }
    starts && !fetches
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    use super::*;

    #[test]
    fn engine_libraries() {
        assert!(is_engine_library("lib/arm64-v8a/libunity.so"));
        assert!(is_engine_library("lib/arm64-v8a/libcocos2dcpp.so"));
        assert!(is_engine_library("lib/armeabi-v7a/libUE4.so"));
        assert!(!is_engine_library("lib/arm64-v8a/libunityads.so"));
        assert!(!is_engine_library("assets/libunity.so"));
        assert!(!is_engine_library("lib/arm64-v8a/libc++_shared.so"));
    }

    #[test]
    fn own_engines() {
        let names = |list: &[&str]| list.iter().map(|name| name.to_string()).collect::<Vec<_>>();
        let draws_and_plays = |list: &[&str]| draws(&names(list)) && plays(&names(list));
        assert!(draws_and_plays(&[
            "libz.so",
            "libGLESv2.so",
            "libOpenSLES.so",
            "libc.so"
        ]));
        assert!(draws_and_plays(&["libvulkan.so", "libaaudio.so"]));
        assert!(!draws_and_plays(&["libGLESv2.so", "libEGL.so", "libc.so"]));
        assert!(!draws_and_plays(&["libOpenSLES.so", "libc.so"]));
    }

    #[test]
    fn graphics_libraries_named_in_code() {
        assert!(names_graphics_library(b"\x7fELF\0libGLESv2.so\0libEGL.so\0"));
        assert!(names_graphics_library(b"x\0/system/lib64/libvulkan.so\0"));
        assert!(names_graphics_library(b"libGLESv3.so\0"));
        // Only whole names: a longer name, or one that runs on, is another library.
        assert!(!names_graphics_library(b"\0libGLESv2_angle.so\0"));
        assert!(!names_graphics_library(b"\0mylibGLESv2.so\0"));
        assert!(!names_graphics_library(b"\0libGLESv2.so.1\0"));
        assert!(!names_graphics_library(b"\0libEGL.so\0libc.so\0"));
    }

    #[test]
    fn own_engine_with_graphics_loaded_by_name() {
        // An APK with `dex_size` bytes of Java code and one library that links `needs` and
        // names libGLESv2.so in its data, the way the Infinity Blade ports do.
        let apk_named = |file: &str, needs: &[&str], dex_size: usize| {
            let mut library = needed::tests::library64(needs);
            library.extend_from_slice(b"\0libGLESv2.so\0libEGL.so\0");
            library.resize(library.len() + 1000, 0);
            let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            writer.start_file("classes.dex", options).unwrap();
            writer.write_all(&vec![0; dex_size]).unwrap();
            writer.start_file(format!("lib/arm64-v8a/{file}"), options).unwrap();
            writer.write_all(&library).unwrap();
            ZipArchive::new(writer.finish().unwrap()).unwrap()
        };
        let apk = |needs: &[&str], dex_size: usize| apk_named("libgame.so", needs, dex_size);
        let is_engine = |mut archive: ZipArchive<_>| own_engine(&mut archive, "arm64-v8a") > java_size(&mut archive);
        assert!(is_engine(apk(&["libOpenSLES.so", "libc.so"], 100)));
        // No sound library of its own: not an engine.
        assert!(!is_engine(apk(&["libc.so"], 100)));
        // Smaller than the Java code: the size rule still says no.
        assert!(!is_engine(apk(&["libOpenSLES.so", "libc.so"], 100_000)));
        // Sound through a game sound library the game ships (Infinity Blade's OpenAL).
        assert!(is_engine(apk(&["libopenal.so", "libGLESv2.so"], 100)));
        // Game Bridge's own bridge draws and plays too, but is no game's engine.
        assert!(!is_engine(apk_named(
            BRIDGE_FILE,
            &["libOpenSLES.so", "libEGL.so"],
            100
        )));
        assert!(!is_engine(apk_named(
            "libapkconvert.so",
            &["libOpenSLES.so", "libEGL.so"],
            100
        )));
    }

    #[test]
    fn blocker_libraries() {
        assert_eq!(
            detect_blocker(["lib/armeabi-v7a/libUE4.so", "lib/armeabi-v7a/libxigncode.so"]).map(|(summary, _)| summary),
            Some("Blocked by XIGNCODE anti-cheat")
        );
        assert_eq!(
            detect_blocker(["lib/arm64-v8a/libngsm-arm32.so"]).map(|(summary, _)| summary),
            Some("Blocked by Nexon anti-cheat (NGSM)")
        );
        assert_eq!(
            detect_blocker(["lib/armeabi-v7a/libjiagu.so"]).map(|(summary, _)| summary),
            Some("Blocked by APK tamper protection")
        );
        assert_eq!(
            detect_blocker(["lib/armeabi-v7a/libunity.so", "lib/arm64-v8a/libarm32_bridge.so"]),
            None
        );
    }
}
