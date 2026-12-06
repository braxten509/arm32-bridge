//! Unit tests for APK rewriting helpers in `rewrite.rs`.
//!
//! Used by `rewrite.rs` via `#[path = "rewrite_tests.rs"] mod tests;`. Uses `rewrite`'s internal
//! helpers and `manifest` to verify DEX slot numbering and manifest compatibility edits.
//!
//! Main parts, in order: `next_dex_names` and `manifest_compat_adds_legacy_external_storage_on_target_29`.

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
