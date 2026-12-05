//! Raising an already-converted APK's target Android version.
//!
//! Used by `main.rs` for the `--raise-target` job. The phone app runs it on games it converted earlier. It
//! rewrites the APK with the manifest's target version raised and the old signature files removed, then uses
//! `manifest.rs`, `dex.rs` and `rewrite.rs` for the edits.
//!
//! The one public function is `raise_target_apk()`.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::rewrite::{
    apply_manifest_compat, dex_files, dex_name, dex_numbering_contiguous, maybe_add_compat_provider, next_dex_number,
    COMPAT_DEX, ENTRY_ALIGNMENT, LIBRARY_ALIGNMENT_64,
};
use crate::{dex, manifest, Failure};

/// Rewrites an already-converted APK with its manifest's target Android version raised to at least `minimum`.
///
/// Its old signature files are stripped (the caller signs the result). When targetSdkVersion is raised from
/// below API 24, this adds Game Bridge's LegacyCompat provider (restoring pre-24 in-process targetSdk checks
/// like implicit service intents). When crossing API 23, it patches restricted TelephonyManager hardware-ID
/// calls to return null.
pub fn raise_target_apk(input: &Path, output: &Path, minimum: u32) -> Result<(), Failure> {
    let mut archive = ZipArchive::new(File::open(input)?)?;
    let has_dex = archive.file_names().any(|name| name == "classes.dex");
    let dex_contiguous = dex_numbering_contiguous(archive.file_names());
    let mut next_dex = next_dex_number(archive.file_names());
    let dex_list = if has_dex { dex_files(&mut archive)? } else { Vec::new() };
    let seed_obb = dex::uses_expansion_prefs(&dex_list);
    let needs_apache_http = dex::uses_apache_http(&dex_list);
    let superclasses = dex::collect_superclasses(&dex_list);
    let has_merged_compat = dex_list
        .iter()
        .any(|bytes| dex::defines_compat_class(bytes) && !dex::is_compat_dex(bytes));
    let compat_dex_count = dex_list.iter().filter(|bytes| dex::is_compat_dex(bytes)).count();
    let mut manifest_bytes: Option<Vec<u8>> = None;
    let mut patch_phone_ids = false;
    let mut shim_flags = dex::RuntimeShimFlags::default();
    let mut adds_compat = false;
    let mut upgrade_compat = false;
    if let Ok(mut entry) = archive.by_name("AndroidManifest.xml") {
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        drop(entry);
        match manifest::raise_target_sdk(&mut bytes, minimum) {
            Ok(Some((old, new))) => {
                println!("raised {old} {new}");
                patch_phone_ids = old < 23 && new >= 23;
                upgrade_compat = !has_merged_compat && compat_dex_count == 1;
                let can_pack_compat = has_dex
                    && dex_contiguous
                    && !has_merged_compat
                    && compat_dex_count <= 1
                    && manifest::split_name(&bytes).is_none()
                    && !manifest::has_code_false(&bytes)
                    && manifest::package_name(&bytes).is_some();
                if can_pack_compat {
                    shim_flags = dex::RuntimeShimFlags::from_sdk_transition(old, new);
                }
                let needs_shims = dex::needs_runtime_shims(&dex_list, &superclasses, shim_flags);
                apply_manifest_compat(&mut bytes, Some((old, new)), needs_apache_http);
                let lower_sdk = (old < 24 && new >= 24).then_some(old);
                adds_compat =
                    maybe_add_compat_provider(&mut bytes, lower_sdk, seed_obb, needs_shims, has_dex, dex_contiguous);
            }
            Ok(None) => {
                if !apply_manifest_compat(&mut bytes, None, needs_apache_http) {
                    println!("unchanged");
                }
            }
            Err(reason) => println!("warn {reason}"),
        }
        manifest_bytes = Some(bytes);
    }
    drop(dex_list);
    let mut replaced_compat_dex = false;
    let mut applied_shims = false;
    let mut writer = ZipWriter::new(File::create(output)?);
    let stored = |alignment: u16| {
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .with_alignment(alignment)
    };
    let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index)?;
        let name = entry.name().to_string();
        let signature_file = name.starts_with("META-INF/")
            && (name == "META-INF/MANIFEST.MF"
                || [".SF", ".RSA", ".DSA", ".EC"]
                    .iter()
                    .any(|ending| name.ends_with(ending)));
        if signature_file || entry.is_dir() {
            continue;
        }
        let is_dex = name.starts_with("classes") && name.ends_with(".dex") && !name.contains('/');
        if name == "AndroidManifest.xml" {
            let was_stored = entry.compression() == CompressionMethod::Stored;
            drop(entry);
            let bytes = manifest_bytes.as_deref().unwrap_or(&[]);
            writer.start_file(
                name.as_str(),
                if was_stored { stored(ENTRY_ALIGNMENT) } else { deflated },
            )?;
            writer.write_all(bytes)?;
        } else if is_dex && (patch_phone_ids || shim_flags.any() || upgrade_compat) {
            let was_stored = entry.compression() == CompressionMethod::Stored;
            drop(entry);
            let mut bytes = Vec::new();
            archive.by_index(index)?.read_to_end(&mut bytes)?;
            if dex::is_compat_dex(&bytes) {
                if upgrade_compat && !replaced_compat_dex {
                    bytes = COMPAT_DEX.to_vec();
                    replaced_compat_dex = true;
                    println!("fix {name}: legacy compatibility helper updated");
                }
            } else {
                if patch_phone_ids {
                    for fix in dex::patch_restricted_phone_ids(&mut bytes) {
                        println!("fix {name}: {}: {} -> {}", fix.reason, fix.old, fix.new);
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
            }
            writer.start_file(
                name.as_str(),
                if was_stored { stored(ENTRY_ALIGNMENT) } else { deflated },
            )?;
            writer.write_all(&bytes)?;
        } else if entry.compression() == CompressionMethod::Stored {
            let alignment = if name.starts_with("lib/") && name.ends_with(".so") {
                LIBRARY_ALIGNMENT_64
            } else {
                ENTRY_ALIGNMENT
            };
            drop(entry);
            writer.start_file(name.as_str(), stored(alignment))?;
            std::io::copy(&mut archive.by_index(index)?, &mut writer)?;
        } else {
            writer.raw_copy_file(entry)?;
        }
    }
    if (adds_compat || applied_shims) && !replaced_compat_dex && !has_merged_compat && compat_dex_count == 0 {
        let file = dex_name(next_dex);
        next_dex += 1;
        writer.start_file(file.as_str(), deflated)?;
        writer.write_all(COMPAT_DEX)?;
        println!("fix {file}: legacy compatibility helper added");
    }
    let _ = next_dex;
    writer.finish()?;
    Ok(())
}
