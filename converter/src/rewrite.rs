//! Rewriting one APK: its Java code, manifest, icons and native libraries.
//!
//! Used by `convert.rs` for every piece it converts. It writes the APK again without its old signature, fixes the
//! dex files (`dex.rs`), edits the manifest (`manifest.rs`), adds the round icons (`icon.rs`), and puts in the
//! bridge, the stand-in libraries, the frame helper and the offline pack, as `Native` says.
//!
//! Main parts, in order: the file-name constants, `Bridge` and `Native` (what happens to the libraries),
//! `rewrite()`, the legacy-compatibility provider (`maybe_add_compat_provider`), and the helpers that number the
//! `classesN.dex` files.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::cli::Options;
use crate::{dex, fixes, icon, manifest, manifest_edits, offline, Failure};

/// Alignment for uncompressed native libraries (Android maps them directly).
const LIBRARY_ALIGNMENT: u16 = 4096;
/// zipalign's alignment for other uncompressed entries.
pub const ENTRY_ALIGNMENT: u16 = 4;
/// The annotation marking a native method that is called without env and class.
const CRITICAL_NATIVE: &[u8] = b"Ldalvik/annotation/optimization/CriticalNative;";
/// The bridge's file name in the converted APK; the stand-in looks for it.
pub const BRIDGE_FILE: &str = "libarm32_bridge.so";
/// The 64-bit frame helper's file name in a converted 64-bit game.
pub const PACER_FILE: &str = "libgamebridge_pacer.so";
/// The Java class that loads it (pacer/java, built by tools/build-pacer-dex.sh).
const PACER_DEX: &[u8] = include_bytes!("../assets/pacer.dex");
const PACER_CLASS: &str = "dev.braxten.gamebridge.Pacer";
/// The Java provider that restores an old game's in-process targetSdkVersion when
/// Game Bridge had to raise the manifest targetSdkVersion (converter/java, tools/build-compat-dex.sh).
pub const COMPAT_DEX: &[u8] = include_bytes!("../assets/compat.dex");
const COMPAT_CLASS: &str = "dev.braxten.gamebridge.LegacyCompat";
/// Android 9+ removed `org.apache.http.legacy` from the default classpath for API 28+ targets.
const APACHE_HTTP_LEGACY_LIBRARY: &str = "org.apache.http.legacy";
/// 64-bit games' libraries are kept 16 KB aligned: phones with 16 KB memory pages need it.
pub const LIBRARY_ALIGNMENT_64: u16 = 16384;

/// The bridge library, and the settings file text to put next to it (empty for none).
#[derive(Clone, Copy)]
pub struct Bridge<'a> {
    pub library: &'a [u8],
    pub settings: &'a str,
}

/// What happens to a piece's native libraries.
pub enum Native<'a> {
    /// 32-bit: `libraries` swapped for the stand-in (originals kept as
    /// lib<name>-arm32.so), non-ELF `data_files` copied verbatim, and when given,
    /// the bridge added (with the game's settings file).
    Bridged {
        bridge: Option<Bridge<'a>>,
        standin: &'a [u8],
        libraries: &'a [(String, Vec<u8>)],
        data_files: &'a [(String, Vec<u8>)],
    },
    /// 64-bit: libraries kept; the frame helper added when given, and when
    /// `loader`, the Java class that loads it (with its manifest entry).
    Paced { helper: Option<&'a [u8]>, loader: bool },
}

/// The archive's dex files (classes*.dex at the top).
pub fn dex_files<R: Read + Seek>(archive: &mut ZipArchive<R>) -> Result<Vec<Vec<u8>>, Failure> {
    let names: Vec<String> = archive
        .file_names()
        .filter(|name| name.starts_with("classes") && name.ends_with(".dex") && !name.contains('/'))
        .map(String::from)
        .collect();
    let mut files = Vec::new();
    for name in names {
        let mut bytes = Vec::new();
        archive.by_name(&name)?.read_to_end(&mut bytes)?;
        files.push(bytes);
    }
    Ok(files)
}

