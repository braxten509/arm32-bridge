//! Translates Apple-side file paths and redirects virtual system and Unreal Engine 3 files.
//!
//! Used by `crate::apple_system::{io, extra, mach}`, `crate::apple_objects::reflect`,
//! `crate::apple::core_data`, and `crate::apple::graphics::opengl`. Most paths pass through
//! unchanged because games see real device folders directly; virtual iOS system version plists
//! and Unreal Engine 3 command lines and packed settings redirect to generated copies.
//!
//! Uses `crate::loader::{try_app_folder, try_loaded}` and
//! `crate::apple::core_data::{coalesced, foundation, system_version}`.
//!
//! Main parts, in order: compatibility alias, virtual/Unreal path constants and caches, text
//! encoding type, public path functions, virtual/Unreal replacement helpers, and unit tests.

use std::collections::HashMap;
use std::ffi::{CStr, CString};
use std::hash::{Hash, Hasher};
use std::sync::Mutex;

use crate::apple::core_data::{coalesced, foundation, system_version};
use crate::apple::services::zone_folder;
use crate::loader::{try_app_folder, try_loaded};

// Temporary aliases kept while `apple_system` callers migrate to `host_path_bytes`.
pub use host_path_bytes as host_path_c;
pub use host_read_path_bytes as host_read_path_c;

const SYSTEM_VERSION_PLIST: &str = "/System/Library/CoreServices/SystemVersion.plist";
const PRODUCT_VERSION_PLIST: &str = "/System/Library/CoreServices/ProductVersion.plist";
const COMMAND_LINE: &str = "/CookedIPhone/UE3CommandLine.txt";
const OUR_COMMANDS: &str = "GameBridgeCommands.txt";
const MIN_SCREEN_REFRESH_HZ: f32 = 30.0;
const MAX_SCREEN_REFRESH_HZ: f32 = 1000.0;
const FRAME_RATE_HEADROOM_HZ: u32 = 2;

/// The command file the game's own command line names (its -exec=, with
/// `\\` turned into `/`); empty when it names none. Set when the game
/// reads its command line.
static GAME_COMMANDS: Mutex<Option<String>> = Mutex::new(None);

/// Copies made so far: the path the game asked for -> the copy's path, or
/// None to let it see the real file. Made once (the contents don't change
/// during a run), under the lock, so threads asking together get the same
/// finished file.
static COPIES: Mutex<Option<HashMap<String, Option<CString>>>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Encoding {
    Bytes,
    Utf16Le,
    Utf16Be,
}

/// Returns the host C path for an Apple path, applying virtual and Unreal copy redirections.
pub unsafe fn host_path_bytes(path: *const libc::c_char) -> CString {
    if path.is_null() {
        return CString::default();
    }
    let original = CStr::from_ptr(path);
    if let Some(replacement) = original.to_str().ok().and_then(redirected_path) {
        return replacement;
    }
    original.to_owned()
}

/// Returns the host C path for a read-only Apple lookup, also redirecting Android's `zoneinfo` cache.
pub unsafe fn host_read_path_bytes(path: *const libc::c_char) -> CString {
    if path.is_null() {
        return CString::default();
    }
    let original = CStr::from_ptr(path);
    if let Some(replacement) = original
        .to_str()
        .ok()
        .and_then(|text| zone_folder::redirected_path(text).or_else(|| redirected_path(text)))
    {
        return replacement;
    }
    original.to_owned()
}

/// Returns the host C path for a 32-bit read-only lookup, redirecting only Android's `zoneinfo` cache.
pub unsafe fn host_zone_read_path_bytes(path: *const libc::c_char) -> CString {
    if path.is_null() {
        return CString::default();
    }
    let original = CStr::from_ptr(path);
    if let Some(replacement) = redirected_zone_path(original) {
        return replacement;
    }
    original.to_owned()
}

/// Returns the redirected Android `zoneinfo` host C path for a read-only lookup, or `None` if unchanged.
pub fn redirected_zone_path(path: &CStr) -> Option<CString> {
    zone_folder::redirected_path(path.to_str().ok()?)
}

