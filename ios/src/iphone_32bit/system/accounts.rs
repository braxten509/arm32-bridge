//! Lookups of users and groups, and the texts of a language, for 32-bit iPhone games.
//!
//! Used by `super::register`. Uses `crate::apple_system::{extra, user_accounts}` for the answers, which are the same
//! at both widths; only Apple's 32-bit `passwd` and `group` are laid out here.
//!
//! Main parts, in order: the layouts, `register`, and writing an answer into the game's own buffer.

use arm32_bridge::engine::runtime::{mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::super::{cstring_permanent, function};
use crate::apple_system::extra::language_text;
use crate::apple_system::user_accounts::{find_group, find_user, Group, User, NO_PASSWORD, SHELL};

/// The same number on both systems.
const ERANGE: u32 = 34;
const WORD_BYTES: u32 = 4;
/// Apple's 32-bit `struct passwd`: ten words, with the last change and the end of the account as plain seconds.
const PASSWORD_WORDS: usize = 10;
/// Apple's 32-bit `struct group`: name, password, number, members.
const GROUP_WORDS: usize = 4;

/// The unused part of the game's buffer.
struct Room {
    next: u32,
    left: u32,
}

/// Registers the `_r` lookups (which answer in the game's buffer) and `nl_langinfo`.
pub(super) fn register() {
    // getpwuid_r(number, passwd *, buffer, length, passwd **result)
    function(
        "getpwuid_r",
        handler!(|_uc, args| {
            let (number, entry, buffer, length, result) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let found = find_user(|_, user| user == number);
            Ret::U32(answer(entry, result, found, |user| {
                user_words(&mut Room::new(buffer, length), user)
            }))
        })
        .unwrap(),
    );
    function(
        "getpwnam_r",
        handler!(|_uc, args| {
            let (wanted, entry, buffer, length, result) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let wanted = text_at(wanted);
            let found = find_user(|name, _| name == wanted);
            Ret::U32(answer(entry, result, found, |user| {
                user_words(&mut Room::new(buffer, length), user)
            }))
        })
        .unwrap(),
    );
    function(
        "getgrgid_r",
        handler!(|_uc, args| {
            let (number, entry, buffer, length, result) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let found = find_group(|_, group| group == number);
            Ret::U32(answer(entry, result, found, |group| {
                group_words(&mut Room::new(buffer, length), group)
            }))
        })
        .unwrap(),
    );
    function(
        "getgrnam_r",
        handler!(|_uc, args| {
            let (wanted, entry, buffer, length, result) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let wanted = text_at(wanted);
            let found = find_group(|name, _| name == wanted);
            Ret::U32(answer(entry, result, found, |group| {
                group_words(&mut Room::new(buffer, length), group)
            }))
        })
        .unwrap(),
    );
    function(
        "nl_langinfo",
        handler!(|_uc, args| Ret::U32(cstring_permanent(language_text(args.i32())))).unwrap(),
    );
}

fn text_at(address: u32) -> String {
    if address == 0 {
        String::new()
    } else {
        mem().string(address)
    }
}

/// Writes the answer. An unknown name is no error: the result is null. Too small a buffer is one.
fn answer<Found, const WORDS: usize>(
    entry: u32,
    result: u32,
    found: Option<Found>,
    words: impl FnOnce(&Found) -> Option<[u32; WORDS]>,
) -> u32 {
    mem().write_u32(result, 0);
    let Some(found) = found else {
        return 0;
    };
    let Some(words) = words(&found) else {
        return ERANGE;
    };
    for (place, word) in words.into_iter().enumerate() {
        mem().write_u32(entry + place as u32 * WORD_BYTES, word);
    }
    mem().write_u32(result, entry);
    0
}

fn user_words(room: &mut Room, user: &User) -> Option<[u32; PASSWORD_WORDS]> {
    Some([
        room.text(user.name)?,
        room.text(NO_PASSWORD)?,
        user.user,
        user.group,
        0,
        room.text("")?,
        room.text(user.full_name)?,
        room.text(&user.home)?,
        room.text(SHELL)?,
        0,
    ])
}

fn group_words(room: &mut Room, group: &Group) -> Option<[u32; GROUP_WORDS]> {
    let list = room.list(group.members.len() as u32 + 1)?;
    for (place, member) in group.members.iter().enumerate() {
        let member = room.text(member)?;
        mem().write_u32(list + place as u32 * WORD_BYTES, member);
    }
    mem().write_u32(list + group.members.len() as u32 * WORD_BYTES, 0);
    Some([room.text(group.name)?, room.text(NO_PASSWORD)?, group.group, list])
}

impl Room {
    fn new(buffer: u32, length: u32) -> Room {
        let left = if buffer == 0 { 0 } else { length };
        Room { next: buffer, left }
    }

    fn take(&mut self, bytes: u32) -> Option<u32> {
        self.left = self.left.checked_sub(bytes)?;
        let start = self.next;
        self.next += bytes;
        Some(start)
    }

    fn text(&mut self, text: &str) -> Option<u32> {
        let start = self.take(text.len() as u32 + 1)?;
        mem().write_bytes(start, text.as_bytes());
        mem().write_u8(start + text.len() as u32, 0);
        Some(start)
    }

    /// Room for `count` words, starting on a word's boundary.
    fn list(&mut self, count: u32) -> Option<u32> {
        self.take(self.next.wrapping_neg() % WORD_BYTES)?;
        self.take(count * WORD_BYTES)
    }
}
