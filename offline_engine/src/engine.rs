//! Core reloadable `OfflineEngine` coordinating modes, vault storage, families, crawlers, and diagnostics.
//!
//! Used by `lib.rs`, `android_jni.rs`, `socket_http.rs`, `src/offline_servers/`, `pacer/src/`, and
//! `ios/src/`. Uses `config`, `crawler`, `diagnostics`, `families`, `http`, `matching`, `pack`,
//! `privacy`, and `vault`.
//!
//! Main parts, in order: `EngineOptions`, `OfflineEngine` construction and reload, request answering
//! and recording, crawler coordination, diagnostics and status reporting, and backup export/import.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};

use serde_json::{json, Value};

use crate::config::{unix_timestamp, HostAction, OfflineMode, VaultConfig};
use crate::crawler::{parse_catalog_urls, CrawlQueue, CrawlStatus, MAX_SINGLE_CRAWL_BYTES, MAX_TOTAL_VAULT_BYTES};
use crate::diagnostics::{DiagnosticKind, DiagnosticsStore, ReadinessState};
use crate::families::{find_family, fingerprint_exchange, FamilyServer};
use crate::http::{apply_conditional_and_range, decode_compressed_body, effective_port, split_url, Request, Response};
use crate::matching::match_vault;
use crate::pack::{Pack, PACK_FILE};
use crate::privacy::{is_ad_or_tracker_host, skip_capture_reason};
use crate::vault::Vault;

/// Subfolder inside each game's private files directory holding its writable offline vault.
pub const VAULT_SUBFOLDER: &str = "gamebridge-offline";

/// Quiet period after the last recorded file before background checks consider capture settled.
const AUTO_OFFLINE_QUIET_SECONDS: i64 = 15;

/// Startup parameters handed from Android (`Context.getFilesDir()`) or iPhone (`<home>`).
#[derive(Debug, Clone)]
pub struct EngineOptions {
    pub files_folder: PathBuf,
    pub library_folder: Option<PathBuf>,
    pub apk_path: Option<PathBuf>,
    pub build_id: String,
}

/// Thread-safe per-game offline engine combining writable vault, fallback pack, and family servers.
pub struct OfflineEngine {
    vault_folder: PathBuf,
    config: RwLock<VaultConfig>,
    vault: RwLock<Vault>,
    pack: Option<Pack>,
    pack_routes: HashMap<String, HostAction>,
    crawl_queue: Mutex<CrawlQueue>,
    diagnostics: Mutex<DiagnosticsStore>,
    families: Mutex<HashMap<String, Box<dyn FamilyServer>>>,
}

impl OfflineEngine {
    /// Opens or initializes the writable vault under `options.files_folder/gamebridge-offline`.
    ///
    /// If an embedded read-only pack (`libarm32_bridge_offline.so`) exists next to the bridge and
    /// no `config.json` has been saved yet, defaults mode to `Offline` so legacy PC-converted APKs
    /// continue playing offline with zero extra steps.
    pub fn open(options: EngineOptions) -> Result<Self, String> {
        let vault_folder = options.files_folder.join(VAULT_SUBFOLDER);
        let config_existed = VaultConfig::exists(&vault_folder);
        let mut config = VaultConfig::load(&vault_folder)?;

        if !options.build_id.is_empty() && config.build_id != options.build_id {
            config.build_id = options.build_id.clone();
        }
        if let Some(apk_path) = &options.apk_path {
            config.apk_path = Some(apk_path.to_string_lossy().into_owned());
        }

        let pack = options
            .library_folder
            .as_ref()
            .map(|folder| folder.join(PACK_FILE))
            .filter(|path| path.is_file())
            .and_then(|path| std::fs::read(&path).ok())
            .and_then(|bytes| Pack::parse(bytes).ok());

        let pack_routes: HashMap<String, HostAction> = pack
            .as_ref()
            .and_then(|loaded| loaded.parse_routes().ok())
            .map(|routes| routes.into_iter().collect())
            .unwrap_or_default();

        if pack.is_some() && !config_existed {
            config.mode = OfflineMode::Offline;
        }

        let vault = Vault::open(vault_folder.clone())?;
        let crawl_queue = CrawlQueue::load(&vault_folder);
        let diagnostics = DiagnosticsStore::load(&vault_folder);

        Ok(Self {
            vault_folder,
            config: RwLock::new(config),
            vault: RwLock::new(vault),
            pack,
            pack_routes,
            crawl_queue: Mutex::new(crawl_queue),
            diagnostics: Mutex::new(diagnostics),
            families: Mutex::new(HashMap::new()),
        })
    }