/// Returns true when an `fopen` mode string requests writing or appending.
pub unsafe fn mode_writes(mode: *const libc::c_char) -> bool {
    !mode.is_null()
        && CStr::from_ptr(mode)
            .to_bytes()
            .iter()
            .any(|&byte| matches!(byte, b'w' | b'a' | b'+'))
}

/// Returns the host path string for an Apple read path, applying virtual and Unreal copy redirections.
pub fn host_path_string(path: &str) -> String {
    zone_folder::redirected_path(path)
        .or_else(|| redirected_path(path))
        .and_then(|replacement| replacement.into_string().ok())
        .unwrap_or_else(|| path.to_string())
}

/// Returns the loaded Apple binary's executable path, or an empty string if none is loaded.
pub fn apple_executable_path() -> String {
    try_loaded().map(|loaded| loaded.path.clone()).unwrap_or_default()
}

fn redirected_path(path: &str) -> Option<CString> {
    system_version_replacement(path)
        .or_else(|| unreal_replacement(path))
        .or_else(|| settings_replacement(path))
}

fn system_version_replacement(path: &str) -> Option<CString> {
    if path != SYSTEM_VERSION_PLIST && path != PRODUCT_VERSION_PLIST {
        return None;
    }
    let mut copies = COPIES.lock().unwrap();
    let copies = copies.get_or_insert_with(HashMap::new);
    if let Some(made) = copies.get(path) {
        return made.clone();
    }
    let made = write_copy(path, &system_version::plist_xml_bytes());
    copies.insert(path.to_string(), made.clone());
    made
}

// ----- Unreal Engine 3 frame limit -----
//
// UE3 games read their command line from CookedIPhone/UE3CommandLine.txt and
// run the console commands in the file its -exec= names. Their frame limit
// (Engine MaxSmoothedFrameRate, often 30 or 60) is set there or in their
// settings, so they never draw faster than the iPhones of their day showed.
// Here the game reads copies of those two files with one line added that
// sets the limit to the phone screen's top rate (IOS_SCREEN_HZ). The game's
// own files stay as they are.
//
// A game's settings in the app may add one more command (IOS_UNREAL_COMMAND),
// so a fix for one game needs nothing about that game here.

fn screen_refresh_rate() -> Option<u32> {
    let rate = std::env::var("IOS_SCREEN_HZ").ok()?.trim().parse::<f32>().ok()?;
    (MIN_SCREEN_REFRESH_HZ..=MAX_SCREEN_REFRESH_HZ)
        .contains(&rate)
        .then(|| rate.round() as u32)
}

/// The console commands we add to the game's own, empty when there are none.
fn added_commands() -> Vec<String> {
    let frame_limit = screen_refresh_rate().map(|refresh_rate| {
        format!(
            "Set Engine MaxSmoothedFrameRate {}",
            refresh_rate.saturating_add(FRAME_RATE_HEADROOM_HZ)
        )
    });
    let from_settings = std::env::var("IOS_UNREAL_COMMAND")
        .ok()
        .map(|command| command.trim().to_string())
        .filter(|command| !command.is_empty());
    frame_limit.into_iter().chain(from_settings).collect()
}

fn unreal_replacement(path: &str) -> Option<CString> {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    if !path.ends_with(COMMAND_LINE) && name != OUR_COMMANDS {
        return None;
    }
    let commands = added_commands();
    if commands.is_empty() {
        return None;
    }
    if name == OUR_COMMANDS && GAME_COMMANDS.lock().unwrap().is_none() {
        // Asked for before the command line was read: not ours yet.
        return None;
    }
    let mut copies = COPIES.lock().unwrap();
    let copies = copies.get_or_insert_with(HashMap::new);
    if let Some(made) = copies.get(path) {
        return made.clone();
    }
    let made = if name == OUR_COMMANDS {
        commands_copy(path, &commands)
    } else {
        command_line_copy(path)
    };
    copies.insert(path.to_string(), made.clone());
    made
}

// ----- Unreal Engine 3 texture detail -----
//
// The game's packed settings (CookedIPhone/Coalesced_*.bin) choose per
// iPhone model how many top picture levels each texture group drops; the
// model we say we are drops some. The game reads a copy with every texture
// group at full size (fw/coalesced.rs). Encrypted settings stay as they are.

