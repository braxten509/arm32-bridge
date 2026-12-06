//! Questions the converter asks about a dex file: does the game fetch its own data, or start Play's download?
//!
//! Used by `dex.rs` (fix 4 uses `download_screens`), `rewrite.rs` (OBB seeding) and `inspect.rs` (the
//! `download` line). It reads with `dex_reader.rs` and never changes the file.
//!
//! Main parts, in order: `download_screens()`, `starts_expansion_download()`, `fetches_own_data()`,
//! `is_compat_dex()`, `uses_expansion_prefs()`, and `uses_apache_http()`, then the bounds-checked string reader they share.

use std::collections::HashMap;

use crate::dex_reader::{instructions, methods, Dex};
use crate::little_endian::read_word;

const DOWNLOADER_CLIENT: &str = "Lcom/google/android/vending/expansion/downloader/IDownloaderClient;";
const INTENT_FOR_CLASS: &str = "Landroid/content/Intent;.<init>:(Landroid/content/Context;Ljava/lang/Class;)V";
const COMPAT_CLASS: &[u8] = b"Ldev/braxten/gamebridge/LegacyCompat;";
const COMPAT_INNER_PREFIX: &[u8] = b"Ldev/braxten/gamebridge/LegacyCompat$";
const PACER_CLASS: &[u8] = b"Ldev/braxten/gamebridge/Pacer;";
const PACER_INNER_PREFIX: &[u8] = b"Ldev/braxten/gamebridge/Pacer$";
const OFFLINE_CLASS: &[u8] = b"Ldev/braxten/gamebridge/Offline;";
const OFFLINE_PREFIX: &[u8] = b"Ldev/braxten/gamebridge/Offline";
const OFFLINE_PROVIDER_CLASS: &[u8] = b"Ldev/braxten/gamebridge/GameBridgeOfflineProvider";
const OFFLINE_APACHE_CLASS: &[u8] = b"Lorg/apache/http/impl/client/OfflineHttpClient;";

/// Fix 4: expansion-file download screens -> the screen each opens when its download is done.
pub fn download_screens(dex: &Dex) -> HashMap<u32, u32> {
    let (class_count, class_defs) = (dex.word(0x60) as usize, dex.word(0x64) as usize);
    let mut targets: HashMap<u32, Vec<u32>> = HashMap::new();
    for class in 0..class_count {
        let class_def = class_defs + class * 32;
        let own_type = dex.word(class_def);
        if !dex
            .interfaces(class_def)
            .iter()
            .any(|&index| dex.type_name(index) == DOWNLOADER_CLIENT)
        {
            continue;
        }
        // `const-class vA, X` followed by `new Intent(context, X)`: the screen it opens.
        for (_, code) in methods(dex, class_def) {
            let list = instructions(dex, code);
            for pair in list.windows(2) {
                let (first, next) = (&pair[0].1, &pair[1].1);
                if first[0] & 0xFF == 0x1C
                    && u32::from(first[1]) != own_type
                    && next[0] & 0xFF == 0x70
                    && dex.method(next[1].into()).0 == INTENT_FOR_CLASS
                {
                    targets.entry(own_type).or_default().push(first[1].into());
                }
            }
        }
    }
    let opened: Vec<u32> = targets.values().flatten().copied().collect();
    targets
        .into_iter()
        .filter_map(|(screen, mut to)| {
            to.sort_unstable();
            to.dedup();
            // Exactly one place to go, and never a screen that another download screen opens
            // (the game's own screen can take part in the download kit too).
            (to.len() == 1 && !opened.contains(&screen)).then(|| (screen, to[0]))
        })
        .collect()
}

/// True when the game's own code starts Google Play's expansion-file download.
///
/// That means a call to the kit's `startDownloadServiceIfRequired` from outside the kit and outside a broadcast
/// receiver. The kit's sample alarm receiver only restarts a download that was already running, and games that
/// ship the kit unused (Puzzle Craft 2) have nothing else calling it.
///
/// Games that need their data file (Assassin's Creed Pirates) call it from their loading screen.
pub fn starts_expansion_download(data: &[u8]) -> bool {
    let dex = Dex { data };
    let (class_count, class_defs) = (dex.word(0x60) as usize, dex.word(0x64) as usize);
    (0..class_count).any(|class| {
        let class_def = class_defs + class * 32;
        if dex
            .type_name(dex.word(class_def))
            .starts_with("Lcom/google/android/vending/")
        {
            return false;
        }
        methods(&dex, class_def).into_iter().any(|(method_index, code)| {
            dex.method(method_index).1 != "onReceive"
                && instructions(&dex, code).iter().any(|(_, units)| {
                    matches!(units[0] & 0xFF, 0x6E..=0x72 | 0x74..=0x78) && units.len() > 1 && {
                        let called = dex.method(units[1].into()).0;
                        called.starts_with("Lcom/google/android/vending/expansion/downloader/")
                            && called.contains(".startDownloadServiceIfRequired:")
                    }
                })
        })
    })
}