    /// Returns the vault directory path (`<game_files>/gamebridge-offline`).
    pub fn vault_folder(&self) -> &Path {
        &self.vault_folder
    }

    /// Returns the current active `OfflineMode`.
    pub fn mode(&self) -> OfflineMode {
        self.config.read().unwrap_or_else(|poison| poison.into_inner()).mode
    }

    /// Updates `config.json` mode atomically (applied cleanly on fresh game launch).
    pub fn set_mode(&self, next_mode: OfflineMode) -> Result<(), String> {
        self.set_mode_with_options(next_mode, false, false)
    }

    /// Updates `config.json` mode with manual-override and auto-switch tracking.
    ///
    /// When the player manually re-enables `Record` after an auto-switch, from `Offline`, or with
    /// existing saved data, sets `auto_offline_disabled` so Game Bridge never turns it off again.
    pub fn set_mode_with_options(
        &self,
        next_mode: OfflineMode,
        manual_user_choice: bool,
        auto_switched: bool,
    ) -> Result<(), String> {
        let mut config = self.config.write().unwrap_or_else(|poison| poison.into_inner());
        let has_saved_data = self
            .vault
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .entry_count()
            > 0
            || self.pack.is_some();
        let previous = config.mode;
        if auto_switched && (previous != OfflineMode::Record || config.auto_offline_disabled) {
            return Ok(());
        }
        config.mode = next_mode;
        config.updated_at = unix_timestamp();
        if manual_user_choice {
            match next_mode {
                OfflineMode::Record => {
                    if previous == OfflineMode::Offline || config.auto_switched_offline || has_saved_data {
                        config.auto_offline_disabled = true;
                    }
                    config.auto_switched_offline = false;
                }
                OfflineMode::Offline => {
                    config.auto_switched_offline = false;
                }
                OfflineMode::Off => {
                    config.auto_switched_offline = false;
                    if !has_saved_data {
                        config.auto_offline_disabled = false;
                    }
                }
            }
        } else if auto_switched && next_mode == OfflineMode::Offline {
            config.auto_switched_offline = true;
        }
        if previous == OfflineMode::Record && next_mode == OfflineMode::Offline {
            config.network_reminder_pending = true;
        } else if next_mode == OfflineMode::Off {
            config.network_reminder_pending = false;
        }
        config.save(&self.vault_folder)?;
        drop(config);
        if next_mode == OfflineMode::Record {
            let mut diagnostics = self.diagnostics.lock().unwrap_or_else(|poison| poison.into_inner());
            diagnostics.clear();
            let _ = diagnostics.save(&self.vault_folder);
        }
        Ok(())
    }

    /// Automatically switches `Record` to `Offline` once saved data looks complete and settled.
    ///
    /// Returns `Ok(true)` if the mode changed, or `Ok(false)` when recording is incomplete,
    /// blocked, or the player manually opted out (`auto_offline_disabled`).
    pub fn try_auto_switch_offline(&self, require_quiet_window: bool) -> Result<bool, String> {
        let mut config = self.config.write().unwrap_or_else(|poison| poison.into_inner());
        if config.mode != OfflineMode::Record || config.auto_offline_disabled {
            return Ok(false);
        }
        let (entry_count, last_recorded_at) = {
            let vault = self.vault.read().unwrap_or_else(|poison| poison.into_inner());
            (vault.entry_count(), vault.latest_recorded_at())
        };
        if entry_count == 0 {
            return Ok(false);
        }
        if require_quiet_window {
            let age = unix_timestamp().saturating_sub(last_recorded_at);
            if last_recorded_at <= 0 || age < AUTO_OFFLINE_QUIET_SECONDS {
                return Ok(false);
            }
        }
        let summary = self
            .crawl_queue
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .summary();
        if summary.pending > 0 || summary.failed_retryable > 0 {
            return Ok(false);
        }
        let has_family_or_pack = config.game_family.is_some() || self.pack.is_some();
        let readiness = self
            .diagnostics
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .readiness(
                true,
                has_family_or_pack,
                summary.server_gone_optional,
                summary.server_gone_required,
            );
        if readiness == ReadinessState::Blocked {
            return Ok(false);
        }
        config.mode = OfflineMode::Offline;
        config.auto_switched_offline = true;
        config.network_reminder_pending = true;
        config.updated_at = unix_timestamp();
        config.save(&self.vault_folder)?;
        Ok(true)
    }

