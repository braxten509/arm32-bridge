//! Resumable background catalog crawler queue (`crawl_queue.json`).
//!
//! Used by `engine.rs` and the Java/iOS background downloader workers to track allowlisted catalog
//! asset URLs, skip art already inside the game APK, and record per-URL completion, permanent
//! 403/404s, and retryable errors. Uses `crate::catalogs`, `crate::config::write_atomic`,
//! `crate::http`, `crate::privacy`, and `serde_json`.
//!
//! Main parts, in order: status/item/summary types and `CrawlQueue` persistence and batch APIs.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde_json::{json, Value};

pub use crate::catalogs::{
    extract_cocos_manifest_urls, extract_storm8_catalog_urls, extract_unity_addressables_urls, parse_catalog_urls,
};
use crate::catalogs::{is_in_apk_assets, read_apk_asset_names};
use crate::config::write_atomic;
use crate::http::split_url;
use crate::privacy::is_ad_or_tracker_host;

/// File name of the resumable crawl queue inside `<game_files>/gamebridge-offline/`.
pub const CRAWL_QUEUE_FILE_NAME: &str = "crawl_queue.json";
/// Maximum size in bytes allowed for a single crawled asset file (64 MB).
pub const MAX_SINGLE_CRAWL_BYTES: u64 = 64 * 1024 * 1024;
/// Maximum total vault size in bytes enforced by the crawler (4 GB).
pub const MAX_TOTAL_VAULT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_CRAWL_ITEMS: usize = 50_000;

/// Lifecycle state of one discovered catalog asset URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CrawlStatus {
    Pending,
    Done,
    AlreadyInApk,
    ServerGone,
    FailedRetryable,
}

/// One queued catalog asset URL and its download state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrawlItem {
    pub url: String,
    pub source_catalog: String,
    pub optional: bool,
    pub status: CrawlStatus,
    pub attempts: u32,
    pub last_status_code: u16,
    pub last_error: String,
}

/// Live progress counts reported to the Game Bridge app UI.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CrawlSummary {
    pub total: usize,
    pub pending: usize,
    pub done: usize,
    pub already_in_apk: usize,
    pub server_gone: usize,
    pub server_gone_optional: usize,
    pub server_gone_required: usize,
    pub failed_retryable: usize,
}

/// Resumable asset-download queue persisted atomically to `crawl_queue.json`.
#[derive(Debug, Clone, Default)]
pub struct CrawlQueue {
    items: BTreeMap<String, CrawlItem>,
    apk_assets: HashSet<String>,
    apk_scanned: bool,
}

impl CrawlStatus {
    /// Returns the JSON string name for this crawl state.
    pub fn as_name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::AlreadyInApk => "already_in_apk",
            Self::ServerGone => "server_gone",
            Self::FailedRetryable => "failed_retryable",
        }
    }

    /// Parses a JSON crawl state name.
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "done" => Self::Done,
            "already_in_apk" => Self::AlreadyInApk,
            "server_gone" => Self::ServerGone,
            "failed_retryable" => Self::FailedRetryable,
            _ => Self::Pending,
        }
    }
}

