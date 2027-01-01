//! The rest of Apple's `stdio.h` for open files.
//!
//! Positions, buffers, lines, streams made of memory or of the game's own functions, and names for
//! temporary files.
//!
//! Used by `super::register`. A game's `FILE *` is the host's own. Uses `super::standard_io`
//! (lines), `crate::apple_system::{io, set_host_errno}`, `crate::apple::{core_data::foundation,
//! services::paths}`, `crate::loader::symbols` and the host's `libc`.
//!
//! Main parts, in order: host functions, `register`, positions, lines, single characters, streams
//! made of functions, temporary names, and the check of a format.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::sync::Mutex;

use libc::{c_char, FILE};

use super::apple_files::{self, AppleFile, APPLE_SRD, APPLE_SRW, APPLE_SWR};
use crate::apple::core_data::foundation;
use crate::apple::services::paths::host_path_c;
use crate::apple_system::heap;
use crate::apple_system::io::{STDIN_CELL, STDOUT_CELL};
use crate::apple_system::set_host_errno;
use crate::loader::symbols::{leak, Registry};

/// Apple's `L_tmpnam`, the room a game gives `tmpnam`.
const NAME_ROOM: usize = 1024;
const NAME_LETTERS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
/// How many X's `tmpnam` and `tempnam` end in, and how often a taken name is drawn again.
const NAME_BLANKS: usize = 6;
const NAME_TRIES: usize = 100;

extern "C" {
    fn fseeko(file: *mut FILE, offset: i64, whence: i32) -> i32;
    fn ftello(file: *mut FILE) -> i64;
    fn ftrylockfile(file: *mut FILE) -> i32;
    fn getc_unlocked(file: *mut FILE) -> i32;
    fn putc_unlocked(character: i32, file: *mut FILE) -> i32;
    fn __fpurge(file: *mut FILE);
    fn setbuf(file: *mut FILE, buffer: *mut c_char);
    fn setbuffer(file: *mut FILE, buffer: *mut c_char, size: usize);
    fn setlinebuf(file: *mut FILE);
    fn fmemopen(memory: *mut u8, size: usize, mode: *const c_char) -> *mut FILE;
    fn open_memstream(text: *mut *mut c_char, size: *mut usize) -> *mut FILE;
    fn mkstemps(template: *mut c_char, ending: i32) -> i32;
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "fgetpos": save_position, "fsetpos": return_to_position, "freopen": open_again, "fgetln": next_line,
        "fpurge": forget_buffer, "setbuf": set_plain_buffer, "setbuffer": set_buffer, "setlinebuf": set_line_buffer,
        "ftrylockfile": try_lock_stream, "getchar": read_input, "getchar_unlocked": read_input,
        "getc_unlocked": read_character_unlocked, "putc_unlocked": write_character_unlocked,
        "putchar_unlocked": write_output, "getw": read_number, "putw": write_number, "gets": read_input_line,
        "funopen": open_functions, "fwopen": open_write_function, "fropen": open_read_function,
        "fmemopen": open_memory, "open_memstream": open_memory_stream, "tmpnam": temporary_name,
        "tempnam": temporary_name_in, "mktemp": fill_in_name, "mkstemps": mkstemps, "fmtcheck": checked_format,
        "ctermid": terminal_name,
    );
}

fn failed(error: i32) -> i32 {
    set_host_errno(error);
    -1
}

// ----- Positions: Apple's `fpos_t` is the 64-bit place itself -----

unsafe extern "C" fn save_position(file: *mut AppleFile, place: *mut i64) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        return failed(libc::EBADF);
    };
    *place = ftello(host);
    if *place < 0 {
        -1
    } else {
        0
    }
}

unsafe extern "C" fn return_to_position(file: *mut AppleFile, place: *const i64) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        return failed(libc::EBADF);
    };
    let _lock = apple_files::HostLock::acquire(host);
    apple_files::reconcile_guest_flags_unlocked(file, host);
    let result = fseeko(host, *place, libc::SEEK_SET);
    if result == 0 {
        apple_files::clear_flags(file, false);
    }
    result
}

/// `freopen`: another file on the same stream, or with no name another way of using the same file.
unsafe extern "C" fn open_again(path: *const c_char, mode: *const c_char, file: *mut AppleFile) -> *mut AppleFile {
    apple_files::reopen(path, mode, file)
}

extern "C" fn forget_buffer(file: *mut AppleFile) -> i32 {
    let Some(host) = (unsafe { apple_files::host_stream(file) }) else {
        return failed(libc::EBADF);
    };
    unsafe { __fpurge(host) };
    0
}

