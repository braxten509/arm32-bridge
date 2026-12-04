//! `AConfiguration` getters, setters, copying, and comparison calls for 32-bit Android games.
//!
//! Used by `super::host::handler` on Android builds. Uses `super::host` (`add`, `get`, `remove`),
//! `crate::engine::runtime`, and `libandroid.so`.
//!
//! Main parts, in order: `libandroid` FFI declarations and `handler` dispatch using helper macros
//! for integer getters, integer setters, and two-letter language/country buffers.

use std::ffi::c_void;

use super::host::{add, get, remove};
use crate::engine::runtime::{mem, ArgSource, Handler, Ret};
use crate::handler;

#[link(name = "android")]
extern "C" {
    fn AConfiguration_new() -> *mut c_void;
    fn AConfiguration_delete(config: *mut c_void);
    fn AConfiguration_fromAssetManager(config: *mut c_void, manager: *mut c_void);
    fn AConfiguration_copy(destination: *mut c_void, source: *mut c_void);
    fn AConfiguration_diff(first: *mut c_void, second: *mut c_void) -> i32;
    fn AConfiguration_match(base: *mut c_void, requested: *mut c_void) -> i32;
    fn AConfiguration_isBetterThan(base: *mut c_void, candidate: *mut c_void, requested: *mut c_void) -> i32;
    fn AConfiguration_getOrientation(config: *mut c_void) -> i32;
    fn AConfiguration_getLanguage(config: *mut c_void, out: *mut libc::c_char);
    fn AConfiguration_getCountry(config: *mut c_void, out: *mut libc::c_char);
    fn AConfiguration_getSdkVersion(config: *mut c_void) -> i32;
    fn AConfiguration_getDensity(config: *mut c_void) -> i32;
    fn AConfiguration_getKeyboard(config: *mut c_void) -> i32;
    fn AConfiguration_getKeysHidden(config: *mut c_void) -> i32;
    fn AConfiguration_getNavigation(config: *mut c_void) -> i32;
    fn AConfiguration_getNavHidden(config: *mut c_void) -> i32;
    fn AConfiguration_getTouchscreen(config: *mut c_void) -> i32;
    fn AConfiguration_getScreenSize(config: *mut c_void) -> i32;
    fn AConfiguration_getScreenLong(config: *mut c_void) -> i32;
    fn AConfiguration_getScreenWidthDp(config: *mut c_void) -> i32;
    fn AConfiguration_getScreenHeightDp(config: *mut c_void) -> i32;
    fn AConfiguration_getSmallestScreenWidthDp(config: *mut c_void) -> i32;
    fn AConfiguration_getLayoutDirection(config: *mut c_void) -> i32;
    fn AConfiguration_getUiModeType(config: *mut c_void) -> i32;
    fn AConfiguration_getUiModeNight(config: *mut c_void) -> i32;
    fn AConfiguration_getMcc(config: *mut c_void) -> i32;
    fn AConfiguration_getMnc(config: *mut c_void) -> i32;
    fn AConfiguration_setOrientation(config: *mut c_void, value: i32);
    fn AConfiguration_setLanguage(config: *mut c_void, language: *const libc::c_char);
    fn AConfiguration_setCountry(config: *mut c_void, country: *const libc::c_char);
    fn AConfiguration_setSdkVersion(config: *mut c_void, value: i32);
    fn AConfiguration_setDensity(config: *mut c_void, value: i32);
    fn AConfiguration_setKeyboard(config: *mut c_void, value: i32);
    fn AConfiguration_setKeysHidden(config: *mut c_void, value: i32);
    fn AConfiguration_setNavigation(config: *mut c_void, value: i32);
    fn AConfiguration_setNavHidden(config: *mut c_void, value: i32);
    fn AConfiguration_setTouchscreen(config: *mut c_void, value: i32);
    fn AConfiguration_setScreenSize(config: *mut c_void, value: i32);
    fn AConfiguration_setScreenLong(config: *mut c_void, value: i32);
    fn AConfiguration_setScreenWidthDp(config: *mut c_void, value: i32);
    fn AConfiguration_setScreenHeightDp(config: *mut c_void, value: i32);
    fn AConfiguration_setSmallestScreenWidthDp(config: *mut c_void, value: i32);
    fn AConfiguration_setLayoutDirection(config: *mut c_void, value: i32);
    fn AConfiguration_setUiModeType(config: *mut c_void, value: i32);
    fn AConfiguration_setUiModeNight(config: *mut c_void, value: i32);
    fn AConfiguration_setMcc(config: *mut c_void, value: i32);
    fn AConfiguration_setMnc(config: *mut c_void, value: i32);
}

