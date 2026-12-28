//! Who the player is: made-up, lasting names and numbers, made once on this phone.
//!
//! Used by `super::{player, pages}`. Uses `super::store` to keep the file and `services::extras` for
//! random bytes.
//!
//! The file lies in Game Bridge's own folder, outside every game's, so all games see the same player.
//! The team's number differs for each app maker, as Apple's does. Nothing comes from the phone's owner.
//!
//! Main parts, in order: `Identity`, `identity`, the file, and the new numbers.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::store;
use crate::apple::core_data::foundation;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::services::extras;

/// Set by the Android app: its own folder for this file.
const FOLDER_SETTING: &str = "GAME_CENTER_FOLDER";
const FILE: &str = "game-center-player.plist";
const USUAL_NAME: &str = "Player";

pub(super) struct Identity {
    /// The shown name, also the alias.
    pub name: String,
    pub game: String,
    pub team: String,
    /// The old `playerID`.
    pub old: String,
}

pub(super) fn identity() -> &'static Identity {
    static IDENTITY: OnceLock<Identity> = OnceLock::new();
    IDENTITY.get_or_init(load)
}

fn path() -> PathBuf {
    let folder = std::env::var_os(FOLDER_SETTING).map(PathBuf::from);
    // Elsewhere: beside the game's folder, where every game's folder lies.
    let folder = folder.unwrap_or_else(|| {
        let home = foundation::home();
        Path::new(&home).parent().unwrap_or(Path::new(&home)).to_path_buf()
    });
    folder.join(FILE)
}

/// The first parts of the bundle identifier, which name the app's maker.
fn maker() -> String {
    let identifier = foundation::bundle_identifier();
    identifier.split('.').take(2).collect::<Vec<_>>().join(".")
}

fn load() -> Identity {
    let path = path();
    let mut entries = match store::read(&path) {
        Some(Value::Dict(entries)) => entries,
        _ => Vec::new(),
    };
    let mut changed = false;
    let mut keep = |key: &str, new: &dyn Fn() -> String| {
        let known = entries.iter().find(|(name, _)| name == key);
        let kept = known.and_then(|(_, value)| store::word(Some(value)));
        if let Some(word) = kept.filter(|word| !word.is_empty()) {
            return word.to_string();
        }
        changed = true;
        let word = new();
        entries.retain(|(name, _)| name != key);
        entries.push((key.to_string(), Value::String(word.clone())));
        word
    };
    let game = keep("game", &|| format!("A:_{}", random_digits()));
    let old = keep("old", &|| {
        let bytes = extras::random_uuid_bytes();
        let number = bytes.iter().take(4).fold(0u64, |sum, &byte| sum << 8 | u64::from(byte));
        format!("G:{number}")
    });
    let team = keep(&format!("team {}", maker()), &|| format!("T:_{}", random_digits()));
    // Set by hand in the file, if at all.
    let name = entries
        .iter()
        .find(|(key, _)| key == "name")
        .and_then(|(_, value)| store::word(Some(value)))
        .filter(|name| !name.is_empty())
        .unwrap_or(USUAL_NAME)
        .to_string();
    if changed {
        if let Err(error) = store::replace(&path, &plist::to_binary(&Value::Dict(entries))) {
            crate::log!("Game Center: can't save the player: {error}");
        }
    }
    Identity { name, game, team, old }
}

fn random_digits() -> String {
    extras::random_uuid_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