unsafe extern "C" fn set_plain_buffer(file: *mut AppleFile, buffer: *mut c_char) {
    if let Some(host) = apple_files::host_stream(file) {
        setbuf(host, buffer);
        apple_files::note_buffering(file, if buffer.is_null() { libc::_IONBF } else { libc::_IOFBF });
    }
}

unsafe extern "C" fn set_line_buffer(file: *mut AppleFile) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        return failed(libc::EBADF);
    };
    setlinebuf(host);
    apple_files::note_buffering(file, libc::_IOLBF);
    0
}

/// `setbuffer`: Apple's size is a 32-bit `int`, the host's is wider.
unsafe extern "C" fn set_buffer(file: *mut AppleFile, buffer: *mut c_char, size: i32) {
    if let Some(host) = apple_files::host_stream(file) {
        setbuffer(host, buffer, size.max(0) as usize);
        apple_files::note_buffering(file, if buffer.is_null() { libc::_IONBF } else { libc::_IOFBF });
    }
}

unsafe extern "C" fn try_lock_stream(file: *mut AppleFile) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        return -1;
    };
    ftrylockfile(host)
}

unsafe extern "C" fn read_character_unlocked(file: *mut AppleFile) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    apple_files::reconcile_guest_flags_unlocked(file, host);
    let byte = getc_unlocked(host);
    if byte == libc::EOF {
        apple_files::sync_end_and_error_unlocked(file, host);
    }
    byte
}

unsafe extern "C" fn write_character_unlocked(character: i32, file: *mut AppleFile) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    apple_files::reconcile_guest_flags_unlocked(file, host);
    let written = putc_unlocked(character, host);
    if written == libc::EOF {
        apple_files::sync_end_and_error_unlocked(file, host);
    }
    written
}

// ----- Lines -----

/// `fgetln`: the next line with its newline and no zero, good until the next call for the same stream.
///
/// A stream keeps its room after it is closed; the next one at that address uses it again.
unsafe extern "C" fn next_line(file: *mut AppleFile, length: *mut usize) -> *mut c_char {
    static LINES: Mutex<BTreeMap<usize, (usize, usize)>> = Mutex::new(BTreeMap::new());
    let lines = || LINES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Not held while reading, which may wait for more to come.
    let (memory, mut room) = lines().get(&(file as usize)).copied().unwrap_or((0, 0));
    let mut line = memory as *mut c_char;
    let read = super::standard_io::read_up_to(&mut line, &mut room, i32::from(b'\n'), file);
    lines().insert(file as usize, (line as usize, room));
    *length = read.max(0) as usize;
    if read > 0 {
        line
    } else {
        std::ptr::null_mut()
    }
}

/// `gets`: a line of the standard input, without its newline.
unsafe extern "C" fn read_input_line(out: *mut u8) -> *mut u8 {
    let mut length = 0;
    loop {
        match read_input() {
            libc::EOF if length == 0 => return std::ptr::null_mut(),
            libc::EOF => break,
            character if character == i32::from(b'\n') => break,
            character => *out.add(length) = character as u8,
        }
        length += 1;
    }
    *out.add(length) = 0;
    out
}

// ----- Single characters and numbers -----

unsafe extern "C" fn read_input() -> i32 {
    let input = *STDIN_CELL.as_pointer() as *mut AppleFile;
    if input.is_null() {
        return libc::EOF;
    }
    apple_files::ios_fgetc(input)
}

unsafe extern "C" fn write_output(character: i32) -> i32 {
    apple_files::ios_fputc(character, *STDOUT_CELL.as_pointer() as *mut AppleFile)
}

unsafe extern "C" fn read_number(file: *mut AppleFile) -> i32 {
    let mut number = 0i32;
    if apple_files::ios_fread((&raw mut number).cast(), 4, 1, file) == 1 {
        number
    } else {
        libc::EOF
    }
}

unsafe extern "C" fn write_number(number: i32, file: *mut AppleFile) -> i32 {
    if apple_files::ios_fwrite((&raw const number).cast(), 4, 1, file) == 1 {
        0
    } else {
        libc::EOF
    }
}

unsafe extern "C" fn open_memory(memory: *mut u8, size: usize, mode: *const c_char) -> *mut AppleFile {
    let host = fmemopen(memory, size, mode);
    apple_files::wrap_host(host, apple_files::flags_from_mode(mode))
}

unsafe extern "C" fn open_memory_stream(text: *mut *mut c_char, size: *mut usize) -> *mut AppleFile {
    let host = open_memstream(text, size);
    apple_files::wrap_host(host, APPLE_SWR)
}

// ----- Streams made of the game's functions -----