fn settings_replacement(path: &str) -> Option<CString> {
    let (folder, name) = path.rsplit_once('/')?;
    if !folder.ends_with("/CookedIPhone") || !name.starts_with("Coalesced") || !name.ends_with(".bin") {
        return None;
    }
    // Test switch: IOS_FULL_SIZE_TEXTURES=0 lets the game read its own settings.
    if std::env::var("IOS_FULL_SIZE_TEXTURES").is_ok_and(|value| value == "0") {
        return None;
    }
    let mut copies = COPIES.lock().unwrap();
    let copies = copies.get_or_insert_with(HashMap::new);
    if let Some(made) = copies.get(path) {
        return made.clone();
    }
    let made = std::fs::read(path).ok().and_then(|bytes| {
        let (changed, entries) = coalesced::full_size_textures(&bytes)?;
        crate::log!("Unreal texture detail: {entries} texture group settings in {name} set to full size");
        write_copy(path, &changed)
    });
    if made.is_none() {
        crate::log!("Unreal texture detail: {name} left as it is (encrypted, or nothing to change)");
    }
    copies.insert(path.to_string(), made.clone());
    made
}

/// The game's command line with its -exec= pointing at our command file.
/// Only when the game has one: a path it merely tries stays missing.
fn command_line_copy(path: &str) -> Option<CString> {
    let original = std::fs::read(path).ok()?;
    let (encoding, text) = decode(&original);
    let (first, rest) = match text.split_once('\n') {
        Some((first, rest)) => (first, Some(rest)),
        None => (text.as_str(), None),
    };
    let ending = if first.ends_with('\r') { "\r\n" } else { "\n" };
    let (first, game_commands) = with_our_commands(first);
    let line = match rest {
        Some(rest) => format!("{first}{ending}{rest}"),
        None => first,
    };
    let game_commands = game_commands.map(|name| name.replace('\\', "/")).unwrap_or_default();
    crate::log!("Unreal commands: ours are added to the game's own ({game_commands:?})");
    *GAME_COMMANDS.lock().unwrap() = Some(game_commands);
    write_copy(path, &encode(encoding, &line))
}

/// The game's command file with our commands added. The game may look
/// in more than one folder; only where its own file is (or anywhere, when
/// it has none) does it find the copy, so the others stay missing as before.
fn commands_copy(path: &str, commands: &[String]) -> Option<CString> {
    let game_commands = GAME_COMMANDS.lock().unwrap().clone()?;
    let folder = path.rsplit_once('/').map_or(".", |(folder, _)| folder);
    let original = if game_commands.is_empty() {
        Vec::new()
    } else {
        let own = if game_commands.starts_with('/') {
            game_commands.clone()
        } else {
            format!("{folder}/{game_commands}")
        };
        match std::fs::read(&own) {
            Ok(original) => original,
            Err(error) => {
                crate::log!("Unreal commands: the game's commands {own} can't be read ({error}); left alone there");
                return None;
            }
        }
    };
    crate::log!("Unreal commands: the game reads its commands from {folder} with {commands:?} added");
    write_copy(path, &append_line(original, &commands.join("\r\n")))
}

/// Text as UE3 reads it: UTF-16 when it starts with a byte order mark,
/// else plain 8-bit text.
fn decode(bytes: &[u8]) -> (Encoding, String) {
    let units = |big: bool| -> Vec<u16> {
        bytes[2..]
            .chunks_exact(2)
            .map(|pair| {
                if big {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                }
            })
            .collect()
    };
    match bytes {
        [0xff, 0xfe, ..] => (Encoding::Utf16Le, String::from_utf16_lossy(&units(false))),
        [0xfe, 0xff, ..] => (Encoding::Utf16Be, String::from_utf16_lossy(&units(true))),
        _ => (Encoding::Bytes, String::from_utf8_lossy(bytes).into_owned()),
    }
}

fn encode(encoding: Encoding, text: &str) -> Vec<u8> {
    match encoding {
        Encoding::Bytes => text.as_bytes().to_vec(),
        Encoding::Utf16Le => [0xff, 0xfe]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
        Encoding::Utf16Be => [0xfe, 0xff]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
    }
}