/// True when the game's code holds the web address of a game data file (`http…/….obb`): it
/// downloads its data file itself (PvZ 2 mods fetch theirs from GitHub on first start), so it
/// doesn't need the one Google Play used to deliver, even when it also calls the download kit.
pub fn fetches_own_data(data: &[u8]) -> bool {
    let dex = Dex { data };
    (0..dex.word(0x38)).any(|index| {
        let text = dex.string(index);
        (text.starts_with("http://") || text.starts_with("https://")) && text.ends_with(".obb")
    })
}

/// True when `data` defines `LegacyCompat` (either as a standalone helper dex or merged into another dex).
pub fn defines_compat_class(data: &[u8]) -> bool {
    compat_class_summary(data).is_some_and(|(has_compat, _)| has_compat)
}

/// True when `data` is Game Bridge's own standalone `compat.dex` helper.
///
/// Requires `LegacyCompat` to be defined AND every class in `data` to belong to `LegacyCompat` (the
/// class itself or its `LegacyCompat$*` inner classes), so a repackaged dex containing unrelated game
/// classes is never mistaken for the standalone helper.
pub fn is_compat_dex(data: &[u8]) -> bool {
    compat_class_summary(data).is_some_and(|(has_compat, only_compat)| has_compat && only_compat)
}

/// True when `data` defines Game Bridge's `Pacer` 64-bit frame helper class.
pub fn defines_pacer_class(data: &[u8]) -> bool {
    class_group_summary(data, PACER_CLASS, PACER_INNER_PREFIX).is_some_and(|(has_class, _)| has_class)
}

/// True when `data` is Game Bridge's standalone `pacer.dex` helper.
pub fn is_pacer_dex(data: &[u8]) -> bool {
    class_group_summary(data, PACER_CLASS, PACER_INNER_PREFIX)
        .is_some_and(|(has_class, only_class)| has_class && only_class)
}

/// True when `data` defines Game Bridge's `Offline` helper class.
pub fn defines_offline_class(data: &[u8]) -> bool {
    offline_class_summary(data).is_some_and(|(has_offline, _)| has_offline)
}

/// True when `data` is Game Bridge's standalone `offline.dex` helper.
pub fn is_offline_dex(data: &[u8]) -> bool {
    offline_class_summary(data).is_some_and(|(has_offline, only_offline)| has_offline && only_offline)
}

fn offline_class_summary(data: &[u8]) -> Option<(bool, bool)> {
    if data.len() < 0x70 || !data.starts_with(b"dex\n") {
        return None;
    }
    let (string_count, string_offset) = (read_word(data, 0x38)?, read_word(data, 0x3C)?);
    let (type_count, type_offset) = (read_word(data, 0x40)?, read_word(data, 0x44)?);
    let (class_count, class_offset) = (read_word(data, 0x60)? as usize, read_word(data, 0x64)? as usize);
    if class_count == 0 {
        return Some((false, false));
    }
    let mut has_offline = false;
    let mut only_offline = true;
    for index in 0..class_count {
        let class_type = read_word(data, class_offset.checked_add(index.checked_mul(32)?)?)?;
        if class_type >= type_count {
            return None;
        }
        let descriptor_index = read_word(data, (type_offset as usize).checked_add(class_type as usize * 4)?)?;
        if descriptor_index >= string_count {
            return None;
        }
        let string_data_offset = read_word(
            data,
            (string_offset as usize).checked_add(descriptor_index as usize * 4)?,
        )?;
        let bytes = checked_string_bytes(data, string_data_offset as usize)?;
        if bytes == OFFLINE_CLASS {
            has_offline = true;
        } else if !bytes.starts_with(OFFLINE_PREFIX)
            && !bytes.starts_with(OFFLINE_PROVIDER_CLASS)
            && bytes != OFFLINE_APACHE_CLASS
        {
            only_offline = false;
        }
    }
    Some((has_offline, only_offline))
}

fn compat_class_summary(data: &[u8]) -> Option<(bool, bool)> {
    class_group_summary(data, COMPAT_CLASS, COMPAT_INNER_PREFIX)
}

