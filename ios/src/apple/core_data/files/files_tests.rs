//! Unit tests for `NSLocale` display names and `NSFileHandle` file/pipe I/O behavior.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `crate::apple::core_data::{data, string}`,
//! `crate::apple_objects::runtime`, and `crate::loader::run::setup`.
//!
//! Main parts, in order: `NSLocale` display-name tests, `NSFileHandle` read/write/seek/close
//! tests, and pipe vs regular-file `-availableData` tests.

use crate::apple::core_data::{data, string};
use crate::apple_objects::runtime::{self, Id};

/// Verifies `-displayNameForKey:value:` for languages, countries, scripts, and currencies.
#[own_test]
fn locales_name_languages_countries_and_currencies() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
    let class = runtime::class_named("NSLocale");
    let english = runtime::send(class, "localeWithLocaleIdentifier:", &[string::make("en_US")]);
    let name = |locale: Id, key: &str, value: &str| {
        let result = runtime::send(
            locale,
            "displayNameForKey:value:",
            &[string::make(key), string::make(value)],
        );
        if result == 0 {
            None
        } else {
            Some(string::get(result))
        }
    };
    let some = |text: &str| Some(text.to_string());
    assert_eq!(name(english, "kCFLocaleLanguageCodeKey", "de"), some("German"));
    assert_eq!(name(english, "kCFLocaleCountryCodeKey", "JP"), some("Japan"));
    assert_eq!(
        name(english, "kCFLocaleIdentifierKey", "fr_FR"),
        some("French (France)")
    );
    assert_eq!(
        name(english, "kCFLocaleIdentifierKey", "zh-Hans"),
        some("Chinese, Simplified")
    );
    assert_eq!(name(english, "currency", "EUR"), some("Euro"));
    assert_eq!(name(english, "kCFLocaleCurrencySymbolKey", "GBP"), some("£"));
    assert_eq!(name(english, "kCFLocaleLanguageCodeKey", "xx"), None, "unknown code");
    assert_eq!(name(english, "someOtherKey", "en"), None, "unknown key");
    let french = runtime::send(class, "localeWithLocaleIdentifier:", &[string::make("fr")]);
    assert_eq!(name(french, "kCFLocaleIdentifierKey", "fr"), some("français"));
    let japanese = runtime::send(class, "localeWithLocaleIdentifier:", &[string::make("ja_JP")]);
    assert_eq!(
        name(japanese, "kCFLocaleLanguageCodeKey", "ja"),
        Some("日本語".to_string())
    );
}

