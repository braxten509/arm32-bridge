//! Per-game offline mode configuration, host routing table, and crash-safe atomic file writes.
//!
//! Used by `engine.rs`, `vault.rs`, `crawler.rs`, and `diagnostics.rs` to read and persist
//! `<game_files>/gamebridge-offline/config.json`. Uses `serde_json` and atomic rename helpers.
//!
//! Main parts, in order: mode/route types (`OfflineMode`, `HostAction`, `VaultConfig`), atomic
//! file-writing helper (`write_atomic`), and JSON load/save methods on `VaultConfig`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Map, Value};

/// File name of the vault configuration inside `<game_files>/gamebridge-offline/`.
pub const CONFIG_FILE_NAME: &str = "config.json";

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// The three per-game offline modes applied cleanly on a fresh launch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum OfflineMode {
    /// Hooks stay dormant with a single atomic check; zero cost to offline-native games.
    #[default]
    Off = 0,
    /// Passes traffic to the real server, records responses, and queues catalog art downloads.
    Record = 1,
    /// Zero packets leave the phone; answers come from family stand-ins, the vault, or packs.
    Offline = 2,
}

/// How the offline engine handles requests for a specific host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAction {
    /// Dynamic game-family stand-in server (for example, `storm8`).
    Family(String),
    /// Static file CDN mirrored in the vault or embedded pack under an optional folder prefix.
    Files(String),
    /// Exact and controlled-fallback recorded HTTP response replay from the vault.
    Replay,
    /// Blocked host (ads, trackers, or store billing) that fails cleanly offline.
    Block,
}

/// Stored settings for one game's writable offline vault (`config.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultConfig {
    pub mode: OfflineMode,
    pub game_family: Option<String>,
    pub host_routes: BTreeMap<String, HostAction>,
    pub build_id: String,
    pub apk_path: Option<String>,
    pub network_reminder_pending: bool,
    pub auto_offline_disabled: bool,
    pub auto_switched_offline: bool,
    pub updated_at: i64,
}

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            mode: OfflineMode::Off,
            game_family: None,
            host_routes: BTreeMap::new(),
            build_id: String::new(),
            apk_path: None,
            network_reminder_pending: false,
            auto_offline_disabled: false,
            auto_switched_offline: false,
            updated_at: 0,
        }
    }
}

impl OfflineMode {
    /// Converts a compact numeric code (`0`, `1`, `2`) into a mode.
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Record,
            2 => Self::Offline,
            _ => Self::Off,
        }
    }

    /// Returns the compact numeric code stored in atomics and passed over JNI.
    pub fn as_code(self) -> u8 {
        self as u8
    }

    /// Returns the JSON string name for `config.json`.
    pub fn as_name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Record => "record",
            Self::Offline => "offline",
        }
    }

    /// Parses a mode name from JSON or CLI settings.
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "record" | "capture" | "setup" => Self::Record,
            "offline" | "play" => Self::Offline,
            _ => Self::Off,
        }
    }
}

impl HostAction {
    /// Serializes this host route action into JSON for `config.json`.
    pub fn to_json(&self) -> Value {
        match self {
            Self::Family(family) => json!({ "kind": "family", "argument": family }),
            Self::Files(prefix) => json!({ "kind": "files", "argument": prefix }),
            Self::Replay => json!({ "kind": "replay" }),
            Self::Block => json!({ "kind": "block" }),
        }
    }

    /// Deserializes a host route action from `config.json`.
    pub fn from_json(value: &Value) -> Option<Self> {
        let kind = value.get("kind").and_then(Value::as_str)?;
        let argument = value.get("argument").and_then(Value::as_str).unwrap_or("").to_string();
        match kind {
            "family" if !argument.is_empty() => Some(Self::Family(argument)),
            "files" => Some(Self::Files(argument)),
            "replay" => Some(Self::Replay),
            "block" => Some(Self::Block),
            _ => None,
        }
    }
}

impl VaultConfig {
    /// Loads `config.json` from `vault_folder`, returning default config if not yet created.
    pub fn load(vault_folder: &Path) -> Result<Self, String> {
        let path = vault_folder.join(CONFIG_FILE_NAME);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(format!("read {}: {error}", path.display())),
        };
        let parsed: Value =
            serde_json::from_slice(&bytes).map_err(|error| format!("parse {}: {error}", path.display()))?;
        let mode = parsed
            .get("mode")
            .and_then(Value::as_str)
            .map(OfflineMode::from_name)
            .unwrap_or(OfflineMode::Off);
        let game_family = parsed
            .get("game_family")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(String::from);
        let mut host_routes = BTreeMap::new();
        if let Some(routes) = parsed.get("host_routes").and_then(Value::as_object) {
            for (host, route_value) in routes {
                if let Some(action) = HostAction::from_json(route_value) {
                    host_routes.insert(host.to_ascii_lowercase(), action);
                }
            }
        }
        let build_id = parsed.get("build_id").and_then(Value::as_str).unwrap_or("").to_string();
        let apk_path = parsed
            .get("apk_path")
            .and_then(Value::as_str)
            .filter(|path_text| !path_text.is_empty())
            .map(String::from);
        let network_reminder_pending = parsed
            .get("network_reminder_pending")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let auto_offline_disabled = parsed
            .get("auto_offline_disabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let auto_switched_offline = parsed
            .get("auto_switched_offline")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let updated_at = parsed.get("updated_at").and_then(Value::as_i64).unwrap_or(0);
        Ok(Self {
            mode,
            game_family,
            host_routes,
            build_id,
            apk_path,
            network_reminder_pending,
            auto_offline_disabled,
            auto_switched_offline,
            updated_at,
        })
    }

    /// Saves `config.json` atomically to `vault_folder`.
    pub fn save(&self, vault_folder: &Path) -> Result<(), String> {
        let mut routes = Map::new();
        for (host, action) in &self.host_routes {
            routes.insert(host.clone(), action.to_json());
        }
        let payload = json!({
            "version": 1,
            "mode": self.mode.as_name(),
            "game_family": self.game_family,
            "host_routes": routes,
            "build_id": self.build_id,
            "apk_path": self.apk_path,
            "network_reminder_pending": self.network_reminder_pending,
            "auto_offline_disabled": self.auto_offline_disabled,
            "auto_switched_offline": self.auto_switched_offline,
            "updated_at": self.updated_at,
        });
        let encoded = serde_json::to_vec_pretty(&payload).map_err(|error| error.to_string())?;
        write_atomic(&vault_folder.join(CONFIG_FILE_NAME), &encoded)
    }

    /// Returns whether `config.json` already exists on disk.
    pub fn exists(vault_folder: &Path) -> bool {
        vault_folder.join(CONFIG_FILE_NAME).is_file()
    }
}

/// Returns current UNIX timestamp in seconds.
pub fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs() as i64)
}

/// Writes `bytes` to a unique temporary sibling file, flushes it, and atomically renames it to `target`.
pub fn write_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    }
    let temp_path = unique_temp_path(target);
    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create(&temp_path)?;
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        std::fs::rename(&temp_path, target)?;
        Ok(())
    })();
    if let Err(error) = write_result {
        let _ = std::fs::remove_file(&temp_path);
        return Err(format!("write {}: {error}", target.display()));
    }
    Ok(())
}

fn unique_temp_path(target: &Path) -> PathBuf {
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let process_id = std::process::id();
    let file_name = target.file_name().and_then(|name| name.to_str()).unwrap_or("vault");
    target.with_file_name(format!(".{file_name}.{process_id}.{sequence}.tmp"))
}
