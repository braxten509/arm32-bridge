//! Core Foundation C functions and framework data constants for 32-bit iPhone games.
//!
//! Used by `apple::register` and `apple::core_foundation_tests`. Converts 32-bit `CFIndex`,
//! `CFRange`, `CFNumberType`, and out-pointer arrays to the 64-bit host Foundation/CoreFoundation
//! layer and exports string, boolean, float, and version data constants.
//!
//! Uses `crate::apple::core_data::core_foundation::CFRange`, `crate::apple::graphics::animation`,
//! `arm32_bridge::engine::runtime`, and `super::{host_fn, host_functions, register_all}`.
//!
//! Main parts, in order: version and constant-name tables, public `register` (simple wrappers,
//! custom out-pointer/range handlers, and data constants), and private conversion helpers.

use std::sync::Arc;

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple::core_data::core_foundation::{is_raw_dictionary_keys, is_raw_dictionary_values, CFRange};
use crate::apple::graphics::animation;

use super::core_foundation_collections::{guest_item_to_host, host_item_to_guest, write_guest_words};

use super::{
    host_fn, host_functions, object_to_guest, object_to_host, register_all, Bool, CStr, Long, Obj, Ptr, Word, F64, I32,
    U32,
};

const CF_NUMBER_SINT32: isize = 3;
const CF_NUMBER_FLOAT32: isize = 5;
/// iOS 6.1 CoreFoundation version number matching the era of 32-bit armv7 games.
const CORE_FOUNDATION_VERSION_IOS_6_1: f64 = 793.0;

/// Pointer-sized number constants.
const WORD_CONSTANTS: &[&str] = &["kCFAllocatorDefault", "UIBackgroundTaskInvalid"];

const WINDOW_LEVEL_CONSTANTS: &[&str] = &["UIWindowLevelNormal", "UIWindowLevelStatusBar", "UIWindowLevelAlert"];

