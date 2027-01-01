//! Crash-safe, content-addressed on-phone Offline Vault storage (`index.bin`, `blobs/`, `state/`).
//!
//! Used by `engine.rs`, `matching.rs`, and `android_jni.rs` to store deduplicated HTTP responses,
//! look up recorded assets, and stream full vault snapshots for Backup & Restore without loading
//! large vaults into memory. Uses `crate::config::write_atomic`, `crate::http`, and `sha2`.
//!
//! Main parts, in order: format constants, `VaultEntry` and `Vault`, blob read/write helpers,
//! versioned `index.bin` codec, and streaming export/import bundle helpers.

use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::config::{unix_timestamp, write_atomic};
use crate::http::{effective_port, normalize_path, sha256_hex, strip_header, Request, Response};

/// File name of the versioned binary vault index.
pub const INDEX_FILE_NAME: &str = "index.bin";
/// Subfolder storing content-addressed immutable file blobs by SHA-256 hex.
pub const BLOBS_FOLDER_NAME: &str = "blobs";
/// Subfolder storing transactional dynamic server save files (`state/<host>.json`).
pub const STATE_FOLDER_NAME: &str = "state";
const INDEX_MAGIC: &[u8; 8] = b"GBVAULT1";
const INDEX_VERSION: u32 = 1;
const EXPORT_MAGIC: &[u8; 8] = b"GBVEXPT1";
const EXPORT_VERSION: u32 = 1;
const STREAM_CHUNK_SIZE: usize = 64 * 1024;

/// One indexed HTTP response stored inside `index.bin`, pointing to an immutable blob in `blobs/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultEntry {
    pub method: String,
    pub origin: String,
    pub host: String,
    pub normalized_path: String,
    pub canonical_query: String,
    pub vary_headers: Vec<(String, String)>,
    pub body_fingerprint: Option<String>,
    pub build_id: String,
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub original_encoding: String,
    pub blob_sha256: String,
    pub blob_size: u64,
    pub recorded_at: i64,
}

/// Content-addressed writable vault rooted at `<game_files>/gamebridge-offline/`.
#[derive(Debug, Clone)]
pub struct Vault {
    root: PathBuf,
    entries: Vec<VaultEntry>,
}