    /// Marks the "turn Network back off" reminder as acknowledged by the user.
    pub fn dismiss_network_reminder(&self) -> Result<(), String> {
        let mut config = self.config.write().unwrap_or_else(|poison| poison.into_inner());
        config.network_reminder_pending = false;
        config.updated_at = unix_timestamp();
        config.save(&self.vault_folder)
    }

    /// Explicitly sets a route for `host` in `config.json`.
    pub fn set_host_route(&self, host: &str, action: HostAction) -> Result<(), String> {
        let mut config = self.config.write().unwrap_or_else(|poison| poison.into_inner());
        config.host_routes.insert(host.to_ascii_lowercase(), action);
        config.updated_at = unix_timestamp();
        config.save(&self.vault_folder)
    }

    /// Answers `request` during `Offline` mode; returns `None` in `Off`/`Record` or on blocked hosts.
    pub fn answer(&self, request: &Request) -> Option<Response> {
        if self.mode() != OfflineMode::Offline {
            return None;
        }
        let host = request.host.trim().to_ascii_lowercase();
        if host.is_empty() || is_ad_or_tracker_host(&host) {
            return None;
        }

        let (route, build_id) = {
            let config = self.config.read().unwrap_or_else(|poison| poison.into_inner());
            let route = config
                .host_routes
                .get(&host)
                .cloned()
                .or_else(|| self.pack_routes.get(&host).cloned());
            (route, config.build_id.clone())
        };

        match route.as_ref() {
            Some(HostAction::Block) => return None,
            Some(HostAction::Family(family_id)) => {
                if let Some(response) = self.answer_via_family(&host, family_id, request) {
                    return Some(response);
                }
            }
            _ => {}
        }

        // First look in the writable vault using smart matching.
        {
            let vault = self.vault.read().unwrap_or_else(|poison| poison.into_inner());
            if let Some(response) = match_vault(&vault, request, route.as_ref(), &build_id) {
                return Some(response);
            }
        }

        // Fall back to the embedded read-only pack when present.
        if let Some(pack) = &self.pack {
            if let Some(HostAction::Files(folder)) = route.as_ref() {
                if let Some(response) = pack.lookup_file_response(folder, request.path()) {
                    return Some(apply_conditional_and_range(request, response));
                }
            }
        }

        // Record the exact missing file in diagnostics.json for honest reporting.
        let blocking = !is_optional_art_path(request.path());
        let display_target = if request.uri.contains("://") {
            request.uri.clone()
        } else {
            format!("{host}{}", request.uri)
        };
        self.record_diagnostic(
            DiagnosticKind::MissingFile,
            format!("{} {}{}", request.normalized_method(), host, request.normalized_path()),
            format!(
                "Missing offline response for {} {display_target}",
                request.normalized_method()
            ),
            blocking,
        );
        None
    }

    /// Records a live network exchange during `Record` mode, fingerprinting families and queuing catalog art.
    pub fn record_exchange(&self, request: &Request, response: &Response) -> Result<bool, String> {
        if self.mode() != OfflineMode::Record {
            return Ok(false);
        }
        if skip_capture_reason(request).is_some() {
            return Ok(false);
        }
        if response.status >= 500 || response.status == 206 || response.status == 304 {
            return Ok(false);
        }
        let length = if let Some(path) = response.blob_path.as_ref().filter(|_| response.body.is_empty()) {
            std::fs::metadata(path).map_err(|error| error.to_string())?.len()
        } else {
            response.body.len() as u64
        };
        if length > MAX_SINGLE_CRAWL_BYTES {
            return Ok(false);
        }
        let body = response.materialized_body();

        let build_id = self
            .config
            .read()
            .unwrap_or_else(|poison| poison.into_inner())
            .build_id
            .clone();

        {
            let mut vault = self.vault.write().unwrap_or_else(|poison| poison.into_inner());
            if vault.total_blob_bytes().saturating_add(body.len() as u64) > MAX_TOTAL_VAULT_BYTES {
                return Err("vault size quota reached".into());
            }
            vault.store_exchange(request, response, &build_id)?;
        }

        let mut config_changed = false;
        if let Some(detected) = fingerprint_exchange(request, response) {
            let mut config = self.config.write().unwrap_or_else(|poison| poison.into_inner());
            if config.game_family.as_deref() != Some(detected.family_id.as_str()) {
                config.game_family = Some(detected.family_id);
                config_changed = true;
            }
            for (route_host, action) in detected.routes {
                if config.host_routes.get(&route_host) != Some(&action) {
                    config.host_routes.insert(route_host, action);
                    config_changed = true;
                }
            }
            if config_changed {
                config.updated_at = unix_timestamp();
                config.save(&self.vault_folder)?;
            }
        }

        // Queue any catalog URLs declared inside this JSON/manifest response (decompressing gzip/deflate first).
        let full_url = build_full_url(request);
        let encoding = response.header("Content-Encoding").unwrap_or("");
        let decoded = if encoding.is_empty() {
            None
        } else {
            decode_compressed_body(encoding, &body)
        };
        let catalog_bytes = decoded.as_deref().unwrap_or(&body);
        let discovered = parse_catalog_urls(&full_url, catalog_bytes);
        let mut queue = self.crawl_queue.lock().unwrap_or_else(|poison| poison.into_inner());
        queue.mark_done_if_present(&full_url);
        let added = queue.enqueue(discovered);
        if added > 0 {
            let _ = queue.save(&self.vault_folder);
        }
        Ok(true)
    }