/// Framework object constants (strings, booleans) exported as 32-bit data pointers.
const OBJECT_CONSTANTS: &[&str] = &[
    // Core Foundation
    "kCFRunLoopDefaultMode",
    "kCFRunLoopCommonModes",
    "kCFBooleanTrue",
    "kCFBooleanFalse",
    "kCFBundleIdentifierKey",
    "kCFBundleVersionKey",
    "kCFLocaleCurrencySymbol",
    "kCFNull",
    "kCFNumberNaN",
    "kCFNumberNegativeInfinity",
    "kCFNumberPositiveInfinity",
    "kCFAllocatorNull",
    "kCFAllocatorMalloc",
    "kCFAllocatorSystemDefault",
    // Game controllers
    "GCControllerDidConnectNotification",
    "GCControllerDidDisconnectNotification",
    // Security (the keychain)
    "kSecClass",
    "kSecClassGenericPassword",
    "kSecClassInternetPassword",
    "kSecClassKey",
    "kSecAttrService",
    "kSecAttrAccount",
    "kSecAttrAccessGroup",
    "kSecAttrAccessible",
    "kSecAttrAccessibleWhenUnlocked",
    "kSecAttrAccessibleAfterFirstUnlock",
    "kSecAttrAccessibleAlways",
    "kSecAttrGeneric",
    "kSecAttrLabel",
    "kSecAttrApplicationTag",
    "kSecAttrApplicationLabel",
    "kSecAttrKeyClass",
    "kSecAttrKeyClassPublic",
    "kSecAttrKeyClassPrivate",
    "kSecAttrKeyType",
    "kSecAttrKeyTypeRSA",
    "kSecAttrKeySizeInBits",
    "kSecValueData",
    "kSecValuePersistentRef",
    "kSecReturnData",
    "kSecReturnAttributes",
    "kSecReturnRef",
    "kSecReturnPersistentRef",
    "kSecMatchLimit",
    "kSecMatchLimitOne",
    "kSecMatchLimitAll",
    // StoreKit, MediaPlayer, Core Animation
    "SKErrorDomain",
    "MPMovieDurationAvailableNotification",
    "MPMoviePlayerContentPreloadDidFinishNotification",
    "MPMoviePlayerLoadStateDidChangeNotification",
    "MPMoviePlayerPlaybackDidFinishNotification",
    "MPMoviePlayerPlaybackDidFinishReasonUserInfoKey",
    "MPMoviePlayerPlaybackStateDidChangeNotification",
    "MPMoviePlayerNowPlayingMovieDidChangeNotification",
    "MPMediaLibraryDidChangeNotification",
    "MPMusicPlayerControllerNowPlayingItemDidChangeNotification",
    "MPMusicPlayerControllerPlaybackStateDidChangeNotification",
    "MPMediaItemPropertyPersistentID",
    // (Core Animation's are apple::graphics::animation::CONSTANT_NAMES.)
    // Foundation
    "NSDefaultRunLoopMode",
    "NSRunLoopCommonModes",
    "NSInternalInconsistencyException",
    "NSInvalidArgumentException",
    "NSLocalizedDescriptionKey",
    "NSLocalizedFailureReasonErrorKey",
    "NSUnderlyingErrorKey",
    "NSPOSIXErrorDomain",
    "NSURLErrorDomain",
    "NSLocaleLanguageCode",
    "NSLocaleCountryCode",
    "NSLocaleCurrencyCode",
    "NSLocaleCurrencySymbol",
    "NSGregorianCalendar",
    "NSCalendarIdentifierGregorian",
    "NSMetadataItemFSNameKey",
    "NSMetadataItemFSCreationDateKey",
    "NSMetadataItemURLKey",
    "NSMetadataQueryDidFinishGatheringNotification",
    "NSMetadataQueryUbiquitousDocumentsScope",
    "NSURLUbiquitousItemIsDownloadedKey",
    "NSFileSystemFreeSize",
    "NSFileSystemSize",
    "NSFileModificationDate",
    // AddressBook
    "kABWorkLabel",
    // UIKit
    "UIApplicationDidBecomeActiveNotification",
    "UIApplicationWillResignActiveNotification",
    "UIApplicationWillTerminateNotification",
    "UIApplicationDidEnterBackgroundNotification",
    "UIApplicationWillEnterForegroundNotification",
    "UIApplicationDidFinishLaunchingNotification",
    "UIApplicationLaunchOptionsURLKey",
    "UIApplicationDidReceiveMemoryWarningNotification",
    "UIApplicationWillChangeStatusBarOrientationNotification",
    "UIApplicationDidChangeStatusBarOrientationNotification",
    "UIApplicationStatusBarOrientationUserInfoKey",
    "UITrackingRunLoopMode",
    "UIApplicationDidChangeStatusBarFrameNotification",
    "UILocalNotificationDefaultSoundName",
    "UIDeviceOrientationDidChangeNotification",
    "UIKeyboardWillShowNotification",
    "UIKeyboardDidShowNotification",
    "UIKeyboardWillHideNotification",
    "UIKeyboardDidHideNotification",
    "UIKeyboardWillChangeFrameNotification",
    "UIKeyboardFrameBeginUserInfoKey",
    "UIKeyboardFrameEndUserInfoKey",
    "UIKeyboardAnimationDurationUserInfoKey",
    "UIKeyboardAnimationCurveUserInfoKey",
    // AVFoundation, OpenGL ES (EAGL), Accounts
    "AVAudioSessionCategoryAmbient",
    "AVAudioSessionCategorySoloAmbient",
    "AVAudioSessionCategoryPlayback",
    "AVAudioSessionCategoryRecord",
    "AVAudioSessionCategoryPlayAndRecord",
    "AVAudioSessionInterruptionNotification",
    "AVAudioSessionInterruptionTypeKey",
    "AVAudioSessionInterruptionOptionKey",
    "kEAGLDrawablePropertyColorFormat",
    "kEAGLDrawablePropertyRetainedBacking",
    "kEAGLColorFormatRGBA8",
    "kEAGLColorFormatRGB565",
    "ACAccountTypeIdentifierTwitter",
    "ACAccountTypeIdentifierFacebook",
];

