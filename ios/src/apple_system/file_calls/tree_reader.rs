//! `fts_open` and its kin: a game reads a folder tree one entry at a time, as in Apple's Libc.
//!
//! Used by `super::register`. Uses `super::file_tree` (what is at a path, a folder's names),
//! `crate::apple_system::io` (Apple's `struct stat`), `crate::loader::symbols` and host `libc`.
//!
//! The game's current folder is never changed, as if it had always asked for `FTS_NOCHDIR`:
//! `fts_accpath` is always the whole path, so games that open that one work either way. Files get
//! their status even when the game said it doesn't need it.
//!
//! Main parts, in order: Apple's numbers and entry layout, `Entry`, the `Reader` with its steps,
//! `register`, and the entry points.

use std::collections::{HashMap, VecDeque};
use std::ffi::{CStr, CString};

use super::file_tree::{
    examine, list, root_name_start, Found, APPLE_BROKEN_LINK, APPLE_IS_FOLDER, APPLE_LINK, APPLE_NO_STATUS,
};
use crate::apple_system::io::{apple_errno, apple_stat, APPLE_STAT_BYTES};
use crate::apple_system::{host_errno, set_host_errno};
use crate::loader::symbols::Registry;

const FOLLOW_ROOTS: i32 = 0x001;
const PHYSICAL: i32 = 0x010;
const SEE_DOT: i32 = 0x020;
const ONE_DEVICE: i32 = 0x040;
/// Every option a game may give.
const ALL_OPTIONS: i32 = 0xcff;
/// `fts_children`'s only option.
const NAMES_ONLY: i32 = 0x100;

// What an entry is (`fts_info`).
const FOLDER: u16 = 1;
const FOLDER_IN_ITSELF: u16 = 2;
const OTHER: u16 = 3;
const UNREADABLE_FOLDER: u16 = 4;
const DOT: u16 = 5;
const FOLDER_AFTER: u16 = 6;
const FILE: u16 = 8;
const NOT_STARTED: u16 = 9;
const NO_STATUS: u16 = 10;
const LINK: u16 = 12;
const BROKEN_LINK: u16 = 13;

// What the game asks for an entry (`fts_set`).
const AGAIN: u16 = 1;
const FOLLOW: u16 = 2;
const NOTHING: u16 = 3;
const SKIP: u16 = 4;

/// Apple's `FTSENT`; the name follows it, and a zero.
#[repr(C)]
struct AppleEntry {
    cycle: *mut AppleEntry,
    parent: *mut AppleEntry,
    link: *mut AppleEntry,
    number: i64,
    pointer: usize,
    access_path: *const libc::c_char,
    path: *const libc::c_char,
    error: i32,
    link_descriptor: i32,
    path_length: u16,
    name_length: u16,
    file_number: u64,
    device: i32,
    links: u16,
    level: i16,
    info: u16,
    flags: u16,
    instruction: u16,
    status: *mut u8,
}

const NAME_AT: usize = std::mem::size_of::<AppleEntry>();
const _: () = assert!(NAME_AT == 104);

/// The game's order of entries: takes two pointers to `FTSENT *`.
type Order = extern "C" fn(*const *const AppleEntry, *const *const AppleEntry) -> i32;

/// One entry and all memory its `FTSENT` points to.
struct Entry {
    memory: Vec<u64>,
    path: CString,
    _status: Box<[u64; APPLE_STAT_BYTES / 8]>,
}

impl Entry {
    /// `name_start` is where the entry's own name starts in `path`.
    unsafe fn new(path: &[u8], name_start: usize, follow: bool, above: Option<&mut Entry>) -> Entry {
        let name = &path[name_start..];
        let mut status = Box::new([0u64; APPLE_STAT_BYTES / 8]);
        let mut memory = vec![0u64; (NAME_AT + name.len() + 1).div_ceil(8)];
        let start: *mut AppleEntry = memory.as_mut_ptr().cast();
        std::ptr::copy_nonoverlapping(name.as_ptr(), start.cast::<u8>().add(NAME_AT), name.len());
        let path = CString::new(path).unwrap_or_default();
        *start = AppleEntry {
            cycle: std::ptr::null_mut(),
            parent: std::ptr::null_mut(),
            link: std::ptr::null_mut(),
            number: 0,
            pointer: 0,
            access_path: path.as_ptr(),
            path: path.as_ptr(),
            error: 0,
            link_descriptor: 0,
            path_length: path.as_bytes().len() as u16,
            name_length: name.len() as u16,
            file_number: 0,
            device: 0,
            links: 0,
            level: 0,
            info: 0,
            flags: 0,
            instruction: NOTHING,
            status: status.as_mut_ptr().cast(),
        };
        if let Some(above) = above {
            (*start).parent = above.start();
            (*start).level = above.apple().level + 1;
        }
        let mut entry = Entry {
            memory,
            path,
            _status: status,
        };
        entry.look(follow);
        entry
    }

