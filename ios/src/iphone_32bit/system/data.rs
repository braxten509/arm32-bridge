//! Darwin 32-bit `libSystem` data imports: `_DefaultRuneLocale`, stdio streams, and block classes.
//!
//! Used by `super::register`, `super::numbers` (`__maskrune`), `crate::iphone_32bit::locale`
//! (`RUNE_*` and `rune_type`), and `crate::iphone_32bit::darwin_abi_tests`. Uses
//! `arm32_bridge::{android::system_calls::HostFile, engine::runtime}` and `super::super::data*`.
//!
//! Main parts, in order: Darwin `_RuneLocale` class/offset constants and stdio/Mach constants,
//! public `rune_type`, `register`, and private `_DefaultRuneLocale`/`FILE` builders.

use arm32_bridge::android::system_calls::HostFile;
use arm32_bridge::engine::runtime::{mem, shared};

use super::super::{alloc_permanent, data, data_bytes, data_words};

pub const RUNE_ALPHA: u32 = 0x100;
pub const RUNE_CONTROL: u32 = 0x200;
pub const RUNE_DIGIT: u32 = 0x400;
pub const RUNE_GRAPH: u32 = 0x800;
pub const RUNE_LOWER: u32 = 0x1000;
pub const RUNE_PUNCT: u32 = 0x2000;
pub const RUNE_SPACE: u32 = 0x4000;
pub const RUNE_UPPER: u32 = 0x8000;
pub const RUNE_XDIGIT: u32 = 0x10000;
pub const RUNE_BLANK: u32 = 0x20000;
pub const RUNE_PRINT: u32 = 0x40000;
/// Printing width 1 bit inside Darwin `_RuneLocale` class masks.
pub const RUNE_WIDTH1: u32 = 0x4000_0000;

/// Offsets in Darwin armv7's `_RuneLocale`: `magic[8]`, `encoding[32]`, two hooks, invalid rune, and 256-entry tables.
pub const RUNE_TYPES: u32 = 52;
pub const RUNE_LOWER_MAP: u32 = RUNE_TYPES + 1024;
pub const RUNE_UPPER_MAP: u32 = RUNE_LOWER_MAP + 1024;
pub const RUNE_LOCALE_SIZE: u32 = RUNE_UPPER_MAP + 1024 + 40;

/// Darwin armv7's opaque `FILE` size (88 bytes).
const FILE_SIZE: u32 = 88;
const INVALID_RUNE: u32 = 0xFFFD;
const MACH_TASK_PORT: u32 = 0x103;
const BLOCK_CLASS_PLACEHOLDER_SIZE: usize = 32;

/// Returns the C locale's `_CTYPE_*` bits for `code` (the low byte holds a hex digit's value).
pub fn rune_type(code: i32) -> u32 {
    let Ok(byte) = u8::try_from(code) else { return 0 };
    if byte > 127 {
        return 0;
    }
    let mut bits = 0;
    let set = |condition: bool, flag: u32, bits: &mut u32| {
        if condition {
            *bits |= flag;
        }
    };
    set(byte.is_ascii_alphabetic(), RUNE_ALPHA, &mut bits);
    set(byte.is_ascii_control(), RUNE_CONTROL, &mut bits);
    set(byte.is_ascii_digit(), RUNE_DIGIT, &mut bits);
    set(byte.is_ascii_graphic(), RUNE_GRAPH, &mut bits);
    set(byte.is_ascii_lowercase(), RUNE_LOWER, &mut bits);
    set(byte.is_ascii_punctuation(), RUNE_PUNCT, &mut bits);
    set(byte == b' ' || (9..=13).contains(&byte), RUNE_SPACE, &mut bits);
    set(byte.is_ascii_uppercase(), RUNE_UPPER, &mut bits);
    set(byte.is_ascii_hexdigit(), RUNE_XDIGIT, &mut bits);
    set(byte == b' ' || byte == b'\t', RUNE_BLANK, &mut bits);
    set(
        byte.is_ascii_graphic() || byte == b' ',
        RUNE_PRINT | RUNE_WIDTH1,
        &mut bits,
    );
    if byte.is_ascii_hexdigit() {
        bits |= (byte as char).to_digit(16).unwrap();
    }
    bits
}