/// Writes `archive` to `output` without its old signature, with the dex and
/// manifest fixes and its native libraries handled as `native` says.
pub fn rewrite<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    output: &Path,
    options: &Options,
    carries_game_data: bool,
    native: Native,
    // A bundle's pieces' resource tables (for the icon: its pictures may be in another piece).
    tables: &[Vec<u8>],
    // True when another piece in the same bundle references `org.apache.http.*`.
    bundle_uses_apache_http: bool,
) -> Result<(), Failure> {
    let paced = matches!(native, Native::Paced { .. });
    let adds_loader = matches!(native, Native::Paced { loader: true, .. });
    // Offline answers need the bridge (32-bit games only for now). In a split bundle the
    // classes go in with the Java code and the pack with the bridge, each once.
    let offline = options.offline_pack.is_some() && !paced;
    if options.offline_pack.is_some() && paced {
        println!("warn offline answers need the bridge; this 64-bit game keeps its network");
    }
    let has_code = archive.file_names().any(|name| name == "classes.dex");
    let dex_contiguous = dex_numbering_contiguous(archive.file_names());
    let offline_pack = match &options.offline_pack {
        Some(folder) if offline && matches!(native, Native::Bridged { bridge: Some(_), .. }) => Some(
            offline::pack_folder(folder)
                .map_err(|problem| Failure::Other(format!("offline pack {}: {problem}", folder.display())))?,
        ),
        _ => None,
    };
    let read = |archive: &mut ZipArchive<R>, name: &str| -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        archive.by_name(name).ok()?.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    };
    let manifest_preview = read(archive, "AndroidManifest.xml");
    let dex_preview = if has_code { dex_files(archive)? } else { Vec::new() };
    // The client class is renamed in every dex file or in none (dex.rs fix 7).
    let rename_client = offline && has_code && !dex_preview.iter().any(|bytes| dex::offline_http_client_refused(bytes));
    let seed_obb = dex::uses_expansion_prefs(&dex_preview);
    let needs_apache_http = bundle_uses_apache_http || dex::uses_apache_http(&dex_preview);
    let superclasses = dex::collect_superclasses(&dex_preview);
    let planned_target = options
        .min_target_sdk
        .zip(manifest_preview.as_deref().and_then(manifest::target_sdk))
        .and_then(|(minimum, old)| (old < minimum).then_some((old, minimum)));
    let patch_phone_ids = planned_target.is_some_and(|(old, new)| old < 23 && new >= 23);
    let has_merged_compat = dex_preview
        .iter()
        .any(|bytes| dex::defines_compat_class(bytes) && !dex::is_compat_dex(bytes));
    let compat_dex_count = dex_preview.iter().filter(|bytes| dex::is_compat_dex(bytes)).count();
    let can_pack_compat = has_code
        && dex_contiguous
        && !has_merged_compat
        && compat_dex_count <= 1
        && manifest_preview.as_deref().is_some_and(|bytes| {
            manifest::split_name(bytes).is_none()
                && !manifest::has_code_false(bytes)
                && manifest::package_name(bytes).is_some()
        });
    let shim_flags = if can_pack_compat {
        planned_target.map_or_else(dex::RuntimeShimFlags::default, |(old, new)| {
            dex::RuntimeShimFlags::from_sdk_transition(old, new)
        })
    } else {
        dex::RuntimeShimFlags::default()
    };
    let needs_shims = dex::needs_runtime_shims(&dex_preview, &superclasses, shim_flags);
    drop(dex_preview);
    let mut offline_client = false;
    let mut adds_compat = false;
    let mut replaced_compat_dex = false;
    let mut applied_shims = false;
    let mut next_dex = next_dex_number(archive.file_names());
    let mut writer = ZipWriter::new(File::create(output)?);
    let stored = |alignment: u16| {
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .with_alignment(alignment)
    };
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let round_icons = match (manifest_preview.as_deref(), read(archive, "resources.arsc")) {
        (Some(manifest), Some(table)) => icon::round_icons(manifest, &table, tables),
        _ => None,
    };
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        let name = entry.name().to_string();
        let signature_file = name.starts_with("META-INF/")
            && (name == "META-INF/MANIFEST.MF"
                || [".SF", ".RSA", ".DSA", ".EC"]
                    .iter()
                    .any(|ending| name.ends_with(ending)));
        if signature_file || entry.is_dir() || (name.starts_with("lib/") && !paced) {
            continue;
        }
        if name.starts_with("lib/") {
            // A 64-bit game keeps its libraries; stored ones stay page-aligned (Android maps them straight from the APK).
            if entry.compression() == CompressionMethod::Stored {
                drop(entry);
                let mut bytes = Vec::new();
                archive.by_index(index)?.read_to_end(&mut bytes)?;
                writer.start_file(name.as_str(), stored(LIBRARY_ALIGNMENT_64))?;
                writer.write_all(&bytes)?;
            } else {
                writer.raw_copy_file(entry)?;
            }
            continue;
        }
        let is_dex = name.starts_with("classes") && name.ends_with(".dex") && !name.contains('/');
        let is_manifest = name == "AndroidManifest.xml";
        if let (Some(icons), "resources.arsc") = (&round_icons, name.as_str()) {
            drop(entry);
            // Android maps the table straight from the APK: stored, 4-byte aligned.
            writer.start_file(name.as_str(), stored(4))?;
            writer.write_all(&icons.table)?;
            continue;
        }
        if is_dex || is_manifest || entry.compression() == CompressionMethod::Stored {
            let was_stored = entry.compression() == CompressionMethod::Stored;
            drop(entry);
            let mut bytes = Vec::new();
            archive.by_index(index)?.read_to_end(&mut bytes)?;
            let mut entry_options = stored(ENTRY_ALIGNMENT);
            if is_dex {
                if name == "classes.dex" {
                    println!("step Fixing known Java problems");
                }
                if dex::is_compat_dex(&bytes) {
                    if !replaced_compat_dex && !has_merged_compat && compat_dex_count == 1 {
                        bytes = COMPAT_DEX.to_vec();
                        replaced_compat_dex = true;
                        println!("fix {name}: legacy compatibility helper updated");
                    }
                } else {
                    for fix in dex::patch(&mut bytes, carries_game_data, patch_phone_ids) {
                        println!("fix {name}: {}: {} -> {}", fix.reason, fix.old, fix.new);
                    }
                    if rename_client {
                        if let Some(fix) = dex::offline_http_client(&mut bytes) {
                            println!("fix {name}: {}: {} -> {}", fix.reason, fix.old, fix.new);
                            offline_client = true;
                        }
                    }
                    if shim_flags.any() {
                        match dex::patch_runtime_shims(&mut bytes, &superclasses, shim_flags) {
                            Some(fixes) if !fixes.is_empty() => {
                                applied_shims = true;
                                for fix in fixes {
                                    println!("fix {name}: {}: {} -> {}", fix.reason, fix.old, fix.new);
                                }
                            }
                            Some(_) => {}
                            None => {
                                println!("warn {name}: skipped Android 8/12/14 runtime shims (unsupported dex layout)");
                            }
                        }
                    }
                    // Such methods get no env/class arguments; the bridge can't tell them
                    // apart at run time (the annotation isn't visible through reflection).
                    if bytes
                        .windows(CRITICAL_NATIVE.len())
                        .any(|window| window == CRITICAL_NATIVE)
                    {
                        println!("warn {name} uses @CriticalNative, a call style the bridge doesn't support yet; those calls may get wrong values");
                    }
                }
                entry_options = deflated;
            }
            if is_manifest && adds_loader {
                let package = manifest::package_name(&bytes).ok_or("the manifest has no package name")?;
                let changed = manifest::add_provider(&bytes, PACER_CLASS, &format!("{package}.gamebridge.pacer"))?;
                if changed != bytes {
                    println!("fix {name}: frame helper loader ({PACER_CLASS}) added");
                }
                bytes = changed;
            }
            if is_manifest {
                if !paced && manifest::extract_native_libs(&mut bytes) == Some(true) {
                    println!(
                        "fix {name}: extractNativeLibs (the bridge reads the 32-bit parts as files): false -> true"
                    );
                }
                let mut raised_target = None;
                if let Some(minimum) = options.min_target_sdk {
                    match manifest::raise_target_sdk(&mut bytes, minimum) {
                        Ok(Some((old, new))) => {
                            println!("fix {name}: target Android version (Android refuses games made for older versions): {old} -> {new}");
                            raised_target = Some((old, new));
                        }
                        Ok(None) => {}
                        Err(reason) => println!("warn {name}: can't raise the target Android version: {reason}"),
                    }
                }
                apply_manifest_compat(&mut bytes, raised_target, needs_apache_http);
                let lower_sdk = raised_target.and_then(|(old, new)| (old < 24 && new >= 24).then_some(old));
                adds_compat =
                    maybe_add_compat_provider(&mut bytes, lower_sdk, seed_obb, needs_shims, has_code, dex_contiguous);
                if let Some(icons) = &round_icons {
                    if icon::switch_icons(&mut bytes, &icons.switched) > 0 {
                        println!("fix {name}: full-size home-screen icon (the game's own picture filling the phone's icon shape)");
                    }
                }
                if !was_stored {
                    entry_options = deflated;
                }
            }
            writer.start_file(name.as_str(), entry_options)?;
            writer.write_all(&bytes)?;
        } else {
            writer.raw_copy_file(entry)?;
        }
    }
    for (path, xml) in round_icons.iter().flat_map(|icons| &icons.files) {
        writer.start_file(path.as_str(), deflated)?;
        writer.write_all(xml)?;
    }
    let target = |file: &str| format!("lib/{}/{file}", options.abi);
    let (bridge, standin, libraries, data_files): (Option<Bridge>, &[u8], &[(String, Vec<u8>)], &[(String, Vec<u8>)]) =
        match native {
            Native::Bridged {
                bridge,
                standin,
                libraries,
                data_files,
            } => (bridge, standin, libraries, data_files),
            Native::Paced { helper, loader } => {
                if let Some(helper) = helper {
                    // Always next to the game's ARM libraries (the emulator runs those through its translator).
                    writer.start_file(format!("lib/arm64-v8a/{PACER_FILE}"), stored(LIBRARY_ALIGNMENT_64))?;
                    writer.write_all(helper)?;
                }
                if loader {
                    let file = dex_name(next_dex);
                    next_dex += 1;
                    writer.start_file(file.as_str(), deflated)?;
                    writer.write_all(PACER_DEX)?;
                    println!("fix {file}: frame helper loader added");
                }
                (None, &[], &[], &[])
            }
        };
    if offline && has_code {
        if !offline_client {
            println!(
                "warn the game doesn't make Apache HTTP clients the offline answers can reach; it keeps its network"
            );
        }
        let file = dex_name(next_dex);
        next_dex += 1;
        writer.start_file(file.as_str(), deflated)?;
        writer.write_all(offline::OFFLINE_DEX)?;
        println!("fix {file}: offline answer classes added");
    }
    if (adds_compat || applied_shims) && !replaced_compat_dex && !has_merged_compat && compat_dex_count == 0 {
        let file = dex_name(next_dex);
        next_dex += 1;
        writer.start_file(file.as_str(), deflated)?;
        writer.write_all(COMPAT_DEX)?;
        println!("fix {file}: legacy compatibility helper added");
    }
    let _ = next_dex;
    if let Some(pack) = &offline_pack {
        writer.start_file(target(offline::PACK_FILE), stored(LIBRARY_ALIGNMENT))?;
        writer.write_all(pack)?;
        println!("fix lib: offline answers added ({} KB pack)", pack.len() / 1024);
    }
    if let Some(bridge) = bridge {
        writer.start_file(target(BRIDGE_FILE), stored(LIBRARY_ALIGNMENT))?;
        writer.write_all(bridge.library)?;
        if !bridge.settings.is_empty() {
            writer.start_file(target(fixes::SETTINGS_FILE), stored(LIBRARY_ALIGNMENT))?;
            writer.write_all(bridge.settings.as_bytes())?;
        }
    }
    for (file, bytes) in libraries {
        let stem = file.strip_suffix(".so").unwrap();
        writer.start_file(target(&format!("{stem}-arm32.so")), stored(LIBRARY_ALIGNMENT))?;
        writer.write_all(bytes)?;
        writer.start_file(target(file), stored(LIBRARY_ALIGNMENT))?;
        writer.write_all(standin)?;
        println!("step Stand-in for {file}");
    }
    for (file, bytes) in data_files {
        writer.start_file(target(file), stored(LIBRARY_ALIGNMENT))?;
        writer.write_all(bytes)?;
        println!("step Kept non-ELF {file}");
    }
    writer.finish()?;
    Ok(())
}

