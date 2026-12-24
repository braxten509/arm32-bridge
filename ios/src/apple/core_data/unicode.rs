//! The `libicucore` calls games make, answered by the host's own ICU.
//!
//! Used by `crate::apple::register`. Apple's `libicucore` is ICU, and both Android (from version
//! 12, our oldest) and ARM64 Linux ship ICU with the same C types, constants, error codes and
//! public struct layouts. Uses `crate::loader::symbols`.
//!
//! These are the character facts, case mapping, text breaking, normalisation and `UText` calls.
//!
//! Main parts, in order: constants and function types, `register`, the stand-ins for the few calls
//! that would answer differently from an iPhone, and the search for the host's ICU.

use std::ffi::{c_char, c_void, CString};
use std::sync::OnceLock;

use crate::loader::symbols::Registry;

/// The locale an iPhone's ICU uses when a game names none: `NSLocale`'s `currentLocale` here.
const DEFAULT_LOCALE: &std::ffi::CStr = c"en_US";

/// The calls whose behaviour and C types are the same on the host, registered as they are.
const SAME_AS_APPLE: [&str; 15] = [
    "u_charAge",
    "u_charName",
    "u_getIntPropertyValue",
    "u_getNumericValue",
    "ubrk_close",
    "ubrk_following",
    "ubrk_preceding",
    "ubrk_setText",
    "ubrk_setUText",
    "unorm2_getNFCInstance",
    "unorm2_normalize",
    "unorm2_spanQuickCheckYes",
    "utext_close",
    "utext_openUChars",
    "utext_openUTF8",
];

/// ICU's major versions that Linux puts after library and function names.
const LINUX_VERSIONS: std::ops::Range<u32> = 49..120;

type CaseMap = unsafe extern "C" fn(*mut u16, i32, *const u16, i32, *const c_char, *mut i32) -> i32;
type TitleMap = unsafe extern "C" fn(*mut u16, i32, *const u16, i32, *mut c_void, *const c_char, *mut i32) -> i32;
type OpenBreaker = unsafe extern "C" fn(i32, *const c_char, *const u16, i32, *mut i32) -> *mut c_void;
type HasProperty = unsafe extern "C" fn(i32, i32) -> i8;
type HasBoundary = unsafe extern "C" fn(*const c_void, i32) -> i8;

/// The host functions that need a stand-in in front of them.
struct Wrapped {
    lower: CaseMap,
    upper: CaseMap,
    title: TitleMap,
    open_breaker: OpenBreaker,
    has_property: HasProperty,
    has_boundary: HasBoundary,
}

/// The host's ICU library and the ending its function names carry ("" on Android).
struct HostIcu {
    library: *mut c_void,
    ending: String,
}

static WRAPPED: OnceLock<Wrapped> = OnceLock::new();

/// Registers the ICU functions the host's library has.
pub fn register(registry: &mut Registry) {
    let Some(host) = HostIcu::open() else {
        crate::log!("ICU: the host's library was not found; its functions are left out");
        return;
    };
    for name in SAME_AS_APPLE {
        if let Some(address) = host.address(name) {
            registry.function(name, address);
        }
    }
    let Some(wrapped) = host.wrapped() else {
        crate::log!("ICU: the host's library lacks case mapping or character properties");
        return;
    };
    WRAPPED.get_or_init(|| wrapped);
    registry.function("u_strToLower", to_lower as usize);
    registry.function("u_strToUpper", to_upper as usize);
    registry.function("u_strToTitle", to_title as usize);
    registry.function("ubrk_open", open_breaker as usize);
    registry.function("u_hasBinaryProperty", has_binary_property as usize);
    registry.function("unorm2_hasBoundaryBefore", has_boundary_before as usize);
}

/// The host functions behind the stand-ins; only registered stand-ins call this.
fn wrapped() -> &'static Wrapped {
    WRAPPED
        .get()
        .expect("ICU stand-ins are registered after the host functions are found")
}

