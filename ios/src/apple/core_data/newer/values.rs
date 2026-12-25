//! Later additions to values, dates, identifiers, errors, places, texts, cookies and packed data.
//!
//! Used by `super::register`. Uses `core_data::{collections, data, string}`, `graphics::geometry`,
//! `shared::{object, counted}`, `miniz_oxide` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, boxed numbers, small answers, texts, cookies, and packing data.

use crate::apple::core_data::collections;
use crate::apple::core_data::{data, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const VECTOR_TYPE: &str = "{CGVector=dd}";
const DIRECTIONAL_TYPE: &str = "{NSDirectionalEdgeInsets=dddd}";
/// `NSDataCompressionAlgorithmZlib`.
const ZLIB: isize = 3;
const COMPRESSION_LEVEL: u8 = 5;
/// `NSCompressionFailedError` and `NSDecompressionFailedError`.
const COMPRESSION_FAILED: isize = 5376;
const DECOMPRESSION_FAILED: isize = 5377;

pub(super) fn register() {
    let class = runtime::class_named("NSValue");
    class_methods(
        class,
        &[
            ("valueWithCGVector:", with_vector as usize),
            ("valueWithDirectionalEdgeInsets:", with_directional as usize),
        ],
    );
    methods(
        class,
        &[
            ("CGVectorValue", vector as usize),
            ("directionalEdgeInsetsValue", directional as usize),
        ],
    );
    class_methods(runtime::class_named("NSDate"), &[("now", now as usize)]);
    methods(runtime::class_named("NSUUID"), &[("compare:", compare_names as usize)]);
    methods(
        runtime::class_named("NSError"),
        &[("underlyingErrors", underlying as usize)],
    );
    methods(
        runtime::class_named("NSLocale"),
        &[
            ("regionCode", region as usize),
            ("languageIdentifier", language as usize),
        ],
    );
    methods(
        runtime::class_named("NSString"),
        &[("variantFittingPresentationWidth:", itself_for_width as usize)],
    );
    methods(
        runtime::class_named("NSMutableString"),
        &[("applyTransform:reverse:range:updatedRange:", transform_text as usize)],
    );
    methods(
        runtime::class_named("NSURLComponents"),
        &[
            ("encodedHost", encoded_host as usize),
            ("setEncodedHost:", set_encoded_host as usize),
        ],
    );
    let cookies = runtime::class_named("NSHTTPCookieStorage");
    class_methods(
        cookies,
        &[(
            "sharedCookieStorageForGroupContainerIdentifier:",
            shared_cookies as usize,
        )],
    );
    methods(
        cookies,
        &[
            ("removeCookiesSinceDate:", remove_cookies as usize),
            ("storeCookies:forTask:", store_cookies as usize),
            ("getCookiesForTask:completionHandler:", cookies_for_task as usize),
        ],
    );
    methods(
        runtime::class_named("NSData"),
        &[
            ("compressedDataUsingAlgorithm:error:", packed as usize),
            ("decompressedDataUsingAlgorithm:error:", unpacked as usize),
        ],
    );
    methods(
        runtime::class_named("NSMutableData"),
        &[
            ("compressUsingAlgorithm:error:", pack as usize),
            ("decompressUsingAlgorithm:error:", unpack as usize),
        ],
    );
}

// ----- Boxed numbers -----

extern "C" fn with_vector(_: Class, _: Sel, vector: Point) -> Id {
    counted::autorelease(collections::value_with(VECTOR_TYPE, &vector))
}

extern "C" fn vector(this: Id, _: Sel) -> Point {
    collections::value_struct(this)
}

/// Four numbers, passed in registers like any such structure.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Edges([f64; 4]);

extern "C" fn with_directional(_: Class, _: Sel, edges: Edges) -> Id {
    counted::autorelease(collections::value_with(DIRECTIONAL_TYPE, &edges))
}

extern "C" fn directional(this: Id, _: Sel) -> Edges {
    collections::value_struct(this)
}

// ----- Small answers -----

extern "C" fn now(class: Class, _: Sel) -> Id {
    runtime::send(class, "date", &[])
}

extern "C" fn compare_names(this: Id, _: Sel, other: Id) -> isize {
    let text = |name: Id| string::get(runtime::send(name, "UUIDString", &[]));
    if other == 0 {
        return 1;
    }
    text(this).cmp(&text(other)) as isize
}

extern "C" fn underlying(this: Id, _: Sel) -> Id {
    let details = runtime::send(this, "userInfo", &[]);
    let look = |key: &str| {
        let key = counted::autorelease(string::make(key));
        match details {
            0 => 0,
            details => runtime::send(details, "objectForKey:", &[key]),
        }
    };
    let mut found: Vec<Id> = match look("NSMultipleUnderlyingErrorsKey") {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    let one = look("NSUnderlyingError");
    if one != 0 {
        found.insert(0, one);
    }
    counted::autorelease(collections::array_from(&found))
}

extern "C" fn region(this: Id, _: Sel) -> Id {
    runtime::send(this, "countryCode", &[])
}

/// `en-US`, where a locale's own name is `en_US`.
extern "C" fn language(this: Id, _: Sel) -> Id {
    let name = string::get(runtime::send(this, "localeIdentifier", &[]));
    let name = name.split('@').next().unwrap_or_default().replace('_', "-");
    counted::autorelease(string::make(&name))
}

// ----- Texts -----

extern "C" fn itself_for_width(this: Id, _: Sel, _width: isize) -> Id {
    this
}

extern "C" fn transform_text(
    this: Id,
    _: Sel,
    name: Id,
    reverse: u8,
    range: string::Range,
    updated: *mut string::Range,
) -> bool {
    let units: Vec<u16> = string::get(this).encode_utf16().collect();
    let Some(part) = units.get(range.location..range.location.saturating_add(range.length)) else {
        return false;
    };
    let part = counted::autorelease(string::make(&String::from_utf16_lossy(part)));
    let made = runtime::send(
        part,
        "stringByApplyingTransform:reverse:",
        &[name, usize::from(reverse)],
    );
    if made == 0 {
        return false;
    }
    let selector = runtime::sel("replaceCharactersInRange:withString:");
    if let Some(found) = runtime::imp_for(this, selector) {
        let replace: extern "C" fn(Id, Sel, string::Range, Id) = unsafe { std::mem::transmute(found) };
        replace(this, selector, range, made);
    }
    if !updated.is_null() {
        let length = runtime::send(made, "length", &[]);
        unsafe {
            *updated = string::Range {
                location: range.location,
                length,
            }
        };
    }
    true
}

extern "C" fn encoded_host(this: Id, _: Sel) -> Id {
    runtime::send(this, "percentEncodedHost", &[])
}

extern "C" fn set_encoded_host(this: Id, _: Sel, host: Id) {
    runtime::send(this, "setPercentEncodedHost:", &[host]);
}

// ----- Cookies -----

extern "C" fn shared_cookies(class: Class, _: Sel, _group: Id) -> Id {
    runtime::send(class, "sharedHTTPCookieStorage", &[])
}

/// When a cookie came isn't noted, so all go: the safe side for one that signs the player out.
extern "C" fn remove_cookies(this: Id, _: Sel, _date: Id) {
    let all = runtime::send(this, "cookies", &[]);
    if all != 0 {
        for cookie in collections::array_items(all) {
            runtime::send(this, "deleteCookie:", &[cookie]);
        }
    }
}

extern "C" fn store_cookies(this: Id, _: Sel, cookies: Id, _task: Id) {
    if cookies != 0 {
        for cookie in collections::array_items(cookies) {
            runtime::send(this, "setCookie:", &[cookie]);
        }
    }
}

extern "C" fn cookies_for_task(this: Id, _: Sel, task: Id, completion: usize) {
    let request = runtime::send(task, "currentRequest", &[]);
    let address = match request {
        0 => 0,
        request => runtime::send(request, "URL", &[]),
    };
    let found = match address {
        0 => 0,
        address => runtime::send(this, "cookiesForURL:", &[address]),
    };
    counted::retain(found);
    crate::apple::screens::controls::call_block_later_releasing(completion, [found, 0, 0], vec![found]);
}

// ----- Packing data -----

/// Only the zlib way is known here; Apple's own ways need Apple's code.
fn work(this: Id, algorithm: isize, packs: bool, error: *mut Id) -> Option<Vec<u8>> {
    let bytes = data::bytes(this);
    let made = if algorithm != ZLIB {
        crate::log!("packed data of kind {algorithm} can't be read or written here");
        None
    } else if packs {
        Some(miniz_oxide::deflate::compress_to_vec(&bytes, COMPRESSION_LEVEL))
    } else {
        miniz_oxide::inflate::decompress_to_vec(&bytes).ok()
    };
    if made.is_some() {
        return made;
    }
    if !error.is_null() {
        let (code, text) = if packs {
            (COMPRESSION_FAILED, "The data couldn't be compressed.")
        } else {
            (DECOMPRESSION_FAILED, "The data couldn't be decompressed.")
        };
        let problem = counted::autorelease(extras::error("NSCocoaErrorDomain", code, text));
        unsafe { *error = problem };
    }
    None
}

fn made_from(this: Id, algorithm: isize, packs: bool, error: *mut Id) -> Id {
    work(this, algorithm, packs, error).map_or(0, |bytes| counted::autorelease(data::make(&bytes)))
}

extern "C" fn packed(this: Id, _: Sel, algorithm: isize, error: *mut Id) -> Id {
    made_from(this, algorithm, true, error)
}

extern "C" fn unpacked(this: Id, _: Sel, algorithm: isize, error: *mut Id) -> Id {
    made_from(this, algorithm, false, error)
}

fn replace_with(this: Id, algorithm: isize, packs: bool, error: *mut Id) -> bool {
    match made_from(this, algorithm, packs, error) {
        0 => false,
        made => {
            runtime::send(this, "setData:", &[made]);
            true
        }
    }
}

extern "C" fn pack(this: Id, _: Sel, algorithm: isize, error: *mut Id) -> bool {
    replace_with(this, algorithm, true, error)
}

extern "C" fn unpack(this: Id, _: Sel, algorithm: isize, error: *mut Id) -> bool {
    replace_with(this, algorithm, false, error)
}