/// Injects Android 9+ and Android 10+ manifest compatibility settings on base APKs.
///
/// When `raised_target` crosses API 28 or API 29, adds `android:usesCleartextTraffic="true"` (unless cleartext
/// traffic or a network security config is already set) and `android:requestLegacyExternalStorage="true"`.
///
/// When the effective target Android version is 28 or higher and any game dex references `org.apache.http.*`,
/// inserts `<uses-library android:name="org.apache.http.legacy" android:required="false" />`.
pub fn apply_manifest_compat(bytes: &mut Vec<u8>, raised_target: Option<(u32, u32)>, needs_apache_http: bool) -> bool {
    if manifest::split_name(bytes).is_some() {
        return false;
    }
    let mut changed_any = false;
    let effective_target = manifest::target_sdk(bytes);
    let add_cleartext = raised_target.is_some_and(|(old, new)| old < 28 && new >= 28);
    let add_legacy_storage = raised_target.is_some_and(|(old, new)| old < 29 && new >= 29)
        || (raised_target.is_none() && effective_target == Some(29));
    if add_cleartext || add_legacy_storage {
        match manifest_edits::add_application_compat_flags(bytes, add_cleartext, add_legacy_storage) {
            Ok((changed, added)) => {
                if added.cleartext_traffic || added.legacy_external_storage {
                    *bytes = changed;
                    changed_any = true;
                }
                if added.cleartext_traffic {
                    println!("fix AndroidManifest.xml: android:usesCleartextTraffic=\"true\" added");
                }
                if added.legacy_external_storage {
                    println!("fix AndroidManifest.xml: android:requestLegacyExternalStorage=\"true\" added");
                }
            }
            Err(reason) => println!("warn AndroidManifest.xml: couldn't add application compatibility flags: {reason}"),
        }
    }
    if needs_apache_http && effective_target.is_some_and(|sdk| sdk >= 28) {
        match manifest_edits::add_uses_library(bytes, APACHE_HTTP_LEGACY_LIBRARY, false) {
            Ok(changed) if changed != *bytes => {
                *bytes = changed;
                changed_any = true;
                println!("fix AndroidManifest.xml: Apache HTTP legacy library ({APACHE_HTTP_LEGACY_LIBRARY}) added");
            }
            Ok(_) => {}
            Err(reason) => println!("warn AndroidManifest.xml: couldn't add {APACHE_HTTP_LEGACY_LIBRARY}: {reason}"),
        }
    }
    changed_any
}

