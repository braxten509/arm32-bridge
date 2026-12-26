//! Shared Game Bridge offline play engine used across 32-bit Android, 64-bit Android, and iPhone.
//!
//! Provides one reloadable writable Offline Vault (`blobs/`, `index.bin`, `config.json`, `state/`,
//! `crawl_queue.json`, `diagnostics.json`), smart HTTP matching, privacy/ad filtering, allowlisted
//! catalog crawlers, game-family plugin traits, GrapheneOS-safe POSIX socket replay, and shared
//! Android JNI bindings.
//!
//! Main parts, in order: module exports, fast lock-free mode atomic, reloadable global engine
//! accessors, and unit tests (`engine_tests.rs`).

#[cfg(target_os = "android")]
pub mod android_jni;
pub mod catalogs;
pub mod config;
pub mod crawler;
pub mod diagnostics;
pub mod engine;
pub mod families;
pub mod http;
pub mod matching;
pub mod native_http;
pub mod pack;
pub mod privacy;
pub mod response_reader;
pub mod socket_http;
pub mod storm8;
pub mod vault;

use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use serde_json::{json, Value};

pub use config::{HostAction, OfflineMode, VaultConfig};
pub use diagnostics::{DiagnosticKind, DiagnosticsStore, ReadinessState};
pub use engine::{EngineOptions, OfflineEngine, VAULT_SUBFOLDER};
pub use families::{register_family, DetectedFamily, FamilyDiagnostic, FamilyFactory, FamilyServer};
pub use http::{form_decode, percent_decode, Request, Response};
pub use pack::{encode_pack, Pack, PACK_FILE, PACK_MAGIC};

static GLOBAL_MODE: AtomicU8 = AtomicU8::new(0);

struct GlobalState {
    options: Option<EngineOptions>,
    engine: Option<Arc<OfflineEngine>>,
}

fn global_cell() -> &'static RwLock<GlobalState> {
    static CELL: OnceLock<RwLock<GlobalState>> = OnceLock::new();
    CELL.get_or_init(|| {
        RwLock::new(GlobalState {
            options: None,
            engine: None,
        })
    })
}

/// Lock-free check of the active per-game offline mode (`Off` returns immediately with zero locks).
pub fn global_mode() -> OfflineMode {
    OfflineMode::from_code(GLOBAL_MODE.load(Ordering::Relaxed))
}

/// True when the offline engine is in `Record` or `Offline` mode (dormant in `Off` mode).
pub fn is_global_active() -> bool {
    global_mode() != OfflineMode::Off
}

/// Initializes or reloads the process-wide `OfflineEngine` without caching failures permanently.
pub fn init_global(options: EngineOptions) -> Result<OfflineMode, String> {
    let loaded = Arc::new(OfflineEngine::open(options.clone())?);
    let mode = loaded.mode();
    let mut state = global_cell().write().unwrap_or_else(|poison| poison.into_inner());
    state.options = Some(options);
    state.engine = Some(loaded);
    GLOBAL_MODE.store(mode.as_code(), Ordering::SeqCst);
    Ok(mode)
}

/// Reloads the process-wide `OfflineEngine` from disk using the last supplied `EngineOptions`.
pub fn reload_global() -> Result<OfflineMode, String> {
    let options = {
        let state = global_cell().read().unwrap_or_else(|poison| poison.into_inner());
        state.options.clone().ok_or("offline engine not initialized yet")?
    };
    init_global(options)
}

/// Returns a cloned handle to the active global `OfflineEngine`, if initialized.
pub fn global_engine() -> Option<Arc<OfflineEngine>> {
    let state = global_cell().read().unwrap_or_else(|poison| poison.into_inner());
    state.engine.clone()
}

/// Answers `request` via the active global `OfflineEngine` (fast-path returns `None` if not Offline).
pub fn answer_global(request: &Request) -> Option<Response> {
    if global_mode() != OfflineMode::Offline {
        return None;
    }
    global_engine()?.answer(request)
}

/// Records a live `(request, response)` exchange via the active global `OfflineEngine`.
pub fn record_global_exchange(request: &Request, response: &Response) -> Result<bool, String> {
    if global_mode() != OfflineMode::Record {
        return Ok(false);
    }
    let Some(engine) = global_engine() else {
        return Ok(false);
    };
    engine.record_exchange(request, response)
}

/// Records a structured diagnostic event into the active vault's `diagnostics.json`.
pub fn record_global_diagnostic(kind: DiagnosticKind, target: String, detail: String, blocking: bool) {
    if let Some(engine) = global_engine() {
        engine.record_diagnostic(kind, target, detail, blocking);
    }
}

