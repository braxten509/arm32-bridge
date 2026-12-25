//! Wide characters read from and written to files (`fgetwc`, `fputws`, ...).
//!
//! Used by `super::register`. Uses `crate::apple_system::{extra, io, set_host_errno}`,
//! `crate::loader::symbols` and the host's plain (byte) stream calls.
//!
//! Apple lets a game mix plain and wide calls on one stream, and the host's wide calls do not, so
//! characters are turned into bytes here and only the host's plain calls are used.
//!
//! Main parts, in order: host functions, `register`, reading, and writing.

use libc::{c_char, FILE};

use crate::apple_system::extra::with_guest_ctype;
use crate::apple_system::io::{STDIN_CELL, STDOUT_CELL};
use crate::apple_system::set_host_errno;
use crate::loader::symbols::Registry;

/// `WEOF`: the file's end, or a failure.
const NO_CHARACTER: u32 = u32::MAX;
/// `mbrtowc`'s answers for a character not all there yet, and for bytes that are none.
const NOT_WHOLE: usize = usize::MAX - 1;
const INVALID_CHARACTER: usize = usize::MAX;
/// Room for the bytes of any character.
const LONGEST: usize = 16;

extern "C" {
    fn mbrtowc(out: *mut i32, text: *const c_char, count: usize, state: usize) -> usize;
    fn wcrtomb(out: *mut c_char, character: i32, state: usize) -> usize;
    fn flockfile(file: *mut FILE);
    fn funlockfile(file: *mut FILE);
}

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "fgetwc": read, "getwc": read, "getwchar": read_input, "fgetws": read_line, "ungetwc": put_back,
        "fputwc": write, "putwc": write, "putwchar": write_output, "fputws": write_text, "fwide": lean,
        "fgetwc_l": read, "getwc_l": read, "getwchar_l": read_input, "fgetws_l": read_line, "ungetwc_l": put_back,
        "fputwc_l": write, "putwc_l": write, "putwchar_l": write_output, "fputws_l": write_text,
    );
}

/// `fwide`: every stream here takes both kinds, so it leans whichever way the game asks.
extern "C" fn lean(_file: *mut FILE, way: i32) -> i32 {
    way.signum()
}

// ----- Reading -----

unsafe extern "C" fn read(file: *mut FILE) -> u32 {
    let mut state = 0u64;
    loop {
        let byte = libc::fgetc(file);
        if byte == libc::EOF {
            if state != 0 {
                set_host_errno(libc::EILSEQ);
            }
            return NO_CHARACTER;
        }
        let mut character = 0;
        match with_guest_ctype(|| mbrtowc(&mut character, &(byte as c_char), 1, &raw mut state as usize)) {
            NOT_WHOLE => {}
            INVALID_CHARACTER => {
                set_host_errno(libc::EILSEQ);
                return NO_CHARACTER;
            }
            _ => return character as u32,
        }
    }
}

unsafe extern "C" fn read_input() -> u32 {
    let input = *STDIN_CELL.as_pointer() as *mut FILE;
    if input.is_null() {
        return NO_CHARACTER;
    }
    read(input)
}

/// `fgetws`: up to and with the newline, or as much as there is room for.
unsafe extern "C" fn read_line(out: *mut u32, room: i32, file: *mut FILE) -> *mut u32 {
    if room <= 0 {
        set_host_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    flockfile(file);
    let mut length = 0;
    while length < room as usize - 1 {
        let character = read(file);
        if character == NO_CHARACTER {
            break;
        }
        *out.add(length) = character;
        length += 1;
        if character == '\n' as u32 {
            break;
        }
    }
    let failed = libc::ferror(file) != 0;
    funlockfile(file);
    if failed || (length == 0 && room > 1) {
        return std::ptr::null_mut();
    }
    *out.add(length) = 0;
    out
}

unsafe extern "C" fn put_back(character: u32, file: *mut FILE) -> u32 {
    let Some((bytes, length)) = bytes_of(character) else {
        return NO_CHARACTER;
    };
    for &byte in bytes[..length].iter().rev() {
        if libc::ungetc(i32::from(byte), file) == libc::EOF {
            return NO_CHARACTER;
        }
    }
    character
}

// ----- Writing -----

/// A character's bytes in the game's character set, and how many there are.
fn bytes_of(character: u32) -> Option<([u8; LONGEST], usize)> {
    let mut bytes = [0u8; LONGEST];
    let mut state = 0u64;
    let length =
        with_guest_ctype(|| unsafe { wcrtomb(bytes.as_mut_ptr().cast(), character as i32, &raw mut state as usize) });
    if character == NO_CHARACTER || length > LONGEST {
        set_host_errno(libc::EILSEQ);
        return None;
    }
    Some((bytes, length))
}

unsafe extern "C" fn write(character: u32, file: *mut FILE) -> u32 {
    match bytes_of(character) {
        Some((bytes, length)) if libc::fwrite(bytes.as_ptr().cast(), 1, length, file) == length => character,
        _ => NO_CHARACTER,
    }
}

unsafe extern "C" fn write_output(character: u32) -> u32 {
    write(character, *STDOUT_CELL.as_pointer() as *mut FILE)
}

unsafe extern "C" fn write_text(text: *const u32, file: *mut FILE) -> i32 {
    flockfile(file);
    let mut at = 0;
    let mut written = true;
    while written && *text.add(at) != 0 {
        written = write(*text.add(at), file) != NO_CHARACTER;
        at += 1;
    }
    funlockfile(file);
    if written {
        0
    } else {
        libc::EOF
    }
}
