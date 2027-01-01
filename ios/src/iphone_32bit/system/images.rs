//! Darwin `dyld` image queries, `dladdr`, and armv7 frame-pointer `backtrace` support.
//!
//! Used by `super::register` and tested by `crate::iphone_32bit::system_tests`. Uses
//! `arm32_bridge::engine::{memory, runtime}` and `super::super::{main_image, main_image_span}`.
//!
//! Main parts, in order: armv7 register constants, `register` (`_dyld_*`, `dyld_stub_binder`,
//! `dladdr`, `backtrace`, `backtrace_symbols`), and private frame-walking and formatting helpers.

use arm32_bridge::engine::memory;
use arm32_bridge::engine::runtime::{call_guest, mem, stop_with_fault, ArgSource, GuestCpu, Ret, Uc};
use arm32_bridge::handler;

use super::super::{alloc, cstring_permanent, function, main_image, main_image_span};

const FRAME_POINTER_REGISTER: usize = 7;
const LINK_REGISTER: usize = 14;
const CPU_TYPE_ARM: u32 = 12;
const CPU_SUBTYPE_ARMV7: u32 = 9;
const NX_LITTLE_ENDIAN: u32 = 1;
const NX_ARCH_INFO_SIZE: u32 = 20;

/// Apple's 32-bit `mach_header`, `segment_command` and `section`.
const HEADER_BYTES: u32 = 28;
const COMMAND_COUNT_OFFSET: u32 = 16;
const SEGMENT_COMMAND: u32 = 1;
const SEGMENT_NAME_OFFSET: u32 = 8;
const SECTION_COUNT_OFFSET: u32 = 48;
const SEGMENT_COMMAND_BYTES: u32 = 56;
const SECTION_BYTES: u32 = 68;
const NAME_BYTES: u32 = 16;

/// Registers Darwin `dyld` image inspection, `dladdr`, and `backtrace` C functions.
pub(super) fn register() {
    // dyld's view of loaded images: only the main 32-bit executable.
    function(
        "_dyld_register_func_for_add_image",
        handler!(|uc, args| {
            let callback = args.u32();
            if let Some(&(header, slide, _)) = main_image() {
                if let Err(error) = call_guest(uc, callback, &[header, slide]) {
                    stop_with_fault(uc, error);
                }
            }
            Ret::Void
        })
        .unwrap(),
    );
    function(
        "_dyld_register_func_for_remove_image",
        handler!(|uc, args| Ret::Void).unwrap(),
    );
    function(
        "_dyld_image_count",
        handler!(|uc, args| Ret::U32(main_image().is_some() as u32)).unwrap(),
    );
    function(
        "_dyld_get_image_header",
        handler!(|uc, args| Ret::U32(if args.u32() == 0 {
            main_image().map_or(0, |image| image.0)
        } else {
            0
        }))
        .unwrap(),
    );
    function(
        "_dyld_get_image_vmaddr_slide",
        handler!(|uc, args| Ret::U32(if args.u32() == 0 {
            main_image().map_or(0, |image| image.1)
        } else {
            0
        }))
        .unwrap(),
    );
    function(
        "_dyld_get_image_name",
        handler!(|uc, args| {
            let index = args.u32();
            match main_image() {
                Some((_, _, path)) if index == 0 => Ret::U32(cstring_permanent(path)),
                _ => Ret::U32(0),
            }
        })
        .unwrap(),
    );
    // Lazy pointers are all bound at load time, so dyld's lazy binder is never reached.
    function(
        "dyld_stub_binder",
        handler!(|uc, args| {
            stop_with_fault(
                uc,
                "dyld_stub_binder was called: a lazy pointer was not bound at load time".into(),
            );
            Ret::Void
        })
        .unwrap(),
    );
    function(
        "backtrace",
        handler!(|uc, args| {
            let (buffer, size) = (args.u32(), args.u32());
            Ret::U32(backtrace(uc, buffer, size))
        })
        .unwrap(),
    );
    function(
        "backtrace_symbols",
        handler!(|uc, args| {
            let (addresses, count) = (args.u32(), args.u32());
            Ret::U32(backtrace_symbols(addresses, count as i32))
        })
        .unwrap(),
    );
    // dladdr(address, Dl_info *{ fname, fbase, sname, saddr }): reports the main image without symbols.
    function(
        "dladdr",
        handler!(|uc, args| {
            let (address, info) = (args.u32(), args.u32());
            let Some((header, path)) = image_of(address) else {
                return Ret::U32(0);
            };
            for (i, word) in [cstring_permanent(&path), header, 0, 0].iter().enumerate() {
                mem().write_u32(info + i as u32 * 4, *word);
            }
            Ret::U32(1)
        })
        .unwrap(),
    );
    // getsectbynamefromheader(header, segment, section): the section's own record in the header, or null.
    function(
        "getsectbynamefromheader",
        handler!(|uc, args| {
            let (header, segment, section) = (args.u32(), args.u32(), args.u32());
            if header == 0 || segment == 0 || section == 0 {
                return Ret::U32(0);
            }
            Ret::U32(section_record(header, segment, section).unwrap_or(0))
        })
        .unwrap(),
    );
    function("NSVersionOfLinkTimeLibrary", |_uc, _args| Ret::U32(u32::MAX));
    function(
        "NXGetLocalArchInfo",
        handler!(|_uc, _args| Ret::U32(local_arch_info())).unwrap(),
    );
}