fn class_group_summary(data: &[u8], main_class: &[u8], inner_prefix: &[u8]) -> Option<(bool, bool)> {
    if data.len() < 0x70 || !data.starts_with(b"dex\n") {
        return None;
    }
    let (string_count, string_offset) = (read_word(data, 0x38)?, read_word(data, 0x3C)?);
    let (type_count, type_offset) = (read_word(data, 0x40)?, read_word(data, 0x44)?);
    let (class_count, class_offset) = (read_word(data, 0x60)? as usize, read_word(data, 0x64)? as usize);
    if class_count == 0 {
        return Some((false, false));
    }
    let mut has_main = false;
    let mut only_group = true;
    for index in 0..class_count {
        let class_type = read_word(data, class_offset.checked_add(index.checked_mul(32)?)?)?;
        if class_type >= type_count {
            return None;
        }
        let descriptor_index = read_word(data, (type_offset as usize).checked_add(class_type as usize * 4)?)?;
        if descriptor_index >= string_count {
            return None;
        }
        let string_data_offset = read_word(
            data,
            (string_offset as usize).checked_add(descriptor_index as usize * 4)?,
        )?;
        let bytes = checked_string_bytes(data, string_data_offset as usize)?;
        if bytes == main_class {
            has_main = true;
        } else if !bytes.starts_with(inner_prefix) {
            only_group = false;
        }
    }
    Some((has_main, only_group))
}

/// True when the game's dex files use Gameloft's `ExpansionPrefs` SharedPreferences for OBB filenames.
///
/// The keys are `mainFileName` and `patchFileName`. Those games normally rely on Google Play Licensing to
/// populate `ExpansionPrefs`. On a fresh install or restore without Play Licensing, `LegacyCompat` seeds those
/// keys from the app's own OBB folder so the game finds its data.
///
/// Skips Game Bridge's own `LegacyCompat` helper dex so re-runs don't self-trigger.
pub fn uses_expansion_prefs(dexes: &[Vec<u8>]) -> bool {
    let (mut has_prefs, mut has_main) = (false, false);
    for data in dexes {
        if data.len() < 0x70 || !data.starts_with(b"dex\n") || is_compat_dex(data) {
            continue;
        }
        let dex = Dex { data };
        let count = dex.word(0x38) as usize;
        let offset = dex.word(0x3C) as usize;
        if count
            .checked_mul(4)
            .and_then(|bytes| offset.checked_add(bytes))
            .is_none_or(|end| end > data.len())
        {
            continue;
        }
        for index in 0..count {
            let entry = offset + index * 4;
            let Some(bytes) = checked_string_bytes(data, dex.word(entry) as usize) else {
                continue;
            };
            match bytes {
                b"ExpansionPrefs" => has_prefs = true,
                b"mainFileName" => has_main = true,
                _ => {}
            }
        }
        if has_prefs && has_main {
            return true;
        }
    }
    false
}

/// True when any game dex file references the removed Apache HTTP client package (`Lorg/apache/http/`).
///
/// Android 9 (API 28) removed `org.apache.http.legacy` from the default classpath for apps targeting API 28 or
/// higher. When this returns true and the manifest targets API 28+, the converter injects
/// `<uses-library android:name="org.apache.http.legacy" android:required="false" />`.
pub fn uses_apache_http(dexes: &[Vec<u8>]) -> bool {
    const APACHE_HTTP_PREFIX: &[u8] = b"Lorg/apache/http/";
    for data in dexes {
        if data.len() < 0x70 || !data.starts_with(b"dex\n") {
            continue;
        }
        let dex = Dex { data };
        let count = dex.word(0x38) as usize;
        let offset = dex.word(0x3C) as usize;
        if count
            .checked_mul(4)
            .and_then(|bytes| offset.checked_add(bytes))
            .is_none_or(|end| end > data.len())
        {
            continue;
        }
        for index in 0..count {
            let entry = offset + index * 4;
            let Some(bytes) = checked_string_bytes(data, dex.word(entry) as usize) else {
                continue;
            };
            if bytes
                .windows(APACHE_HTTP_PREFIX.len())
                .any(|window| window == APACHE_HTTP_PREFIX)
            {
                return true;
            }
        }
    }
    false
}

/// Bounds-checked read of one MUTF-8 string entry at `offset` in a dex file.
fn checked_string_bytes(data: &[u8], mut at: usize) -> Option<&[u8]> {
    for _ in 0..5 {
        let byte = *data.get(at)?;
        at += 1;
        if byte & 0x80 == 0 {
            let rest = data.get(at..)?;
            let end = rest.iter().position(|&byte| byte == 0)?;
            return Some(&rest[..end]);
        }
    }
    None
}