/// Updates the active vault's mode on disk and refreshes the fast global atomic.
pub fn set_global_mode(mode: OfflineMode) -> Result<(), String> {
    set_global_mode_with_options(mode, false, false)
}

/// Updates the active vault's mode with manual-override and auto-switch metadata.
pub fn set_global_mode_with_options(
    mode: OfflineMode,
    manual_user_choice: bool,
    auto_switched: bool,
) -> Result<(), String> {
    let Some(engine) = global_engine() else {
        return Err("offline engine not initialized".into());
    };
    engine.set_mode_with_options(mode, manual_user_choice, auto_switched)?;
    GLOBAL_MODE.store(engine.mode().as_code(), Ordering::SeqCst);
    Ok(())
}

/// Switches the active vault from `Record` to `Offline` if downloads look complete and auto-switch is enabled.
pub fn try_auto_switch_global_offline(require_quiet_window: bool) -> Result<bool, String> {
    let Some(engine) = global_engine() else {
        return Ok(false);
    };
    let switched = engine.try_auto_switch_offline(require_quiet_window)?;
    if switched {
        GLOBAL_MODE.store(OfflineMode::Offline.as_code(), Ordering::SeqCst);
        log_line("[offline] auto-switched game to Offline Play");
    }
    Ok(switched)
}

/// Dismisses the pending "turn Network back off" reminder for this game.
pub fn dismiss_global_network_reminder() -> Result<(), String> {
    let Some(engine) = global_engine() else {
        return Err("offline engine not initialized".into());
    };
    engine.dismiss_network_reminder()
}

/// Scans `apk_path` for bundled assets so the catalog crawler skips them.
pub fn scan_global_apk(apk_path: &Path) -> Result<usize, String> {
    let Some(engine) = global_engine() else {
        return Err("offline engine not initialized".into());
    };
    engine.scan_apk(apk_path)
}

/// Returns up to `limit` pending URLs from the active game's catalog crawl queue.
pub fn pop_global_crawl_batch(limit: usize) -> Vec<String> {
    global_engine()
        .map(|engine| engine.pop_crawl_batch(limit))
        .unwrap_or_default()
}

/// Stores one downloaded crawl asset or marks it `ServerGone` / `FailedRetryable`.
pub fn report_global_crawl_result(
    url: &str,
    http_status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    error_text: Option<String>,
) -> Result<(), String> {
    let Some(engine) = global_engine() else {
        return Err("offline engine not initialized".into());
    };
    engine.report_crawl_result(url, http_status, headers, body, error_text)
}

/// Resets failed retryable crawl entries back to pending.
pub fn retry_global_failed_crawl() -> Result<usize, String> {
    let Some(engine) = global_engine() else {
        return Err("offline engine not initialized".into());
    };
    engine.retry_failed_crawl()
}

/// Exports the active vault into a single streamed archive file.
pub fn export_global_vault(output_path: &Path) -> Result<u64, String> {
    let Some(engine) = global_engine() else {
        return Err("offline engine not initialized".into());
    };
    engine.export_vault(output_path)
}

/// Atomically imports a vault archive into the active vault folder and reloads the engine.
pub fn import_global_vault(input_path: &Path) -> Result<u64, String> {
    let Some(engine) = global_engine() else {
        return Err("offline engine not initialized".into());
    };
    let bytes = engine.import_vault(input_path)?;
    let _ = reload_global()?;
    Ok(bytes)
}

/// Returns the live status JSON for `GameBridgeOfflineProvider` and the Game Bridge UI.
pub fn global_status_json() -> Value {
    match global_engine() {
        Some(engine) => engine.status_json(),
        None => json!({
            "mode": OfflineMode::Off.as_name(),
            "mode_code": OfflineMode::Off.as_code(),
            "readiness": ReadinessState::NotConfigured.as_name(),
            "vault_entries": 0,
            "vault_bytes": 0,
        }),
    }
}

/// Returns the live diagnostics JSON for the active vault.
pub fn global_diagnostics_json() -> Value {
    match global_engine() {
        Some(engine) => engine.diagnostics_json(),
        None => json!({ "issues": [] }),
    }
}

/// Writes an informational offline-engine diagnostic line to Android logcat or stderr.
pub(crate) fn log_line(text: &str) {
    #[cfg(target_os = "android")]
    {
        #[link(name = "log")]
        extern "C" {
            fn __android_log_write(priority: i32, tag: *const libc::c_char, text: *const libc::c_char) -> i32;
        }
        let body = std::ffi::CString::new(text.replace('\0', "")).unwrap_or_default();
        unsafe { __android_log_write(4, c"arm32bridge".as_ptr(), body.as_ptr()) };
    }
    #[cfg(not(target_os = "android"))]
    eprintln!("[gamebridge] {text}");
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
