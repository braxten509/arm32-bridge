//! The users and groups of an iPhone: who the game runs as, and the account lookups.
//!
//! Used by `super::register` and `super::io` (the owner of a file in `stat`). Uses
//! `crate::apple::core_data::foundation` (the home folder), `crate::loader::symbols`, host `libc`.
//!
//! The game runs as `mobile` (501), as every iPhone app does. Only `mobile` and `root` and their
//! groups are known; other names and numbers are answered "no such entry".
//!
//! Main parts, in order: the accounts, Apple's `passwd` and `group` layouts, owner mapping,
//! `register`, the lookup entry points, those that answer in the thread's own room, and packing
//! answers into a buffer.

use std::cell::RefCell;
use std::ffi::CStr;
use std::mem::MaybeUninit;

use crate::apple::core_data::foundation;
use crate::loader::symbols::Registry;

pub(super) const MOBILE_ID: u32 = 501;
const ROOT_ID: u32 = 0;

/// Each user: name, user and group number, full name. The home folder of `mobile` is the app's.
const USERS: [(&str, u32, u32, &str); 2] = [
    ("root", ROOT_ID, ROOT_ID, "System Administrator"),
    ("mobile", MOBILE_ID, MOBILE_ID, "Mobile User"),
];
/// Each group: name, number, the members listed for it.
const GROUPS: [(&str, u32, &[&str]); 2] = [("wheel", ROOT_ID, &["root"]), ("mobile", MOBILE_ID, &[])];

const ROOT_HOME: &str = "/var/root";
pub const SHELL: &str = "/bin/sh";
pub const NO_PASSWORD: &str = "*";
/// Room for the texts of an answer: a home folder's path is the longest.
const ANSWER_BYTES: usize = libc::PATH_MAX as usize + 256;

/// Apple's `struct passwd`.
#[repr(C)]
struct ApplePassword {
    name: *mut libc::c_char,
    password: *mut libc::c_char,
    user: u32,
    group: u32,
    change_time: i64,
    class: *mut libc::c_char,
    full_name: *mut libc::c_char,
    home: *mut libc::c_char,
    shell: *mut libc::c_char,
    expire_time: i64,
}

/// Apple's `struct group`.
#[repr(C)]
struct AppleGroup {
    name: *mut libc::c_char,
    password: *mut libc::c_char,
    group: u32,
    members: *mut *mut libc::c_char,
}

/// The last answer of `getpwuid` and the like, kept for the thread that asked.
struct Answer<Entry> {
    entry: MaybeUninit<Entry>,
    texts: [u8; ANSWER_BYTES],
}

thread_local! {
    static USER_ANSWER: RefCell<Box<Answer<ApplePassword>>> = Answer::empty();
    static GROUP_ANSWER: RefCell<Box<Answer<AppleGroup>>> = Answer::empty();
}

/// The unused part of the caller's buffer.
struct Room {
    next: *mut u8,
    left: usize,
}

/// A user as the lookups answer, in no particular layout.
pub struct User {
    pub name: &'static str,
    pub user: u32,
    pub group: u32,
    pub full_name: &'static str,
    pub home: String,
}

pub struct Group {
    pub name: &'static str,
    pub group: u32,
    pub members: &'static [&'static str],
}

pub fn find_user(wanted: impl Fn(&str, u32) -> bool) -> Option<User> {
    let &(name, user, group, full_name) = USERS.iter().find(|row| wanted(row.0, row.1))?;
    let home = if user == ROOT_ID {
        ROOT_HOME.to_string()
    } else {
        foundation::home()
    };
    Some(User {
        name,
        user,
        group,
        full_name,
        home,
    })
}

pub fn find_group(wanted: impl Fn(&str, u32) -> bool) -> Option<Group> {
    let &(name, group, members) = GROUPS.iter().find(|row| wanted(row.0, row.1))?;
    Some(Group { name, group, members })
}

