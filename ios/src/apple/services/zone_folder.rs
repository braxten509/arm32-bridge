//! Unpacks Android's `tzdata` into a cached iOS-shaped `zoneinfo` folder on first read.
//!
//! Used by `super::paths` on Android, or on the PC when `IOS_TZDATA_FILE` names a `tzdata` file.
//! Uses `crate::apple::core_data::{dates::zone_data, foundation, language_data}`,
//! `crate::apple::services::system::time_zone`, and `crate::loader::try_app_folder`.
//!
//! Main parts, in order: constants and cache state, public `redirected_path`, prefix matching,
//! lazy atomic cache publishing, and `tzdata`/table writers.

use std::collections::{BTreeMap, HashSet};
use std::ffi::CString;
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::dates::zone_data;
use crate::apple::core_data::{foundation, language_data};
use crate::apple::services::system::time_zone;
use crate::loader::try_app_folder;

pub const TZDATA_OVERRIDE_VARIABLE: &str = "IOS_TZDATA_FILE";

#[cfg(target_os = "android")]
const ANDROID_TZDATA_PATHS: [&str; 2] = [
    "/apex/com.android.tzdata/etc/tz/tzdata",
    "/system/usr/share/zoneinfo/tzdata",
];
const PREFIXES: [&str; 5] = [
    "/usr/share/zoneinfo",
    "/var/db/timezone",
    "/private/var/db/timezone",
    "/etc/localtime",
    "/private/etc/localtime",
];
const CACHE_FOLDER_NAME: &str = "gamebridge-zoneinfo";
const HEADER_BYTES: usize = 24;
const MAGIC: &[u8] = b"tzdata";
const INDEX_OFFSET_AT: usize = 12;
const DATA_OFFSET_AT: usize = 16;
const FINAL_OFFSET_AT: usize = 20;
const NAME_BYTES: usize = 40;
const ENTRY_BYTES: usize = 52;
const NON_COUNTRY_CODES: &[&str] = &["EU", "EZ", "QO", "UN", "XA", "XB", "ZZ"];

#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    source: PathBuf,
    length: u64,
    release: String,
    local_zone: String,
}

static READY: Mutex<Option<(CacheKey, PathBuf)>> = Mutex::new(None);
static STAGING_NUMBER: AtomicUsize = AtomicUsize::new(0);

/// Redirects an iOS time-zone read path into our cached Android `zoneinfo` folder when active.
pub(crate) fn redirected_path(path: &str) -> Option<CString> {
    if !PREFIXES.iter().any(|prefix| path.starts_with(prefix)) {
        return None;
    }
    let relative = virtual_relative_path(path)?;
    let source = source_tzdata_path()?;
    let root = ensure_cache_root(&source)?;
    let mapped = if relative.is_empty() { root } else { root.join(relative) };
    CString::new(mapped.as_os_str().as_bytes()).ok()
}

fn source_tzdata_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var(TZDATA_OVERRIDE_VARIABLE) {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    #[cfg(target_os = "android")]
    {
        ANDROID_TZDATA_PATHS
            .iter()
            .map(PathBuf::from)
            .find(|candidate| candidate.is_file())
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

fn virtual_relative_path(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            normal => parts.push(normal),
        }
    }
    match parts.as_slice() {
        ["usr", "share", "zoneinfo" | "zoneinfo.default", rest @ ..] => Some(if rest.is_empty() {
            "zoneinfo".into()
        } else {
            format!("zoneinfo/{}", rest.join("/"))
        }),
        ["var", "db", "timezone", rest @ ..] | ["private", "var", "db", "timezone", rest @ ..] => Some(rest.join("/")),
        ["etc", "localtime"] | ["private", "etc", "localtime"] => Some("localtime".into()),
        _ => None,
    }
}

