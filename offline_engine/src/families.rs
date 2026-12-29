//! Plugin traits and global registry for isolated game-family offline stand-in servers.
//!
//! Used by `engine.rs` to detect known game families during Record mode and instantiate dynamic
//! stand-in servers during Offline Play mode, while keeping family-specific logic isolated under
//! `src/offline_servers/`. Uses `crate::config::HostAction`, `crate::diagnostics`, `crate::http`,
//! `crate::pack`, and `crate::vault`.
//!
//! Main parts, in order: `FamilyDiagnostic`, `DetectedFamily`, `FamilyServer` and `FamilyFactory`
//! traits, and the thread-safe global factory registry.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Once, RwLock};

use crate::config::HostAction;
use crate::diagnostics::DiagnosticKind;
use crate::http::{Request, Response};
use crate::pack::Pack;
use crate::vault::Vault;

/// Diagnostic event emitted by a game-family stand-in server (such as an unknown API method).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyDiagnostic {
    pub kind: DiagnosticKind,
    pub target: String,
    pub detail: String,
    pub blocking: bool,
}

/// Family detection result returned when a recorded exchange matches a known game family.
#[derive(Debug, Clone)]
pub struct DetectedFamily {
    pub family_id: String,
    pub routes: BTreeMap<String, HostAction>,
}

/// Stateful dynamic stand-in server for one game family host (such as Storm8/TeamLava).
pub trait FamilyServer: Send {
    /// Answers one HTTP request for this host, updating persistent save state as needed.
    fn answer(&mut self, request: &Request) -> Response;

    /// Drains any newly observed unsupported methods or change events for `diagnostics.json`.
    fn drain_diagnostics(&mut self) -> Vec<FamilyDiagnostic> {
        Vec::new()
    }
}

/// Factory that fingerprints a game family in Record mode and builds a stand-in in Offline mode.
pub trait FamilyFactory: Send + Sync {
    /// Stable identifier matching `config.json` and `pack.txt` (for example, `"storm8"`).
    fn family_id(&self) -> &'static str;

    /// Inspects a recorded `(request, response)` exchange to recognize this game family and its hosts.
    fn fingerprint(&self, request: &Request, response: &Response) -> Option<DetectedFamily>;

    /// Builds a stand-in server from the writable `Vault` or legacy fallback `Pack`.
    fn create(
        &self,
        host: &str,
        vault: &Vault,
        pack: Option<&Pack>,
        pack_folder: Option<&str>,
        state_path: PathBuf,
    ) -> Result<Box<dyn FamilyServer>, String>;
}

static FACTORIES: RwLock<Vec<Arc<dyn FamilyFactory>>> = RwLock::new(Vec::new());

/// Registers a game-family factory once (replacing any existing factory with the same `family_id`).
pub fn register_family(factory: Arc<dyn FamilyFactory>) {
    let mut list = FACTORIES.write().unwrap_or_else(|poison| poison.into_inner());
    list.retain(|existing| existing.family_id() != factory.family_id());
    list.push(factory);
}

/// Registers built-in game-family stand-ins once so 32-bit, 64-bit, and iPhone share them.
fn ensure_builtin_families() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        register_family(Arc::new(crate::storm8::Storm8Factory));
        register_family(Arc::new(crate::playmesh::PlaymeshFactory));
    });
}

/// Looks up a registered game-family factory by `family_id`.
pub fn find_family(family_id: &str) -> Option<Arc<dyn FamilyFactory>> {
    ensure_builtin_families();
    let list = FACTORIES.read().unwrap_or_else(|poison| poison.into_inner());
    list.iter()
        .find(|factory| factory.family_id().eq_ignore_ascii_case(family_id))
        .cloned()
}

/// Runs all registered family fingerprinters against a recorded `(request, response)` exchange.
pub fn fingerprint_exchange(request: &Request, response: &Response) -> Option<DetectedFamily> {
    ensure_builtin_families();
    let list = FACTORIES.read().unwrap_or_else(|poison| poison.into_inner());
    list.iter().find_map(|factory| factory.fingerprint(request, response))
}