impl CrawlQueue {
    /// Loads `crawl_queue.json` from `vault_folder`, returning an empty queue if missing.
    pub fn load(vault_folder: &Path) -> Self {
        let path = vault_folder.join(CRAWL_QUEUE_FILE_NAME);
        let Ok(bytes) = std::fs::read(&path) else {
            return Self::default();
        };
        let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
            return Self::default();
        };
        let mut queue = Self {
            items: BTreeMap::new(),
            apk_assets: HashSet::new(),
            apk_scanned: parsed.get("apk_scanned").and_then(Value::as_bool).unwrap_or(false),
        };
        if let Some(list) = parsed.get("items").and_then(Value::as_array) {
            for entry in list {
                let Some(url) = entry.get("url").and_then(Value::as_str) else {
                    continue;
                };
                queue.items.insert(
                    url.to_string(),
                    CrawlItem {
                        url: url.to_string(),
                        source_catalog: entry
                            .get("source_catalog")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        optional: entry.get("optional").and_then(Value::as_bool).unwrap_or(true),
                        status: entry
                            .get("status")
                            .and_then(Value::as_str)
                            .map(CrawlStatus::from_name)
                            .unwrap_or(CrawlStatus::Pending),
                        attempts: entry.get("attempts").and_then(Value::as_u64).unwrap_or(0) as u32,
                        last_status_code: entry.get("last_status_code").and_then(Value::as_u64).unwrap_or(0) as u16,
                        last_error: entry
                            .get("last_error")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    },
                );
            }
        }
        queue
    }

    /// Saves `crawl_queue.json` atomically to `vault_folder`.
    pub fn save(&self, vault_folder: &Path) -> Result<(), String> {
        let encoded = serde_json::to_vec(&self.to_json()).map_err(|error| error.to_string())?;
        write_atomic(&vault_folder.join(CRAWL_QUEUE_FILE_NAME), &encoded)
    }

    /// Scans an APK file's `assets/`, `res/`, and `assets/asset_list.txt` so bundled art is skipped.
    pub fn scan_apk(&mut self, apk_path: &Path) -> Result<usize, String> {
        let names = read_apk_asset_names(apk_path)?;
        self.apk_assets = names;
        self.apk_scanned = true;
        let mut marked = 0usize;
        for item in self.items.values_mut() {
            if item.status == CrawlStatus::Pending && is_in_apk_assets(&item.url, &self.apk_assets) {
                item.status = CrawlStatus::AlreadyInApk;
                marked += 1;
            }
        }
        Ok(marked)
    }

    /// Enqueues a list of discovered asset URLs, respecting privacy filters, quotas, and APK deduplication.
    pub fn enqueue(&mut self, discovered: Vec<(String, String, bool)>) -> usize {
        let mut added = 0usize;
        for (url, source_catalog, optional) in discovered {
            if self.items.len() >= MAX_CRAWL_ITEMS {
                break;
            }
            let Some((scheme, host, _, _)) = split_url(&url) else {
                continue;
            };
            if (scheme != "http" && scheme != "https") || is_ad_or_tracker_host(&host) {
                continue;
            }
            if self.items.contains_key(&url) {
                continue;
            }
            let status = if is_in_apk_assets(&url, &self.apk_assets) {
                CrawlStatus::AlreadyInApk
            } else {
                CrawlStatus::Pending
            };
            self.items.insert(
                url.clone(),
                CrawlItem {
                    url,
                    source_catalog,
                    optional,
                    status,
                    attempts: 0,
                    last_status_code: 0,
                    last_error: String::new(),
                },
            );
            added += 1;
        }
        added
    }

    /// Returns up to `limit` pending URLs for worker threads to fetch next.
    pub fn next_pending(&self, limit: usize) -> Vec<String> {
        self.items
            .values()
            .filter(|item| item.status == CrawlStatus::Pending)
            .take(limit)
            .map(|item| item.url.clone())
            .collect()
    }

    /// Updates a URL's state after a download attempt (permanent 403/404/410 -> `ServerGone`).
    pub fn report_outcome(&mut self, url: &str, status: CrawlStatus, http_status: u16, error_text: String) {
        if let Some(item) = self.items.get_mut(url) {
            item.attempts = item.attempts.saturating_add(1);
            item.last_status_code = http_status;
            item.last_error = error_text;
            item.status = status;
        }
    }

    /// Marks an already-recorded URL as `Done` if it exists in the crawl queue.
    pub fn mark_done_if_present(&mut self, url: &str) {
        if let Some(item) = self.items.get_mut(url) {
            item.status = CrawlStatus::Done;
            item.last_status_code = 200;
            item.last_error.clear();
        }
    }

    /// Resets all `FailedRetryable` entries back to `Pending` for another crawl pass.
    pub fn retry_failed(&mut self) -> usize {
        let mut reset = 0usize;
        for item in self.items.values_mut() {
            if item.status == CrawlStatus::FailedRetryable {
                item.status = CrawlStatus::Pending;
                item.last_error.clear();
                reset += 1;
            }
        }
        reset
    }

    /// Summarizes queue counts for live progress bars and readiness badges.
    pub fn summary(&self) -> CrawlSummary {
        let mut summary = CrawlSummary {
            total: self.items.len(),
            ..CrawlSummary::default()
        };
        for item in self.items.values() {
            match item.status {
                CrawlStatus::Pending => summary.pending += 1,
                CrawlStatus::Done => summary.done += 1,
                CrawlStatus::AlreadyInApk => summary.already_in_apk += 1,
                CrawlStatus::ServerGone => {
                    summary.server_gone += 1;
                    if item.optional {
                        summary.server_gone_optional += 1;
                    } else {
                        summary.server_gone_required += 1;
                    }
                }
                CrawlStatus::FailedRetryable => summary.failed_retryable += 1,
            }
        }
        summary
    }

    /// Serializes the queue to JSON for `crawl_queue.json`.
    pub fn to_json(&self) -> Value {
        let items: Vec<Value> = self
            .items
            .values()
            .map(|item| {
                json!({
                    "url": item.url,
                    "source_catalog": item.source_catalog,
                    "optional": item.optional,
                    "status": item.status.as_name(),
                    "attempts": item.attempts,
                    "last_status_code": item.last_status_code,
                    "last_error": item.last_error,
                })
            })
            .collect();
        json!({
            "version": 1,
            "apk_scanned": self.apk_scanned,
            "items": items,
        })
    }
}