fn ensure_cache_root(source: &Path) -> Option<PathBuf> {
    let mut guard = READY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (length, release) = read_header_release(source)?;
    let key = CacheKey {
        source: source.to_path_buf(),
        length,
        release,
        local_zone: time_zone::host_zone_name(),
    };
    if let Some((cached, root)) = guard.as_ref() {
        if *cached == key && cache_ready(root) {
            return Some(root.clone());
        }
    }
    let (base, private_to_game) = if std::env::var("IOS_HOME").is_ok() || try_app_folder().is_some() {
        (
            PathBuf::from(format!("{}/Library/Caches/{CACHE_FOLDER_NAME}", foundation::home())),
            true,
        )
    } else {
        (std::env::temp_dir().join(CACHE_FOLDER_NAME), false)
    };
    let final_folder = base.join(folder_stamp(&key));
    if !cache_ready(&final_folder) {
        publish_cache(&base, &final_folder, &key, private_to_game)?;
    }
    *guard = Some((key, final_folder.clone()));
    Some(final_folder)
}

fn folder_stamp(key: &CacheKey) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.source.hash(&mut hasher);
    key.length.hash(&mut hasher);
    key.release.hash(&mut hasher);
    key.local_zone.hash(&mut hasher);
    let label: String = key
        .release
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_'))
        .collect();
    format!(
        "v1-{}-{:016x}",
        if label.is_empty() { "unknown" } else { &label },
        hasher.finish()
    )
}

fn cache_ready(folder: &Path) -> bool {
    folder.join("zoneinfo/+VERSION").is_file() && folder.join("localtime").symlink_metadata().is_ok()
}

fn publish_cache(base: &Path, final_folder: &Path, key: &CacheKey, private_to_game: bool) -> Option<()> {
    fs::create_dir_all(base).ok()?;
    let staging = loop {
        let sequence = STAGING_NUMBER.fetch_add(1, Ordering::Relaxed);
        let candidate = base.join(format!(".staging-{}-{sequence}", std::process::id()));
        match fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    };
    if unpack_tzdata(&staging, final_folder, key).is_err() {
        let _ = fs::remove_dir_all(&staging);
        return None;
    }
    match fs::rename(&staging, final_folder) {
        Ok(()) => {
            if private_to_game {
                if let Ok(entries) = fs::read_dir(base) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        if path != final_folder
                            && entry.file_name().to_str().is_some_and(|name| name.starts_with("v1-"))
                        {
                            let _ = fs::remove_dir_all(&path);
                        }
                    }
                }
            }
            Some(())
        }
        Err(_) => {
            let _ = fs::remove_dir_all(&staging);
            cache_ready(final_folder).then_some(())
        }
    }
}

fn read_header_release(source: &Path) -> Option<(u64, String)> {
    let mut file = File::open(source).ok()?;
    let length = file.metadata().ok()?.len();
    let mut header = [0u8; HEADER_BYTES];
    file.read_exact(&mut header).ok()?;
    let (release, ..) = parse_header(&header, usize::try_from(length).ok()?)?;
    Some((length, release))
}

fn parse_header(bytes: &[u8], total: usize) -> Option<(String, usize, usize, usize)> {
    if bytes.len() < HEADER_BYTES || !bytes.starts_with(MAGIC) {
        return None;
    }
    let read = |at: usize| usize::try_from(i32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?)).ok();
    let (index_offset, data_offset, final_offset) =
        (read(INDEX_OFFSET_AT)?, read(DATA_OFFSET_AT)?, read(FINAL_OFFSET_AT)?);
    if index_offset < HEADER_BYTES || data_offset < index_offset || final_offset < data_offset || final_offset > total {
        return None;
    }
    let raw = &bytes[MAGIC.len()..INDEX_OFFSET_AT];
    let end = raw.iter().position(|&byte| byte == 0).unwrap_or(raw.len());
    let release = String::from_utf8_lossy(&raw[..end]).trim().to_string();
    Some((
        if release.is_empty() { "unknown".into() } else { release },
        index_offset,
        data_offset,
        final_offset,
    ))
}

