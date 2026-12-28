//! Where the file of a song in the phone's library is, from its `ipod-library://` address.
//!
//! Used by `services::extras` for `-[NSURL path]`, which is how players and readers open a file, and by
//! `media` to know such an address for a file. Uses `super` to ask `IosOwnMusic.kt`.
//!
//! Only a game whose player let it read the library is told a path, and only for a song on its list. An
//! address of this kind that names none must open nothing, so it never stands for the file its path names.
//!
//! Main parts, in order: telling the addresses apart, and finding a song's file.

/// The scheme of the address of a library song.
const SCHEME: &str = "ipod-library:";
/// What the address of a song starts with, before the file's ending.
const SONG_START: &str = "ipod-library://item/item.";

/// Whether `address` is of the library's kind, whether or not it names a song.
pub fn is_library_address(address: &str) -> bool {
    address
        .get(..SCHEME.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(SCHEME))
}

/// The number of the song an address names; `None` unless it is written as an item's `assetURL` is.
pub fn song_number(address: &str) -> Option<&str> {
    let (ending, query) = address.strip_prefix(SONG_START)?.split_once('?')?;
    let number = query.strip_prefix("id=")?;
    let is_ending = !ending.is_empty() && ending.bytes().all(|byte| byte.is_ascii_alphanumeric());
    let is_number = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    (is_ending && is_number).then_some(number)
}

/// The file of the song an address names; `None` for other addresses, and where it can't be read.
pub fn library_file(address: &str) -> Option<String> {
    let number = song_number(address)?;
    super::ask_now("music", "path", &[number]).filter(|path| !path.is_empty())
}