/// The iPhone's number for the owner of a host file: the app's own files belong to `mobile`.
pub fn apple_user_id(host: u32) -> u32 {
    if host == unsafe { libc::getuid() } {
        MOBILE_ID
    } else {
        host
    }
}

pub fn apple_group_id(host: u32) -> u32 {
    if host == unsafe { libc::getgid() } {
        MOBILE_ID
    } else {
        host
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("getuid", ios_getuid as usize);
    registry.function("geteuid", ios_getuid as usize);
    // The group `mobile` has the same number as the user.
    registry.function("getgid", ios_getuid as usize);
    registry.function("getegid", ios_getuid as usize);
    registry.function("getpwuid_r", ios_password_by_user as usize);
    registry.function("getpwnam_r", ios_password_by_name as usize);
    registry.function("getgrgid_r", ios_group_by_number as usize);
    registry.function("getgrnam_r", ios_group_by_name as usize);
    registry.function("getpwuid", ios_own_password_by_user as usize);
    registry.function("getpwnam", ios_own_password_by_name as usize);
    registry.function("getgrgid", ios_own_group_by_number as usize);
    registry.function("getgrnam", ios_own_group_by_name as usize);
}

extern "C" fn ios_getuid() -> u32 {
    MOBILE_ID
}

unsafe extern "C" fn ios_password_by_user(
    user: u32,
    entry: *mut ApplePassword,
    buffer: *mut u8,
    length: usize,
    result: *mut *mut ApplePassword,
) -> i32 {
    let found = find_user(|_, number| number == user);
    answer_user(found, entry, Room::new(buffer, length), result)
}

unsafe extern "C" fn ios_password_by_name(
    name: *const libc::c_char,
    entry: *mut ApplePassword,
    buffer: *mut u8,
    length: usize,
    result: *mut *mut ApplePassword,
) -> i32 {
    let found = text_of(name).and_then(|wanted| find_user(|name, _| name.as_bytes() == wanted));
    answer_user(found, entry, Room::new(buffer, length), result)
}

unsafe extern "C" fn ios_group_by_number(
    group: u32,
    entry: *mut AppleGroup,
    buffer: *mut u8,
    length: usize,
    result: *mut *mut AppleGroup,
) -> i32 {
    let found = find_group(|_, number| number == group);
    answer_group(found, entry, Room::new(buffer, length), result)
}

unsafe extern "C" fn ios_group_by_name(
    name: *const libc::c_char,
    entry: *mut AppleGroup,
    buffer: *mut u8,
    length: usize,
    result: *mut *mut AppleGroup,
) -> i32 {
    let found = text_of(name).and_then(|wanted| find_group(|name, _| name.as_bytes() == wanted));
    answer_group(found, entry, Room::new(buffer, length), result)
}

extern "C" fn ios_own_password_by_user(user: u32) -> *mut ApplePassword {
    own_answer(&USER_ANSWER, |entry, texts, length, result| unsafe {
        ios_password_by_user(user, entry, texts, length, result)
    })
}

extern "C" fn ios_own_password_by_name(name: *const libc::c_char) -> *mut ApplePassword {
    own_answer(&USER_ANSWER, |entry, texts, length, result| unsafe {
        ios_password_by_name(name, entry, texts, length, result)
    })
}

extern "C" fn ios_own_group_by_number(group: u32) -> *mut AppleGroup {
    own_answer(&GROUP_ANSWER, |entry, texts, length, result| unsafe {
        ios_group_by_number(group, entry, texts, length, result)
    })
}

extern "C" fn ios_own_group_by_name(name: *const libc::c_char) -> *mut AppleGroup {
    own_answer(&GROUP_ANSWER, |entry, texts, length, result| unsafe {
        ios_group_by_name(name, entry, texts, length, result)
    })
}

/// Runs an `_r` lookup into the thread's own room; null when there is no such entry.
fn own_answer<Entry>(
    place: &'static std::thread::LocalKey<RefCell<Box<Answer<Entry>>>>,
    lookup: impl FnOnce(*mut Entry, *mut u8, usize, *mut *mut Entry) -> i32,
) -> *mut Entry {
    place.with_borrow_mut(|answer| {
        let mut result = std::ptr::null_mut();
        let error = lookup(
            answer.entry.as_mut_ptr(),
            answer.texts.as_mut_ptr(),
            ANSWER_BYTES,
            &mut result,
        );
        if error != 0 {
            crate::apple_system::set_host_errno(libc::ERANGE);
        }
        result
    })
}

impl<Entry> Answer<Entry> {
    fn empty() -> RefCell<Box<Answer<Entry>>> {
        RefCell::new(Box::new(Answer {
            entry: MaybeUninit::uninit(),
            texts: [0; ANSWER_BYTES],
        }))
    }
}

unsafe fn text_of<'a>(name: *const libc::c_char) -> Option<&'a [u8]> {
    (!name.is_null()).then(|| CStr::from_ptr(name).to_bytes())
}

/// The `_r` calls return an error number (not through errno); an unknown entry is not an error.
unsafe fn answer_user(
    found: Option<User>,
    entry: *mut ApplePassword,
    mut room: Room,
    result: *mut *mut ApplePassword,
) -> i32 {
    *result = std::ptr::null_mut();
    let Some(found) = found else {
        return 0;
    };
    let filled = (|| {
        Some(ApplePassword {
            name: room.text(found.name)?,
            password: room.text(NO_PASSWORD)?,
            user: found.user,
            group: found.group,
            change_time: 0,
            class: room.text("")?,
            full_name: room.text(found.full_name)?,
            home: room.text(&found.home)?,
            shell: room.text(SHELL)?,
            expire_time: 0,
        })
    })();
    let Some(filled) = filled else {
        return crate::apple_system::io::apple_errno(libc::ERANGE);
    };
    entry.write(filled);
    *result = entry;
    0
}

unsafe fn answer_group(
    found: Option<Group>,
    entry: *mut AppleGroup,
    mut room: Room,
    result: *mut *mut AppleGroup,
) -> i32 {
    *result = std::ptr::null_mut();
    let Some(Group { name, group, members }) = found else {
        return 0;
    };
    let filled = (|| {
        let list = room.list(members.len() + 1)?;
        for (place, member) in members.iter().enumerate() {
            list.add(place).write(room.text(member)?);
        }
        list.add(members.len()).write(std::ptr::null_mut());
        Some(AppleGroup {
            name: room.text(name)?,
            password: room.text(NO_PASSWORD)?,
            group,
            members: list,
        })
    })();
    let Some(filled) = filled else {
        return crate::apple_system::io::apple_errno(libc::ERANGE);
    };
    entry.write(filled);
    *result = entry;
    0
}

impl Room {
    fn new(buffer: *mut u8, length: usize) -> Room {
        let left = if buffer.is_null() { 0 } else { length };
        Room { next: buffer, left }
    }

    unsafe fn take(&mut self, bytes: usize) -> Option<*mut u8> {
        if bytes > self.left {
            return None;
        }
        let start = self.next;
        self.next = start.add(bytes);
        self.left -= bytes;
        Some(start)
    }

    unsafe fn text(&mut self, text: &str) -> Option<*mut libc::c_char> {
        let start = self.take(text.len() + 1)?;
        std::ptr::copy_nonoverlapping(text.as_ptr(), start, text.len());
        start.add(text.len()).write(0);
        Some(start.cast())
    }

    /// Room for `count` pointers, starting on a pointer's boundary.
    unsafe fn list(&mut self, count: usize) -> Option<*mut *mut libc::c_char> {
        let skip = self.next.align_offset(std::mem::align_of::<usize>());
        self.take(skip)?;
        Some(self.take(count * std::mem::size_of::<usize>())?.cast())
    }
}