/// Registers every 32-bit Core Foundation, SystemConfiguration, and framework constant symbol.
pub fn register() {
    register_all(host_functions! {
        "CFRetain" => fn(object: Obj) -> Obj;
        "CFEqual" => fn(first: Obj, second: Obj) -> Bool;
        "CFHash" => fn(object: Obj) -> Word;
        "CFMakeCollectable" => fn(object: Obj) -> Obj;
        "CFAbsoluteTimeGetCurrent" => fn() -> F64;
        "CFLocaleGetSystem" => fn() -> Obj;
        "CFArrayGetCount" => fn(array: Obj) -> Long;
        "CFDictionaryGetCount" => fn(dictionary: Obj) -> Long;
        // Data bytes live in guest memory (apple::core_data::data), so their pointers cross as they are.
        "CFDataCreate" => fn(allocator: Ptr, bytes: Ptr, length: Long) -> Obj;
        "CFDataCreateMutable" => fn(allocator: Ptr, capacity: Long) -> Obj;
        "CFDataCreateWithBytesNoCopy" => fn(allocator: Ptr, bytes: Ptr, length: Long, deallocator: Obj) -> Obj;
        "CFDataGetBytePtr" => fn(data: Obj) -> Ptr;
        "CFDataGetMutableBytePtr" => fn(data: Obj) -> Ptr;
        "CFDataGetLength" => fn(data: Obj) -> Long;
        "CFDataSetLength" => fn(data: Obj, length: Long);
        "CFStringGetLength" => fn(text: Obj) -> Long;
        "CFStringCreateMutable" => fn(allocator: Ptr, max_length: Long) -> Obj;
        "CFStringLowercase" => fn(text: Obj, locale: Obj);
        "CFStringConvertIANACharSetNameToEncoding" => fn(name: Obj) -> U32;
        "CFStringGetFastestEncoding" => fn(text: Obj) -> U32;
        "CFStringGetMaximumSizeForEncoding" => fn(length: Long, encoding: U32) -> Long;
        "CFStringCreateWithBytes" => fn(allocator: Ptr, bytes: Ptr, length: Long, encoding: U32, external: Bool) -> Obj;
        "CFStringCreateWithBytesNoCopy" => fn(allocator: Ptr, bytes: Ptr, length: Long, encoding: U32, external: Bool, deallocator: Obj) -> Obj;
        "NSTemporaryDirectory" => fn() -> Obj;
        "CFGetTypeID" => fn(object: Obj) -> Word;
        "CFRunLoopGetCurrent" => fn() -> Obj;
        "CFRunLoopRunInMode" => fn(mode: Obj, seconds: F64, return_after: Bool) -> I32;
        "CFBundleGetMainBundle" => fn() -> Obj;
        "CFBundleCopyBundleURL" => fn(bundle: Obj) -> Obj;
        "CFURLCopyFileSystemPath" => fn(url: Obj, style: I32) -> Obj;
        "NSHomeDirectory" => fn() -> Obj;
        "CFUUIDCreate" => fn(allocator: Ptr) -> Obj;
        "CFUUIDCreateString" => fn(allocator: Ptr, uuid: Obj) -> Obj;
        "CFUUIDCreateFromString" => fn(allocator: Ptr, text: Obj) -> Obj;
        "CFURLCreateStringByAddingPercentEscapes" => fn(allocator: Ptr, text: Obj, leave: Obj, escape: Obj, encoding: U32) -> Obj;
        "CFURLCreateStringByReplacingPercentEscapesUsingEncoding" => fn(allocator: Ptr, text: Obj, leave: Obj, encoding: U32) -> Obj;
        "CFURLCopyPathExtension" => fn(url: Obj) -> Obj;
        "CFStringGetCString" => fn(text: Obj, buffer: Ptr, size: Long, encoding: U32) -> Bool;
        "CFStringGetCStringPtr" => fn(text: Obj, encoding: U32) -> CStr;
        "CFStringCreateWithCharacters" => fn(allocator: Ptr, characters: Ptr, count: Long) -> Obj;
        "CFStringAppendCharacters" => fn(text: Obj, characters: Ptr, count: Long);
        "CFStringCompare" => fn(first: Obj, second: Obj, flags: Word) -> Long;
        "CFStringConvertNSStringEncodingToEncoding" => fn(encoding: Word) -> U32;
        "CFStringConvertEncodingToNSStringEncoding" => fn(encoding: U32) -> Word;
        "CFBitVectorCreate" => fn(allocator: Ptr, bytes: Ptr, count: Long) -> Obj;
        "CFBitVectorCreateCopy" => fn(allocator: Ptr, vector: Obj) -> Obj;
        "CFBitVectorCreateMutable" => fn(allocator: Ptr, capacity: Long) -> Obj;
        "CFBitVectorCreateMutableCopy" => fn(allocator: Ptr, capacity: Long, vector: Obj) -> Obj;
        "CFBitVectorGetCount" => fn(vector: Obj) -> Long;
        "CFBitVectorSetCount" => fn(vector: Obj, count: Long);
        "CFBitVectorGetBitAtIndex" => fn(vector: Obj, index: Long) -> U32;
        "CFBitVectorSetBitAtIndex" => fn(vector: Obj, index: Long, value: U32);
        "NSSearchPathForDirectoriesInDomains" => fn(directory: Word, domains: Word, expand: Bool) -> Obj;
        // SystemConfiguration uses CF objects and an explicit bridge for guest callbacks.
        "SCNetworkReachabilityCreateWithName" => fn(allocator: Ptr, name: Ptr) -> Obj;
        "SCNetworkReachabilityCreateWithAddress" => fn(allocator: Ptr, address: Ptr) -> Obj;
        "SCNetworkReachabilityCreateWithAddressPair" => fn(allocator: Ptr, local: Ptr, remote: Ptr) -> Obj;
        "SCNetworkReachabilityGetFlags" => fn(target: Obj, flags: Ptr) -> Bool;
        "SCNetworkReachabilityScheduleWithRunLoop" => fn(target: Obj, run_loop: Obj, mode: Obj) -> Bool;
        "SCNetworkReachabilityUnscheduleFromRunLoop" => fn(target: Obj, run_loop: Obj, mode: Obj) -> Bool;
        "SCNetworkReachabilitySetDispatchQueue" => fn(target: Obj, queue: Obj) -> Bool;
    });
    super::super::function(
        "NSStringFromRange",
        handler!(|uc, args| {
            let (location, length) = (args.u32() as usize, args.u32() as usize);
            #[repr(C)]
            struct HostRange {
                location: usize,
                length: usize,
            }
            let Some(format_range) = host_fn!("NSStringFromRange": unsafe extern "C" fn(HostRange) -> usize) else {
                return super::no_host_function(uc, "NSStringFromRange");
            };
            Ret::U32(object_to_guest(unsafe { format_range(HostRange { location, length }) }))
        })
        .unwrap(),
    );
    super::super::function(
        "NSRangeFromString",
        handler!(|uc, args| {
            let text = object_to_host(args.u32());
            #[repr(C)]
            struct HostRange {
                location: usize,
                length: usize,
            }
            let Some(parse_range) = host_fn!("NSRangeFromString": unsafe extern "C" fn(usize) -> HostRange) else {
                return super::no_host_function(uc, "NSRangeFromString");
            };
            let range = unsafe { parse_range(text) };
            Ret::U64(u64::from(range.location as u32) | (u64::from(range.length as u32) << 32))
        })
        .unwrap(),
    );
    super::super::function(
        "SCNetworkReachabilitySetCallback",
        handler!(|engine, args| {
            let target = object_to_host(args.u32());
            let function = args.u32();
            let context = args.u32();
            let mut info = 0;
            let mut release = 0;
            if function != 0 && context != 0 {
                if mem().read_u32(context) != 0 {
                    return Ret::U32(0);
                }
                info = mem().read_u32(context + 4);
                let retain = mem().read_u32(context + 8);
                release = mem().read_u32(context + 12);
                if retain != 0 {
                    info = runtime::call_guest(engine, retain, &[info]).unwrap_or(0) as u32;
                }
            }
            let callback = (function != 0).then(|| {
                let context = GuestReachabilityContext { info, release };
                Arc::new(move |target, flags| {
                    context.invoke(function, object_to_guest(target), flags);
                }) as Arc<dyn Fn(usize, u32) + Send + Sync>
            });
            let set = crate::apple::services::reachability::set_callback(target, callback);
            Ret::U32(u32::from(set))
        })
        .unwrap(),
    );
    // CFRelease(object): a data provider's release callback is guest code
    // the host runs from inside the release, before this returns.
    super::super::function(
        "CFRelease",
        handler!(|_uc, args| {
            let object = object_to_host(args.u32());
            if object != 0 {
                if let Some(release) = host_fn!("CFRelease": unsafe extern "C" fn(usize)) {
                    unsafe { release(object) };
                }
            }
            Ret::Void
        })
        .unwrap(),
    );
    // CFNumberGetValue(number, type, out): the long-sized types are 4 bytes
    // here and CGFloat a float, 8 bytes in the host.
    super::super::function(
        "CFNumberGetValue",
        handler!(|uc, args| {
            let (number, kind, out) = (object_to_host(args.u32()), host_number_type(args.i32()), args.u32());
            let Some(get) = host_fn!("CFNumberGetValue": unsafe extern "C" fn(usize, isize, *mut u8) -> bool) else {
                return super::no_host_function(uc, "CFNumberGetValue");
            };
            Ret::U32(unsafe { get(number, kind, mem().host_or_null(out)) } as u32)
        })
        .unwrap(),
    );
    // CFNumberCreate(allocator, type, &value): the value in its 32-bit size.
    super::super::function(
        "CFNumberCreate",
        handler!(|uc, args| {
            let (_allocator, kind, value) = (args.u32(), host_number_type(args.i32()), args.u32());
            let Some(create) = host_fn!("CFNumberCreate": unsafe extern "C" fn(usize, isize, *const u8) -> usize)
            else {
                return super::no_host_function(uc, "CFNumberCreate");
            };
            Ret::U32(object_to_guest(unsafe { create(0, kind, mem().host_or_null(value)) }))
        })
        .unwrap(),
    );
    // CFArrayGetValueAtIndex(array, index): raw-value arrays return 32-bit values directly.
    super::super::function(
        "CFArrayGetValueAtIndex",
        handler!(|uc, args| {
            let (array, index) = (object_to_host(args.u32()), args.i32() as isize);
            let Some(get) = host_fn!("CFArrayGetValueAtIndex": unsafe extern "C" fn(usize, isize) -> usize) else {
                return super::no_host_function(uc, "CFArrayGetValueAtIndex");
            };
            let value = unsafe { get(array, index) };
            if crate::apple::core_data::collections::is_raw_array(array) {
                Ret::U32(value as u32)
            } else {
                Ret::U32(object_to_guest(value))
            }
        })
        .unwrap(),
    );
    // CFArrayGetValues(array, CFRange, values): 4-byte object words or raw values.
    super::super::function(
        "CFArrayGetValues",
        handler!(|uc, args| {
            let (array, location, length, out) = (
                object_to_host(args.u32()),
                args.i32() as isize,
                args.i32() as isize,
                args.u32(),
            );
            let Some(get) = host_fn!("CFArrayGetValues": unsafe extern "C" fn(usize, CFRange, *mut usize)) else {
                return super::no_host_function(uc, "CFArrayGetValues");
            };
            let mut values = vec![0usize; length.max(0) as usize];
            unsafe { get(array, CFRange { location, length }, values.as_mut_ptr()) };
            if crate::apple::core_data::collections::is_raw_array(array) {
                if out != 0 {
                    for (index, &value) in values.iter().enumerate() {
                        mem().write_u32(out + index as u32 * 4, value as u32);
                    }
                }
            } else {
                write_objects(out, &values);
            }
            Ret::Void
        })
        .unwrap(),
    );
    // CFDictionaryGetValue(dictionary, key): preserves raw integer/pointer keys and values.
    super::super::function(
        "CFDictionaryGetValue",
        handler!(|uc, args| {
            let (dictionary, key_word) = (object_to_host(args.u32()), args.u32());
            let Some(get) = host_fn!("CFDictionaryGetValue": unsafe extern "C" fn(usize, usize) -> usize) else {
                return super::no_host_function(uc, "CFDictionaryGetValue");
            };
            let host_key = guest_item_to_host(key_word, is_raw_dictionary_keys(dictionary));
            let value = unsafe { get(dictionary, host_key) };
            Ret::U32(host_item_to_guest(value, is_raw_dictionary_values(dictionary)))
        })
        .unwrap(),
    );
    // CFDictionaryGetKeysAndValues(dictionary, keys, values): either may be NULL.
    super::super::function(
        "CFDictionaryGetKeysAndValues",
        handler!(|uc, args| {
            let (dictionary, keys_out, values_out) = (object_to_host(args.u32()), args.u32(), args.u32());
            let (Some(count), Some(get)) = (
                host_fn!("CFDictionaryGetCount": unsafe extern "C" fn(usize) -> isize),
                host_fn!("CFDictionaryGetKeysAndValues": unsafe extern "C" fn(usize, *mut usize, *mut usize)),
            ) else {
                return super::no_host_function(uc, "CFDictionaryGetKeysAndValues");
            };
            let count = unsafe { count(dictionary) }.max(0) as usize;
            let (mut keys, mut values) = (vec![0usize; count], vec![0usize; count]);
            unsafe { get(dictionary, keys.as_mut_ptr(), values.as_mut_ptr()) };
            write_guest_words(keys_out, &keys, is_raw_dictionary_keys(dictionary));
            write_guest_words(values_out, &values, is_raw_dictionary_values(dictionary));
            Ret::Void
        })
        .unwrap(),
    );
    // CFStringGetBytes(string, CFRange, encoding, loss byte, external, buffer, room, &used):
    // the bytes are written straight into the game's buffer; *used is a 4-byte CFIndex.
    super::super::function(
        "CFStringGetBytes",
        handler!(|uc, args| {
            let (text, location, length, encoding) = (
                object_to_host(args.u32()),
                args.i32() as isize,
                args.i32() as isize,
                args.u32(),
            );
            let (loss, external, buffer, room, used) = (
                args.u32() as u8,
                args.u32() & 0xff != 0,
                args.u32(),
                args.i32() as isize,
                args.u32(),
            );
            type GetBytes = unsafe extern "C" fn(usize, CFRange, u32, u8, bool, *mut u8, isize, *mut isize) -> isize;
            let Some(get) = host_fn!("CFStringGetBytes": GetBytes) else {
                return super::no_host_function(uc, "CFStringGetBytes");
            };
            let mut written = 0isize;
            let range = CFRange { location, length };
            let converted = unsafe {
                get(
                    text,
                    range,
                    encoding,
                    loss,
                    external,
                    mem().host_or_null(buffer),
                    room,
                    &mut written,
                )
            };
            if used != 0 {
                mem().write_u32(used, written as u32);
            }
            Ret::U32(converted as u32)
        })
        .unwrap(),
    );
    // CFPropertyListCreateFromXMLData(allocator, data, options, &errorString).
    super::super::function(
        "CFPropertyListCreateFromXMLData",
        handler!(|uc, args| {
            let (_allocator, data, options, error) = (args.u32(), object_to_host(args.u32()), args.u32(), args.u32());
            type Create = unsafe extern "C" fn(usize, usize, usize, *mut usize) -> usize;
            let Some(create) = host_fn!("CFPropertyListCreateFromXMLData": Create) else {
                return super::no_host_function(uc, "CFPropertyListCreateFromXMLData");
            };
            let mut message = 0usize;
            let list = unsafe { create(0, data, options as usize, &mut message) };
            if error != 0 {
                mem().write_u32(error, object_to_guest(message));
            }
            Ret::U32(object_to_guest(list))
        })
        .unwrap(),
    );
    for name in WORD_CONSTANTS {
        if super::host_data(name).is_some() {
            super::word_constant(name);
        }
    }
    for name in OBJECT_CONSTANTS.iter().chain(animation::CONSTANT_NAMES) {
        if super::host_data(name).is_some() {
            super::object_constant(name);
        }
    }
    for name in WINDOW_LEVEL_CONSTANTS {
        super::float_constant(name);
    }
    // iOS 6.1's CoreFoundation version: a double, four-byte aligned on armv7.
    super::super::data("kCFCoreFoundationVersionNumber", || {
        let cell = super::super::alloc_permanent(8, 4);
        mem().write_u64(cell, CORE_FOUNDATION_VERSION_IOS_6_1.to_bits());
        cell
    });
}