/// A game's locale, or the iPhone's default one when it passes null (not the host's).
fn locale_or_default(locale: *const c_char) -> *const c_char {
    if locale.is_null() {
        DEFAULT_LOCALE.as_ptr()
    } else {
        locale
    }
}

unsafe extern "C" fn to_lower(
    destination: *mut u16,
    capacity: i32,
    source: *const u16,
    length: i32,
    locale: *const c_char,
    status: *mut i32,
) -> i32 {
    let locale = locale_or_default(locale);
    (wrapped().lower)(destination, capacity, source, length, locale, status)
}

unsafe extern "C" fn to_upper(
    destination: *mut u16,
    capacity: i32,
    source: *const u16,
    length: i32,
    locale: *const c_char,
    status: *mut i32,
) -> i32 {
    let locale = locale_or_default(locale);
    (wrapped().upper)(destination, capacity, source, length, locale, status)
}

unsafe extern "C" fn to_title(
    destination: *mut u16,
    capacity: i32,
    source: *const u16,
    length: i32,
    title_breaker: *mut c_void,
    locale: *const c_char,
    status: *mut i32,
) -> i32 {
    let locale = locale_or_default(locale);
    (wrapped().title)(destination, capacity, source, length, title_breaker, locale, status)
}

unsafe extern "C" fn open_breaker(
    kind: i32,
    locale: *const c_char,
    text: *const u16,
    length: i32,
    status: *mut i32,
) -> *mut c_void {
    (wrapped().open_breaker)(kind, locale_or_default(locale), text, length, status)
}

/// `UBool` is one byte; Apple's callers expect it widened to the whole register.
unsafe extern "C" fn has_binary_property(character: i32, property: i32) -> i32 {
    i32::from((wrapped().has_property)(character, property) != 0)
}

unsafe extern "C" fn has_boundary_before(normalizer: *const c_void, character: i32) -> i32 {
    i32::from((wrapped().has_boundary)(normalizer, character) != 0)
}

impl HostIcu {
    /// Android's public `libicu.so` has plain names; Linux's `libicuuc` adds its major version.
    fn open() -> Option<HostIcu> {
        if cfg!(target_os = "android") {
            let library = open_library("libicu.so")?;
            return Some(HostIcu {
                library,
                ending: String::new(),
            });
        }
        LINUX_VERSIONS.rev().find_map(|version| {
            let library = open_library(&format!("libicuuc.so.{version}"))?;
            let host = HostIcu {
                library,
                ending: format!("_{version}"),
            };
            host.address("u_charAge").map(|_| host)
        })
    }

    fn address(&self, name: &str) -> Option<usize> {
        let symbol = CString::new(format!("{name}{}", self.ending)).ok()?;
        let address = unsafe { libc::dlsym(self.library, symbol.as_ptr()) } as usize;
        (address != 0).then_some(address)
    }

    fn wrapped(&self) -> Option<Wrapped> {
        // Each address is the C function of that name, whose type ICU's headers give.
        unsafe {
            Some(Wrapped {
                lower: std::mem::transmute::<usize, CaseMap>(self.address("u_strToLower")?),
                upper: std::mem::transmute::<usize, CaseMap>(self.address("u_strToUpper")?),
                title: std::mem::transmute::<usize, TitleMap>(self.address("u_strToTitle")?),
                open_breaker: std::mem::transmute::<usize, OpenBreaker>(self.address("ubrk_open")?),
                has_property: std::mem::transmute::<usize, HasProperty>(self.address("u_hasBinaryProperty")?),
                has_boundary: std::mem::transmute::<usize, HasBoundary>(self.address("unorm2_hasBoundaryBefore")?),
            })
        }
    }
}

/// Opens a host library for the rest of the run.
fn open_library(name: &str) -> Option<*mut c_void> {
    let name = CString::new(name).ok()?;
    let library = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    (!library.is_null()).then_some(library)
}