fn unpack_tzdata(staging: &Path, final_folder: &Path, key: &CacheKey) -> std::io::Result<()> {
    let bytes = fs::read(&key.source)?;
    let (release, index_offset, data_offset, final_offset) = parse_header(&bytes, bytes.len())
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid tzdata header"))?;
    let zoneinfo = staging.join("zoneinfo");
    fs::create_dir_all(&zoneinfo)?;

    let mut written: HashSet<String> = HashSet::new();
    for entry in bytes[index_offset..data_offset].chunks_exact(ENTRY_BYTES) {
        let Some(name_bytes) = entry[..NAME_BYTES].split(|&byte| byte == 0).next() else {
            continue;
        };
        let Ok(name) = std::str::from_utf8(name_bytes) else {
            continue;
        };
        if !safe_zone_name(name) {
            continue;
        }
        let read = |at: usize| usize::try_from(i32::from_be_bytes(entry[at..at + 4].try_into().ok()?)).ok();
        let (Some(offset), Some(length)) = (read(NAME_BYTES), read(NAME_BYTES + 4)) else {
            continue;
        };
        let Some(payload) = data_offset
            .checked_add(offset)
            .and_then(|start| bytes.get(start..start.checked_add(length)?))
        else {
            continue;
        };
        let destination = zoneinfo.join(name);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&destination, payload)?;
        written.insert(name.to_string());
    }

    fs::write(zoneinfo.join("+VERSION"), format!("{release}\n"))?;
    fs::write(
        zoneinfo.join("zone.tab"),
        build_zone_tab(&bytes[final_offset..], &written),
    )?;
    fs::write(zoneinfo.join("iso3166.tab"), build_iso3166_tab())?;

    let local = pick_local_zone(&key.local_zone, &written, &zoneinfo)?;
    symlink(final_folder.join("zoneinfo").join(local), staging.join("localtime"))
}

fn safe_zone_name(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "+VERSION" | "zone.tab" | "iso3166.tab")
        && name.split('/').all(|segment| {
            !segment.is_empty()
                && !matches!(segment, "." | "..")
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+' | b'.'))
        })
}

fn pick_local_zone(wanted: &str, written: &HashSet<String>, zoneinfo: &Path) -> std::io::Result<String> {
    if written.contains(wanted) {
        return Ok(wanted.to_string());
    }
    if let Some(target) = language_data::supplemental::zone_link_target(wanted) {
        if written.contains(target) {
            return Ok(target.to_string());
        }
    }
    for fallback in ["UTC", "GMT", "Etc/UTC", "Etc/GMT"] {
        if written.contains(fallback) {
            return Ok(fallback.to_string());
        }
    }
    if let Some(first) = written.iter().next() {
        return Ok(first.clone());
    }
    fs::write(zoneinfo.join("GMT"), zone_data::encode_fixed_tzif(0, "GMT"))?;
    Ok("GMT".to_string())
}

fn build_zone_tab(trailing: &[u8], written: &HashSet<String>) -> String {
    if let Ok(text) = std::str::from_utf8(trailing) {
        if text
            .lines()
            .any(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#') && line.split('\t').count() >= 3)
        {
            return if text.ends_with('\n') {
                text.to_string()
            } else {
                format!("{text}\n")
            };
        }
    }
    let mut rows: BTreeMap<(&str, &str), ()> = BTreeMap::new();
    for name in written {
        if !name.contains('/') || name.starts_with("Etc/") {
            continue;
        }
        if let Some(country) = language_data::supplemental::zone_territory(name) {
            if is_country_code(country) {
                rows.insert((country, name.as_str()), ());
            }
        }
    }
    let mut output =
        String::from("# Generated from Android tzdata (coordinates unavailable)\n#code\tcoordinates\tTZ\n");
    for (country, name) in rows.keys() {
        output.push_str(&format!("{country}\t+0000+0000\t{name}\n"));
    }
    output
}

fn build_iso3166_tab() -> String {
    let mut output = String::from("# ISO 3166 alpha-2 country codes\n#code\tname\n");
    for code in language_data::names::iso_country_codes() {
        let upper = code.to_ascii_uppercase();
        if !is_country_code(&upper) {
            continue;
        }
        if let Some(name) = language_data::names::display_name_for("en", "kCFLocaleCountryCodeKey", &upper) {
            let clean = name.replace(['\t', '\r', '\n'], " ");
            let trimmed = clean.trim();
            if !trimmed.is_empty() && trimmed != upper {
                output.push_str(&format!("{upper}\t{trimmed}\n"));
            }
        }
    }
    output
}

fn is_country_code(code: &str) -> bool {
    code.len() == 2 && code.bytes().all(|byte| byte.is_ascii_uppercase()) && !NON_COUNTRY_CODES.contains(&code)
}