/// The command line with its -exec= pointing at our command file, and the
/// file it named before (None when it had no -exec=).
fn with_our_commands(line: &str) -> (String, Option<String>) {
    let line = line.trim_end_matches(['\r', '\n', '\0']);
    let ours = format!("-exec=\"{OUR_COMMANDS}\"");
    let Some(start) = line.to_ascii_lowercase().find("-exec=") else {
        let separator = if line.trim().is_empty() { "" } else { " " };
        return (format!("{line}{separator}{ours}"), None);
    };
    let value = &line[start + "-exec=".len()..];
    let (name, length) = match value.strip_prefix('"') {
        Some(quoted) => {
            let end = quoted.find('"').unwrap_or(quoted.len());
            (&quoted[..end], (end + 2).min(value.len()))
        }
        None => {
            let end = value.find(char::is_whitespace).unwrap_or(value.len());
            (&value[..end], end)
        }
    };
    let end = start + "-exec=".len() + length;
    (
        format!("{}{ours}{}", &line[..start], &line[end..]),
        Some(name.to_string()),
    )
}

/// Adds a line at the end, in the file's own text encoding.
fn append_line(text: Vec<u8>, line: &str) -> Vec<u8> {
    let (encoding, text) = decode(&text);
    let text = text.trim_end_matches('\0');
    encode(encoding, &format!("{text}\r\n{line}\r\n"))
}

/// Writes a copy in the game's tmp folder and returns its path (one file
/// per path the game asked for, named after it).
fn write_copy(asked: &str, contents: &[u8]) -> Option<CString> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    asked.hash(&mut hasher);
    let name = asked.rsplit_once('/').map_or(asked, |(_, name)| name);
    let folder = if std::env::var("IOS_HOME").is_ok() || try_app_folder().is_some() {
        format!("{}/tmp/gamebridge", foundation::home())
    } else {
        std::env::temp_dir()
            .join("gamebridge-system-files")
            .to_string_lossy()
            .into_owned()
    };
    std::fs::create_dir_all(&folder).ok()?;
    let path = format!("{folder}/{:016x}-{name}", hasher.finish());
    // Same copy as last run: kept as it is.
    if std::fs::read(&path).is_ok_and(|old| old == contents) {
        return CString::new(path).ok();
    }
    let partial = format!("{path}.partial");
    std::fs::write(&partial, contents).ok()?;
    std::fs::rename(&partial, &path).ok()?;
    CString::new(path).ok()
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    #[own_test]
    fn command_line_points_at_our_commands() {
        assert_eq!(
            with_our_commands("-exec=\"Commands.txt\""),
            (
                "-exec=\"GameBridgeCommands.txt\"".to_string(),
                Some("Commands.txt".to_string())
            )
        );
        assert_eq!(
            with_our_commands("-nosound -EXEC=Startup.txt -log\r\n"),
            (
                "-nosound -exec=\"GameBridgeCommands.txt\" -log".to_string(),
                Some("Startup.txt".to_string())
            )
        );
        assert_eq!(
            with_our_commands(""),
            ("-exec=\"GameBridgeCommands.txt\"".to_string(), None)
        );
        assert_eq!(
            with_our_commands("-nosound"),
            ("-nosound -exec=\"GameBridgeCommands.txt\"".to_string(), None)
        );
    }

    #[own_test]
    fn line_added_in_the_file_encoding() {
        assert_eq!(append_line(b"Stat FPS".to_vec(), "X"), b"Stat FPS\r\nX\r\n".to_vec());
        assert_eq!(
            append_line(encode(Encoding::Utf16Le, "A"), "X"),
            encode(Encoding::Utf16Le, "A\r\nX\r\n")
        );
        assert_eq!(
            append_line(encode(Encoding::Utf16Be, "A\0"), "X"),
            encode(Encoding::Utf16Be, "A\r\nX\r\n")
        );
        assert_eq!(
            decode(&encode(Encoding::Utf16Be, "-exec=x")),
            (Encoding::Utf16Be, "-exec=x".to_string())
        );
    }
}
