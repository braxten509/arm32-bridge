//! Unit tests for `NSData` and `NSMutableData` buffers, URL/file I/O, and ownership rules.
//!
//! Run under `cargo test` alongside `super`. Uses `super`, sibling `string`, `apple::shared::object`,
//! `apple_objects::runtime`, and `loader::run`.
//!
//! Main parts, in order: foreign-subclass test fixture and test cases covering foreign data
//! bridging, file-only URL loading, byte ranges and file errors, and freeing handed-over bytes.

use super::super::string::{self, Range};
use super::{bytes, make, make_over};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, class_named, send, Id, Sel};
use crate::loader::run;
use std::sync::Mutex;

static FOREIGN_BYTES: &[u8] = b"0,#,1\r#,.,2";

extern "C" fn foreign_length(_this: Id, _: Sel) -> usize {
    FOREIGN_BYTES.len()
}

extern "C" fn foreign_bytes(_this: Id, _: Sel) -> *const u8 {
    FOREIGN_BYTES.as_ptr()
}

/// Foreign `NSData` subclasses are read through their `-length` and `-bytes` methods.
#[own_test]
fn other_data_objects_are_read_through_length_and_bytes() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("TestForeignBytes", "NSData", 16);
    methods(
        class,
        &[("length", foreign_length as usize), ("bytes", foreign_bytes as usize)],
    );
    let foreign = runtime::alloc_instance(class);
    let text = send(
        send(class_named("NSString"), "alloc", &[]),
        "initWithData:encoding:",
        &[foreign, 1],
    );
    assert_eq!(string::get(text), "0,#,1\r#,.,2");
    assert_eq!(
        bytes(send(class_named("NSData"), "dataWithData:", &[foreign])),
        FOREIGN_BYTES
    );
}

/// File URLs read their target files while web URLs return `nil` on an offline device.
#[own_test]
fn data_from_urls_reads_files_only() {
    let _offline = crate::apple::shared::test_gate::keep_offline_setting_off();
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let path = std::env::temp_dir().join(format!("data-url-{}", std::process::id()));
    std::fs::write(&path, b"saved").unwrap();
    let text = path.to_str().unwrap();
    let url_class = class_named("NSURL");
    let file = send(url_class, "fileURLWithPath:", &[string::make(text)]);
    let web = send(
        url_class,
        "URLWithString:",
        &[string::make(&format!("http://example.com{text}"))],
    );
    let made = send(
        send(class_named("NSData"), "alloc", &[]),
        "initWithContentsOfURL:",
        &[file],
    );
    assert_eq!(bytes(made), b"saved");
    assert_eq!(
        bytes(send(class_named("NSData"), "dataWithContentsOfURL:", &[file])),
        b"saved"
    );
    assert_eq!(
        send(
            send(class_named("NSData"), "alloc", &[]),
            "initWithContentsOfURL:",
            &[web]
        ),
        0,
        "offline"
    );
    assert_eq!(
        send(class_named("NSData"), "dataWithContentsOfURL:", &[web]),
        0,
        "not the file at its path"
    );
    std::fs::remove_file(&path).unwrap();
}

/// Verifies byte range copying/replacement, zero-extended length growth, and file read/write errors.
#[own_test]
fn byte_ranges_and_files() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    let method_implementation = |object: Id, name: &str| {
        runtime::imp_for(object, runtime::sel(name)).unwrap_or_else(|| panic!("{name} is missing"))
    };
    let data_object = make(b"spellcraft");
    let subdata_method: extern "C" fn(Id, Sel, Range) -> Id =
        unsafe { std::mem::transmute(method_implementation(data_object, "subdataWithRange:")) };
    assert_eq!(
        bytes(subdata_method(data_object, 0, Range { location: 5, length: 5 })),
        b"craft"
    );
    let mut buffer = [0u8; 5];
    runtime::send(data_object, "getBytes:length:", &[buffer.as_mut_ptr() as usize, 5]);
    assert_eq!(&buffer, b"spell");
    let mutable = runtime::send(data_object, "mutableCopy", &[]);
    let replace: extern "C" fn(Id, Sel, Range, *const u8, usize) =
        unsafe { std::mem::transmute(method_implementation(mutable, "replaceBytesInRange:withBytes:length:")) };
    replace(mutable, 0, Range { location: 5, length: 5 }, b"book".as_ptr(), 4);
    assert_eq!(bytes(mutable), b"spellbook");
    replace(mutable, 0, Range { location: 0, length: 2 }, b"SP".as_ptr(), 2);
    assert_eq!(bytes(mutable), b"SPellbook");
    runtime::send(mutable, "increaseLengthBy:", &[2]);
    assert_eq!(bytes(mutable), b"SPellbook\0\0");
    let sized = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSMutableData")),
        "initWithLength:",
        &[3],
    );
    assert_eq!(bytes(sized), [0, 0, 0]);
    let path = std::env::temp_dir().join(format!("data-test-{}", std::process::id()));
    let path_text = string::make(path.to_str().unwrap());
    let mut error: Id = 0;
    assert_eq!(
        runtime::send(
            data_object,
            "writeToFile:options:error:",
            &[path_text, 1, &mut error as *mut Id as usize]
        ) & 0xFF,
        1
    );
    let class = runtime::class_named("NSData");
    let read = runtime::send(
        class,
        "dataWithContentsOfFile:options:error:",
        &[path_text, 0, &mut error as *mut Id as usize],
    );
    assert_eq!(bytes(read), b"spellcraft");
    std::fs::remove_file(&path).ok();
    let missing = runtime::send(
        class,
        "dataWithContentsOfFile:options:error:",
        &[path_text, 0, &mut error as *mut Id as usize],
    );
    assert_eq!(missing, 0);
    assert_ne!(error, 0, "a missing file sets the error");
    assert_eq!(runtime::send(error, "code", &[]), 260, "NSFileReadNoSuchFileError");
}

/// Bytes handed over with no copy are read in place and freed once, at the final release.
///
/// The free is counted here instead of asking the shared heap about the block: another test may
/// already have that address again, or have moved `NSData` to the 32-bit heap for a while.
#[own_test]
fn handed_over_bytes_go_with_the_last_release() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(run::setup);
    static HANDED_OVER: [u8; 64] = [7; 64];
    static FREED: Mutex<Vec<usize>> = Mutex::new(Vec::new());
    let count_free: fn(*mut u8) = |pointer| FREED.lock().unwrap().push(pointer as usize);
    let block = HANDED_OVER.as_ptr();
    let data_object = make_over(block, HANDED_OVER.len(), Some(count_free));
    assert_eq!(
        send(data_object, "bytes", &[]),
        block as usize,
        "reads the block itself"
    );
    send(data_object, "retain", &[]);
    send(data_object, "release", &[]);
    assert!(FREED.lock().unwrap().is_empty(), "still held once");
    send(data_object, "release", &[]);
    assert_eq!(*FREED.lock().unwrap(), [block as usize], "freed once");
}