impl Vault {
    /// Opens an existing vault at `root` or initializes an empty one if `index.bin` does not exist.
    pub fn open(root: PathBuf) -> Result<Self, String> {
        let index_path = root.join(INDEX_FILE_NAME);
        let entries = match fs::read(&index_path) {
            Ok(bytes) => decode_index(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(format!("read {}: {error}", index_path.display())),
        };
        Ok(Self { root, entries })
    }

    /// Returns the vault root folder path.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the `state/` subfolder path for game-family transactional saves.
    pub fn state_folder(&self) -> PathBuf {
        self.root.join(STATE_FOLDER_NAME)
    }

    /// Returns all indexed entries currently in the vault.
    pub fn entries(&self) -> &[VaultEntry] {
        &self.entries
    }

    /// Returns the number of indexed HTTP entries.
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Returns the newest Unix timestamp (`recorded_at`) across all indexed entries, or `0` if empty.
    pub fn latest_recorded_at(&self) -> i64 {
        self.entries.iter().map(|entry| entry.recorded_at).max().unwrap_or(0)
    }

    /// Computes total deduplicated size in bytes of all unique blobs referenced by `entries`.
    pub fn total_blob_bytes(&self) -> u64 {
        let mut seen = std::collections::HashSet::new();
        let mut total = 0u64;
        for entry in &self.entries {
            if seen.insert(entry.blob_sha256.as_str()) {
                total = total.saturating_add(entry.blob_size);
            }
        }
        total
    }

    /// Returns the on-disk path of the content-addressed blob for `sha256`.
    pub fn blob_path(&self, sha256: &str) -> PathBuf {
        debug_assert!(is_valid_sha256_hex(sha256));
        self.root.join(BLOBS_FOLDER_NAME).join(sha256)
    }

    /// Reads the raw bytes of `entry`'s blob from disk.
    pub fn read_blob(&self, entry: &VaultEntry) -> Result<Vec<u8>, String> {
        if entry.blob_size == 0 {
            return Ok(Vec::new());
        }
        if !is_valid_sha256_hex(&entry.blob_sha256) {
            return Err(format!("invalid blob sha256 in vault index: {}", entry.blob_sha256));
        }
        let path = self.blob_path(&entry.blob_sha256);
        fs::read(&path).map_err(|error| format!("read blob {}: {error}", path.display()))
    }

    /// Records a `(request, response)` exchange with content-addressed deduplication and atomic index save.
    pub fn store_exchange(
        &mut self,
        request: &Request,
        response: &Response,
        build_id: &str,
    ) -> Result<VaultEntry, String> {
        self.store_exchange_with_fingerprint(request, None, response, build_id)
    }

    /// Like `store_exchange`, using `body_fingerprint` when the sent body was streamed.
    pub fn store_exchange_with_fingerprint(
        &mut self,
        request: &Request,
        body_fingerprint: Option<String>,
        response: &Response,
        build_id: &str,
    ) -> Result<VaultEntry, String> {
        let body_bytes = response.materialized_body();
        let blob_sha256 = sha256_hex(&body_bytes);
        let blob_size = body_bytes.len() as u64;
        if blob_size > 0 {
            self.write_blob_if_missing(&blob_sha256, &body_bytes)?;
        }
        let original_encoding = response
            .header("Content-Encoding")
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let vary_headers = extract_vary_headers(request, response);
        let mut headers = response.headers.clone();
        strip_header(&mut headers, "Transfer-Encoding");
        strip_header(&mut headers, "Connection");
        let entry = VaultEntry {
            method: request.normalized_method(),
            origin: request.origin(),
            host: request.host.trim().to_ascii_lowercase(),
            normalized_path: request.normalized_path(),
            canonical_query: request.canonical_query(),
            vary_headers,
            body_fingerprint: body_fingerprint.or_else(|| request.body_fingerprint()),
            build_id: build_id.to_string(),
            status: response.status,
            headers,
            original_encoding,
            blob_sha256,
            blob_size,
            recorded_at: unix_timestamp(),
        };
        self.upsert_entry(entry.clone())?;
        Ok(entry)
    }

    /// Stores a crawled GET asset by URL with content-addressed deduplication.
    pub fn store_crawled_asset(
        &mut self,
        scheme: &str,
        host: &str,
        port: i32,
        uri: &str,
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        build_id: &str,
    ) -> Result<VaultEntry, String> {
        let request = Request {
            scheme: scheme.to_string(),
            host: host.to_string(),
            port: effective_port(scheme, port),
            method: "GET".to_string(),
            uri: uri.to_string(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        let response = Response::from_parts(status, headers, body);
        self.store_exchange(&request, &response, build_id)
    }

    /// Finds the latest recorded entry whose host and path match (used by family loaders such as Storm8).
    pub fn find_latest_by_host_and_path(
        &self,
        host: &str,
        path: &str,
        query_contains: Option<&str>,
    ) -> Option<&VaultEntry> {
        let normalized_host = host.trim().to_ascii_lowercase();
        let normalized = normalize_path(path);
        self.entries.iter().rev().find(|entry| {
            entry.host == normalized_host
                && entry.normalized_path == normalized
                && entry.status == 200
                && query_contains.is_none_or(|needle| entry.canonical_query.contains(needle))
        })
    }

    /// Streams all vault files (`config.json`, `index.bin`, `diagnostics.json`, `crawl_queue.json`,
    /// `state/*`, `blobs/*`) into a single backup archive file without buffering the whole vault in memory.
    pub fn export_bundle(&self, output_path: &Path) -> Result<u64, String> {
        let mut relative_files = Vec::new();
        collect_vault_files(&self.root, &self.root, &mut relative_files)?;
        relative_files.sort();
        if let Some(parent) = output_path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
        }
        let temp_path = output_path.with_extension("export.tmp");
        let export_result = (|| -> Result<u64, String> {
            let file = File::create(&temp_path).map_err(|error| format!("create {}: {error}", temp_path.display()))?;
            let mut writer = BufWriter::new(file);
            writer
                .write_all(EXPORT_MAGIC)
                .and_then(|_| writer.write_all(&EXPORT_VERSION.to_le_bytes()))
                .and_then(|_| writer.write_all(&(relative_files.len() as u32).to_le_bytes()))
                .map_err(|error| error.to_string())?;
            let mut total_bytes = 0u64;
            let mut chunk = vec![0u8; STREAM_CHUNK_SIZE];
            for relative in &relative_files {
                let source_path = self.root.join(relative);
                let metadata =
                    fs::metadata(&source_path).map_err(|error| format!("stat {}: {error}", source_path.display()))?;
                let file_size = metadata.len();
                let name_bytes = relative.as_bytes();
                writer
                    .write_all(&(name_bytes.len() as u32).to_le_bytes())
                    .and_then(|_| writer.write_all(name_bytes))
                    .and_then(|_| writer.write_all(&file_size.to_le_bytes()))
                    .map_err(|error| error.to_string())?;
                let mut reader =
                    File::open(&source_path).map_err(|error| format!("open {}: {error}", source_path.display()))?;
                let mut remaining = file_size;
                while remaining > 0 {
                    let want = (remaining as usize).min(chunk.len());
                    let read_bytes = reader.read(&mut chunk[..want]).map_err(|error| error.to_string())?;
                    if read_bytes == 0 {
                        return Err(format!("unexpected EOF reading {}", source_path.display()));
                    }
                    writer
                        .write_all(&chunk[..read_bytes])
                        .map_err(|error| error.to_string())?;
                    remaining -= read_bytes as u64;
                    total_bytes += read_bytes as u64;
                }
            }
            writer.flush().map_err(|error| error.to_string())?;
            let inner = writer.into_inner().map_err(|error| error.to_string())?;
            inner.sync_all().map_err(|error| error.to_string())?;
            fs::rename(&temp_path, output_path).map_err(|error| error.to_string())?;
            Ok(total_bytes)
        })();
        if export_result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        export_result
    }

    /// Streams a vault backup archive into a fresh staging directory and atomically swaps it into `target_root`.
    pub fn import_bundle(bundle_path: &Path, target_root: &Path) -> Result<u64, String> {
        let file = File::open(bundle_path).map_err(|error| format!("open {}: {error}", bundle_path.display()))?;
        let mut reader = BufReader::new(file);
        let mut header = [0u8; 16];
        reader
            .read_exact(&mut header)
            .map_err(|error| format!("read export header: {error}"))?;
        if &header[..8] != EXPORT_MAGIC {
            return Err("not a Game Bridge offline vault archive".into());
        }
        let version = u32::from_le_bytes(header[8..12].try_into().unwrap());
        if version != EXPORT_VERSION {
            return Err(format!("unsupported vault archive version {version}"));
        }
        let file_count = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
        let staging = target_root.with_file_name(format!(".gamebridge-offline-import-{}", unix_timestamp()));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).map_err(|error| format!("create staging {}: {error}", staging.display()))?;

        let extract_result = (|| -> Result<u64, String> {
            let mut total_bytes = 0u64;
            let mut chunk = vec![0u8; STREAM_CHUNK_SIZE];
            for _ in 0..file_count {
                let mut length_bytes = [0u8; 4];
                reader
                    .read_exact(&mut length_bytes)
                    .map_err(|error| format!("read entry name length: {error}"))?;
                let name_length = u32::from_le_bytes(length_bytes) as usize;
                if name_length == 0 || name_length > 4096 {
                    return Err("invalid archive entry name length".into());
                }
                let mut name_buffer = vec![0u8; name_length];
                reader
                    .read_exact(&mut name_buffer)
                    .map_err(|error| format!("read entry name: {error}"))?;
                let relative = String::from_utf8(name_buffer).map_err(|_| "entry name is not UTF-8")?;
                if !is_safe_relative_path(&relative) {
                    return Err(format!("unsafe path in vault archive: {relative}"));
                }
                let mut size_bytes = [0u8; 8];
                reader
                    .read_exact(&mut size_bytes)
                    .map_err(|error| format!("read entry size: {error}"))?;
                let file_size = u64::from_le_bytes(size_bytes);
                let destination = staging.join(&relative);
                if let Some(parent) = destination.parent() {
                    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                let mut writer = File::create(&destination).map_err(|error| error.to_string())?;
                let mut remaining = file_size;
                while remaining > 0 {
                    let want = (remaining as usize).min(chunk.len());
                    reader
                        .read_exact(&mut chunk[..want])
                        .map_err(|error| format!("read entry {relative}: {error}"))?;
                    writer.write_all(&chunk[..want]).map_err(|error| error.to_string())?;
                    remaining -= want as u64;
                    total_bytes += want as u64;
                }
                writer.sync_all().map_err(|error| error.to_string())?;
            }
            // Validate index.bin and every referenced blob before committing the swap.
            verify_staged_vault(&staging)?;
            Ok(total_bytes)
        })();

        let total_bytes = match extract_result {
            Ok(total) => total,
            Err(error) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(error);
            }
        };

        if let Some(parent) = target_root.parent() {
            fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        let previous = target_root.with_file_name(format!(".gamebridge-offline-previous-{}", unix_timestamp()));
        let _ = fs::remove_dir_all(&previous);
        let had_existing = target_root.exists();
        if had_existing {
            fs::rename(target_root, &previous).map_err(|error| {
                let _ = fs::remove_dir_all(&staging);
                format!("move existing vault aside: {error}")
            })?;
        }
        if let Err(error) = fs::rename(&staging, target_root) {
            if had_existing {
                let _ = fs::rename(&previous, target_root);
            }
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("activate imported vault: {error}"));
        }
        if had_existing {
            let _ = fs::remove_dir_all(&previous);
        }
        Ok(total_bytes)
    }

    fn write_blob_if_missing(&self, sha256: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.blob_path(sha256);
        if let Ok(metadata) = fs::metadata(&path) {
            if metadata.len() == bytes.len() as u64 {
                return Ok(());
            }
        }
        write_atomic(&path, bytes)
    }

    fn upsert_entry(&mut self, entry: VaultEntry) -> Result<(), String> {
        if let Some(existing) = self.entries.iter_mut().find(|candidate| {
            candidate.method == entry.method
                && candidate.origin == entry.origin
                && candidate.normalized_path == entry.normalized_path
                && candidate.canonical_query == entry.canonical_query
                && candidate.vary_headers == entry.vary_headers
                && candidate.body_fingerprint == entry.body_fingerprint
                && candidate.build_id == entry.build_id
        }) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
        let encoded = encode_index(&self.entries)?;
        write_atomic(&self.root.join(INDEX_FILE_NAME), &encoded)
    }
}

fn extract_vary_headers(request: &Request, response: &Response) -> Vec<(String, String)> {
    let Some(vary_header) = response.header("Vary") else {
        return Vec::new();
    };
    let mut names: Vec<String> = vary_header
        .split(',')
        .map(|name| name.trim().to_ascii_lowercase())
        .filter(|name| !name.is_empty() && name != "*" && name != "accept-encoding" && name != "user-agent")
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            let value = request.header(&name).unwrap_or("").trim().to_string();
            (name, value)
        })
        .collect()
}