/// Adds `LegacyCompat` to `AndroidManifest.xml` when the game needs targetSdk compatibility
/// (raised from < 24 to >= 24), `ExpansionPrefs` OBB discovery (`seed_obb`), or Android 8/12/14 runtime shims.
/// Returns true if the provider was newly added (so the caller should also add `COMPAT_DEX`).
pub fn maybe_add_compat_provider(
    bytes: &mut Vec<u8>,
    lower_sdk: Option<u32>,
    seed_obb: bool,
    needs_shims: bool,
    has_code: bool,
    dex_contiguous: bool,
) -> bool {
    if lower_sdk.is_none() && !seed_obb && !needs_shims {
        return false;
    }
    if !has_code || manifest::split_name(bytes).is_some() {
        return false;
    }
    if manifest::has_code_false(bytes) {
        println!("warn AndroidManifest.xml: skipped legacy compatibility helper (android:hasCode is false)");
        return false;
    }
    if !dex_contiguous {
        println!(
            "warn AndroidManifest.xml: skipped legacy compatibility helper (non-contiguous classesN.dex numbering)"
        );
        return false;
    }
    let Some(package) = manifest::package_name(bytes) else {
        return false;
    };
    let sdk = lower_sdk.unwrap_or(0);
    let authority = if seed_obb {
        format!("{package}.gamebridge.compat.{sdk}.obb")
    } else {
        format!("{package}.gamebridge.compat.{sdk}")
    };
    match manifest::add_provider(bytes, COMPAT_CLASS, &authority) {
        Ok(changed) if changed != *bytes => {
            *bytes = changed;
            let mut details = Vec::new();
            if let Some(old) = lower_sdk {
                details.push(format!("target {old}"));
            }
            if seed_obb {
                details.push("OBB prefs".into());
            }
            if needs_shims {
                details.push("runtime shims".into());
            }
            println!(
                "fix AndroidManifest.xml: legacy compatibility helper ({COMPAT_CLASS}) added ({})",
                details.join(" + ")
            );
            true
        }
        Ok(_) => false,
        Err(reason) => {
            println!("warn AndroidManifest.xml: couldn't add legacy compatibility helper: {reason}");
            false
        }
    }
}

