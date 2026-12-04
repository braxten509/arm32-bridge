//! POSIX regular expressions (`regcomp`, `regexec`, `regfree`) in Darwin's 32-bit layout.
//!
//! Used by `super::register_all` and `super::system_tests`. Uses the host C library (`libc`) and
//! `arm32_bridge::engine::runtime` to bridge Darwin armv7 `regex_t` and `regmatch_t` structures.
//!
//! Darwin armv7's `regex_t` is 16 bytes (`re_magic`, `re_nsub`, `re_endp`, `re_g`) and
//! `regmatch_t` holds two 64-bit offsets (16 bytes). Host `regex_t` instances stay in a host
//! table keyed by `re_g`, and BSD flags (`REG_NOSUB`, `REG_NEWLINE`, `REG_NOSPEC`, `REG_PEND`)
//! are translated because glibc swaps `REG_NOSUB` and `REG_NEWLINE`.
//!
//! Main parts, in order: Darwin flag/error constants, `Compiled` table state, `register`, and
//! flag/error/escaping helpers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::function;

const REG_EXTENDED: u32 = 1;
const REG_ICASE: u32 = 2;
const REG_NOSUB: u32 = 4;
const REG_NEWLINE: u32 = 8;
const REG_NOSPEC: u32 = 0x10;
const REG_PEND: u32 = 0x20;
/// `regexec` flags: `REG_NOTBOL` (1), `REG_NOTEOL` (2), `REG_STARTEND` (4).
const REG_STARTEND: u32 = 4;
const EXEC_FLAGS: u32 = 7;

const REG_NOMATCH: u32 = 1;
const REG_BADPAT: u32 = 2;
#[cfg(not(target_os = "android"))]
const REG_EPAREN: u32 = 8;
#[cfg(not(target_os = "android"))]
const REG_ESPACE: u32 = 12;
const REG_INVARG: u32 = 16;
/// Darwin Libc's `MAGIC1` tag stored at offset 0 of a compiled `regex_t`.
const MAGIC: u32 = 0xF265;
const REGMATCH_SIZE: u32 = 16;

/// Offset of `re_nsub` in host `libc::regex_t` (bionic: 1 word; glibc: 6 words).
#[cfg(target_os = "android")]
const HOST_NSUB_OFFSET: usize = std::mem::size_of::<usize>();
#[cfg(not(target_os = "android"))]
const HOST_NSUB_OFFSET: usize = 6 * std::mem::size_of::<usize>();

struct Compiled {
    host: Box<libc::regex_t>,
    no_sub: bool,
}

// Each compiled regex_t is used by at most one call at a time per pattern, as in C.
unsafe impl Send for Compiled {}

static COMPILED: Mutex<Option<HashMap<u32, Compiled>>> = Mutex::new(None);
static NEXT: AtomicU32 = AtomicU32::new(1);