/// Dispatches `AConfiguration_*` calls from guest code.
pub(super) fn handler(name: &str) -> Option<Handler> {
    macro_rules! config_int {
        ($function:ident) => {
            handler!(|uc, args| {
                let config = get(args.u32());
                Ret::U32(if config.is_null() {
                    0
                } else {
                    (unsafe { $function(config) }) as u32
                })
            })
        };
    }
    macro_rules! config_set_int {
        ($function:ident) => {
            handler!(|uc, args| {
                let (config, value) = (get(args.u32()), args.i32());
                if !config.is_null() {
                    unsafe { $function(config, value) };
                }
                Ret::Void
            })
        };
    }
    macro_rules! config_letters {
        ($function:ident) => {
            handler!(|uc, args| {
                let (config, out) = (get(args.u32()), args.u32());
                let mut letters = [0 as libc::c_char; 2];
                if !config.is_null() {
                    unsafe { $function(config, letters.as_mut_ptr()) };
                }
                if out != 0 {
                    mem().write_bytes(out, &[letters[0] as u8, letters[1] as u8]);
                }
                Ret::Void
            })
        };
    }
    macro_rules! config_set_letters {
        ($function:ident) => {
            handler!(|uc, args| {
                let (config, letters) = (get(args.u32()), args.u32());
                if !config.is_null() {
                    unsafe { $function(config, mem().host_or_null(letters).cast()) };
                }
                Ret::Void
            })
        };
    }
    match name {
        "AConfiguration_new" => handler!(|uc, args| Ret::U32(add(unsafe { AConfiguration_new() }))),
        "AConfiguration_delete" => handler!(|uc, args| {
            let config = remove(args.u32());
            if !config.is_null() {
                unsafe { AConfiguration_delete(config) };
            }
            Ret::Void
        }),
        "AConfiguration_fromAssetManager" => handler!(|uc, args| {
            let (config, manager) = (get(args.u32()), get(args.u32()));
            if !config.is_null() && !manager.is_null() {
                unsafe { AConfiguration_fromAssetManager(config, manager) };
            }
            Ret::Void
        }),
        "AConfiguration_copy" => handler!(|uc, args| {
            let (destination, source) = (get(args.u32()), get(args.u32()));
            if !destination.is_null() && !source.is_null() {
                unsafe { AConfiguration_copy(destination, source) };
            }
            Ret::Void
        }),
        "AConfiguration_diff" => handler!(|uc, args| {
            let (first, second) = (get(args.u32()), get(args.u32()));
            Ret::U32(if first.is_null() || second.is_null() {
                0
            } else {
                (unsafe { AConfiguration_diff(first, second) }) as u32
            })
        }),
        "AConfiguration_match" => handler!(|uc, args| {
            let (base, requested) = (get(args.u32()), get(args.u32()));
            Ret::U32(if base.is_null() || requested.is_null() {
                0
            } else {
                (unsafe { AConfiguration_match(base, requested) }) as u32
            })
        }),
        "AConfiguration_isBetterThan" => handler!(|uc, args| {
            let (base, candidate, requested) = (get(args.u32()), get(args.u32()), get(args.u32()));
            Ret::U32(if base.is_null() || candidate.is_null() {
                0
            } else {
                (unsafe { AConfiguration_isBetterThan(base, candidate, requested) }) as u32
            })
        }),
        "AConfiguration_getLanguage" => config_letters!(AConfiguration_getLanguage),
        "AConfiguration_getCountry" => config_letters!(AConfiguration_getCountry),
        "AConfiguration_getOrientation" => config_int!(AConfiguration_getOrientation),
        "AConfiguration_getSdkVersion" => config_int!(AConfiguration_getSdkVersion),
        "AConfiguration_getDensity" => config_int!(AConfiguration_getDensity),
        "AConfiguration_getKeyboard" => config_int!(AConfiguration_getKeyboard),
        "AConfiguration_getKeysHidden" => config_int!(AConfiguration_getKeysHidden),
        "AConfiguration_getNavigation" => config_int!(AConfiguration_getNavigation),
        "AConfiguration_getNavHidden" => config_int!(AConfiguration_getNavHidden),
        "AConfiguration_getTouchscreen" => config_int!(AConfiguration_getTouchscreen),
        "AConfiguration_getScreenSize" => config_int!(AConfiguration_getScreenSize),
        "AConfiguration_getScreenLong" => config_int!(AConfiguration_getScreenLong),
        "AConfiguration_getScreenWidthDp" => config_int!(AConfiguration_getScreenWidthDp),
        "AConfiguration_getScreenHeightDp" => config_int!(AConfiguration_getScreenHeightDp),
        "AConfiguration_getSmallestScreenWidthDp" => config_int!(AConfiguration_getSmallestScreenWidthDp),
        "AConfiguration_getLayoutDirection" => config_int!(AConfiguration_getLayoutDirection),
        "AConfiguration_getUiModeType" => config_int!(AConfiguration_getUiModeType),
        "AConfiguration_getUiModeNight" => config_int!(AConfiguration_getUiModeNight),
        "AConfiguration_getMcc" => config_int!(AConfiguration_getMcc),
        "AConfiguration_getMnc" => config_int!(AConfiguration_getMnc),
        "AConfiguration_setLanguage" => config_set_letters!(AConfiguration_setLanguage),
        "AConfiguration_setCountry" => config_set_letters!(AConfiguration_setCountry),
        "AConfiguration_setOrientation" => config_set_int!(AConfiguration_setOrientation),
        "AConfiguration_setSdkVersion" => config_set_int!(AConfiguration_setSdkVersion),
        "AConfiguration_setDensity" => config_set_int!(AConfiguration_setDensity),
        "AConfiguration_setKeyboard" => config_set_int!(AConfiguration_setKeyboard),
        "AConfiguration_setKeysHidden" => config_set_int!(AConfiguration_setKeysHidden),
        "AConfiguration_setNavigation" => config_set_int!(AConfiguration_setNavigation),
        "AConfiguration_setNavHidden" => config_set_int!(AConfiguration_setNavHidden),
        "AConfiguration_setTouchscreen" => config_set_int!(AConfiguration_setTouchscreen),
        "AConfiguration_setScreenSize" => config_set_int!(AConfiguration_setScreenSize),
        "AConfiguration_setScreenLong" => config_set_int!(AConfiguration_setScreenLong),
        "AConfiguration_setScreenWidthDp" => config_set_int!(AConfiguration_setScreenWidthDp),
        "AConfiguration_setScreenHeightDp" => config_set_int!(AConfiguration_setScreenHeightDp),
        "AConfiguration_setSmallestScreenWidthDp" => config_set_int!(AConfiguration_setSmallestScreenWidthDp),
        "AConfiguration_setLayoutDirection" => config_set_int!(AConfiguration_setLayoutDirection),
        "AConfiguration_setUiModeType" => config_set_int!(AConfiguration_setUiModeType),
        "AConfiguration_setUiModeNight" => config_set_int!(AConfiguration_setUiModeNight),
        "AConfiguration_setMcc" => config_set_int!(AConfiguration_setMcc),
        "AConfiguration_setMnc" => config_set_int!(AConfiguration_setMnc),
        _ => None,
    }
}