fn encode_index(entries: &[VaultEntry]) -> Result<Vec<u8>, String> {
    let items: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let vary: Vec<Value> = entry
                .vary_headers
                .iter()
                .map(|(name, value)| json!([name, value]))
                .collect();
            let headers: Vec<Value> = entry.headers.iter().map(|(name, value)| json!([name, value])).collect();
            json!({
                "method": entry.method,
                "origin": entry.origin,
                "host": entry.host,
                "path": entry.normalized_path,
                "query": entry.canonical_query,
                "vary": vary,
                "body_hash": entry.body_fingerprint,
                "build_id": entry.build_id,
                "status": entry.status,
                "headers": headers,
                "encoding": entry.original_encoding,
                "sha256": entry.blob_sha256,
                "size": entry.blob_size,
                "recorded_at": entry.recorded_at,
            })
        })
        .collect();
    let payload = serde_json::to_vec(&items).map_err(|error| error.to_string())?;
    let mut output = Vec::with_capacity(16 + payload.len() + 32);
    output.extend_from_slice(INDEX_MAGIC);
    output.extend_from_slice(&INDEX_VERSION.to_le_bytes());
    output.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    output.extend_from_slice(&payload);
    let digest = Sha256::digest(&output);
    output.extend_from_slice(&digest);
    Ok(output)
}

