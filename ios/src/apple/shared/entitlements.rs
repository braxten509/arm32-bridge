//! What an app's signature says it may do: its entitlements, read from the program or the profile inside the app.
//!
//! Used by `cloud_switch` (iCloud), `shared_folder` (app groups), the keychain and app extensions. Uses
//! `core_data::plist` and the app's folder.
//!
//! The list is what the app claims. Whether Apple's signature proves the maker's team is checked by the phone app
//! (`IosSignature.kt`), which names the proven team in a setting taken before any program code runs.
//!
//! Main parts, in order: the signature's marks, this app's list and what it says (team, app and keychain groups),
//! the proven team, then reading a list from a program file.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::OnceLock;

use crate::apple::core_data::plist::{self, Value};
use crate::loader;

/// `LC_CODE_SIGNATURE`, and the marks of a signature's parts.
const SIGNATURE_COMMAND: u32 = 0x1d;
const SIGNATURE_MARK: u32 = 0xfade_0cc0;
const ENTITLEMENTS_MARK: u32 = 0xfade_7171;
/// Where the list stands among the signature's parts.
const ENTITLEMENTS_SLOT: u32 = 5;
/// The setting that names the maker's team Apple's signature proves; the phone app sets it.
const PROVEN_SETTING: &str = "IOS_PROVEN_TEAM";
static PROVEN: OnceLock<Option<String>> = OnceLock::new();
const MACH_64_MARK: u32 = 0xfeed_facf;
const MACH_32_MARK: u32 = 0xfeed_face;
const FAT_MARK: u32 = 0xcafe_babe;
const FAT_64_MARK: u32 = 0xcafe_babf;
const ARM_64_CHIP: u32 = 0x0100_000c;
/// Bounds on what is read, so a damaged program can't ask for gigabytes.
const MOST_BYTES: usize = 1 << 20;
const MOST_PARTS: u32 = 64;
const TEAM_KEY: &str = "com.apple.developer.team-identifier";
/// Every real app's signature names the app, its team first.
pub const APPLICATION_KEY: &str = "application-identifier";
const APP_GROUPS_KEY: &str = "com.apple.security.application-groups";
const KEYCHAIN_GROUPS_KEY: &str = "keychain-access-groups";
/// A team identifier is this many letters and digits.
const TEAM_LENGTH: usize = 10;

/// This app's list, read once; `None` when its signature can't be read.
pub fn own() -> Option<&'static Value> {
    static OWN: OnceLock<Option<Value>> = OnceLock::new();
    OWN.get_or_init(|| loader::try_app_folder().and_then(|folder| list_of(Path::new(&folder))))
        .as_ref()
}

fn text(key: &str) -> Option<&'static str> {
    match own()?.get(key)? {
        Value::String(text) => Some(text.as_str()),
        _ => None,
    }
}

/// The names listed under `key`, without patterns.
pub fn names(key: &str) -> Vec<String> {
    let listed: Vec<&Value> = match own().and_then(|list| list.get(key)) {
        Some(Value::Array(many)) => many.iter().collect(),
        Some(one) => vec![one],
        None => Vec::new(),
    };
    listed
        .into_iter()
        .filter_map(|item| match item {
            Value::String(name) if !name.is_empty() && !name.contains('*') => Some(name.clone()),
            _ => None,
        })
        .collect()
}

fn is_team(team: &str) -> bool {
    team.len() == TEAM_LENGTH && team.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Takes the phone app's proof out of the environment. Called before any program code runs, which could set it.
pub fn take_proof() {
    let proven = std::env::var(PROVEN_SETTING).ok().filter(|team| is_team(team));
    std::env::remove_var(PROVEN_SETTING);
    // A second call finds the first one's answer kept.
    let _ = PROVEN.set(proven);
}

/// The maker's team that Apple's signature proves. Only apps of one proven team share with each other.
pub fn proven_team() -> Option<&'static str> {
    PROVEN.get()?.as_deref()
}

/// The maker's team as the app's own list names it: what the app may do by itself follows from it.
pub fn team() -> Option<String> {
    let from_application = || text(APPLICATION_KEY)?.split_once('.').map(|(team, _)| team);
    text(TEAM_KEY)
        .or_else(from_application)
        .filter(|team| is_team(team))
        .map(str::to_string)
}

/// The app's own identifier with its team, which is its private keychain group.
pub fn application_identifier() -> Option<String> {
    text(APPLICATION_KEY).map(str::to_string)
}

pub fn app_groups() -> Vec<String> {
    names(APP_GROUPS_KEY)
}

pub fn keychain_groups() -> Vec<String> {
    names(KEYCHAIN_GROUPS_KEY)
}

/// The entitlements from the program's signature, or else from the profile inside the app.
pub fn list_of(app: &Path) -> Option<Value> {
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
        // The part the signature's code directory records, as the phone app checks it.
        if big(entry, 0)? == ENTITLEMENTS_SLOT && big(&part, 0)? == ENTITLEMENTS_MARK {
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
