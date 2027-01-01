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

use super::apple_files::{self, AppleFile};
use crate::apple_system::extra::{with_guest_ctype, with_locale};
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
        "fgetwc_l": read_in, "getwc_l": read_in, "getwchar_l": read_input_in, "fgetws_l": read_line_in,
        "ungetwc_l": put_back_in, "fputwc_l": write_in, "putwc_l": write_in, "putwchar_l": write_output_in,
        "fputws_l": write_text_in,
    );
}

/// Defines `$name`: like `$plain`, in the locale it is given last.
macro_rules! in_locale {
    ($($name:ident: $plain:ident($($part:ident: $kind:ty),*) -> $answer:ty;)*) => { $(
        unsafe extern "C" fn $name($($part: $kind,)* locale: usize) -> $answer {
            with_locale(locale, || $plain($($part),*))
        }
    )* };
}

in_locale! {
    read_in: read(file: *mut AppleFile) -> u32;
    read_input_in: read_input() -> u32;
    read_line_in: read_line(out: *mut u32, room: i32, file: *mut AppleFile) -> *mut u32;
    put_back_in: put_back(character: u32, file: *mut AppleFile) -> u32;
    write_in: write(character: u32, file: *mut AppleFile) -> u32;
    write_output_in: write_output(character: u32) -> u32;
    write_text_in: write_text(text: *const u32, file: *mut AppleFile) -> i32;
}

/// `fwide`: every stream here takes both kinds, so it leans whichever way the game asks.
extern "C" fn lean(_file: *mut AppleFile, way: i32) -> i32 {
    way.signum()
}

// ----- Reading -----

unsafe extern "C" fn read(file: *mut AppleFile) -> u32 {
    read_character(file).unwrap_or(NO_CHARACTER)
}

/// Why no character came.
#[derive(PartialEq)]
enum Missing {
    End,
    /// Bytes that are no character.
    Broken,
}

unsafe fn read_character(file: *mut AppleFile) -> Result<u32, Missing> {
    let mut state = 0u64;
    loop {
        let byte = apple_files::ios_fgetc(file);
        if byte == libc::EOF {
            if state != 0 {
                set_host_errno(libc::EILSEQ);
                return Err(Missing::Broken);
            }
            return Err(Missing::End);
        }
        let mut character = 0;
        match with_guest_ctype(|| mbrtowc(&mut character, &(byte as c_char), 1, &raw mut state as usize)) {
            NOT_WHOLE => {}
            INVALID_CHARACTER => {
                set_host_errno(libc::EILSEQ);
                return Err(Missing::Broken);
            }
            _ => return Ok(character as u32),
        }
    }
}

unsafe extern "C" fn read_input() -> u32 {
    let input = *STDIN_CELL.as_pointer() as *mut AppleFile;
    if input.is_null() {
        return NO_CHARACTER;
    }
    read(input)
}

/// `fgetws`: up to and with the newline, or as much as there is room for.
unsafe extern "C" fn read_line(out: *mut u32, room: i32, file: *mut AppleFile) -> *mut u32 {
    if room <= 0 {
        set_host_errno(libc::EINVAL);
        return std::ptr::null_mut();
    }
    let Some(host) = apple_files::host_stream(file) else {
        set_host_errno(libc::EBADF);
        return std::ptr::null_mut();
    };
    flockfile(host);
    let mut length = 0;
    let mut broken = false;
    while length < room as usize - 1 {
        let character = match read_character(file) {
            Ok(character) => character,
            Err(missing) => {
                broken = missing == Missing::Broken;
                break;
            }
        };
        *out.add(length) = character;
        length += 1;
        if character == '\n' as u32 {
            break;
        }
    }
    let failed = broken || libc::ferror(host) != 0;
    funlockfile(host);
    if failed || (length == 0 && room > 1) {
        return std::ptr::null_mut();
    }
    *out.add(length) = 0;
    out
}

unsafe extern "C" fn put_back(character: u32, file: *mut AppleFile) -> u32 {
    let Some(host) = apple_files::host_stream(file) else {
        set_host_errno(libc::EBADF);
        return NO_CHARACTER;
    };
    let Some((bytes, length)) = bytes_of(character) else {
        return NO_CHARACTER;
    };
    for &byte in bytes[..length].iter().rev() {
        if libc::ungetc(i32::from(byte), host) == libc::EOF {
            return NO_CHARACTER;
        }
    }
    apple_files::clear_flags(file, false);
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

unsafe extern "C" fn write(character: u32, file: *mut AppleFile) -> u32 {
    match bytes_of(character) {
        Some((bytes, length)) if apple_files::ios_fwrite(bytes.as_ptr().cast(), 1, length, file) == length => character,
        _ => NO_CHARACTER,
    }
}

unsafe extern "C" fn write_output(character: u32) -> u32 {
    write(character, *STDOUT_CELL.as_pointer() as *mut AppleFile)
}

unsafe extern "C" fn write_text(text: *const u32, file: *mut AppleFile) -> i32 {
    let Some(host) = apple_files::host_stream(file) else {
        set_host_errno(libc::EBADF);
        return libc::EOF;
    };
    flockfile(host);
    let mut at = 0;
    let mut written = true;
    while written && *text.add(at) != 0 {
        written = write(*text.add(at), file) != NO_CHARACTER;
        at += 1;
    }
    funlockfile(host);
    if written {
        0
    } else {
        libc::EOF
    }
}
