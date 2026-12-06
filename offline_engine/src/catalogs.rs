//! Allowlisted game catalog parsers and APK ZIP asset index reader for the offline crawler.
//!
//! Used by `crate::crawler` to extract Storm8/TeamLava `gameData` art templates, Unity
//! Addressables `catalog.json` entries, Cocos2d-x `AssetsManagerEx` manifests, and bundled APK
//! `assets/` + `asset_list.txt` filenames for zero-duplicate background prefetching.
//!
//! Main parts, in order: top-level `parse_catalog_urls()`, family extractors (`Storm8`, `Unity`,
//! `Cocos2d-x`), URL resolution helpers, and the APK ZIP central-directory scanner.

use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use flate2::read::DeflateDecoder;
use serde_json::Value;

use crate::http::{normalize_path, split_url};

/// Discovers allowlisted asset URLs from Storm8 logins, Unity Addressables, or Cocos2d-x manifests.
///
/// Returns `(url, source_catalog, optional)` triples ready to enqueue in `CrawlQueue`.
pub fn parse_catalog_urls(request_url: &str, body: &[u8]) -> Vec<(String, String, bool)> {
    let Ok(parsed) = serde_json::from_slice::<Value>(body) else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    if parsed.get("gameData").is_some_and(Value::is_object) {
        urls.extend(extract_storm8_catalog_urls(&parsed["gameData"]));
    }
    if parsed.get("m_InternalIds").is_some_and(Value::is_array) || parsed.get("m_LocatorId").is_some() {
        urls.extend(extract_unity_addressables_urls(request_url, &parsed));
    }
    if parsed.get("packageUrl").is_some_and(Value::is_string) && parsed.get("assets").is_some_and(Value::is_object) {
        urls.extend(extract_cocos_manifest_urls(&parsed));
    }
    urls
}

/// Parses Storm8/TeamLava `gameData` catalog templates without hardcoding any game's paths.
pub fn extract_storm8_catalog_urls(game_data: &Value) -> Vec<(String, String, bool)> {
    let mut urls = Vec::new();
    let Some(constants) = game_data.get("appConstants").and_then(Value::as_object) else {
        return urls;
    };
    let cdn_root = constants
        .get("serverImagePathRoot")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim_end_matches('/');
    let template = |key: &str| -> Option<String> {
        let raw = constants.get(key)?.as_str()?.trim();
        if raw.is_empty() {
            return None;
        }
        if raw.starts_with("http://") || raw.starts_with("https://") {
            Some(raw.to_string())
        } else if !cdn_root.is_empty() {
            Some(format!("{cdn_root}/{}", raw.trim_start_matches('/')))
        } else {
            None
        }
    };

    let item_image_base = template("itemImagePath");
    let item_thumb_base = template("itemThumbnailImagePath");
    let animation_base = template("animationsImagePath");
    let quest_thumb_base = template("questThumbnailImagePath");
    let character_base = template("characterImagePath");
    let achievement_base = template("achievementImagePath");

    if let Some(ui_paths) = constants.get("uiImagePaths") {
        collect_string_urls(ui_paths, cdn_root, "storm8:uiImagePaths", true, &mut urls);
    }
    if let Some(files) = constants.get("filesToDownload") {
        collect_string_urls(files, cdn_root, "storm8:filesToDownload", false, &mut urls);
    }
    if let Some(packages) = constants.get("contentPackages") {
        collect_string_urls(packages, cdn_root, "storm8:contentPackages", false, &mut urls);
    }
    if let Some(drive_star) = game_data.get("driveStarData") {
        collect_string_urls(drive_star, cdn_root, "storm8:driveStarData", true, &mut urls);
    }

    if let Some(items) = game_data.get("items").and_then(Value::as_object) {
        for item in items.values() {
            push_storm8_field(
                item,
                &["image", "imageName", "icon"],
                item_image_base.as_deref(),
                cdn_root,
                "storm8:items",
                true,
                &mut urls,
            );
            push_storm8_field(
                item,
                &["thumbnail", "thumbnailImage", "thumbImage"],
                item_thumb_base.as_deref(),
                cdn_root,
                "storm8:thumbnails",
                true,
                &mut urls,
            );
            push_storm8_field(
                item,
                &["animation", "animationImage", "spriteSheet"],
                animation_base.as_deref(),
                cdn_root,
                "storm8:animations",
                true,
                &mut urls,
            );
        }
    }
    if let Some(slots) = game_data.get("categorySlots").and_then(Value::as_object) {
        for slot in slots.values() {
            push_storm8_field(
                slot,
                &["image", "icon", "thumbnail"],
                item_thumb_base.as_deref(),
                cdn_root,
                "storm8:categorySlots",
                true,
                &mut urls,
            );
        }
    }
    if let Some(quests) = game_data.get("quests").and_then(Value::as_object) {
        for quest in quests.values() {
            push_storm8_field(
                quest,
                &["thumbnail", "image", "icon"],
                quest_thumb_base.as_deref(),
                cdn_root,
                "storm8:quests",
                true,
                &mut urls,
            );
            push_storm8_field(
                quest,
                &["characterImage", "npcImage"],
                character_base.as_deref(),
                cdn_root,
                "storm8:characters",
                true,
                &mut urls,
            );
        }
    }
    if let Some(achievements) = game_data.get("achievements").and_then(Value::as_object) {
        for achievement in achievements.values() {
            push_storm8_field(
                achievement,
                &["image", "icon", "thumbnail"],
                achievement_base.as_deref(),
                cdn_root,
                "storm8:achievements",
                true,
                &mut urls,
            );
        }
    }
    urls
}

