//! POSIX/GNU/BSD command-line option parsing (`getopt`, `getopt_long`, `getopt_long_only`).
//!
//! Used by `super::handler` to dispatch `<unistd.h>` and `<getopt.h>` parsing calls against the
//! guest's `argv` array and `struct option` table. Uses `super::super::data_import` for the five
//! shared globals (`optarg`, `optind`, `opterr`, `optopt`, `optreset`) and `crate::engine::runtime`.
//!
//! All argument strings and option names are read as raw guest bytes so inline `optarg` pointer
//! offsets after `'='` remain exact even for non-UTF-8 bytes.
//!
//! Main parts, in order: constants, `GetoptState`, `handler` dispatch, long-option matching,
//! permutation helper, and `parse_options`.

use crate::android::system_calls::data_import;
use crate::engine::runtime::{mem, shared, ArgSource, Handler, Ret};
use crate::handler;

const NO_ARGUMENT: i32 = 0;
const REQUIRED_ARGUMENT: i32 = 1;
const OPTIONAL_ARGUMENT: i32 = 2;
const OPTION_STRUCT_BYTES: u32 = 16;

/// Persistent scan cursor shared across consecutive `getopt*` calls.
pub struct GetoptState {
    char_offset: usize,
    nonopt_start: i32,
    nonopt_end: i32,
}

impl Default for GetoptState {
    fn default() -> GetoptState {
        GetoptState {
            char_offset: 0,
            nonopt_start: -1,
            nonopt_end: -1,
        }
    }
}

#[derive(Clone, Copy)]
enum Mode {
    ShortOnly,
    Long,
    LongOnly,
}

#[derive(Clone, Copy)]
enum OrderingMode {
    Permute,
    RequireOrder,
    ReturnInOrder,
}

