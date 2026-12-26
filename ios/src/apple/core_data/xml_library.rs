//! libxml2, which iPhones ship and Android does not: reading, changing and writing XML and HTML.
//!
//! Many older games read their levels with it, through GDataXML, KissXML, cocos2d-x or by themselves.
//! The library is the real one (`vendor/libxml2`), so its structures, which games read directly, are
//! as they expect. Its memory comes from the game's heap: a game may free a text with plain `free`.
//!
//! Used by `crate::apple::register`. Uses `vendor/libxml2` (built by `ios/build/xml_library.rs`),
//! `crate::apple_system::{heap, libc}` and `crate::loader::{symbols, varargs}`.
//!
//! Main parts, in order: `register`, and the calls that take a format, whose further arguments Apple
//! puts on the stack.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

use crate::apple_system::heap;
use crate::apple_system::libc::variadic;
use crate::loader::symbols::Registry;
use crate::loader::varargs::{self, Args};

/// A line of `gamebridge_xml_exports`; the last one has no name.
#[repr(C)]
struct Export {
    name: *const c_char,
    address: *const c_void,
    is_data: c_int,
}

type Free = extern "C" fn(*mut c_void);
type Allocate = extern "C" fn(usize) -> *mut c_void;
type Resize = extern "C" fn(*mut c_void, usize) -> *mut c_void;
type Duplicate = extern "C" fn(*const c_char) -> *mut c_char;

extern "C" {
    static gamebridge_xml_exports: Export;
    fn xmlMemSetup(free: Free, allocate: Allocate, resize: Resize, duplicate: Duplicate) -> c_int;
}

/// Registers every public function and variable of the library.
pub fn register(registry: &mut Registry) {
    unsafe { xmlMemSetup(heap::free, heap::malloc, heap::realloc, duplicate) };
    let mut export = std::ptr::addr_of!(gamebridge_xml_exports);
    while let Some(name) = unsafe { (*export).name.as_ref() } {
        let name = unsafe { CStr::from_ptr(name) }.to_str().unwrap_or_default();
        let (address, is_data) = unsafe { ((*export).address as usize, (*export).is_data != 0) };
        if is_data {
            registry.data(name, address);
        } else {
            registry.function(name, address);
        }
        export = unsafe { export.add(1) };
    }
    register_formatted(registry);
}

extern "C" fn duplicate(text: *const c_char) -> *mut c_char {
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes_with_nul();
    let copy = heap::malloc(bytes.len()).cast::<u8>();
    if !copy.is_null() {
        unsafe { copy.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
    }
    copy.cast()
}

// ----- Calls with a format -----

fn written_out(format: *const c_char, slots: *const u64) -> CString {
    let format = unsafe { varargs::null_terminated_bytes(format) };
    let mut text = varargs::format(format, &mut Args::new(slots), false);
    text.retain(|&byte| byte != 0);
    CString::new(text).unwrap_or_default()
}

/// Each writes its text out and hands it to the call without a format. Apple's `va_list` is a pointer
/// to the arguments, just what the calls get from their entry, so the `V` ones are the same function.
macro_rules! formatted {
    ($(($plain:ident, $name:literal, $listed_name:literal, $entry:ident, $target:ident, $count:literal,
        [$($argument:ident),+])),+ $(,)?) => {
        extern "C" {
            $(fn $plain($($argument: usize,)+ text: *const c_char) -> c_int;)+
        }
        $(
            variadic!($entry, $count, $target);
            #[no_mangle]
            extern "C" fn $target($($argument: usize,)+ format: *const c_char, slots: *const u64) -> c_int {
                let text = written_out(format, slots);
                unsafe { $plain($($argument,)+ text.as_ptr()) }
            }
        )+
        fn register_writers(registry: &mut Registry) {
            $(
                registry.function($name, $entry as usize);
                registry.function($listed_name, $target as usize);
            )+
        }
    };
}

formatted!(
    (
        xmlTextWriterWriteComment,
        "xmlTextWriterWriteFormatComment",
        "xmlTextWriterWriteVFormatComment",
        ios_xml_comment,
        ios_xml_comment_impl,
        2,
        [writer]
    ),
    (
        xmlTextWriterWriteRaw,
        "xmlTextWriterWriteFormatRaw",
        "xmlTextWriterWriteVFormatRaw",
        ios_xml_raw,
        ios_xml_raw_impl,
        2,
        [writer]
    ),
    (
        xmlTextWriterWriteString,
        "xmlTextWriterWriteFormatString",
        "xmlTextWriterWriteVFormatString",
        ios_xml_string,
        ios_xml_string_impl,
        2,
        [writer]
    ),
    (
        xmlTextWriterWriteCDATA,
        "xmlTextWriterWriteFormatCDATA",
        "xmlTextWriterWriteVFormatCDATA",
        ios_xml_plain_part,
        ios_xml_plain_part_impl,
        2,
        [writer]
    ),
    (
        xmlTextWriterWriteElement,
        "xmlTextWriterWriteFormatElement",
        "xmlTextWriterWriteVFormatElement",
        ios_xml_element,
        ios_xml_element_impl,
        3,
        [writer, name]
    ),
    (
        xmlTextWriterWriteAttribute,
        "xmlTextWriterWriteFormatAttribute",
        "xmlTextWriterWriteVFormatAttribute",
        ios_xml_attribute,
        ios_xml_attribute_impl,
        3,
        [writer, name]
    ),
    (
        xmlTextWriterWritePI,
        "xmlTextWriterWriteFormatPI",
        "xmlTextWriterWriteVFormatPI",
        ios_xml_instruction,
        ios_xml_instruction_impl,
        3,
        [writer, name]
    ),
    (
        xmlTextWriterWriteElementNS,
        "xmlTextWriterWriteFormatElementNS",
        "xmlTextWriterWriteVFormatElementNS",
        ios_xml_named_element,
        ios_xml_named_element_impl,
        5,
        [writer, prefix, name, address]
    ),
    (
        xmlTextWriterWriteAttributeNS,
        "xmlTextWriterWriteFormatAttributeNS",
        "xmlTextWriterWriteVFormatAttributeNS",
        ios_xml_named_attribute,
        ios_xml_named_attribute_impl,
        5,
        [writer, prefix, name, address]
    ),
);

variadic!(ios_xml_print, 3, ios_xml_print_impl);

#[no_mangle]
extern "C" fn ios_xml_print_impl(buffer: *mut c_char, size: c_int, format: *const c_char, slots: *const u64) -> c_int {
    if buffer.is_null() || format.is_null() {
        return -1;
    }
    let text = written_out(format, slots);
    unsafe { varargs::write_bounded(buffer, size.max(0) as usize, text.as_bytes()) }
}

fn register_formatted(registry: &mut Registry) {
    register_writers(registry);
    registry.function("xmlStrPrintf", ios_xml_print as usize);
    registry.function("xmlStrVPrintf", ios_xml_print_impl as usize);
}