    /// Scans the game's APK to mark bundled assets as `AlreadyInApk` in the crawl queue.
    pub fn scan_apk(&self, apk_path: &Path) -> Result<usize, String> {
        let mut queue = self.crawl_queue.lock().unwrap_or_else(|poison| poison.into_inner());
        let marked = queue.scan_apk(apk_path)?;
        queue.save(&self.vault_folder)?;
        Ok(marked)
    }

    /// Returns up to `limit` pending URLs for the background catalog crawler to fetch next.
    pub fn pop_crawl_batch(&self, limit: usize) -> Vec<String> {
        let queue = self.crawl_queue.lock().unwrap_or_else(|poison| poison.into_inner());
        queue.next_pending(limit)
    }

    /// Applies one crawled URL download outcome and persists both the vault blob and crawl queue.
    pub fn report_crawl_result(
        &self,
        url: &str,
        http_status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        error_text: Option<String>,
    ) -> Result<(), String> {
        let outcome = if error_text.is_some() {
            CrawlStatus::FailedRetryable
        } else if matches!(http_status, 200..=299) {
            if body.len() as u64 > MAX_SINGLE_CRAWL_BYTES {
                CrawlStatus::FailedRetryable
            } else if let Some((scheme, host, port, uri)) = split_url(url) {
                let build_id = self
                    .config
                    .read()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .build_id
                    .clone();
                let mut vault = self.vault.write().unwrap_or_else(|poison| poison.into_inner());
                if vault.total_blob_bytes().saturating_add(body.len() as u64) > MAX_TOTAL_VAULT_BYTES {
                    CrawlStatus::FailedRetryable
                } else {
                    vault.store_crawled_asset(
                        &scheme,
                        &host,
                        effective_port(&scheme, port),
                        &uri,
                        http_status,
                        headers,
                        body,
                        &build_id,
                    )?;
                    CrawlStatus::Done
                }
            } else {
                CrawlStatus::FailedRetryable
            }
        } else if matches!(http_status, 403 | 404 | 410) {
            CrawlStatus::ServerGone
        } else {
            CrawlStatus::FailedRetryable
        };

        let mut queue = self.crawl_queue.lock().unwrap_or_else(|poison| poison.into_inner());
        queue.report_outcome(url, outcome, http_status, error_text.unwrap_or_default());
        queue.save(&self.vault_folder)
    }

    /// Resets retryable crawl failures back to pending so the user can resume cleanly.
    pub fn retry_failed_crawl(&self) -> Result<usize, String> {
        let mut queue = self.crawl_queue.lock().unwrap_or_else(|poison| poison.into_inner());
        let reset = queue.retry_failed();
        queue.save(&self.vault_folder)?;
        Ok(reset)
    }

    /// Records a diagnostic finding (missing file, skipped DEX, locked encrypted connection, etc.).
    pub fn record_diagnostic(&self, kind: DiagnosticKind, target: String, detail: String, blocking: bool) {
        let mut diagnostics = self.diagnostics.lock().unwrap_or_else(|poison| poison.into_inner());
        if diagnostics.record(kind, target, detail, blocking) {
            let _ = diagnostics.save(&self.vault_folder);
        }
    }

    /// Exports the full writable vault (config, index, blobs, saves, crawl queue, diagnostics).
    pub fn export_vault(&self, output_path: &Path) -> Result<u64, String> {
        let vault = self.vault.read().unwrap_or_else(|poison| poison.into_inner());
        vault.export_bundle(output_path)
    }