struct LongOption {
    name: Vec<u8>,
    has_argument: i32,
    flag_address: u32,
    value: i32,
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "getopt" => handler!(|uc, args| {
            let (argc, argv, optstring) = (args.i32(), args.u32(), args.u32());
            Ret::U32(parse_options(argc, argv, optstring, 0, 0, Mode::ShortOnly) as u32)
        }),
        "getopt_long" => handler!(|uc, args| {
            let (argc, argv, optstring, long_options, long_index) =
                (args.i32(), args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(parse_options(argc, argv, optstring, long_options, long_index, Mode::Long) as u32)
        }),
        "getopt_long_only" => handler!(|uc, args| {
            let (argc, argv, optstring, long_options, long_index) =
                (args.i32(), args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(parse_options(argc, argv, optstring, long_options, long_index, Mode::LongOnly) as u32)
        }),
        _ => None,
    }
}

fn read_guest_cbytes(address: u32) -> Vec<u8> {
    let memory = mem();
    let mut bytes = Vec::new();
    let mut offset = 0u32;
    loop {
        let byte = memory.read_u8(address.wrapping_add(offset));
        if byte == 0 {
            return bytes;
        }
        bytes.push(byte);
        offset += 1;
    }
}

fn parse_options(argc: i32, argv: u32, optstring: u32, long_options: u32, long_index: u32, mode: Mode) -> i32 {
    if argc < 1 || argv == 0 || optstring == 0 {
        return -1;
    }
    let optarg_slot = data_import("optarg");
    let optind_slot = data_import("optind");
    let optopt_slot = data_import("optopt");
    let optreset_slot = data_import("optreset");
    let memory = mem();

    let mut optind = memory.read_u32(optind_slot) as i32;
    let optreset = memory.read_u32(optreset_slot) as i32;
    if optind == 0 || optreset != 0 {
        if optind <= 0 {
            optind = 1;
            memory.write_u32(optind_slot, 1);
        }
        memory.write_u32(optreset_slot, 0);
        shared().state.getopt = GetoptState::default();
    }
    memory.write_u32(optarg_slot, 0);

    let full_spec = read_guest_cbytes(optstring);
    let mut spec_bytes = full_spec.as_slice();
    let ordering = match spec_bytes.first() {
        Some(b'+') => {
            spec_bytes = &spec_bytes[1..];
            OrderingMode::RequireOrder
        }
        Some(b'-') => {
            spec_bytes = &spec_bytes[1..];
            OrderingMode::ReturnInOrder
        }
        _ if std::env::var_os("POSIXLY_CORRECT").is_some() => OrderingMode::RequireOrder,
        _ => OrderingMode::Permute,
    };
    let missing_result = if spec_bytes.first() == Some(&b':') {
        spec_bytes = &spec_bytes[1..];
        i32::from(b':')
    } else {
        i32::from(b'?')
    };

    let mut cursor = shared().state.getopt.char_offset;
    let mut nonopt_start = shared().state.getopt.nonopt_start;
    let mut nonopt_end = shared().state.getopt.nonopt_end;

    if cursor == 0 {
        if nonopt_end != -1 && nonopt_end != optind {
            nonopt_start = -1;
            nonopt_end = -1;
        }
        if matches!(ordering, OrderingMode::Permute) {
            if nonopt_start != -1 && nonopt_end != -1 && nonopt_end == optind {
                permute_args(argv, nonopt_start, nonopt_end, optind);
            }
            let scan_start = optind;
            while optind < argc && !is_option_argument(argv, optind) {
                optind += 1;
            }
            if optind > scan_start {
                if nonopt_start == -1 {
                    nonopt_start = scan_start;
                }
                nonopt_end = optind;
            }
        }
        if optind >= argc {
            if nonopt_start != -1 && nonopt_end != -1 {
                optind = nonopt_start;
            }
            save_getopt_state(optind_slot, optind, 0, -1, -1);
            return -1;
        }
        let current_address = memory.read_u32(argv + optind as u32 * 4);
        if current_address == 0 {
            save_getopt_state(optind_slot, optind, 0, nonopt_start, nonopt_end);
            return -1;
        }
        let current_bytes = read_guest_cbytes(current_address);
        if current_bytes == b"--" {
            optind += 1;
            if nonopt_start != -1 && nonopt_end != -1 {
                permute_args(argv, nonopt_start, nonopt_end, optind);
                optind = nonopt_start + (optind - nonopt_end);
            }
            save_getopt_state(optind_slot, optind, 0, -1, -1);
            return -1;
        }
        if !current_bytes.starts_with(b"-") || current_bytes == b"-" {
            if matches!(ordering, OrderingMode::ReturnInOrder) {
                memory.write_u32(optarg_slot, current_address);
                save_getopt_state(optind_slot, optind + 1, 0, nonopt_start, nonopt_end);
                return 1;
            }
            save_getopt_state(optind_slot, optind, 0, nonopt_start, nonopt_end);
            return -1;
        }
        // Try long option matching before stepping into short option characters.
        let is_double_dash = current_bytes.starts_with(b"--");
        if long_options != 0 && (is_double_dash || matches!(mode, Mode::LongOnly)) {
            let prefix_length = if is_double_dash { 2 } else { 1 };
            let candidate = &current_bytes[prefix_length..];
            let allow_short_fallback = !is_double_dash && matches!(mode, Mode::LongOnly);
            if let Some(code) = match_long_option(
                argc,
                argv,
                &mut optind,
                current_address,
                prefix_length,
                candidate,
                long_options,
                long_index,
                optarg_slot,
                optopt_slot,
                missing_result,
                allow_short_fallback,
                spec_bytes,
            ) {
                if matches!(ordering, OrderingMode::Permute) && nonopt_start != -1 && nonopt_end != -1 {
                    let consumed = optind - nonopt_end;
                    permute_args(argv, nonopt_start, nonopt_end, optind);
                    nonopt_start += consumed;
                    nonopt_end = optind;
                }
                save_getopt_state(optind_slot, optind, 0, nonopt_start, nonopt_end);
                return code;
            }
        }
        cursor = 1;
    }

    let current_address = memory.read_u32(argv + optind as u32 * 4);
    let current_bytes = read_guest_cbytes(current_address);
    let option_byte = current_bytes[cursor];
    cursor += 1;

    let result = match find_short_option(spec_bytes, option_byte) {
        None => {
            memory.write_u32(optopt_slot, u32::from(option_byte));
            if cursor >= current_bytes.len() {
                optind += 1;
                cursor = 0;
            }
            i32::from(b'?')
        }
        Some(NO_ARGUMENT) => {
            if cursor >= current_bytes.len() {
                optind += 1;
                cursor = 0;
            }
            i32::from(option_byte)
        }
        Some(OPTIONAL_ARGUMENT) => {
            if cursor < current_bytes.len() {
                memory.write_u32(optarg_slot, current_address + cursor as u32);
            }
            optind += 1;
            cursor = 0;
            i32::from(option_byte)
        }
        Some(_) => {
            if cursor < current_bytes.len() {
                memory.write_u32(optarg_slot, current_address + cursor as u32);
                optind += 1;
                cursor = 0;
                i32::from(option_byte)
            } else if optind + 1 < argc {
                let next_argument = memory.read_u32(argv + (optind as u32 + 1) * 4);
                memory.write_u32(optarg_slot, next_argument);
                optind += 2;
                cursor = 0;
                i32::from(option_byte)
            } else {
                memory.write_u32(optopt_slot, u32::from(option_byte));
                optind += 1;
                cursor = 0;
                missing_result
            }
        }
    };

    if cursor == 0 && matches!(ordering, OrderingMode::Permute) && nonopt_start != -1 && nonopt_end != -1 {
        let consumed = optind - nonopt_end;
        permute_args(argv, nonopt_start, nonopt_end, optind);
        nonopt_start += consumed;
        nonopt_end = optind;
    }
    save_getopt_state(optind_slot, optind, cursor, nonopt_start, nonopt_end);
    result
}

fn save_getopt_state(optind_slot: u32, optind: i32, char_offset: usize, nonopt_start: i32, nonopt_end: i32) {
    mem().write_u32(optind_slot, optind as u32);
    shared().state.getopt = GetoptState {
        char_offset,
        nonopt_start,
        nonopt_end,
    };
}

fn is_option_argument(argv: u32, index: i32) -> bool {
    let address = mem().read_u32(argv + index as u32 * 4);
    if address == 0 {
        return false;
    }
    let bytes = read_guest_cbytes(address);
    bytes.starts_with(b"-") && bytes.len() > 1
}

/// Rotates `[nonopt_start..nonopt_end)` past `[nonopt_end..optind)` inside guest `argv`.
fn permute_args(argv: u32, nonopt_start: i32, nonopt_end: i32, optind: i32) {
    if nonopt_start < 0 || nonopt_end <= nonopt_start || optind <= nonopt_end {
        return;
    }
    let memory = mem();
    let count = (optind - nonopt_start) as usize;
    let split = (nonopt_end - nonopt_start) as usize;
    let mut pointers: Vec<u32> = (0..count)
        .map(|index| memory.read_u32(argv + (nonopt_start as u32 + index as u32) * 4))
        .collect();
    pointers.rotate_left(split);
    for (index, pointer) in pointers.into_iter().enumerate() {
        memory.write_u32(argv + (nonopt_start as u32 + index as u32) * 4, pointer);
    }
}

fn find_short_option(spec: &[u8], option: u8) -> Option<i32> {
    if option == b':' || option == b';' {
        return None;
    }
    for (index, &byte) in spec.iter().enumerate() {
        if byte == option {
            if spec.get(index + 1) == Some(&b':') {
                if spec.get(index + 2) == Some(&b':') {
                    return Some(OPTIONAL_ARGUMENT);
                }
                return Some(REQUIRED_ARGUMENT);
            }
            return Some(NO_ARGUMENT);
        }
    }
    None
}

fn read_long_options(address: u32) -> Vec<LongOption> {
    let mut table = Vec::new();
    let memory = mem();
    let mut offset = 0u32;
    loop {
        let entry = address + offset * OPTION_STRUCT_BYTES;
        let name_address = memory.read_u32(entry);
        let has_argument = memory.read_u32(entry + 4) as i32;
        let flag_address = memory.read_u32(entry + 8);
        let value = memory.read_u32(entry + 12) as i32;
        if name_address == 0 && has_argument == 0 && flag_address == 0 && value == 0 {
            break;
        }
        if name_address != 0 {
            table.push(LongOption {
                name: read_guest_cbytes(name_address),
                has_argument,
                flag_address,
                value,
            });
        }
        offset += 1;
    }
    table
}

#[allow(clippy::too_many_arguments)]
fn match_long_option(
    argc: i32,
    argv: u32,
    optind: &mut i32,
    current_address: u32,
    prefix_length: usize,
    candidate: &[u8],
    long_options: u32,
    long_index: u32,
    optarg_slot: u32,
    optopt_slot: u32,
    missing_result: i32,
    allow_short_fallback: bool,
    short_spec: &[u8],
) -> Option<i32> {
    let (name_part, inline_value_offset) = match candidate.iter().position(|&byte| byte == b'=') {
        Some(position) => (&candidate[..position], Some(prefix_length + position + 1)),
        None => (candidate, None),
    };
    // Under getopt_long_only, a bare single-letter valid short option takes precedence over long matching.
    if allow_short_fallback
        && inline_value_offset.is_none()
        && name_part.len() == 1
        && find_short_option(short_spec, name_part[0]).is_some()
    {
        return None;
    }
    let options = read_long_options(long_options);
    let mut exact_match: Option<usize> = None;
    let mut prefix_match: Option<usize> = None;
    let mut ambiguous = false;
    for (index, option) in options.iter().enumerate() {
        if option.name == name_part {
            exact_match = Some(index);
            break;
        }
        if option.name.starts_with(name_part) {
            if prefix_match.is_some() {
                ambiguous = true;
            } else {
                prefix_match = Some(index);
            }
        }
    }
    let matched_index = match (exact_match, prefix_match, ambiguous) {
        (Some(index), _, _) => Some(index),
        (None, Some(index), false) => Some(index),
        (None, _, true) => {
            *optind += 1;
            mem().write_u32(optopt_slot, 0);
            return Some(i32::from(b'?'));
        }
        (None, None, false) => None,
    };
    let Some(index) = matched_index else {
        if allow_short_fallback && (candidate.len() == 1 || find_short_option(short_spec, candidate[0]).is_some()) {
            return None;
        }
        *optind += 1;
        mem().write_u32(optopt_slot, 0);
        return Some(i32::from(b'?'));
    };

    let option = &options[index];
    let memory = mem();
    *optind += 1;
    match option.has_argument {
        NO_ARGUMENT => {
            if inline_value_offset.is_some() {
                memory.write_u32(optopt_slot, option.value as u32);
                return Some(i32::from(b'?'));
            }
        }
        REQUIRED_ARGUMENT => {
            if let Some(offset) = inline_value_offset {
                memory.write_u32(optarg_slot, current_address + offset as u32);
            } else if *optind < argc {
                let next_argument = memory.read_u32(argv + (*optind as u32) * 4);
                memory.write_u32(optarg_slot, next_argument);
                *optind += 1;
            } else {
                memory.write_u32(optopt_slot, option.value as u32);
                return Some(missing_result);
            }
        }
        OPTIONAL_ARGUMENT => {
            if let Some(offset) = inline_value_offset {
                memory.write_u32(optarg_slot, current_address + offset as u32);
            }
        }
        _ => {}
    }
    if long_index != 0 {
        memory.write_u32(long_index, index as u32);
    }
    if option.flag_address != 0 {
        memory.write_u32(option.flag_address, option.value as u32);
        Some(0)
    } else {
        Some(option.value)
    }
}