/// Registers Darwin-compatible `regcomp`, `regexec`, and `regfree` handlers.
pub fn register() {
    // regcomp(regex_t *, const char *pattern, int flags)
    function(
        "regcomp",
        handler!(|uc, args| {
            let (regex, pattern, flags) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let mut text = if flags & REG_PEND != 0 {
                let end = memory.read_u32(regex + 8);
                if end < pattern {
                    return Ret::U32(REG_INVARG);
                }
                memory.bytes(pattern, (end - pattern) as usize).to_vec()
            } else {
                memory
                    .bytes(pattern, unsafe { libc::strlen(memory.host(pattern).cast()) })
                    .to_vec()
            };
            if flags & REG_NOSPEC != 0 {
                if flags & REG_EXTENDED != 0 {
                    return Ret::U32(REG_INVARG);
                }
                text = literal(&text, false);
            }
            if text.contains(&0) {
                return Ret::U32(REG_BADPAT);
            }
            text.push(0);
            let mut host: Box<libc::regex_t> = Box::new(unsafe { std::mem::zeroed() });
            let result = unsafe { libc::regcomp(&mut *host, text.as_ptr().cast(), host_compile_flags(flags)) };
            if result != 0 {
                return Ret::U32(darwin_error(result));
            }
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            memory.write_u32(regex, MAGIC);
            memory.write_u32(regex + 4, host_subexpressions(&host) as u32);
            memory.write_u32(regex + 12, id);
            compiled(|table| {
                table.insert(
                    id,
                    Compiled {
                        host,
                        no_sub: flags & REG_NOSUB != 0,
                    },
                )
            });
            Ret::U32(0)
        })
        .unwrap(),
    );
    // regexec(const regex_t *, const char *, size_t nmatch, regmatch_t pmatch[], int flags)
    function(
        "regexec",
        handler!(|uc, args| {
            let (regex, string, count, matches, flags) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let memory = mem();
            let id = memory.read_u32(regex + 12);
            let found = compiled(|table| {
                table
                    .get(&id)
                    .map(|entry| (&*entry.host as *const libc::regex_t, entry.no_sub))
            });
            let Some((host, no_sub)) = found.filter(|_| memory.read_u32(regex) == MAGIC) else {
                return Ret::U32(REG_BADPAT);
            };
            let count = if no_sub { 0 } else { count as usize };
            let mut host_matches: Vec<libc::regmatch_t> = vec![unsafe { std::mem::zeroed() }; count.max(1)];
            if flags & REG_STARTEND != 0 {
                host_matches[0].rm_so = memory.read_u64(matches) as i64 as _;
                host_matches[0].rm_eo = memory.read_u64(matches + 8) as i64 as _;
            }
            let given = if flags & REG_STARTEND != 0 { count.max(1) } else { count };
            let result = unsafe {
                libc::regexec(
                    host,
                    memory.host(string).cast(),
                    given,
                    host_matches.as_mut_ptr(),
                    (flags & EXEC_FLAGS) as libc::c_int,
                )
            };
            if result != 0 {
                return Ret::U32(if result == libc::REG_NOMATCH {
                    REG_NOMATCH
                } else {
                    darwin_error(result)
                });
            }
            for (i, found) in host_matches.iter().take(count).enumerate() {
                let at = matches + i as u32 * REGMATCH_SIZE;
                memory.write_u64(at, found.rm_so as i64 as u64);
                memory.write_u64(at + 8, found.rm_eo as i64 as u64);
            }
            Ret::U32(0)
        })
        .unwrap(),
    );
    function(
        "regfree",
        handler!(|uc, args| {
            let regex = args.u32();
            let memory = mem();
            if let Some(mut gone) = compiled(|table| table.remove(&memory.read_u32(regex + 12))) {
                unsafe { libc::regfree(&mut *gone.host) };
            }
            memory.write_u32(regex, 0);
            memory.write_u32(regex + 12, 0);
            Ret::Void
        })
        .unwrap(),
    );
}

fn compiled<ResultValue>(work: impl FnOnce(&mut HashMap<u32, Compiled>) -> ResultValue) -> ResultValue {
    work(
        COMPILED
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get_or_insert_with(HashMap::new),
    )
}

fn host_subexpressions(host: &libc::regex_t) -> usize {
    unsafe { ((host as *const libc::regex_t as *const u8).add(HOST_NSUB_OFFSET) as *const usize).read() }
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

/// Translates host regex error codes into Darwin numbers (1-13 agree everywhere).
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

/// Escapes regex metacharacters to emulate Darwin's `REG_NOSPEC` literal matching.
fn literal(pattern: &[u8], extended: bool) -> Vec<u8> {
    let special: &[u8] = if extended { b"\\^$.[]|()?*+{}" } else { b"\\^$.[]*" };
    let mut out = Vec::with_capacity(pattern.len() * 2);
    for &byte in pattern {
        if special.contains(&byte) {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out
}
