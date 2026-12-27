//! The keychain's file, `Library/keychain.plist`, read and written so that only the app can.
//!
//! Used by `super::keychain`. Uses `super::{foundation, plist}` and `crate::apple_system::secret_bytes`.
//!
//! The file holds passwords and private keys, so it is made readable and writable by the app alone
//! (mode 0600), and an older one that is wider is tightened when it is opened. Its format is the plain
//! property list it always was. The secret bytes read into memory here are wiped when done with.
//!
//! Main parts, in order: the item types, `load`, `save`, then permissions and wiping.

use std::fs::{File, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::ops::{Deref, DerefMut};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

use super::{foundation, plist};
use crate::apple_system::secret_bytes::{wipe_vector, SecretBytes};

/// The mode of the keychain file: the app reads and writes it, nobody else does anything with it.
const PRIVATE_MODE: u32 = 0o600;
/// The permission bits of the group and of everybody.
const OTHERS_BITS: u32 = 0o077;
const IO_ERROR: i32 = -36;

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

/// Reads the stored keychain items.
///
/// A missing file is an empty keychain; an unreadable or damaged file answers `errSecIO`, so that it
/// is never written over.
pub(super) fn load() -> Result<Items, i32> {
    let path = keychain_path();
    let unreadable = |error: std::io::Error| {
        crate::log!("keychain: can't read {path}: {error}; leaving it untouched");
        IO_ERROR
    };
    let mut file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Items::default()),
        Err(error) => return Err(unreadable(error)),
    };
    let metadata = file.metadata().map_err(unreadable)?;
    tighten(&file, metadata.permissions().mode(), &path);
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

/// Writes all items: to a new private file first, which takes the old one's place once it is on disk.
pub(super) fn save(items: &[Item]) -> bool {
    let mut value = plist::Value::Array(items.iter().cloned().map(plist::Value::Dict).collect());
    let text = SecretBytes::from_vector(plist::to_xml(&value).into_bytes());
    wipe_value(&mut value);
    let path = keychain_path();
    write_private(&path, &text)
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
