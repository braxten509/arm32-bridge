//! POSIX regular expressions with Darwin's flags and error numbers, run by the host's.
//!
//! Used by `super::register` (64-bit `regcomp`, `regexec`, `regerror`, `regfree`) and by
//! `crate::iphone_32bit::regex`, which shares everything but the guest struct layouts.
//! Uses `crate::apple_system::extra` and `crate::loader::{symbols, varargs}`.
//!
//! A game's `regex_t` only carries a number: the host's compiled pattern stays in a table
//! here. Flags and errors are translated (glibc swaps `REG_NOSUB` and `REG_NEWLINE`).
//!
//! Main parts, in order: Darwin flag and error values, `Pattern` and its table, compiling
//! and searching, the 64-bit entry points, and translation helpers.

use crate::loader::symbols::Registry;
use crate::loader::varargs;
use libc::c_char;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

pub(crate) const REG_EXTENDED: u32 = 0x01;
const REG_ICASE: u32 = 0x02;
pub(crate) const REG_NOSUB: u32 = 0x04;
const REG_NEWLINE: u32 = 0x08;
pub(crate) const REG_NOSPEC: u32 = 0x10;
pub(crate) const REG_PEND: u32 = 0x20;
/// `REG_ENHANCED` and `REG_MINIMAL`: a richer pattern language the host doesn't have.
const REG_UNSUPPORTED: u32 = 0x100 | 0x40;

/// `regexec` flags, the same numbers on the host.
const REG_NOTBOL: u32 = 1;
const REG_NOTEOL: u32 = 2;
pub(crate) const REG_STARTEND: u32 = 4;

const REG_NOMATCH: u32 = 1;
pub(crate) const REG_BADPAT: u32 = 2;
#[cfg(not(target_os = "android"))]
const REG_EPAREN: u32 = 8;
#[cfg(not(target_os = "android"))]
const REG_ESPACE: u32 = 12;
pub(crate) const REG_INVARG: u32 = 16;
/// What Darwin calls each error, by its number.
const ERROR_TEXTS: [&str; 18] = [
    "no error",
    "regexec() failed to match",
    "invalid regular expression",
    "invalid collating element",
    "invalid character class",
    "trailing backslash (\\)",
    "invalid backreference number",
    "brackets ([ ]) not balanced",
    "parentheses not balanced",
    "braces not balanced",
    "invalid repetition count(s)",
    "invalid character range",
    "out of memory",
    "repetition-operator operand invalid",
    "empty (sub)expression",
    "\"can't happen\" -- you found a bug",
    "invalid argument to regex routine",
    "illegal byte sequence",
];
const UNKNOWN_ERROR_TEXT: &str = "*** unknown regexp error code ***";
/// Darwin Libc's `MAGIC1` tag at the start of a compiled `regex_t`.
pub(crate) const REGEX_MAGIC: u32 = 0xF265;

/// Offset of `re_nsub` in the host's `regex_t` (Bionic: 1 word; glibc: 6 words).
#[cfg(target_os = "android")]
const HOST_NSUB_OFFSET: usize = std::mem::size_of::<usize>();
#[cfg(not(target_os = "android"))]
const HOST_NSUB_OFFSET: usize = 6 * std::mem::size_of::<usize>();

/// A compiled pattern of the host's.
pub(crate) struct Pattern {
    host: Box<libc::regex_t>,
    no_sub: bool,
}

// The host's regexec may run on one compiled pattern from several threads at once.
unsafe impl Send for Pattern {}
unsafe impl Sync for Pattern {}

impl Drop for Pattern {
    fn drop(&mut self) {
        unsafe { libc::regfree(&mut *self.host) };
    }
}

impl Pattern {
    pub(crate) fn subexpressions(&self) -> usize {
        unsafe {
            (&*self.host as *const libc::regex_t)
                .cast::<u8>()
                .add(HOST_NSUB_OFFSET)
                .cast::<usize>()
                .read()
        }
    }

    /// How many match pairs a search that was given room for `asked` fills.
    pub(crate) fn pairs(&self, asked: usize) -> usize {
        if self.no_sub {
            0
        } else {
            asked
        }
    }