type Read = unsafe extern "C" fn(usize, *mut u8, i32) -> i32;
type Write = unsafe extern "C" fn(usize, *const u8, i32) -> i32;
type Seek = unsafe extern "C" fn(usize, i64, i32) -> i64;
type Close = unsafe extern "C" fn(usize) -> i32;

unsafe extern "C" fn open_write_function(cookie: usize, write: Option<Write>) -> *mut AppleFile {
    open_functions(cookie, None, write, None, None)
}

unsafe extern "C" fn open_read_function(cookie: usize, read: Option<Read>) -> *mut AppleFile {
    open_functions(cookie, read, None, None, None)
}

/// `funopen`: a stream that reads, writes, moves and closes by calling the game. Android has it.
#[cfg(target_os = "android")]
unsafe extern "C" fn open_functions(
    cookie: usize,
    read: Option<Read>,
    write: Option<Write>,
    seek: Option<Seek>,
    close: Option<Close>,
) -> *mut AppleFile {
    extern "C" {
        fn funopen(
            cookie: usize,
            read: Option<Read>,
            write: Option<Write>,
            seek: Option<Seek>,
            close: Option<Close>,
        ) -> *mut FILE;
    }
    let flags = match (read.is_some(), write.is_some()) {
        (true, true) => APPLE_SRW,
        (true, false) => APPLE_SRD,
        (false, true) => APPLE_SWR,
        (false, false) => {
            set_host_errno(libc::EINVAL);
            return std::ptr::null_mut();
        }
    };
    let host = funopen(cookie, read, write, seek, close);
    apple_files::wrap_host(host, flags)
}

/// `funopen` by way of the PC's `fopencookie`, whose functions are shaped a little differently.
#[cfg(not(target_os = "android"))]
unsafe extern "C" fn open_functions(
    cookie: usize,
    read: Option<Read>,
    write: Option<Write>,
    seek: Option<Seek>,
    close: Option<Close>,
) -> *mut AppleFile {
    #[repr(C)]
    struct Functions {
        cookie: usize,
        read: Option<Read>,
        write: Option<Write>,
        seek: Option<Seek>,
        close: Option<Close>,
    }
    #[repr(C)]
    struct HostFunctions {
        read: Option<unsafe extern "C" fn(*mut Functions, *mut u8, usize) -> isize>,
        write: Option<unsafe extern "C" fn(*mut Functions, *const u8, usize) -> isize>,
        seek: Option<unsafe extern "C" fn(*mut Functions, *mut i64, i32) -> i32>,
        close: Option<unsafe extern "C" fn(*mut Functions) -> i32>,
    }
    extern "C" {
        fn fopencookie(functions: *mut Functions, mode: *const c_char, calls: HostFunctions) -> *mut FILE;
    }
    unsafe extern "C" fn read_on(functions: *mut Functions, out: *mut u8, count: usize) -> isize {
        let read = (*functions)
            .read
            .map(|read| read((*functions).cookie, out, count as i32));
        read.unwrap_or(-1) as isize
    }
    unsafe extern "C" fn write_on(functions: *mut Functions, from: *const u8, count: usize) -> isize {
        let written = (*functions)
            .write
            .map(|write| write((*functions).cookie, from, count as i32));
        // The host wants 0, not -1, for a write that failed.
        written.unwrap_or(0).max(0) as isize
    }
    unsafe extern "C" fn move_on(functions: *mut Functions, place: *mut i64, whence: i32) -> i32 {
        let Some(seek) = (*functions).seek else {
            return failed(libc::ESPIPE);
        };
        let reached = seek((*functions).cookie, *place, whence);
        if reached < 0 {
            return -1;
        }
        *place = reached;
        0
    }
    unsafe extern "C" fn close_on(functions: *mut Functions) -> i32 {
        let functions = Box::from_raw(functions);
        functions.close.map_or(0, |close| close(functions.cookie))
    }
    let (mode, flags) = match (read.is_some(), write.is_some()) {
        (true, true) => (c"r+", APPLE_SRW),
        (true, false) => (c"r", APPLE_SRD),
        (false, true) => (c"w", APPLE_SWR),
        (false, false) => {
            set_host_errno(libc::EINVAL);
            return std::ptr::null_mut();
        }
    };
    let functions = Box::into_raw(Box::new(Functions {
        cookie,
        read,
        write,
        seek,
        close,
    }));
    let calls = HostFunctions {
        read: Some(read_on),
        write: Some(write_on),
        seek: Some(move_on),
        close: Some(close_on),
    };
    let file = fopencookie(functions, mode.as_ptr(), calls);
    if file.is_null() {
        drop(Box::from_raw(functions));
        return std::ptr::null_mut();
    }
    apple_files::wrap_host(file, flags)
}

