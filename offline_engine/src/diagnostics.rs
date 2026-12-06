//! Structured diagnostics and offline readiness tracking persisted to `diagnostics.json`.
//!
//! Used by `engine.rs`, `crawler.rs`, and `src/offline_servers/` to record the exact first missing
//! file, unsupported API method or change event, skipped DEX, or locked encrypted connection.
//! Uses `crate::config::{unix_timestamp, write_atomic}` and `serde_json`.
//!
//! Main parts, in order: `DiagnosticKind`, `ReadinessState`, `DiagnosticIssue`, `DiagnosticsStore`,
//! persistence helpers, and readiness calculation.

use std::path::Path;

use serde_json::{json, Value};

use crate::config::{unix_timestamp, write_atomic};

/// File name of the structured diagnostics report inside `<game_files>/gamebridge-offline/`.
pub const DIAGNOSTICS_FILE_NAME: &str = "diagnostics.json";
const MAX_STORED_ISSUES: usize = 64;

/// Category of an offline capture or playback issue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticKind {
    MissingFile,
    UnsupportedApiMethod,
    UnsupportedChangeEvent,
    SkippedDex,
    LockedEncryptedConnection,
    UnsupportedWebViewFeature,
    ServerGone,
}

/// High-level readiness badge displayed by the Game Bridge phone app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadinessState {
    NotConfigured,
    Ready,
    PlayableMissingOptionalArt,
    Blocked,
}

/// One structured diagnostic finding with the exact target and plain explanation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticIssue {
    pub kind: DiagnosticKind,
    pub target: String,
    pub detail: String,
    pub blocking: bool,
    pub timestamp: i64,
}

/// Persistent diagnostics store for one game's offline vault.
#[derive(Debug, Clone, Default)]
pub struct DiagnosticsStore {
    pub issues: Vec<DiagnosticIssue>,
    pub missing_requests: u64,
    pub unsupported_methods: u64,
    pub unsupported_events: u64,
    pub skipped_dexes: u64,
    pub locked_connections: u64,
}

impl DiagnosticKind {
    /// Returns the stable JSON identifier for this diagnostic category.
    pub fn as_name(self) -> &'static str {
        match self {
            Self::MissingFile => "missing_file",
            Self::UnsupportedApiMethod => "unsupported_api_method",
            Self::UnsupportedChangeEvent => "unsupported_change_event",
            Self::SkippedDex => "skipped_dex",
            Self::LockedEncryptedConnection => "locked_encrypted_connection",
            Self::UnsupportedWebViewFeature => "unsupported_webview_feature",
            Self::ServerGone => "server_gone",
        }
    }

    /// Parses a JSON category name into a `DiagnosticKind`.
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "missing_file" => Self::MissingFile,
            "unsupported_api_method" => Self::UnsupportedApiMethod,
            "unsupported_change_event" => Self::UnsupportedChangeEvent,
            "skipped_dex" => Self::SkippedDex,
            "locked_encrypted_connection" => Self::LockedEncryptedConnection,
            "unsupported_webview_feature" => Self::UnsupportedWebViewFeature,
            "server_gone" => Self::ServerGone,
            _ => Self::MissingFile,
        }
    }
}

impl ReadinessState {
    /// Returns the stable JSON string identifier for this readiness badge.
    pub fn as_name(self) -> &'static str {
        match self {
            Self::NotConfigured => "not_configured",
            Self::Ready => "ready",
            Self::PlayableMissingOptionalArt => "playable_missing_optional_art",
            Self::Blocked => "blocked",
        }
    }
}

