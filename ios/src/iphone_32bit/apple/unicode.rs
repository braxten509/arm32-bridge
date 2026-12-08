//! Exposes the system ICU case mapping and character categories to ARM32 games.
//! The host ICU takes UTF-16, so strings and Unicode scalars can use guest memory directly.
//! Android exports plain names, while many Linux distributions add the ICU major version.

use std::ffi::CString;
use std::sync::OnceLock;

use arm32_bridge::engine::memory::{layout, readable_region_end};
use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret, Uc};

type CaseMap = unsafe extern "C" fn(*mut u16, i32, *const u16, i32, *const libc::c_char, *mut i32) -> i32;

/// Registers the available ICU entry points without a hard link to a particular ICU version.
pub fn register() {
    for (name, handler) in [
        ("u_charType", category as arm32_bridge::engine::runtime::Handler),
        ("u_tolower", lowercase_character),
        ("u_toupper", uppercase_character),
        ("u_strToLower", lowercase_string),
        ("u_strToUpper", uppercase_string),
    ] {
        if resolve(name) != 0 {
            super::super::function(name, handler);
        }
    }
}

fn resolve(name: &str) -> usize {
    static LIBRARY: OnceLock<usize> = OnceLock::new();
    let handle = *LIBRARY.get_or_init(|| {
        let library = if cfg!(target_os = "android") {
            c"libicu.so"
        } else {
            c"libicuuc.so"
        };
        unsafe { libc::dlopen(library.as_ptr(), libc::RTLD_LOCAL | libc::RTLD_NOW) as usize }
    }) as *mut libc::c_void;
    if handle.is_null() {
        return 0;
    }
    let plain = CString::new(name).unwrap();
    let address = unsafe { libc::dlsym(handle, plain.as_ptr()) } as usize;
    if address != 0 || cfg!(target_os = "android") {
        return address;
    }
    // Upstream ICU has used major-version suffixes since ICU 49.
    (49..100)
        .rev()
        .find_map(|major| {
            let versioned = CString::new(format!("{name}_{major}")).unwrap();
            let address = unsafe { libc::dlsym(handle, versioned.as_ptr()) } as usize;
            (address != 0).then_some(address)
        })
        .unwrap_or(0)
}

fn category(_engine: &mut Uc, arguments: &mut Args) -> Ret {
    static FUNCTION: OnceLock<usize> = OnceLock::new();
    let function: unsafe extern "C" fn(i32) -> i8 =
        unsafe { std::mem::transmute(*FUNCTION.get_or_init(|| resolve("u_charType"))) };
    Ret::U32(unsafe { function(arguments.i32()) } as u32)
}

fn lowercase_character(_engine: &mut Uc, arguments: &mut Args) -> Ret {
    static FUNCTION: OnceLock<usize> = OnceLock::new();
    let function: unsafe extern "C" fn(i32) -> i32 =
        unsafe { std::mem::transmute(*FUNCTION.get_or_init(|| resolve("u_tolower"))) };
    Ret::U32(unsafe { function(arguments.i32()) } as u32)
}

fn uppercase_character(_engine: &mut Uc, arguments: &mut Args) -> Ret {
    static FUNCTION: OnceLock<usize> = OnceLock::new();
    let function: unsafe extern "C" fn(i32) -> i32 =
        unsafe { std::mem::transmute(*FUNCTION.get_or_init(|| resolve("u_toupper"))) };
    Ret::U32(unsafe { function(arguments.i32()) } as u32)
}

fn lowercase_string(_engine: &mut Uc, arguments: &mut Args) -> Ret {
    static FUNCTION: OnceLock<usize> = OnceLock::new();
    let function: CaseMap = unsafe { std::mem::transmute(*FUNCTION.get_or_init(|| resolve("u_strToLower"))) };
    map_string(function, arguments)
}

fn uppercase_string(_engine: &mut Uc, arguments: &mut Args) -> Ret {
    static FUNCTION: OnceLock<usize> = OnceLock::new();
    let function: CaseMap = unsafe { std::mem::transmute(*FUNCTION.get_or_init(|| resolve("u_strToUpper"))) };
    map_string(function, arguments)
}

fn map_string(function: CaseMap, arguments: &mut Args) -> Ret {
    const ILLEGAL_ARGUMENT: u32 = 1;
    const STATUS_SIZE: u32 = std::mem::size_of::<i32>() as u32;
    let memory = mem();
    let destination = arguments.u32();
    let capacity = arguments.i32();
    let source = arguments.u32();
    let length = arguments.i32();
    let locale = arguments.u32();
    let error = arguments.u32();
    if !writable(error, u64::from(STATUS_SIZE)) {
        return Ret::U32(0);
    }
    if memory.read_u32(error) as i32 > 0 {
        return Ret::U32(0);
    }
    let invalid = || {
        memory.write_u32(error, ILLEGAL_ARGUMENT);
        Ret::U32(0)
    };
    if capacity < 0 || !destination.is_multiple_of(2) || (capacity > 0 && !writable(destination, (capacity as u64) * 2))
    {
        return invalid();
    }
    let Some(source_end) = readable_region_end(source).filter(|_| source.is_multiple_of(2)) else {
        return invalid();
    };
    let available = (source_end - source) / 2;
    let length = if length == -1 {
        let Some(length) = (0..available).find(|index| memory.read_u16(source + index * 2) == 0) else {
            return invalid();
        };
        length as i32
    } else if length >= 0 && length as u32 <= available {
        length
    } else {
        return invalid();
    };
    let locale = if locale == 0 {
        None
    } else {
        let Some(end) = readable_region_end(locale) else {
            return invalid();
        };
        let mut bytes = Vec::new();
        for address in locale..end {
            let byte = memory.read_u8(address);
            if byte == 0 {
                break;
            }
            bytes.push(byte);
        }
        if bytes.len() == (end - locale) as usize {
            return invalid();
        }
        Some(CString::new(bytes).unwrap())
    };
    let mut status = memory.read_u32(error) as i32;
    let result = unsafe {
        function(
            if capacity == 0 {
                std::ptr::null_mut()
            } else {
                memory.host(destination).cast()
            },
            capacity,
            memory.host(source).cast(),
            length,
            locale.as_ref().map_or(std::ptr::null(), |value| value.as_ptr()),
            &mut status,
        )
    };
    memory.write_u32(error, status as u32);
    Ret::U32(result as u32)
}

fn writable(address: u32, length: u64) -> bool {
    let end = u64::from(address) + length;
    address != 0 && end <= u64::from(u32::MAX) && layout().mapped_writable(address, end)
}
