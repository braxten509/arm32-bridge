//! The keychain's file, `Library/keychain.plist`, read and written so that only the app can.
//!
//! Used by `super::keychain`, `super::keychain_changes` and `super::keychain_sealed`. Uses `super::{foundation, plist}`, `crate::apple_system::secret_bytes`,
//! `entitlements` and `shared_folder`.
//!
//! Items of a keychain group the app is entitled to share are kept in that group's file, which the maker's other
//! apps with the group read too; all other items stay in the app's own file.
//!
//! The file holds passwords and private keys, so it is made readable and writable by the app alone
//! (mode 0600), and an older one that is wider is tightened when it is opened. Its format is the plain
//! property list it always was. The secret bytes read into memory here are wiped when done with.
//!
//! Main parts, in order: the item types, the groups, `load`, `save`, then permissions and wiping.

use std::fs::{File, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::{foundation, plist, string};
use crate::apple::shared::{entitlements, shared_folder};
use crate::apple_objects::runtime::Id;
use crate::apple_system::secret_bytes::{wipe_vector, SecretBytes};

/// The mode of the keychain file: the app reads and writes it, nobody else does anything with it.
const PRIVATE_MODE: u32 = 0o600;
/// The permission bits of the group and of everybody.
const OTHERS_BITS: u32 = 0o077;
const IO_ERROR: i32 = -36;
/// `errSecNotAvailable`: the group's keychain is busy in another process.
const BUSY: i32 = -25291;
/// The attribute that names an item's access group.
const GROUP_KEY: &str = "agrp";

pub(super) type Item = Vec<(String, plist::Value)>;

/// Keychain items, whose secret bytes are wiped when they are dropped.
#[derive(Default)]
pub(super) struct Items(pub Vec<Item>);

impl Deref for Items {
    type Target = Vec<Item>;

    fn deref(&self) -> &Vec<Item> {
        &self.0
    }
}

impl DerefMut for Items {
    fn deref_mut(&mut self) -> &mut Vec<Item> {
        &mut self.0
    }
}

impl Drop for Items {
    fn drop(&mut self) {
        for (_, value) in self.0.iter_mut().flatten() {
            wipe_value(value);
        }
    }
}

/// The groups whose items the maker's other apps may have; none for an app without a team.
fn shared_groups() -> Vec<String> {
    if entitlements::team().is_none() {
        return Vec::new();
    }
    let mut groups = entitlements::keychain_groups();
    groups.extend(entitlements::app_groups());
    groups.sort();
    groups.dedup();
    groups
}

/// The group of an item that names none, when the app shares one.
fn default_group() -> Option<String> {
    entitlements::team()?;
    entitlements::keychain_groups().into_iter().next()
}

/// Puts an item that names no group into the app's usual one.
pub(super) fn put_in_default_group(item: &mut Item) {
    if group_of(item).is_none() {
        if let Some(group) = default_group() {
            item.push((GROUP_KEY.into(), plist::Value::String(group)));
        }
    }
}

/// Whether the app may put an item in `group`. One whose signature names no team may use any.
fn may_use(group: &str) -> bool {
    // Every app may name the token group (`kSecAttrAccessGroupToken`).
    group == "com.apple.token"
        || entitlements::team().is_none()
        || shared_groups().iter().any(|known| known == group)
        || entitlements::application_identifier().is_some_and(|own| own == group)
}

/// Whether a call names a group that is not the app's to use.
pub(super) fn foreign(pairs: &[(String, Id)]) -> bool {
    pairs
        .iter()
        .any(|(key, value)| key == GROUP_KEY && string::is_string(*value) && !may_use(&string::get(*value)))
}

fn group_file(group: &str) -> PathBuf {
    shared_folder::kept_path("keychain", &format!("{group}.plist"))
}

/// Keeps other processes from changing a shared group between a `load` and its `save`; an app with no group
/// needs nothing held. Busy, the call fails and nothing is written.
pub(super) fn hold() -> Result<Option<shared_folder::Held>, i32> {
    if shared_groups().is_empty() {
        return Ok(None);
    }
    let file = shared_folder::root().join(shared_folder::scope()).join("keychain");
    shared_folder::lock(&file).map(Some).ok_or(BUSY)
}

fn group_of(item: &Item) -> Option<&str> {
    item.iter().find_map(|(key, value)| match value {
        plist::Value::String(group) if key == GROUP_KEY => Some(group.as_str()),
        _ => None,
    })
}

/// Reads the stored keychain items: the app's own, and those of the groups it shares.
///
/// A missing file is an empty keychain; an unreadable or damaged file answers `errSecIO`, so that it
/// is never written over.
pub(super) fn load() -> Result<Items, i32> {
    let mut items = read(&keychain_path())?;
    // Items saved before the app's groups were known are in its usual group.
    items.iter_mut().for_each(put_in_default_group);
    for group in shared_groups() {
        let mut shared = read(&group_file(&group).to_string_lossy())?;
        items.append(&mut shared.0);
    }
    Ok(items)
}

fn read(path: &str) -> Result<Items, i32> {
    let unreadable = |error: std::io::Error| {
        crate::log!("keychain: can't read {path}: {error}; leaving it untouched");
        IO_ERROR
    };
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Items::default()),
        Err(error) => return Err(unreadable(error)),
    };
    let metadata = file.metadata().map_err(unreadable)?;
    tighten(&file, metadata.permissions().mode(), path);
    // The whole size at once, so that reading leaves no copy behind by growing.
    let mut bytes = SecretBytes::zeroed(usize::try_from(metadata.len()).map_err(|_| IO_ERROR)?);
    file.read_exact(&mut bytes).map_err(unreadable)?;
    match plist::parse(&bytes) {
        Some(plist::Value::Array(values)) => Ok(Items(
            values
                .into_iter()
                .filter_map(|value| match value {
                    plist::Value::Dict(entries) => Some(entries),
                    _ => None,
                })
                .collect(),
        )),
        _ => {
            crate::log!("keychain: {path} is damaged; leaving it untouched");
            Err(IO_ERROR)
        }
    }
}

