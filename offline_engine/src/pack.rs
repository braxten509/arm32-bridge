//! Backwards-compatible reader for embedded read-only offline packs (`libarm32_bridge_offline.so`).
//!
//! Used by `engine.rs` as a fallback layer under the writable on-phone vault, and by
//! `src/offline_servers/` for legacy PC-converted offline APKs. Uses `crate::config::HostAction`
//! and `crate::http::{guess_content_type, normalize_path, Response}`.
//!
//! Main parts, in order: format constants (`PACK_MAGIC`, `PACK_FILE`), `Pack` parser and file
//! lookup, `parse_pack_routes()` for `pack.txt`, and `pack_of()` for test fixtures.

use std::collections::{BTreeMap, HashMap};

use crate::config::HostAction;
use crate::http::{guess_content_type, normalize_path, Response};

/// The legacy read-only pack file's 8-byte header magic.
pub const PACK_MAGIC: &[u8; 8] = b"GBOFFLN1";
/// File name of the embedded pack next to the bridge (`lib*.so` so Android unpacks it).
pub const PACK_FILE: &str = "libarm32_bridge_offline.so";

/// Immutable read-only offline pack holding indexed files by forward-slash name.
///
/// Layout: `PACK_MAGIC`, `u32` file count, then per file `u32` name length, UTF-8 name, `u64`
/// offset and `u64` size from pack start; followed by concatenated file bytes (little-endian).
pub struct Pack {
    data: Vec<u8>,
    files: HashMap<String, (usize, usize)>,
}

impl Pack {
    /// Parses a binary `GBOFFLN1` pack buffer, refusing truncated or out-of-bounds entries.
    pub fn parse(data: Vec<u8>) -> Result<Self, String> {
        if data.len() < 12 || &data[..8] != PACK_MAGIC {
            return Err("not an offline pack".into());
        }
        let read_u32 = |offset: usize| {
            data.get(offset..offset + 4)
                .map(|slice| u32::from_le_bytes(slice.try_into().unwrap()) as usize)
        };
        let read_u64 = |offset: usize| {
            data.get(offset..offset + 8)
                .map(|slice| u64::from_le_bytes(slice.try_into().unwrap()) as usize)
        };
        let count = read_u32(8).unwrap();
        let mut files = HashMap::with_capacity(count);
        let mut cursor = 12usize;
        for _ in 0..count {
            let length = read_u32(cursor).ok_or("cut short")?;
            let raw_name = data.get(cursor + 4..cursor + 4 + length).ok_or("cut short")?;
            let name = String::from_utf8(raw_name.to_vec()).map_err(|_| "file name isn't UTF-8")?;
            cursor += 4 + length;
            let offset = read_u64(cursor).ok_or("cut short")?;
            let size = read_u64(cursor + 8).ok_or("cut short")?;
            cursor += 16;
            if offset.checked_add(size).is_none_or(|end| end > data.len()) {
                return Err(format!("{name} lies outside the pack"));
            }
            files.insert(name, (offset, size));
        }
        Ok(Self { data, files })
    }

    /// Returns the raw bytes for `name`, if present in the pack.
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files
            .get(name)
            .map(|&(offset, size)| &self.data[offset..offset + size])
    }

    /// Returns the number of indexed files in the pack.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Returns true when the pack contains no files.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Parses `pack.txt` routing lines into lowercase host routes.
    pub fn parse_routes(&self) -> Result<BTreeMap<String, HostAction>, String> {
        let raw = self.file("pack.txt").ok_or("the pack has no pack.txt")?;
        let text = String::from_utf8_lossy(raw);
        let mut routes = BTreeMap::new();
        for line in text
            .lines()
            .map(|line| line.split('#').next().unwrap_or("").trim())
            .filter(|line| !line.is_empty())
        {
            let words: Vec<&str> = line.split_whitespace().collect();
            let argument = words.get(2).map_or(String::new(), |word| word.to_string());
            let action = match words.get(1) {
                Some(&"files") => HostAction::Files(argument),
                Some(&"storm8") => HostAction::Family("storm8".into()),
                Some(&"replay") => HostAction::Replay,
                Some(&"block") => HostAction::Block,
                other => return Err(format!("pack.txt: unknown handler {other:?} in {line:?}")),
            };
            routes.insert(words[0].to_ascii_lowercase(), action);
        }
        Ok(routes)
    }

    /// Parses `pack.txt` to extract the raw folder argument for a family host (such as `storm8/`).
    pub fn family_folder(&self, host: &str) -> Option<String> {
        let raw = self.file("pack.txt")?;
        let text = String::from_utf8_lossy(raw);
        for line in text
            .lines()
            .map(|line| line.split('#').next().unwrap_or("").trim())
            .filter(|line| !line.is_empty())
        {
            let words: Vec<&str> = line.split_whitespace().collect();
            if words.first().is_some_and(|first| first.eq_ignore_ascii_case(host)) {
                return words.get(2).map(|word| word.to_string());
            }
        }
        None
    }

    /// Looks up a mirrored CDN file inside the pack under `folder` for the requested path.
    pub fn lookup_file_response(&self, folder: &str, request_path: &str) -> Option<Response> {
        let normalized = normalize_path(request_path);
        let relative = normalized.trim_start_matches('/');
        let name = if folder.is_empty() {
            relative.to_string()
        } else {
            format!("{}/{}", folder.trim_end_matches('/'), relative)
        };
        let bytes = self.file(&name)?;
        Some(Response::ok(guess_content_type(&name), bytes.to_vec()))
    }
}

/// Builds a valid binary `GBOFFLN1` pack from `(name, bytes)` pairs (used by tests and tools).
pub fn encode_pack(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut index = Vec::new();
    let header_size = 12 + files.iter().map(|(name, _)| 4 + name.len() + 16).sum::<usize>();
    let mut offset = header_size;
    for (name, bytes) in files {
        index.extend_from_slice(&(name.len() as u32).to_le_bytes());
        index.extend_from_slice(name.as_bytes());
        index.extend_from_slice(&(offset as u64).to_le_bytes());
        index.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
        offset += bytes.len();
    }
    let mut output = PACK_MAGIC.to_vec();
    output.extend_from_slice(&(files.len() as u32).to_le_bytes());
    output.extend(index);
    for (_, bytes) in files {
        output.extend_from_slice(bytes);
    }
    output
}