    /// Searches `text` for the pattern's matches.
    ///
    /// Gives a `[start, end]` pair for each of `self.pairs(asked)` matches (`[-1, -1]`
    /// where there is none). `range` is read with `REG_STARTEND`.
    ///
    /// An error is Darwin's number, `REG_NOMATCH` included.
    ///
    /// # Safety
    ///
    /// `text` must be readable up to its ending zero, or to `range`'s end.
    pub(crate) unsafe fn search(
        &self,
        text: *const c_char,
        asked: usize,
        range: [i64; 2],
        flags: u32,
    ) -> Result<Vec<[i64; 2]>, u32> {
        let count = self.pairs(asked);
        let mut found: Vec<libc::regmatch_t> = vec![std::mem::zeroed(); count.max(1)];
        let mut host_flags = flags & (REG_NOTBOL | REG_NOTEOL);
        let mut start = 0;
        if flags & REG_STARTEND != 0 {
            let [from, to] = range;
            if to < from {
                return Err(REG_INVARG);
            }
            // Apple matches the piece as if it were the whole text, then reports
            // places counted from the text's own start.
            start = from;
            found[0].rm_eo = (to - from) as _;
            host_flags |= REG_STARTEND;
        }
        let result = crate::apple_system::extra::with_guest_ctype(|| {
            libc::regexec(
                &*self.host,
                text.offset(start as isize),
                count,
                found.as_mut_ptr(),
                host_flags as libc::c_int,
            )
        });
        if result != 0 {
            return Err(if result == libc::REG_NOMATCH {
                REG_NOMATCH
            } else {
                darwin_error(result)
            });
        }
        let shifted = |place: i64| if place < 0 { place } else { place + start };
        Ok(found
            .iter()
            .take(count)
            .map(|pair| [shifted(pair.rm_so as i64), shifted(pair.rm_eo as i64)])
            .collect())
    }
}

#[repr(C)]
struct AppleRegex {
    magic: u32,
    subexpressions: usize,
    /// The pattern's end, read with `REG_PEND`.
    end: *const u8,
    number: usize,
}

static PATTERNS: LazyLock<Mutex<HashMap<u32, Arc<Pattern>>>> = LazyLock::new(Default::default);
static NEXT_NUMBER: AtomicU32 = AtomicU32::new(1);

pub(super) fn register(registry: &mut Registry) {
    registry.function("regcomp", compile_for_game as usize);
    registry.function("regexec", search_for_game as usize);
    registry.function("regerror", error_text_for_game as usize);
    registry.function("regfree", free_for_game as usize);
}

/// Compiles the pattern's bytes (no ending zero) under Darwin's compile flags.
pub(crate) fn compile(pattern: &[u8], flags: u32) -> Result<Pattern, u32> {
    let mut text = if flags & REG_NOSPEC != 0 {
        if flags & REG_EXTENDED != 0 {
            return Err(REG_INVARG);
        }
        literal(pattern)
    } else {
        host_word_edges(pattern)
    };
    // The host reads the pattern as a C string, so it can't hold a zero.
    if text.contains(&0) {
        return Err(REG_BADPAT);
    }
    text.push(0);
    let mut host: Box<libc::regex_t> = Box::new(unsafe { std::mem::zeroed() });
    let result = crate::apple_system::extra::with_guest_ctype(|| unsafe {
        libc::regcomp(&mut *host, text.as_ptr().cast(), host_compile_flags(flags))
    });
    if result != 0 {
        return Err(darwin_error(result));
    }
    Ok(Pattern {
        host,
        no_sub: flags & REG_NOSUB != 0,
    })
}

/// Stores a compiled pattern and gives the number that finds it again.
pub(crate) fn keep(pattern: Pattern) -> u32 {
    let number = NEXT_NUMBER.fetch_add(1, Ordering::Relaxed);
    patterns().insert(number, Arc::new(pattern));
    number
}

/// The pattern stays usable for the caller even if another thread frees it meanwhile.
pub(crate) fn kept(number: u32) -> Option<Arc<Pattern>> {
    patterns().get(&number).cloned()
}

pub(crate) fn discard(number: u32) {
    patterns().remove(&number);
}