/// Writes all items, each into the file of its group, or the app's own.
pub(super) fn save(items: &[Item]) -> bool {
    let shared = shared_groups();
    let mut saved = true;
    for group in &shared {
        let file = group_file(group);
        let members: Vec<Item> = items
            .iter()
            .filter(|item| group_of(item) == Some(group.as_str()))
            .cloned()
            .collect();
        if !members.is_empty() || file.exists() {
            saved &= write(&file.to_string_lossy(), members);
        }
    }
    let own: Vec<Item> = items
        .iter()
        .filter(|item| !group_of(item).is_some_and(|group| shared.iter().any(|known| known == group)))
        .cloned()
        .collect();
    saved && write(&keychain_path(), own)
}

/// Writes items to a new private file first, which takes the old one's place once it is on disk.
fn write(path: &str, items: Vec<Item>) -> bool {
    let mut value = plist::Value::Array(items.into_iter().map(plist::Value::Dict).collect());
    let text = SecretBytes::from_vector(plist::to_xml(&value).into_bytes());
    wipe_value(&mut value);
    if let Some(folder) = Path::new(path).parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    write_private(path, &text)
        .inspect_err(|error| crate::log!("keychain: can't write {path}: {error}"))
        .is_ok()
}

/// Wipes the data in a property list, which in a keychain item is its secret.
pub(super) fn wipe_value(value: &mut plist::Value) {
    match value {
        plist::Value::Data(bytes) => wipe_vector(bytes),
        plist::Value::Array(values) => values.iter_mut().for_each(wipe_value),
        plist::Value::Dict(entries) => entries.iter_mut().for_each(|(_, value)| wipe_value(value)),
        _ => {}
    }
}

fn keychain_path() -> String {
    format!("{}/Library/keychain.plist", foundation::home())
}

fn write_private(path: &str, text: &[u8]) -> std::io::Result<()> {
    let temporary = format!("{path}.part");
    // One left over from a crash may be open to others, and writing into it would keep its mode.
    match std::fs::remove_file(&temporary) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_MODE)
        .open(&temporary)?;
    file.write_all(text)?;
    file.sync_all()?;
    std::fs::rename(&temporary, path)?;
    // The new name is on disk once its folder is; not every file system allows asking for that.
    if let Some(folder) = Path::new(path).parent() {
        if let Err(error) = File::open(folder).and_then(|folder| folder.sync_all()) {
            crate::log!("keychain: can't sync {}: {error}", folder.display());
        }
    }
    Ok(())
}

/// Takes away what others may do with an older keychain file. Its contents stay as they are.
fn tighten(file: &File, mode: u32, path: &str) {
    if mode & OTHERS_BITS != 0 {
        if let Err(error) = file.set_permissions(Permissions::from_mode(mode & PRIVATE_MODE)) {
            crate::log!("keychain: can't make {path} private: {error}");
        }
    }
}