fn decode_index(bytes: &[u8]) -> Result<Vec<VaultEntry>, String> {
    if bytes.len() < 16 + 32 || &bytes[..8] != INDEX_MAGIC {
        return Err("corrupted or unsupported vault index.bin header".into());
    }
    let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
    if version != INDEX_VERSION {
        return Err(format!("unsupported vault index version {version}"));
    }
    let payload_length = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let payload_end = 16usize
        .checked_add(payload_length)
        .ok_or("vault index length overflow")?;
    if payload_end + 32 != bytes.len() {
        return Err("vault index.bin length mismatch (truncated write)".into());
    }
    let expected = Sha256::digest(&bytes[..payload_end]);
    if expected.as_slice() != &bytes[payload_end..] {
        return Err("vault index.bin checksum mismatch".into());
    }
    let parsed: Vec<Value> = serde_json::from_slice(&bytes[16..payload_end])
        .map_err(|error| format!("decode vault index payload: {error}"))?;
    let mut entries = Vec::with_capacity(parsed.len());
    for item in parsed {
        let pairs = |key: &str| -> Vec<(String, String)> {
            item.get(key)
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|pair| {
                            let pair_array = pair.as_array()?;
                            Some((
                                pair_array.first()?.as_str()?.to_string(),
                                pair_array.get(1)?.as_str()?.to_string(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let blob_sha256 = item.get("sha256").and_then(Value::as_str).unwrap_or("").to_string();
        let blob_size = item.get("size").and_then(Value::as_u64).unwrap_or(0);
        if (blob_size > 0 || !blob_sha256.is_empty()) && !is_valid_sha256_hex(&blob_sha256) {
            return Err("vault index.bin contains invalid blob sha256".into());
        }
        entries.push(VaultEntry {
            method: item.get("method").and_then(Value::as_str).unwrap_or("GET").to_string(),
            origin: item.get("origin").and_then(Value::as_str).unwrap_or("").to_string(),
            host: item.get("host").and_then(Value::as_str).unwrap_or("").to_string(),
            normalized_path: item.get("path").and_then(Value::as_str).unwrap_or("/").to_string(),
            canonical_query: item.get("query").and_then(Value::as_str).unwrap_or("").to_string(),
            vary_headers: pairs("vary"),
            body_fingerprint: item
                .get("body_hash")
                .and_then(Value::as_str)
                .filter(|hash| !hash.is_empty())
                .map(String::from),
            build_id: item.get("build_id").and_then(Value::as_str).unwrap_or("").to_string(),
            status: item.get("status").and_then(Value::as_u64).unwrap_or(200) as u16,
            headers: pairs("headers"),
            original_encoding: item.get("encoding").and_then(Value::as_str).unwrap_or("").to_string(),
            blob_sha256,
            blob_size,
            recorded_at: item.get("recorded_at").and_then(Value::as_i64).unwrap_or(0),
        });
    }
    Ok(entries)
}

fn is_valid_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn verify_staged_vault(staging: &Path) -> Result<(), String> {
    let index_path = staging.join(INDEX_FILE_NAME);
    if index_path.is_file() {
        let imported = Vault::open(staging.to_path_buf())?;
        let mut verified = std::collections::HashSet::new();
        for entry in imported.entries() {
            if entry.blob_size == 0 {
                continue;
            }
            if !is_valid_sha256_hex(&entry.blob_sha256) {
                return Err(format!("invalid blob digest in imported vault: {}", entry.blob_sha256));
            }
            let blob_path = staging.join(BLOBS_FOLDER_NAME).join(&entry.blob_sha256);
            if verified.insert(entry.blob_sha256.clone()) {
                let bytes = fs::read(&blob_path)
                    .map_err(|error| format!("imported vault is missing blob {}: {error}", entry.blob_sha256))?;
                if bytes.len() as u64 != entry.blob_size {
                    return Err(format!("imported vault blob {} has wrong size", entry.blob_sha256));
                }
                if !sha256_hex(&bytes).eq_ignore_ascii_case(&entry.blob_sha256) {
                    return Err(format!("imported vault blob {} failed checksum", entry.blob_sha256));
                }
            } else {
                let metadata = fs::metadata(&blob_path)
                    .map_err(|error| format!("imported vault is missing blob {}: {error}", entry.blob_sha256))?;
                if metadata.len() != entry.blob_size {
                    return Err(format!("imported vault blob {} has wrong size", entry.blob_sha256));
                }
            }
        }
        return Ok(());
    }
    let config_path = staging.join(crate::config::CONFIG_FILE_NAME);
    if !config_path.is_file() {
        return Err("imported vault archive is missing index.bin".into());
    }
    let config_bytes = fs::read(&config_path).map_err(|error| format!("read imported config.json: {error}"))?;
    let parsed: Value =
        serde_json::from_slice(&config_bytes).map_err(|error| format!("invalid imported config.json: {error}"))?;
    if !parsed.is_object() || parsed.get("mode").and_then(Value::as_str).is_none() {
        return Err("imported vault config.json is invalid".into());
    }
    let blobs_folder = staging.join(BLOBS_FOLDER_NAME);
    if blobs_folder.is_dir()
        && fs::read_dir(&blobs_folder)
            .map(|mut it| it.next().is_some())
            .unwrap_or(false)
    {
        return Err("imported vault has blobs without index.bin".into());
    }
    Ok(())
}

fn collect_vault_files(root: &Path, current: &Path, files: &mut Vec<String>) -> Result<(), String> {
    if !current.exists() {
        return Ok(());
    }
    let entries = fs::read_dir(current).map_err(|error| format!("read {}: {error}", current.display()))?;
    for entry in entries {
        let path = entry.map_err(|error| error.to_string())?.path();
        if let Some(name) = path.file_name().and_then(|file_name| file_name.to_str()) {
            if name.ends_with(".tmp") || name.starts_with('.') {
                continue;
            }
        }
        if path.is_dir() {
            collect_vault_files(root, &path, files)?;
        } else if path.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| error.to_string())?
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            files.push(relative);
        }
    }
    Ok(())
}

fn is_safe_relative_path(relative: &str) -> bool {
    !relative.is_empty()
        && !relative.starts_with('/')
        && !relative.contains('\\')
        && relative
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}