/// Parses Unity Addressables `catalog.json` `m_InternalIds` HTTP/HTTPS bundle entries.
pub fn extract_unity_addressables_urls(request_url: &str, catalog: &Value) -> Vec<(String, String, bool)> {
    let mut urls = Vec::new();
    let base_prefix = request_url.rfind('/').map(|slash| &request_url[..=slash]).unwrap_or("");
    if let Some(internal_ids) = catalog.get("m_InternalIds").and_then(Value::as_array) {
        for entry in internal_ids {
            let Some(raw) = entry.as_str() else {
                continue;
            };
            let trimmed = raw.trim();
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                urls.push((trimmed.to_string(), "unity:addressables".into(), false));
            } else if !base_prefix.is_empty()
                && (trimmed.ends_with(".bundle") || trimmed.ends_with(".hash") || trimmed.ends_with(".json"))
                && !trimmed.contains('{')
            {
                urls.push((
                    format!("{base_prefix}{}", trimmed.trim_start_matches('/')),
                    "unity:addressables".into(),
                    false,
                ));
            }
        }
    }
    urls
}

/// Parses Cocos2d-x `AssetsManagerEx` `project.manifest` / `version.manifest` asset maps.
pub fn extract_cocos_manifest_urls(manifest: &Value) -> Vec<(String, String, bool)> {
    let mut urls = Vec::new();
    let Some(package_url) = manifest.get("packageUrl").and_then(Value::as_str) else {
        return urls;
    };
    let root = package_url.trim_end_matches('/');
    if !(root.starts_with("http://") || root.starts_with("https://")) {
        return urls;
    }
    if let Some(assets) = manifest.get("assets").and_then(Value::as_object) {
        for relative in assets.keys() {
            let clean = relative.trim_start_matches('/');
            if !clean.is_empty() && !clean.contains("..") {
                urls.push((format!("{root}/{clean}"), "cocos2dx:manifest".into(), false));
            }
        }
    }
    urls
}

