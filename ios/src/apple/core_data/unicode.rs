//! The `libicucore` calls games make, answered by the host's own ICU.
//!
//! Used by `crate::apple::register` and, for the library itself, `super::text_rules`. Apple's `libicucore` is ICU, and both Android (from version
//! 12, our oldest) and ARM64 Linux ship ICU with the same C types, constants, error codes and
//! public struct layouts. Uses `super::unicode_calls` (the rest of the library) and `crate::loader::symbols`.
//!
//! These are the character facts, case mapping, text breaking, normalisation and `UText` calls.
//!
//! Main parts, in order: constants and function types, `register`, the stand-ins for the few calls
//! that would answer differently from an iPhone, and the search for the host's ICU.

use std::ffi::{c_char, c_void, CString};
use std::sync::OnceLock;

use super::{
    unicode_calendar, unicode_calls, unicode_collation, unicode_converters, unicode_dates, unicode_domain_names,
    unicode_locale_helpers, unicode_numbers, unicode_plurals, unicode_resources, unicode_time_zones,
};
use crate::loader::symbols::Registry;

/// The locale an iPhone's ICU uses when a game names none: `NSLocale`'s `currentLocale` here.
pub(super) const DEFAULT_LOCALE: &std::ffi::CStr = c"en_US";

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

/// The host's ICU libraries and the ending their function names carry ("" on Android).
pub(super) struct HostIcu {
    libraries: Vec<usize>,
    ending: String,
}

static WRAPPED: OnceLock<Wrapped> = OnceLock::new();