/// Registers Darwin `libSystem` data imports (stack guard, rune locale, stdio, blocks, Mach task, isa ivar).
pub(super) fn register() {
    data("__stack_chk_guard", || {
        let mut guard = [0u8; 4];
        unsafe { libc::getrandom(guard.as_mut_ptr().cast(), 4, 0) };
        let address = alloc_permanent(4, 4);
        mem().write_bytes(address, &guard);
        address
    });
    data("_DefaultRuneLocale", make_rune_locale);
    for (name, descriptor) in [("__stdinp", 0), ("__stdoutp", 1), ("__stderrp", 2)] {
        data(name, move || {
            let pointer = alloc_permanent(4, 4);
            mem().write_u32(pointer, standard_file(descriptor));
            pointer
        });
    }
    // Older programs import FILE __sF[3].
    data("__sF", || {
        let base = alloc_permanent(FILE_SIZE * 3, 4);
        let mut shared = shared();
        for descriptor in 0..3 {
            shared
                .state
                .files
                .insert(base + descriptor * FILE_SIZE, HostFile::Descriptor(descriptor as i32));
        }
        base
    });
    // Block classes: placeholders until the Objective-C helper registers real ones.
    for name in [
        "_NSConcreteStackBlock",
        "_NSConcreteGlobalBlock",
        "_NSConcreteMallocBlock",
        "_NSConcreteAutoBlock",
        "_NSConcreteFinalizingBlock",
        "_NSConcreteWeakBlockVariable",
    ] {
        data_bytes(name, vec![0; BLOCK_CLASS_PLACEHOLDER_SIZE], 4);
    }
    data_words("mach_task_self_", vec![MACH_TASK_PORT]);
    // Offset of NSObject's single ivar, isa.
    data_words("OBJC_IVAR_$_NSObject.isa", vec![0]);
    // POSIX environment and getopt globals (empty environment, getopt initial defaults).
    data("environ", || {
        let array = alloc_permanent(4, 4);
        mem().write_u32(array, 0);
        let slot = alloc_permanent(4, 4);
        mem().write_u32(slot, array);
        slot
    });
    data_words("optarg", vec![0]);
    data_words("optind", vec![1]);
    data_words("opterr", vec![1]);
    data_words("optopt", vec![0]);
    data_words("h_errno", vec![0]);
    data_bytes("in6addr_any", std::net::Ipv6Addr::UNSPECIFIED.octets().to_vec(), 4);
    data_bytes("in6addr_loopback", std::net::Ipv6Addr::LOCALHOST.octets().to_vec(), 4);
}

fn make_rune_locale() -> u32 {
    let address = alloc_permanent(RUNE_LOCALE_SIZE, 4);
    let memory = mem();
    memory.write_bytes(address, b"RuneMagA");
    memory.write_bytes(address + 8, b"NONE");
    memory.write_u32(address + 48, INVALID_RUNE);
    for code in 0..256u32 {
        let byte = code as u8;
        memory.write_u32(address + RUNE_TYPES + code * 4, rune_type(code as i32));
        memory.write_u32(address + RUNE_LOWER_MAP + code * 4, byte.to_ascii_lowercase() as u32);
        memory.write_u32(address + RUNE_UPPER_MAP + code * 4, byte.to_ascii_uppercase() as u32);
    }
    address
}

/// Returns or creates the permanent guest `FILE` backing host file `descriptor`.
fn standard_file(descriptor: i32) -> u32 {
    let key = format!("guest32-file:{descriptor}");
    if let Some(&file) = shared().state.data_imports.get(&key) {
        return file;
    }
    let file = alloc_permanent(FILE_SIZE, 4);
    let mut shared = shared();
    shared.state.files.insert(file, HostFile::Descriptor(descriptor));
    *shared.state.data_imports.entry(key).or_insert(file)
}