/// Verifies `NSFileHandle` reading, writing, seeking, truncating, standard streams, and closing.
#[own_test]
fn file_handles_read_write_seek_and_close() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
    let folder = std::env::temp_dir().join(format!("gamebridge-filehandle-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let class = runtime::class_named("NSFileHandle");
    let reading = folder.join("reading.txt");
    std::fs::write(&reading, b"hello world").unwrap();
    let path = string::make(&reading.to_string_lossy());
    let handle = runtime::send(class, "fileHandleForReadingAtPath:", &[path]);
    assert_ne!(handle, 0, "a readable file gives a handle");
    let first = runtime::send(handle, "readDataOfLength:", &[5usize]);
    assert_eq!(data::bytes(first), b"hello");
    assert_eq!(
        runtime::send(handle, "offsetInFile", &[]),
        5,
        "the read moved the offset"
    );
    runtime::send(handle, "seekToFileOffset:", &[6usize]);
    let rest = runtime::send(handle, "readDataToEndOfFile", &[]);
    assert_eq!(data::bytes(rest), b"world");
    assert_eq!(runtime::send(handle, "seekToEndOfFile", &[]), 11, "the end of the file");
    assert!(runtime::send(handle, "fileDescriptor", &[]) as isize >= 0);
    runtime::send(handle, "closeFile", &[]);
    assert_eq!(
        runtime::send(handle, "fileDescriptor", &[]) as isize,
        -1,
        "a closed handle has no descriptor"
    );
    assert_eq!(
        runtime::send(
            class,
            "fileHandleForReadingAtPath:",
            &[string::make(&folder.join("missing.txt").to_string_lossy())]
        ),
        0,
        "no file, no handle"
    );

    let writing = folder.join("writing.txt");
    std::fs::write(&writing, b"").unwrap();
    let writer = runtime::send(
        class,
        "fileHandleForWritingAtPath:",
        &[string::make(&writing.to_string_lossy())],
    );
    assert_ne!(writer, 0, "an existing file opens for writing");
    runtime::send(writer, "writeData:", &[data::make(b"abc")]);
    runtime::send(writer, "synchronizeFile", &[]);
    runtime::send(writer, "closeFile", &[]);
    assert_eq!(std::fs::read(&writing).unwrap(), b"abc");

    // `-truncateFileAtOffset:` leaves the offset at the new end too.
    let editing = folder.join("truncate.txt");
    std::fs::write(&editing, b"abcdef").unwrap();
    let editor = runtime::send(
        class,
        "fileHandleForUpdatingAtPath:",
        &[string::make(&editing.to_string_lossy())],
    );
    runtime::send(editor, "seekToFileOffset:", &[4usize]);
    runtime::send(editor, "truncateFileAtOffset:", &[3usize]);
    assert_eq!(
        runtime::send(editor, "offsetInFile", &[]) as u64,
        3,
        "the offset moved to the end"
    );
    assert_eq!(std::fs::read(&editing).unwrap(), b"abc");
    runtime::send(editor, "closeFile", &[]);

    // Standard handles are singletons, and owning handles close on dealloc.
    let first = runtime::send(class, "fileHandleWithStandardOutput", &[]);
    let second = runtime::send(class, "fileHandleWithStandardOutput", &[]);
    assert_eq!(first, second, "standard output is one handle, not a new dup each call");
    let doomed = runtime::send(
        class,
        "fileHandleForReadingAtPath:",
        &[string::make(&reading.to_string_lossy())],
    );
    assert_ne!(runtime::send(doomed, "fileDescriptor", &[]) as isize, -1);
    runtime::send(doomed, "dealloc", &[]);
    assert_eq!(
        runtime::send(doomed, "fileDescriptor", &[]) as isize,
        -1,
        "dealloc closed the handle's file"
    );
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Verifies `-availableData` reads one chunk from a pipe without blocking and all of a regular file.
#[own_test]
fn available_data_reads_pipe_once_and_file_to_end() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
    let mut pipe_descriptors = [0i32; 2];
    assert_eq!(unsafe { libc::pipe(pipe_descriptors.as_mut_ptr()) }, 0, "a pipe");
    let class = runtime::class_named("NSFileHandle");
    let handle = runtime::send(
        runtime::send(class, "alloc", &[]),
        "initWithFileDescriptor:closeOnDealloc:",
        &[pipe_descriptors[0] as usize, 1],
    );
    assert_ne!(handle, 0, "-initWithFileDescriptor:closeOnDealloc:");
    let wrote = unsafe { libc::write(pipe_descriptors[1], b"abc".as_ptr() as *const libc::c_void, 3) };
    assert_eq!(wrote, 3);
    let (done, got) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let payload = runtime::send(handle, "availableData", &[]);
        let _ = done.send(data::bytes(payload));
    });
    let bytes = got
        .recv_timeout(crate::apple::shared::test_gate::HANG_LIMIT)
        .expect("availableData waited for the pipe to close");
    assert_eq!(bytes, b"abc", "one read gives what the pipe holds");
    unsafe { libc::close(pipe_descriptors[1]) };

    let folder = std::env::temp_dir().join(format!("gamebridge-available-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("large.txt");
    let contents: Vec<u8> = (0..5000).map(|i| (i % 251) as u8).collect();
    std::fs::write(&path, &contents).unwrap();
    let reader = runtime::send(
        class,
        "fileHandleForReadingAtPath:",
        &[string::make(&path.to_string_lossy())],
    );
    let first = runtime::send(reader, "readDataOfLength:", &[100usize]);
    assert_eq!(data::bytes(first), contents[..100], "the first hundred bytes");
    let rest = runtime::send(reader, "availableData", &[]);
    assert_eq!(
        data::bytes(rest),
        contents[100..],
        "the rest of the file, not just 4 KiB"
    );
    runtime::send(reader, "closeFile", &[]);
    std::fs::remove_dir_all(&folder).unwrap();
}
