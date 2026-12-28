//! Whether this phone has its own iCloud for the app, and what the app is allowed to use of it.
//!
//! iCloud here lives on this phone only: nothing is sent anywhere. Without it everything answers as on
//! an iPhone where nobody is signed in.
//!
//! Used by `core_data` (the key-value store, iCloud Documents, `NSPersistentCloudKitContainer`) and by
//! `services::cloud_kit`. Uses the app's folders and `entitlements`.
//!
//! Main parts, in order: `on`, what the app may use, and `entitlements`.

use std::path::Path;
use std::sync::OnceLock;

use crate::apple::core_data::foundation;
use crate::apple::core_data::plist::Value;
use crate::apple::shared::entitlements::{self, APPLICATION_KEY};

/// The per-game file that turns iCloud off when it holds "off".
const GAME_SWITCH: &str = "Library/Preferences/gamebridge-icloud.txt";
/// The environment's word for iCloud on this phone.
const LOCAL: &str = "local";
const SERVICES_KEY: &str = "com.apple.developer.icloud-services";
const CONTAINERS_KEY: &str = "com.apple.developer.icloud-container-identifiers";
const DOCUMENT_CONTAINERS_KEY: &str = "com.apple.developer.ubiquity-container-identifiers";
const KEY_VALUE_KEY: &str = "com.apple.developer.ubiquity-kvstore-identifier";

/// What the app's signature lets it do with iCloud.
pub struct Entitlements {
    pub cloud_kit: bool,
    pub documents: bool,
    pub key_value: bool,
    /// The containers the app names, the first one its usual one.
    pub containers: Vec<String>,
    pub document_containers: Vec<String>,
}

/// Whether iCloud on this phone is on, read once: the environment's `ICLOUD=local`, unless the game's
/// own file says "off".
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let asked = std::env::var("ICLOUD").is_ok_and(|word| word.trim().eq_ignore_ascii_case(LOCAL));
        if !asked {
            return false;
        }
        let file = Path::new(&foundation::home()).join(GAME_SWITCH);
        let turned_off = std::fs::read_to_string(file).is_ok_and(|word| word.trim().eq_ignore_ascii_case("off"));
        !turned_off
    })
}

/// Whether the app can use CloudKit's databases here.
pub fn cloud_kit() -> bool {
    on() && entitlements().cloud_kit
}

/// Whether the app can keep files in iCloud here.
pub fn documents() -> bool {
    on() && entitlements().documents
}

/// The container an app gets that names none.
pub fn default_container() -> String {
    entitlements()
        .containers
        .first()
        .cloned()
        .unwrap_or_else(|| format!("iCloud.{}", foundation::bundle_identifier()))
}

/// The container for iCloud Documents an app gets that names none.
pub fn default_document_container() -> String {
    entitlements()
        .document_containers
        .first()
        .cloned()
        .unwrap_or_else(default_container)
}

pub fn entitlements() -> &'static Entitlements {
    static ENTITLEMENTS: OnceLock<Entitlements> = OnceLock::new();
    ENTITLEMENTS.get_or_init(|| read(entitlements::own().cloned()))
}

/// An app whose list can't be read is taken to be allowed everything.
fn read(list: Option<Value>) -> Entitlements {
    let strings = |key: &str| -> Vec<String> {
        match list.as_ref().and_then(|list| list.get(key)) {
            Some(Value::String(one)) => vec![one.clone()],
            Some(Value::Array(many)) => many
                .iter()
                .filter_map(|item| match item {
                    Value::String(text) if !text.contains('*') || text == "*" => Some(text.clone()),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    };
    let services = strings(SERVICES_KEY);
    let containers = strings(CONTAINERS_KEY);
    let document_containers = strings(DOCUMENT_CONTAINERS_KEY);
    let key_value = list.as_ref().is_some_and(|list| list.get(KEY_VALUE_KEY).is_some());
    let names = |service: &str| services.iter().any(|one| one == service || one == "*");
    let cloud_kit = names("CloudKit") || names("CloudKit-Anonymous");
    let documents = names("CloudDocuments") || !document_containers.is_empty();
    let unknown = list.as_ref().is_none_or(|list| {
        list.get(APPLICATION_KEY).is_none() && !cloud_kit && !documents && !key_value && containers.is_empty()
    });
    Entitlements {
        cloud_kit: unknown || cloud_kit,
        documents: unknown || documents,
        key_value: unknown || key_value,
        containers: containers.into_iter().filter(|name| name != "*").collect(),
        document_containers: document_containers.into_iter().filter(|name| name != "*").collect(),
    }
}