    fn start(&mut self) -> *mut AppleEntry {
        self.memory.as_mut_ptr().cast()
    }

    fn apple(&mut self) -> &mut AppleEntry {
        unsafe { &mut *self.start() }
    }

    fn name(&self) -> &[u8] {
        let bytes = unsafe { CStr::from_ptr(self.memory.as_ptr().cast::<libc::c_char>().add(NAME_AT)) };
        bytes.to_bytes()
    }

    /// Finds out, again perhaps, what is at the entry's path.
    unsafe fn look(&mut self, follow: bool) {
        let Found { kind, status, .. } = examine(self.path.as_bytes(), follow);
        let error = apple_errno(*host_errno());
        let is_dot = self.apple().level > 0 && matches!(self.name(), b"." | b"..");
        let apple = self.apple();
        apple.error = 0;
        apple.cycle = std::ptr::null_mut();
        if kind == APPLE_NO_STATUS {
            apple.info = NO_STATUS;
            apple.error = error;
            std::ptr::write_bytes(apple.status, 0, APPLE_STAT_BYTES);
            return;
        }
        apple_stat(&status, apple.status);
        apple.device = status.st_dev as i32;
        apple.file_number = status.st_ino as u64;
        apple.links = status.st_nlink as u16;
        apple.info = match kind {
            _ if is_dot => DOT,
            APPLE_IS_FOLDER => FOLDER,
            APPLE_LINK => LINK,
            APPLE_BROKEN_LINK => BROKEN_LINK,
            _ if status.st_mode & libc::S_IFMT == libc::S_IFREG => FILE,
            _ => OTHER,
        };
        if apple.info != FOLDER {
            return;
        }
        let mut above = apple.parent;
        while !above.is_null() && (*above).level >= 0 {
            if (*above).file_number == apple.file_number && (*above).device == apple.device {
                apple.cycle = above;
                apple.info = FOLDER_IN_ITSELF;
                return;
            }
            above = (*above).parent;
        }
    }
}

/// Apple's `FTS`, which games only pass around.
struct Reader {
    options: i32,
    order: Option<Order>,
    /// The device of the starting path being read.
    device: i32,
    /// The folders entered, from an unnamed one that holds the starting paths; entries point here.
    above: Vec<Entry>,
    /// What is still to come in each folder entered.
    waiting: Vec<VecDeque<Entry>>,
    current: Option<Entry>,
    /// What `fts_children` listed in the current folder.
    listed: Option<VecDeque<Entry>>,
}

impl Reader {
    fn follows(&self) -> bool {
        self.options & PHYSICAL == 0
    }

    /// Puts entries in the game's order and links each to the next.
    unsafe fn arrange(&self, entries: Vec<Entry>) -> VecDeque<Entry> {
        let mut entries: VecDeque<Entry> = match self.order {
            Some(order) if entries.len() > 1 => {
                let mut by_place: HashMap<*mut AppleEntry, Entry> =
                    entries.into_iter().map(|mut entry| (entry.start(), entry)).collect();
                let mut places: Vec<*mut AppleEntry> = by_place.keys().copied().collect();
                let compare: extern "C" fn(*const libc::c_void, *const libc::c_void) -> i32 =
                    std::mem::transmute(order);
                let size = std::mem::size_of::<*mut AppleEntry>();
                libc::qsort(places.as_mut_ptr().cast(), places.len(), size, Some(compare));
                places.iter().filter_map(|place| by_place.remove(place)).collect()
            }
            _ => entries.into(),
        };
        let mut next = std::ptr::null_mut();
        for entry in entries.iter_mut().rev() {
            entry.apple().link = next;
            next = entry.start();
        }
        entries
    }

    /// What is in the current folder, or the host's error number.
    unsafe fn contents(&mut self) -> Result<VecDeque<Entry>, i32> {
        let follow = self.follows();
        let Some(folder) = self.current.as_mut() else {
            return Ok(VecDeque::new());
        };
        let path = folder.path.as_bytes().to_vec();
        let mut names = list(&path)?;
        if self.options & SEE_DOT != 0 {
            names.splice(0..0, [b".".to_vec(), b"..".to_vec()]);
        }
        let mut start = path.strip_suffix(b"/").unwrap_or(&path).to_vec();
        start.push(b'/');
        let entries = names
            .iter()
            .map(|name| {
                Entry::new(
                    &[&start[..], &name[..]].concat(),
                    start.len(),
                    follow,
                    Some(&mut *folder),
                )
            })
            .collect();
        Ok(self.arrange(entries))
    }

    fn at_current(&mut self) -> *mut AppleEntry {
        self.current.as_mut().map_or(std::ptr::null_mut(), Entry::start)
    }