/// Walks a 32-bit header's segments for the section with these names (up to 16 letters each).
fn section_record(header: u32, segment: u32, section: u32) -> Option<u32> {
    let memory = mem();
    let same = |at: u32, wanted: u32| {
        for letter in 0..NAME_BYTES {
            let (one, other) = (memory.read_u8(at + letter), memory.read_u8(wanted + letter));
            if one != other {
                return false;
            }
            if one == 0 {
                break;
            }
        }
        true
    };
    let mut command = header + HEADER_BYTES;
    for _ in 0..memory.read_u32(header + COMMAND_COUNT_OFFSET) {
        if memory.read_u32(command) == SEGMENT_COMMAND && same(command + SEGMENT_NAME_OFFSET, segment) {
            let count = memory.read_u32(command + SECTION_COUNT_OFFSET);
            let mut sections = (0..count).map(|index| command + SEGMENT_COMMAND_BYTES + index * SECTION_BYTES);
            if let Some(found) = sections.find(|&record| same(record, section)) {
                return Some(found);
            }
        }
        command += memory.read_u32(command + 4);
    }
    None
}

/// Returns a permanent 32-bit `NXArchInfo` describing Apple armv7.
fn local_arch_info() -> u32 {
    static INFO: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *INFO.get_or_init(|| {
        let block = super::super::alloc_permanent(NX_ARCH_INFO_SIZE, 4);
        let name = cstring_permanent("armv7");
        let description = cstring_permanent("ARMv7");
        let memory = mem();
        memory.write_u32(block, name);
        memory.write_u32(block + 4, CPU_TYPE_ARM);
        memory.write_u32(block + 8, CPU_SUBTYPE_ARMV7);
        memory.write_u32(block + 12, NX_LITTLE_ENDIAN);
        memory.write_u32(block + 16, description);
        block
    })
}

/// Returns `(header_address, path)` when guest `address` lies inside the main loaded image.
fn image_of(address: u32) -> Option<(u32, String)> {
    let (start, end) = main_image_span()?;
    let (header, _, path) = main_image()?;
    (start..end).contains(&address).then(|| (*header, path.clone()))
}

/// Walks Apple armv7's `r7` frame chain (`{ saved_r7, lr }`), writing up to `size` return addresses.
fn backtrace(uc: &Uc, buffer: u32, size: u32) -> u32 {
    let memory = mem();
    let readable = |at: u32| {
        at.is_multiple_of(4)
            && memory::layout()
                .regions
                .iter()
                .any(|&(from, to, _)| from <= at && at.checked_add(8).is_some_and(|end| end <= to))
    };
    let mut count = 0;
    let add = |address: u32, count: &mut u32| {
        memory.write_u32(buffer + *count * 4, address);
        *count += 1;
    };
    if size == 0 {
        return 0;
    }
    add(uc.reg(LINK_REGISTER), &mut count);
    let mut frame = uc.reg(FRAME_POINTER_REGISTER);
    while count < size && frame != 0 && readable(frame) {
        let (next, address) = (memory.read_u32(frame), memory.read_u32(frame + 4));
        if address == 0 {
            break;
        }
        add(address, &mut count);
        if next <= frame {
            break;
        }
        frame = next;
    }
    count
}

/// Formats `count` return addresses into one heap-allocated Apple backtrace symbol table.
fn backtrace_symbols(addresses: u32, count: i32) -> u32 {
    if count <= 0 {
        return 0;
    }
    let memory = mem();
    let lines: Vec<String> = (0..count as u32)
        .map(|i| {
            let address = memory.read_u32(addresses + i * 4);
            let (image, base) = match image_of(address) {
                Some((header, path)) => (path.rsplit('/').next().unwrap_or("").to_string(), header),
                None => ("???".to_string(), 0),
            };
            format!(
                "{i:<4}{image:<35} 0x{address:08x} 0x{base:x} + {}",
                address.wrapping_sub(base)
            )
        })
        .collect();
    let table = count as u32 * 4;
    let total = table + lines.iter().map(|line| line.len() as u32 + 1).sum::<u32>();
    let block = alloc(total);
    let mut text = block + table;
    for (i, line) in lines.iter().enumerate() {
        memory.write_u32(block + i as u32 * 4, text);
        memory.write_bytes(text, line.as_bytes());
        memory.write_u8(text + line.len() as u32, 0);
        text += line.len() as u32 + 1;
    }
    block
}