unsafe extern "C" fn compile_for_game(regex: *mut AppleRegex, pattern: *const u8, flags: i32) -> i32 {
    let flags = flags as u32;
    if flags & REG_UNSUPPORTED != 0 {
        crate::log!("regcomp: enhanced patterns (flags {flags:#x}) aren't available");
        return REG_INVARG as i32;
    }
    let bytes = if flags & REG_PEND != 0 {
        let end = (*regex).end;
        if end < pattern {
            return REG_INVARG as i32;
        }
        std::slice::from_raw_parts(pattern, end.offset_from(pattern) as usize)
    } else {
        varargs::null_terminated_bytes(pattern.cast())
    };
    match compile(bytes, flags) {
        Ok(compiled) => {
            (*regex).magic = REGEX_MAGIC;
            (*regex).subexpressions = compiled.subexpressions();
            (*regex).number = keep(compiled) as usize;
            0
        }
        Err(error) => error as i32,
    }
}

unsafe extern "C" fn search_for_game(
    regex: *const AppleRegex,
    text: *const c_char,
    asked: usize,
    matches: *mut [i64; 2],
    flags: i32,
) -> i32 {
    let found = kept((*regex).number as u32).filter(|_| (*regex).magic == REGEX_MAGIC);
    let Some(pattern) = found else {
        return REG_BADPAT as i32;
    };
    let flags = flags as u32;
    let range = if flags & REG_STARTEND != 0 {
        matches.read()
    } else {
        [0, 0]
    };
    match pattern.search(text, asked, range, flags) {
        Ok(pairs) => {
            for (i, pair) in pairs.into_iter().enumerate() {
                matches.add(i).write(pair);
            }
            0
        }
        Err(error) => error as i32,
    }
}

/// Writes as much of the error's text as fits; answers the room all of it needs.
unsafe extern "C" fn error_text_for_game(
    error: i32,
    _regex: *const AppleRegex,
    buffer: *mut c_char,
    size: usize,
) -> usize {
    let text = usize::try_from(error)
        .ok()
        .and_then(|error| ERROR_TEXTS.get(error))
        .unwrap_or(&UNKNOWN_ERROR_TEXT);
    varargs::write_bounded(buffer, size, text.as_bytes());
    text.len() + 1
}

unsafe extern "C" fn free_for_game(regex: *mut AppleRegex) {
    if (*regex).magic == REGEX_MAGIC {
        discard((*regex).number as u32);
        (*regex).magic = 0;
    }
}

fn patterns() -> std::sync::MutexGuard<'static, HashMap<u32, Arc<Pattern>>> {
    PATTERNS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn host_compile_flags(darwin: u32) -> libc::c_int {
    let mut host = 0;
    for (apple, own) in [
        (REG_EXTENDED, libc::REG_EXTENDED),
        (REG_ICASE, libc::REG_ICASE),
        (REG_NOSUB, libc::REG_NOSUB),
        (REG_NEWLINE, libc::REG_NEWLINE),
    ] {
        if darwin & apple != 0 {
            host |= own;
        }
    }
    host
}

/// Translates host error codes into Darwin's (1-13 agree everywhere).
fn darwin_error(host: libc::c_int) -> u32 {
    match host {
        0..=13 => host as u32,
        #[cfg(target_os = "android")]
        14..=16 => host as u32,
        #[cfg(not(target_os = "android"))]
        15 => REG_ESPACE, // REG_ESIZE
        #[cfg(not(target_os = "android"))]
        16 => REG_EPAREN, // REG_ERPAREN
        _ => REG_BADPAT,
    }
}

/// Escapes a basic pattern's special characters, for Darwin's `REG_NOSPEC`.
fn literal(pattern: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pattern.len() * 2);
    for &byte in pattern {
        if b"\\^$.[]*".contains(&byte) {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out
}

/// BSD's word edges `[[:<:]]` and `[[:>:]]`, which Bionic reads and glibc spells `\<`, `\>`.
fn host_word_edges(pattern: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some((&byte, after)) = rest.split_first() {
        let edge: Option<&[u8]> = if cfg!(target_os = "android") {
            None
        } else if rest.starts_with(b"[[:<:]]") {
            Some(b"\\<")
        } else if rest.starts_with(b"[[:>:]]") {
            Some(b"\\>")
        } else {
            None
        };
        if let Some(edge) = edge {
            out.extend_from_slice(edge);
            rest = &rest[b"[[:<:]]".len()..];
        } else if let (b'\\', Some((&next, beyond))) = (byte, after.split_first()) {
            // An escaped character never begins an edge.
            out.extend_from_slice(&[byte, next]);
            rest = beyond;
        } else {
            out.push(byte);
            rest = after;
        }
    }
    out
}