/// Returns true when the URL path or filename already exists in the scanned APK asset set.
pub(crate) fn is_in_apk_assets(url: &str, apk_assets: &HashSet<String>) -> bool {
    if apk_assets.is_empty() {
        return false;
    }
    let Some((_, _, _, uri)) = split_url(url) else {
        return false;
    };
    let normalized = normalize_path(uri.split(['?', '#']).next().unwrap_or("/"));
    let trimmed = normalized.trim_start_matches('/').to_ascii_lowercase();
    if apk_assets.contains(&trimmed) {
        return true;
    }
    if let Some(base_name) = Path::new(&trimmed).file_name().and_then(|name| name.to_str()) {
        return apk_assets.contains(base_name);
    }
    false
}

/// Reads `assets/`, `res/`, and `assets/asset_list.txt` entries from an APK ZIP central directory.
pub(crate) fn read_apk_asset_names(apk_path: &Path) -> Result<HashSet<String>, String> {
    let mut file = File::open(apk_path).map_err(|error| format!("open {}: {error}", apk_path.display()))?;
    let file_length = file.metadata().map_err(|error| error.to_string())?.len();
    let tail_size = file_length.min(65_557) as usize;
    file.seek(SeekFrom::Start(file_length - tail_size as u64))
        .map_err(|error| error.to_string())?;
    let mut tail = vec![0u8; tail_size];
    file.read_exact(&mut tail).map_err(|error| error.to_string())?;

    let eocd_offset = tail
        .windows(4)
        .rposition(|window| window == [0x50, 0x4B, 0x05, 0x06])
        .ok_or("APK is not a valid ZIP archive")?;
    if eocd_offset + 22 > tail.len() {
        return Err("truncated ZIP EOCD".into());
    }
    let central_size = u32::from_le_bytes(tail[eocd_offset + 12..eocd_offset + 16].try_into().unwrap()) as usize;
    let central_offset = u32::from_le_bytes(tail[eocd_offset + 16..eocd_offset + 20].try_into().unwrap()) as u64;
    file.seek(SeekFrom::Start(central_offset))
        .map_err(|error| error.to_string())?;
    let mut central = vec![0u8; central_size];
    file.read_exact(&mut central).map_err(|error| error.to_string())?;

    let mut names = HashSet::new();
    let mut asset_list_entry: Option<(u16, u32, u64)> = None;
    let mut cursor = 0usize;
    while cursor + 46 <= central.len() {
        if central[cursor..cursor + 4] != [0x50, 0x4B, 0x01, 0x02] {
            break;
        }
        let method = u16::from_le_bytes(central[cursor + 10..cursor + 12].try_into().unwrap());
        let compressed_size = u32::from_le_bytes(central[cursor + 20..cursor + 24].try_into().unwrap());
        let name_length = u16::from_le_bytes(central[cursor + 28..cursor + 30].try_into().unwrap()) as usize;
        let extra_length = u16::from_le_bytes(central[cursor + 30..cursor + 32].try_into().unwrap()) as usize;
        let comment_length = u16::from_le_bytes(central[cursor + 32..cursor + 34].try_into().unwrap()) as usize;
        let local_offset = u32::from_le_bytes(central[cursor + 42..cursor + 46].try_into().unwrap()) as u64;
        let name_end = cursor + 46 + name_length;
        if name_end > central.len() {
            break;
        }
        let name = String::from_utf8_lossy(&central[cursor + 46..name_end]).into_owned();
        if let Some(asset_relative) = name.strip_prefix("assets/") {
            let lower = asset_relative.to_ascii_lowercase();
            if let Some(base_name) = Path::new(&lower).file_name().and_then(|file_name| file_name.to_str()) {
                names.insert(base_name.to_string());
            }
            names.insert(lower);
            if asset_relative == "asset_list.txt" {
                asset_list_entry = Some((method, compressed_size, local_offset));
            }
        } else if let Some(resource_relative) = name.strip_prefix("res/") {
            if let Some(base_name) = Path::new(resource_relative)
                .file_name()
                .and_then(|file_name| file_name.to_str())
            {
                names.insert(base_name.to_ascii_lowercase());
            }
        }
        cursor = name_end + extra_length + comment_length;
    }

    if let Some((method, compressed_size, local_offset)) = asset_list_entry {
        if let Ok(text) = read_zip_entry_text(&mut file, method, compressed_size as usize, local_offset) {
            for line in text.lines() {
                let cleaned = line.trim().trim_start_matches('/').to_ascii_lowercase();
                if !cleaned.is_empty() {
                    if let Some(base_name) = Path::new(&cleaned).file_name().and_then(|name| name.to_str()) {
                        names.insert(base_name.to_string());
                    }
                    names.insert(cleaned);
                }
            }
        }
    }
    Ok(names)
}