    /// Imports a vault archive atomically into this engine's vault folder while locking out writes.
    pub fn import_vault(&self, bundle_path: &Path) -> Result<u64, String> {
        let mut vault = self.vault.write().unwrap_or_else(|poison| poison.into_inner());
        let imported = Vault::import_bundle(bundle_path, &self.vault_folder)?;
        *vault = Vault::open(self.vault_folder.clone())?;
        drop(vault);
        if let Ok(reloaded_config) = VaultConfig::load(&self.vault_folder) {
            *self.config.write().unwrap_or_else(|poison| poison.into_inner()) = reloaded_config;
        }
        Ok(imported)
    }

    /// Builds a JSON snapshot of mode, readiness, crawl progress, vault size, and diagnostics.
    pub fn status_json(&self) -> Value {
        let config = self.config.read().unwrap_or_else(|poison| poison.into_inner());
        let vault = self.vault.read().unwrap_or_else(|poison| poison.into_inner());
        let queue = self.crawl_queue.lock().unwrap_or_else(|poison| poison.into_inner());
        let diagnostics = self.diagnostics.lock().unwrap_or_else(|poison| poison.into_inner());
        let summary = queue.summary();
        let has_saved_data = vault.entry_count() > 0;
        let has_family_or_pack = config.game_family.is_some() || self.pack.is_some();
        let readiness = diagnostics.readiness(
            has_saved_data,
            has_family_or_pack,
            summary.server_gone_optional,
            summary.server_gone_required,
        );
        json!({
            "mode": config.mode.as_name(),
            "mode_code": config.mode.as_code(),
            "readiness": readiness.as_name(),
            "game_family": config.game_family,
            "build_id": config.build_id,
            "has_embedded_pack": self.pack.is_some(),
            "network_reminder_pending": config.network_reminder_pending,
            "auto_offline_disabled": config.auto_offline_disabled,
            "auto_switched_offline": config.auto_switched_offline,
            "vault_entries": vault.entry_count(),
            "vault_bytes": vault.total_blob_bytes(),
            "last_recorded_at": vault.latest_recorded_at(),
            "crawl": {
                "total": summary.total,
                "pending": summary.pending,
                "done": summary.done,
                "already_in_apk": summary.already_in_apk,
                "server_gone": summary.server_gone,
                "server_gone_optional": summary.server_gone_optional,
                "server_gone_required": summary.server_gone_required,
                "failed_retryable": summary.failed_retryable,
            },
            "diagnostics": diagnostics.to_json(),
        })
    }

    /// Returns the diagnostics JSON document directly.
    pub fn diagnostics_json(&self) -> Value {
        let diagnostics = self.diagnostics.lock().unwrap_or_else(|poison| poison.into_inner());
        diagnostics.to_json()
    }

    fn answer_via_family(&self, host: &str, family_id: &str, request: &Request) -> Option<Response> {
        let mut servers = self.families.lock().unwrap_or_else(|poison| poison.into_inner());
        if !servers.contains_key(host) {
            let factory = find_family(family_id)?;
            let vault = self.vault.read().unwrap_or_else(|poison| poison.into_inner());
            let pack_folder = self.pack.as_ref().and_then(|pack| pack.family_folder(host));
            let state_path = vault.state_folder().join(format!("{host}.json"));
            match factory.create(host, &vault, self.pack.as_ref(), pack_folder.as_deref(), state_path) {
                Ok(server) => {
                    servers.insert(host.to_string(), server);
                }
                Err(error) => {
                    drop(servers);
                    self.record_diagnostic(
                        DiagnosticKind::MissingFile,
                        format!("family:{family_id}:{host}"),
                        format!("Could not start {family_id} offline server for {host}: {error}"),
                        true,
                    );
                    return None;
                }
            }
        }
        let server = servers.get_mut(host)?;
        let response = server.answer(request);
        let events = server.drain_diagnostics();
        drop(servers);
        for event in events {
            self.record_diagnostic(event.kind, event.target, event.detail, event.blocking);
        }
        Some(response)
    }
}

fn build_full_url(request: &Request) -> String {
    if request.uri.starts_with("http://") || request.uri.starts_with("https://") {
        return request.uri.clone();
    }
    let scheme = if request.scheme.is_empty() {
        "http"
    } else {
        request.scheme.as_str()
    };
    let port = effective_port(scheme, request.port);
    let default_port = if scheme.eq_ignore_ascii_case("https") { 443 } else { 80 };
    if port == default_port {
        format!("{scheme}://{}{}", request.host, request.uri)
    } else {
        format!("{scheme}://{}:{port}{}", request.host, request.uri)
    }
}

fn is_optional_art_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
        || lower.ends_with(".s8i")
        || lower.ends_with(".gif")
}