    /// Goes to the next entry; null at the end.
    unsafe fn next(&mut self) -> *mut AppleEntry {
        if let Some(entry) = self.current.as_mut() {
            let asked = std::mem::replace(&mut entry.apple().instruction, NOTHING);
            if asked == AGAIN || (asked == FOLLOW && matches!(entry.apple().info, LINK | BROKEN_LINK)) {
                entry.look(asked == FOLLOW || self.options & PHYSICAL == 0);
                self.listed = None;
                return self.at_current();
            }
            if entry.apple().info == FOLDER {
                let elsewhere = self.options & ONE_DEVICE != 0 && entry.apple().device != self.device;
                if asked == SKIP || elsewhere {
                    self.listed = None;
                    entry.apple().info = FOLDER_AFTER;
                    return self.at_current();
                }
                let inside = match self.listed.take() {
                    Some(listed) => Ok(listed),
                    None => self.contents(),
                };
                match inside {
                    Err(error) => {
                        set_host_errno(error);
                        if let Some(entry) = self.current.as_mut() {
                            entry.apple().info = UNREADABLE_FOLDER;
                            entry.apple().error = apple_errno(error);
                        }
                        return self.at_current();
                    }
                    Ok(inside) => {
                        self.waiting.push(inside);
                        self.above.extend(self.current.take());
                    }
                }
            }
        }
        self.listed = None;
        while let Some(mut entry) = self.waiting.last_mut().and_then(VecDeque::pop_front) {
            match std::mem::replace(&mut entry.apple().instruction, NOTHING) {
                SKIP => continue,
                FOLLOW if matches!(entry.apple().info, LINK | BROKEN_LINK) => entry.look(true),
                _ => {}
            }
            if entry.apple().level == 0 {
                self.device = entry.apple().device;
            }
            self.current = Some(entry);
            return self.at_current();
        }
        self.waiting.pop();
        // The unnamed holder of the starting paths is no entry of its own.
        self.current = if self.above.len() > 1 { self.above.pop() } else { None };
        match self.current.as_mut() {
            Some(folder) => folder.apple().info = FOLDER_AFTER,
            None => set_host_errno(0),
        }
        self.at_current()
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("fts_open", open as usize);
    registry.function("fts_read", read as usize);
    registry.function("fts_children", children as usize);
    registry.function("fts_set", ask as usize);
    registry.function("fts_close", close as usize);
}

unsafe extern "C" fn open(paths: *const *const libc::c_char, options: i32, order: Option<Order>) -> *mut Reader {
    if options & !ALL_OPTIONS != 0 || paths.is_null() {
        set_host_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    let mut holder = Entry::new(b"", 0, false, None);
    holder.apple().level = -1;
    holder.apple().info = NOT_STARTED;
    let mut reader = Box::new(Reader {
        options,
        order,
        device: 0,
        above: Vec::new(),
        waiting: Vec::new(),
        current: None,
        listed: None,
    });
    let follow = reader.follows() || options & FOLLOW_ROOTS != 0;
    let mut roots = Vec::new();
    for index in 0.. {
        let path = *paths.add(index);
        if path.is_null() {
            break;
        }
        let path = CStr::from_ptr(path).to_bytes();
        if path.is_empty() {
            set_host_errno(libc::ENOENT);
            return std::ptr::null_mut();
        }
        roots.push(Entry::new(path, root_name_start(path), follow, Some(&mut holder)));
    }
    let roots = reader.arrange(roots);
    reader.waiting.push(roots);
    reader.above.push(holder);
    Box::into_raw(reader)
}

unsafe extern "C" fn read(reader: *mut Reader) -> *mut AppleEntry {
    reader.as_mut().map_or(std::ptr::null_mut(), |reader| reader.next())
}

/// The first of the current folder's entries, each linked to the next; before the first read, of
/// the starting paths. Null with no error when there are none.
unsafe extern "C" fn children(reader: *mut Reader, options: i32) -> *mut AppleEntry {
    let Some(reader) = reader.as_mut() else {
        return std::ptr::null_mut();
    };
    if options != 0 && options != NAMES_ONLY {
        set_host_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    set_host_errno(0);
    let first = |entries: &mut VecDeque<Entry>| entries.front_mut().map_or(std::ptr::null_mut(), Entry::start);
    let Some(current) = reader.current.as_mut() else {
        return reader.waiting.last_mut().map_or(std::ptr::null_mut(), first);
    };
    if current.apple().info != FOLDER {
        return std::ptr::null_mut();
    }
    match reader.contents() {
        Ok(entries) => first(reader.listed.insert(entries)),
        Err(error) => {
            set_host_errno(error);
            std::ptr::null_mut()
        }
    }
}

unsafe extern "C" fn ask(_reader: *mut Reader, entry: *mut AppleEntry, instruction: i32) -> i32 {
    if !(0..=i32::from(SKIP)).contains(&instruction) {
        set_host_errno(libc::EINVAL);
        return 1;
    }
    (*entry).instruction = instruction as u16;
    0
}

unsafe extern "C" fn close(reader: *mut Reader) -> i32 {
    if !reader.is_null() {
        drop(Box::from_raw(reader));
    }
    0
}