// ----- Names for temporary files -----

/// `mktemp`: puts letters for the X's at the end so that no file has the name.
unsafe extern "C" fn fill_in_name(template: *mut c_char) -> *mut c_char {
    let length = libc::strlen(template);
    let name = std::slice::from_raw_parts_mut(template.cast::<u8>(), length);
    let start = name.iter().rposition(|&byte| byte != b'X').map_or(0, |at| at + 1);
    for _ in 0..NAME_TRIES {
        for blank in &mut name[start..] {
            let mut random = [0u8; 4];
            libc::getrandom(random.as_mut_ptr().cast(), random.len(), 0);
            *blank = NAME_LETTERS[u32::from_ne_bytes(random) as usize % NAME_LETTERS.len()];
        }
        if libc::access(host_path_c(template).as_ptr(), libc::F_OK) != 0 {
            return template;
        }
        if start == length {
            break;
        }
    }
    set_host_errno(libc::EEXIST);
    std::ptr::null_mut()
}

/// `tmpnam`: a free name in the app's `tmp` folder, in the game's room or in a room of our own.
unsafe extern "C" fn temporary_name(out: *mut c_char) -> *mut c_char {
    static OWN_ROOM: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let out = if out.is_null() {
        *OWN_ROOM.get_or_init(|| leak([0u8; NAME_ROOM])) as *mut c_char
    } else {
        out
    };
    let name = unfinished_name(&format!("{}/tmp", foundation::home()), "tmp.");
    if name.as_bytes_with_nul().len() > NAME_ROOM {
        set_host_errno(libc::ENAMETOOLONG);
        return std::ptr::null_mut();
    }
    libc::strcpy(out, name.as_ptr());
    fill_in_name(out)
}

/// `tempnam`: a free name in a folder the game chose, in memory the game frees.
unsafe extern "C" fn temporary_name_in(folder: *const c_char, beginning: *const c_char) -> *mut c_char {
    let folder = if folder.is_null() {
        format!("{}/tmp", foundation::home())
    } else {
        CStr::from_ptr(folder).to_string_lossy().into_owned()
    };
    let beginning = if beginning.is_null() {
        "tmp.".into()
    } else {
        CStr::from_ptr(beginning).to_string_lossy()
    };
    let name = unfinished_name(folder.trim_end_matches('/'), &beginning);
    let out: *mut c_char = heap::malloc(name.as_bytes_with_nul().len()).cast();
    if out.is_null() {
        return out;
    }
    libc::strcpy(out, name.as_ptr());
    fill_in_name(out)
}

fn unfinished_name(folder: &str, beginning: &str) -> CString {
    CString::new(format!("{folder}/{beginning}{}", "X".repeat(NAME_BLANKS))).unwrap_or_default()
}

unsafe extern "C" fn terminal_name(out: *mut c_char) -> *mut c_char {
    const TERMINAL: &CStr = c"/dev/tty";
    if out.is_null() {
        return crate::loader::symbols::lasting_text("/dev/tty") as *mut c_char;
    }
    libc::strcpy(out, TERMINAL.as_ptr())
}

// ----- `fmtcheck` -----

/// The given format if it asks for the same kinds of values as the game's own, else the game's own.
unsafe extern "C" fn checked_format(given: *const c_char, own: *const c_char) -> *const c_char {
    if given.is_null() {
        return own;
    }
    let same = conversions(CStr::from_ptr(given).to_bytes()) == conversions(CStr::from_ptr(own).to_bytes());
    if same {
        given
    } else {
        own
    }
}

/// What each `%` takes: its length letters and a letter for its family.
fn conversions(format: &[u8]) -> Vec<Vec<u8>> {
    let mut found = Vec::new();
    let mut rest = format;
    while let Some(at) = rest.iter().position(|&byte| byte == b'%') {
        rest = &rest[at + 1..];
        let end = rest
            .iter()
            .position(|byte| byte.is_ascii_alphabetic() && !b"hlqLjzt".contains(byte));
        if rest.first() == Some(&b'%') {
            rest = &rest[1..];
            continue;
        }
        let Some(end) = end else { break };
        found.extend(rest[..end].iter().filter(|&&byte| byte == b'*').map(|_| b"*".to_vec()));
        let mut kind: Vec<u8> = rest[..end].iter().copied().filter(u8::is_ascii_alphabetic).collect();
        kind.push(match rest[end] {
            b'i' | b'o' | b'u' | b'x' | b'X' | b'c' => b'd',
            b'e' | b'E' | b'F' | b'g' | b'G' | b'a' | b'A' => b'f',
            other => other,
        });
        found.push(kind);
        rest = &rest[end + 1..];
    }
    found
}