/// The next free dex index (1 = classes.dex, 2 = classes2.dex, …).
pub fn next_dex_number<'a>(names: impl Iterator<Item = &'a str>) -> u32 {
    let highest = dex_numbers(names).into_iter().max();
    highest.map_or(1, |number| number + 1)
}

/// Whether top-level `classes*.dex` files form a gap-free `1..=max` sequence.
/// Android's multidex loader stops at the first missing index, so adding a new
/// dex after a gap would never be loaded and would crash when instantiated.
pub fn dex_numbering_contiguous<'a>(names: impl Iterator<Item = &'a str>) -> bool {
    let numbers = dex_numbers(names);
    let Some(&highest) = numbers.iter().max() else {
        return false;
    };
    (1..=highest).all(|index| numbers.contains(&index))
}

fn dex_numbers<'a>(names: impl Iterator<Item = &'a str>) -> Vec<u32> {
    names
        .filter(|name| !name.contains('/'))
        .filter_map(|name| name.strip_prefix("classes")?.strip_suffix(".dex"))
        .filter_map(|number| {
            if number.is_empty() {
                Some(1)
            } else {
                number
                    .parse::<u32>()
                    .ok()
                    .filter(|&parsed| parsed >= 2 && parsed.to_string() == number)
            }
        })
        .collect()
}

