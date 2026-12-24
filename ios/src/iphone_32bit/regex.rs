//! POSIX regular expressions (`regcomp`, `regexec`, `regfree`) in Darwin's 32-bit layout.
//!
//! Used by `super::register_all` and `super::system_tests`. Uses `arm32_bridge::engine::runtime`
//! and `crate::apple_system::libc::regular_expressions`, which compiles, searches and keeps
//! the patterns for 32-bit and 64-bit games alike.
//!
//! Darwin armv7's `regex_t` is 16 bytes (`re_magic`, `re_nsub`, `re_endp`, `re_g`) and
//! `regmatch_t` holds two 64-bit offsets (16 bytes). `re_g` holds the kept pattern's number.
//!
//! Main parts, in order: the match record's size and `register`.

use arm32_bridge::engine::runtime::{mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::function;
use crate::apple_system::libc::regular_expressions::{
    compile, discard, keep, kept, REGEX_MAGIC, REG_BADPAT, REG_INVARG, REG_PEND, REG_STARTEND,
};

const REGMATCH_SIZE: u32 = 16;

/// Registers Darwin-compatible `regcomp`, `regexec`, and `regfree` handlers.
pub fn register() {
    // regcomp(regex_t *, const char *pattern, int flags)
    function(
        "regcomp",
        handler!(|uc, args| {
            let (regex, pattern, flags) = (args.u32(), args.u32(), args.u32());
            let memory = mem();
            let bytes = if flags & REG_PEND != 0 {
                let end = memory.read_u32(regex + 8);
                if end < pattern {
                    return Ret::U32(REG_INVARG);
                }
                memory.bytes(pattern, (end - pattern) as usize)
            } else {
                memory.bytes(pattern, unsafe { libc::strlen(memory.host(pattern).cast()) })
            };
            match compile(bytes, flags) {
                Ok(compiled) => {
                    memory.write_u32(regex, REGEX_MAGIC);
                    memory.write_u32(regex + 4, compiled.subexpressions() as u32);
                    memory.write_u32(regex + 12, keep(compiled));
                    Ret::U32(0)
                }
                Err(error) => Ret::U32(error),
            }
        })
        .unwrap(),
    );
    // regexec(const regex_t *, const char *, size_t nmatch, regmatch_t pmatch[], int flags)
    function(
        "regexec",
        handler!(|uc, args| {
            let (regex, string, count, matches, flags) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let memory = mem();
            let found = kept(memory.read_u32(regex + 12)).filter(|_| memory.read_u32(regex) == REGEX_MAGIC);
            let Some(pattern) = found else {
                return Ret::U32(REG_BADPAT);
            };
            let range = if flags & REG_STARTEND != 0 {
                [memory.read_u64(matches) as i64, memory.read_u64(matches + 8) as i64]
            } else {
                [0, 0]
            };
            match unsafe { pattern.search(memory.host(string).cast(), count as usize, range, flags) } {
                Ok(pairs) => {
                    for (i, [start, end]) in pairs.into_iter().enumerate() {
                        let at = matches + i as u32 * REGMATCH_SIZE;
                        memory.write_u64(at, start as u64);
                        memory.write_u64(at + 8, end as u64);
                    }
                    Ret::U32(0)
                }
                Err(error) => Ret::U32(error),
            }
        })
        .unwrap(),
    );
    function(
        "regfree",
        handler!(|uc, args| {
            let regex = args.u32();
            let memory = mem();
            discard(memory.read_u32(regex + 12));
            memory.write_u32(regex, 0);
            memory.write_u32(regex + 12, 0);
            Ret::Void
        })
        .unwrap(),
    );
}