/// Registers the ICU functions the host's library has, plus pure-Rust UTS #46 and CLDR formatters.
pub fn register(registry: &mut Registry) {
    unicode_domain_names::register(registry);
    let host = HostIcu::shared();
    unicode_calendar::register(registry);
    unicode_time_zones::register(registry);
    unicode_dates::register(registry);
    unicode_numbers::register(registry);
    unicode_plurals::register(registry);
    unicode_converters::register(registry);
    let Some(host) = host else {
        unicode_locale_helpers::register(registry, None);
        unicode_collation::register(registry, None);
        unicode_resources::register(registry, None);
        crate::log!("ICU: the host's library was not found; host-backed functions are left out");
        return;
    };
    for name in SAME_AS_APPLE {
        if let Some(address) = host.address(name) {
            registry.function(name, address);
        }
    }
    unicode_calls::register(registry, host);
    unicode_locale_helpers::register(registry, Some(host));
    unicode_collation::register(registry, Some(host));
    // Registered after `unicode_calls` so the hybrid `uenum_*` wrapper covers both Rust and host enums.
    unicode_resources::register(registry, Some(host));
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
    /// The host's ICU, opened once for the whole run.
    pub(super) fn shared() -> Option<&'static HostIcu> {
        static HOST: OnceLock<Option<HostIcu>> = OnceLock::new();
        HOST.get_or_init(HostIcu::open).as_ref()
    }

    /// The host's function of this name.
    pub(super) fn address(&self, name: &str) -> Option<usize> {
        let symbol = CString::new(format!("{name}{}", self.ending)).ok()?;
        self.libraries
            .iter()
            .map(|&library| unsafe { libc::dlsym(library as *mut c_void, symbol.as_ptr()) } as usize)
            .find(|&address| address != 0)
    }

    /// Android's public `libicu.so` has everything under plain names. Linux splits ICU into
    /// `libicuuc` and `libicui18n` (alphabetical order) and adds the major version to each name.
    fn open() -> Option<HostIcu> {
        if cfg!(target_os = "android") {
            return Some(HostIcu {
                libraries: vec![open_library("libicu.so")?],
                ending: String::new(),
            });
        }
        LINUX_VERSIONS.rev().find_map(|version| {
            let common = open_library(&format!("libicuuc.so.{version}"))?;
            let order = open_library(&format!("libicui18n.so.{version}"));
            let host = HostIcu {
                libraries: std::iter::once(common).chain(order).collect(),
                ending: format!("_{version}"),
            };
            host.address("u_charAge").map(|_| host)
        })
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

/// The host's calls that find where lines may end, and a breaker of this thread's own.
struct LineBreaker {
    breaker: *mut c_void,
    set_text: extern "C" fn(*mut c_void, *const u16, i32, *mut i32),
    first: extern "C" fn(*mut c_void) -> i32,
    next: extern "C" fn(*mut c_void) -> i32,
    status: extern "C" fn(*mut c_void) -> i32,
}

impl LineBreaker {
    fn open() -> Option<LineBreaker> {
        /// `UBRK_LINE`
        const LINES: i32 = 2;
        let host = HostIcu::shared()?;
        let [open, set_text, first, next, status] = [
            "ubrk_open",
            "ubrk_setText",
            "ubrk_first",
            "ubrk_next",
            "ubrk_getRuleStatus",
        ]
        .map(|name| host.address(name));
        let mut error = 0;
        // Each address is the C function of that name, whose type ICU's headers give.
        unsafe {
            let open = std::mem::transmute::<usize, OpenBreaker>(open?);
            let breaker = open(LINES, DEFAULT_LOCALE.as_ptr(), std::ptr::null(), 0, &mut error);
            (!breaker.is_null() && error <= 0).then_some(())?;
            Some(LineBreaker {
                breaker,
                set_text: std::mem::transmute::<usize, extern "C" fn(*mut c_void, *const u16, i32, *mut i32)>(
                    set_text?,
                ),
                first: std::mem::transmute::<usize, extern "C" fn(*mut c_void) -> i32>(first?),
                next: std::mem::transmute::<usize, extern "C" fn(*mut c_void) -> i32>(next?),
                status: std::mem::transmute::<usize, extern "C" fn(*mut c_void) -> i32>(status?),
            })
        }
    }

    fn ends(&self, units: &[u16]) -> Vec<(usize, bool)> {
        /// From this on a rule's status means the line must end (`UBRK_LINE_HARD`).
        const HARD: i32 = 100;
        let mut error = 0;
        (self.set_text)(self.breaker, units.as_ptr(), units.len() as i32, &mut error);
        if error > 0 {
            return Vec::new();
        }
        (self.first)(self.breaker);
        let next = || usize::try_from((self.next)(self.breaker)).ok();
        std::iter::from_fn(next)
            .map(|end| (end, (self.status)(self.breaker) >= HARD))
            .collect()
    }
}

/// Where the lines of a text may end, and whether they must; None if the host has no ICU.
pub fn line_ends(units: &[u16]) -> Option<Vec<(usize, bool)>> {
    thread_local! {
        /// Making one reads the rules, so each thread keeps its own.
        static BREAKER: Option<LineBreaker> = LineBreaker::open();
    }
    let own = BREAKER.try_with(|breaker| breaker.as_ref().map(|breaker| breaker.ends(units)));
    // A thread already ending has let its own go.
    own.unwrap_or_else(|_| LineBreaker::open().map(|breaker| breaker.ends(units)))
}

/// A locale's name with the writing and country it most likely means: "ja" is "ja_Jpan_JP".
pub(crate) fn likely_locale(name: &str) -> Option<String> {
    type AddLikely = extern "C" fn(*const c_char, *mut c_char, i32, *mut i32) -> i32;
    let address = HostIcu::shared()?.address("uloc_addLikelySubtags")?;
    // The address is the C function of that name, whose type ICU's headers give.
    let add_likely = unsafe { std::mem::transmute::<usize, AddLikely>(address) };
    let name = CString::new(name).ok()?;
    let mut whole = [0u8; 160];
    let mut error = 0;
    let length = add_likely(name.as_ptr(), whole.as_mut_ptr().cast(), whole.len() as i32, &mut error);
    let written = whole.get(..usize::try_from(length).ok()?)?;
    (error <= 0).then(|| String::from_utf8_lossy(written).into_owned())
}

/// Opens a host library for the rest of the run.
fn open_library(name: &str) -> Option<usize> {
    let name = CString::new(name).ok()?;
    let library = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    (!library.is_null()).then_some(library as usize)
}