fn push_storm8_field(
    object: &Value,
    fields: &[&str],
    base: Option<&str>,
    cdn_root: &str,
    source: &str,
    optional: bool,
    output: &mut Vec<(String, String, bool)>,
) {
    for &field in fields {
        let Some(raw) = object.get(field).and_then(Value::as_str) else {
            continue;
        };
        if let Some(url) = resolve_storm8_url(raw, base, cdn_root) {
            output.push((url, source.to_string(), optional));
        }
    }
}

fn resolve_storm8_url(raw: &str, template_base: Option<&str>, cdn_root: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    if let Some(base) = template_base {
        if base.contains("%s") {
            return Some(base.replacen("%s", trimmed.trim_start_matches('/'), 1));
        }
        return Some(format!(
            "{}/{}",
            base.trim_end_matches('/'),
            trimmed.trim_start_matches('/')
        ));
    }
    if !cdn_root.is_empty() {
        return Some(format!("{cdn_root}/{}", trimmed.trim_start_matches('/')));
    }
    None
}

fn collect_string_urls(
    value: &Value,
    cdn_root: &str,
    source: &str,
    optional: bool,
    output: &mut Vec<(String, String, bool)>,
) {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                output.push((trimmed.to_string(), source.to_string(), optional));
            } else if !cdn_root.is_empty()
                && trimmed.contains('.')
                && !trimmed.contains(' ')
                && (trimmed.contains('/')
                    || trimmed.ends_with(".png")
                    || trimmed.ends_with(".s8i")
                    || trimmed.ends_with(".zip"))
            {
                output.push((
                    format!("{cdn_root}/{}", trimmed.trim_start_matches('/')),
                    source.to_string(),
                    optional,
                ));
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_string_urls(item, cdn_root, source, optional, output);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                collect_string_urls(item, cdn_root, source, optional, output);
            }
        }
        _ => {}
    }
}

fn read_zip_entry_text(
    file: &mut File,
    method: u16,
    compressed_size: usize,
    local_offset: u64,
) -> Result<String, String> {
    file.seek(SeekFrom::Start(local_offset))
        .map_err(|error| error.to_string())?;
    let mut header = [0u8; 30];
    file.read_exact(&mut header).map_err(|error| error.to_string())?;
    let name_length = u16::from_le_bytes(header[26..28].try_into().unwrap()) as u64;
    let extra_length = u16::from_le_bytes(header[28..30].try_into().unwrap()) as u64;
    file.seek(SeekFrom::Start(local_offset + 30 + name_length + extra_length))
        .map_err(|error| error.to_string())?;
    let mut raw = vec![0u8; compressed_size];
    file.read_exact(&mut raw).map_err(|error| error.to_string())?;
    let plain = match method {
        0 => raw,
        8 => {
            let mut decoder = DeflateDecoder::new(raw.as_slice());
            let mut decoded = Vec::new();
            decoder.read_to_end(&mut decoded).map_err(|error| error.to_string())?;
            decoded
        }
        _ => return Err(format!("unsupported ZIP compression method {method}")),
    };
    Ok(String::from_utf8_lossy(&plain).into_owned())
}