pub fn dex_name(number: u32) -> String {
    if number <= 1 {
        "classes.dex".into()
    } else {
        format!("classes{number}.dex")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_dex_names() {
        assert_eq!(
            dex_name(next_dex_number(["classes.dex", "res/a.xml"].into_iter())),
            "classes2.dex"
        );
        assert_eq!(
            dex_name(next_dex_number(
                ["classes.dex", "classes2.dex", "classes10.dex"].into_iter()
            )),
            "classes11.dex"
        );
        assert_eq!(
            dex_name(next_dex_number(["AndroidManifest.xml"].into_iter())),
            "classes.dex"
        );
    }

    #[test]
    fn manifest_compat_adds_legacy_external_storage_on_target_29() {
        let mut target_29 = include_bytes!("testdata/target23.axml").to_vec();
        assert_eq!(manifest::raise_target_sdk(&mut target_29, 29), Ok(Some((23, 29))));
        assert!(apply_manifest_compat(&mut target_29, None, false));
        // Second pass must be a no-op once the attribute is present.
        assert!(!apply_manifest_compat(&mut target_29, None, false));

        // Target 30+ without raising targetSdk must not inject the Android 10 flag.
        let mut target_30 = include_bytes!("testdata/target23.axml").to_vec();
        assert_eq!(manifest::raise_target_sdk(&mut target_30, 30), Ok(Some((23, 30))));
        assert!(!apply_manifest_compat(&mut target_30, None, false));
    }
}
