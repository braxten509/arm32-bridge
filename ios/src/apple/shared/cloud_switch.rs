//! Whether this phone has its own iCloud for the app, and what the app is allowed to use of it.
//!
//! iCloud here lives on this phone only: nothing is sent anywhere. Without it everything answers as on
//! an iPhone where nobody is signed in.
//!
//! Used by `core_data` (the key-value store, iCloud Documents, `NSPersistentCloudKitContainer`) and by
//! `services::cloud_kit`. Uses the app's folders, its `Info.plist` and its program file.
//!
//! Main parts, in order: `on`, what the app may use, `entitlements`, and reading them from the app.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::OnceLock;

use crate::apple::core_data::foundation;
use crate::apple::core_data::plist::{self, Value};
use crate::loader;

/// The per-game file that turns iCloud off when it holds "off".
const GAME_SWITCH: &str = "Library/Preferences/gamebridge-icloud.txt";
/// The environment's word for iCloud on this phone.
const LOCAL: &str = "local";
const SERVICES_KEY: &str = "com.apple.developer.icloud-services";
const CONTAINERS_KEY: &str = "com.apple.developer.icloud-container-identifiers";
const DOCUMENT_CONTAINERS_KEY: &str = "com.apple.developer.ubiquity-container-identifiers";
const KEY_VALUE_KEY: &str = "com.apple.developer.ubiquity-kvstore-identifier";
/// Every real app's signature names the app; a signature without it was made by hand.
const APPLICATION_KEY: &str = "application-identifier";

/// `LC_CODE_SIGNATURE`, and the marks of a signature's parts.
const SIGNATURE_COMMAND: u32 = 0x1d;
const SIGNATURE_MARK: u32 = 0xfade_0cc0;
const ENTITLEMENTS_MARK: u32 = 0xfade_7171;
const MACH_64_MARK: u32 = 0xfeed_facf;
const MACH_32_MARK: u32 = 0xfeed_face;
const FAT_MARK: u32 = 0xcafe_babe;
const FAT_64_MARK: u32 = 0xcafe_babf;
const ARM_64_CHIP: u32 = 0x0100_000c;
/// Bounds on what is read, so a damaged program can't ask for gigabytes.
const MOST_BYTES: usize = 1 << 20;
const MOST_PARTS: u32 = 64;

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
    ENTITLEMENTS.get_or_init(|| read(loader::try_app_folder().and_then(|folder| list_of(Path::new(&folder)))))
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

/// The entitlements from the program's signature, or else from the profile inside the app.
fn list_of(app: &Path) -> Option<Value> {
    let information = plist::parse(&std::fs::read(app.join("Info.plist")).ok()?)?;
    let program = match information.get("CFBundleExecutable") {
        Some(Value::String(name)) => app.join(name),
        _ => app.join(app.file_stem()?),
    };
    File::open(program)
        .ok()
        .and_then(|mut file| signed_list(&mut file))
        .or_else(|| profile_list(&std::fs::read(app.join("embedded.mobileprovision")).ok()?))
}

fn bytes_at(file: &mut File, place: u64, length: usize) -> Option<Vec<u8>> {
    if length > MOST_BYTES {
        return None;
    }
    file.seek(SeekFrom::Start(place)).ok()?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn little(bytes: &[u8], place: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(place..place + 4)?.try_into().ok()?))
}

fn big(bytes: &[u8], place: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(place..place + 4)?.try_into().ok()?))
}

/// Where the 64-bit program (else the first one) starts in a file that holds several.
fn slice_start(file: &mut File) -> Option<u64> {
    let head = bytes_at(file, 0, 8)?;
    let mark = big(&head, 0)?;
    if mark != FAT_MARK && mark != FAT_64_MARK {
        return Some(0);
    }
    let size = if mark == FAT_64_MARK { 32 } else { 20 };
    let count = big(&head, 4)?.min(MOST_PARTS) as usize;
    let table = bytes_at(file, 8, count * size)?;
    let start_of = |entry: &[u8]| match mark {
        FAT_64_MARK => Some(u64::from(big(entry, 8)?) << 32 | u64::from(big(entry, 12)?)),
        _ => big(entry, 8).map(u64::from),
    };
    table
        .chunks_exact(size)
        .find(|entry| big(entry, 0) == Some(ARM_64_CHIP))
        .or_else(|| table.chunks_exact(size).next())
        .and_then(start_of)
}

fn signed_list(file: &mut File) -> Option<Value> {
    let start = slice_start(file)?;
    let header = bytes_at(file, start, 32)?;
    let header_size = match little(&header, 0)? {
        MACH_64_MARK => 32,
        MACH_32_MARK => 28,
        _ => return None,
    };
    let count = little(&header, 16)?;
    let commands = bytes_at(file, start + header_size, little(&header, 20)? as usize)?;
    let mut place = 0;
    for _ in 0..count {
        let size = little(&commands, place + 4)? as usize;
        if little(&commands, place)? == SIGNATURE_COMMAND {
            let signature = start + u64::from(little(&commands, place + 8)?);
            return part_list(file, signature);
        }
        if size == 0 {
            break;
        }
        place += size;
    }
    None
}

fn part_list(file: &mut File, signature: u64) -> Option<Value> {
    let head = bytes_at(file, signature, 12)?;
    if big(&head, 0)? != SIGNATURE_MARK {
        return None;
    }
    let count = big(&head, 8)?.min(MOST_PARTS) as usize;
    let index = bytes_at(file, signature + 12, count * 8)?;
    for entry in index.chunks_exact(8) {
        let place = signature + u64::from(big(entry, 4)?);
        let part = bytes_at(file, place, 8)?;
        if big(&part, 0)? == ENTITLEMENTS_MARK {
            let length = (big(&part, 4)? as usize).checked_sub(8)?;
            return plist::parse(&bytes_at(file, place + 8, length)?);
        }
    }
    None
}

/// A profile is a signed envelope with a list in plain text inside.
fn profile_list(bytes: &[u8]) -> Option<Value> {
    let find = |mark: &[u8]| bytes.windows(mark.len()).position(|window| window == mark);
    let (start, end) = (find(b"<?xml")?, find(b"</plist>")?);
    let list = plist::parse(bytes.get(start..end + b"</plist>".len())?)?;
    list.get("Entitlements").cloned()
}