/// Maps 32-bit `CFNumberType` values whose width differs on 64-bit hosts (`long`, `CFIndex`, `CGFloat`).
fn host_number_type(kind: i32) -> isize {
    match kind {
        10 | 14 | 15 => CF_NUMBER_SINT32, // long, CFIndex, NSInteger
        16 => CF_NUMBER_FLOAT32,          // CGFloat
        other => other as isize,
    }
}

/// Writes host objects as 32-bit guest words into `out` (no-op when `out` is null).
fn write_objects(out: u32, objects: &[usize]) {
    if out != 0 {
        for (i, object) in objects.iter().enumerate() {
            mem().write_u32(out + i as u32 * 4, object_to_guest(*object));
        }
    }
}

struct GuestReachabilityContext {
    info: u32,
    release: u32,
}

impl GuestReachabilityContext {
    fn invoke(&self, function: u32, target: u32, flags: u32) {
        guest_call(function, &[target, flags, self.info]);
    }
}

impl Drop for GuestReachabilityContext {
    fn drop(&mut self) {
        if self.release != 0 {
            guest_call(self.release, &[self.info]);
        }
    }
}

fn guest_call(function: u32, arguments: &[u32]) {
    let _locked = runtime::hold_gil();
    let _ = runtime::call_guest(runtime::engine(), function, arguments);
}