impl DiagnosticsStore {
    /// Loads `diagnostics.json` from `vault_folder`, returning an empty store if missing.
    pub fn load(vault_folder: &Path) -> Self {
        let path = vault_folder.join(DIAGNOSTICS_FILE_NAME);
        let Ok(bytes) = std::fs::read(&path) else {
            return Self::default();
        };
        let Ok(parsed) = serde_json::from_slice::<Value>(&bytes) else {
            return Self::default();
        };
        let mut store = Self {
            issues: Vec::new(),
            missing_requests: parsed.get("missing_requests").and_then(Value::as_u64).unwrap_or(0),
            unsupported_methods: parsed.get("unsupported_methods").and_then(Value::as_u64).unwrap_or(0),
            unsupported_events: parsed.get("unsupported_events").and_then(Value::as_u64).unwrap_or(0),
            skipped_dexes: parsed.get("skipped_dexes").and_then(Value::as_u64).unwrap_or(0),
            locked_connections: parsed.get("locked_connections").and_then(Value::as_u64).unwrap_or(0),
        };
        if let Some(items) = parsed.get("issues").and_then(Value::as_array) {
            for item in items {
                let kind = item
                    .get("kind")
                    .and_then(Value::as_str)
                    .map(DiagnosticKind::from_name)
                    .unwrap_or(DiagnosticKind::MissingFile);
                let target = item.get("target").and_then(Value::as_str).unwrap_or("").to_string();
                let detail = item.get("detail").and_then(Value::as_str).unwrap_or("").to_string();
                let blocking = item.get("blocking").and_then(Value::as_bool).unwrap_or(false);
                let timestamp = item.get("timestamp").and_then(Value::as_i64).unwrap_or(0);
                if !target.is_empty() {
                    store.issues.push(DiagnosticIssue {
                        kind,
                        target,
                        detail,
                        blocking,
                        timestamp,
                    });
                }
            }
        }
        store
    }

    /// Saves `diagnostics.json` atomically to `vault_folder`.
    pub fn save(&self, vault_folder: &Path) -> Result<(), String> {
        let encoded = serde_json::to_vec_pretty(&self.to_json()).map_err(|error| error.to_string())?;
        write_atomic(&vault_folder.join(DIAGNOSTICS_FILE_NAME), &encoded)
    }

    /// Records a diagnostic finding, deduplicating identical `(kind, target)` entries.
    pub fn record(&mut self, kind: DiagnosticKind, target: String, detail: String, blocking: bool) -> bool {
        match kind {
            DiagnosticKind::MissingFile => self.missing_requests += 1,
            DiagnosticKind::UnsupportedApiMethod => self.unsupported_methods += 1,
            DiagnosticKind::UnsupportedChangeEvent => self.unsupported_events += 1,
            DiagnosticKind::SkippedDex => self.skipped_dexes += 1,
            DiagnosticKind::LockedEncryptedConnection => self.locked_connections += 1,
            DiagnosticKind::UnsupportedWebViewFeature | DiagnosticKind::ServerGone => {}
        }
        if self
            .issues
            .iter()
            .any(|existing| existing.kind == kind && existing.target == target)
        {
            return false;
        }
        if self.issues.len() >= MAX_STORED_ISSUES {
            return false;
        }
        self.issues.push(DiagnosticIssue {
            kind,
            target,
            detail,
            blocking,
            timestamp: unix_timestamp(),
        });
        true
    }

    /// Returns the exact first blocking issue, if any.
    pub fn first_blocker(&self) -> Option<&DiagnosticIssue> {
        self.issues.iter().find(|issue| issue.blocking)
    }

    /// Clears recorded issues (for example, when re-entering Record mode).
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Computes the user-facing readiness badge given vault file counts and crawl totals.
    pub fn readiness(
        &self,
        has_saved_data: bool,
        has_family_or_pack: bool,
        missing_optional_art: usize,
        missing_required_crawl: usize,
    ) -> ReadinessState {
        if !has_saved_data && !has_family_or_pack {
            return ReadinessState::NotConfigured;
        }
        if self.first_blocker().is_some() || missing_required_crawl > 0 {
            return ReadinessState::Blocked;
        }
        if missing_optional_art > 0 {
            return ReadinessState::PlayableMissingOptionalArt;
        }
        ReadinessState::Ready
    }

    /// Converts the diagnostics store to JSON for persistence and provider status responses.
    pub fn to_json(&self) -> Value {
        let issues: Vec<Value> = self
            .issues
            .iter()
            .map(|issue| {
                json!({
                    "kind": issue.kind.as_name(),
                    "target": issue.target,
                    "detail": issue.detail,
                    "blocking": issue.blocking,
                    "timestamp": issue.timestamp,
                })
            })
            .collect();
        let first_blocker = self.first_blocker().map(|issue| {
            json!({
                "kind": issue.kind.as_name(),
                "target": issue.target,
                "detail": issue.detail,
            })
        });
        json!({
            "version": 1,
            "missing_requests": self.missing_requests,
            "unsupported_methods": self.unsupported_methods,
            "unsupported_events": self.unsupported_events,
            "skipped_dexes": self.skipped_dexes,
            "locked_connections": self.locked_connections,
            "first_blocker": first_blocker,
            "issues": issues,
        })
    }
}
