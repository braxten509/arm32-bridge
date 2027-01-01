//! Unit tests for offline `NSURLConnection` delegate lifetime and `NSURLCache` capacities.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, `crate::fw::{runloop, string}`, and `crate::loader::run`.
//!
//! Main parts, in order: shared retain-count tracking statics, delegate test methods, and tests
//! for `NSURLConnection` delegate lifetime and `NSURLCache` configuration.

use crate::apple::core_data::{data, run_loop, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::test_gate::{keep_offline_setting_off, take_offline_setting};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;
use gamebridge_offline::{EngineOptions, OfflineMode};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Mutex, Once};

const DEFAULT_CACHE_MEMORY_BYTES: usize = 512 * 1024;

static COUNTS: Mutex<Vec<(Id, isize)>> = Mutex::new(Vec::new());
static COUNTS_IN_CALLBACK: Mutex<Vec<(Id, isize)>> = Mutex::new(Vec::new());
static RECEIVED_EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Verifies `NSURLConnection` retains its delegate until failure delivery or cancellation.
///
/// Matches Apple's `NSURLConnectionInternal` (`-initWithInfo:` retains the delegate, and
/// `_withConnectionDisconnectFromConnection` releases it after the last callback). A cancelled
/// connection tells its delegate nothing more and releases it immediately.
#[own_test]
fn connection_holds_its_delegate_until_its_last_callback() {
    let _offline = keep_offline_setting_off();
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let _ = gamebridge_offline::set_global_mode(OfflineMode::Off);
    let class = define_class("WebHeldDelegate", "NSObject", 8);
    methods(
        class,
        &[
            ("retain", counted_retain as usize),
            ("release", counted_release as usize),
            ("connection:didFailWithError:", failed as usize),
        ],
    );
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("http://example.com/")],
    );
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]);
    let connect = |start: bool| {
        let delegate = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        change_count(delegate, 1);
        let connection = runtime::send(runtime::class_named("NSURLConnection"), "alloc", &[]);
        runtime::send(
            connection,
            "initWithRequest:delegate:startImmediately:",
            &[request, delegate, start as usize],
        );
        runtime::send(delegate, "release", &[]);
        (delegate, connection)
    };
    // Started only after the test let go of its delegate: other tests' threads run the main loop
    // too, and one could deliver the failure between -init and the test's -release.
    let (failing, started) = connect(false);
    runtime::send(started, "start", &[]);
    let (cancelled, connection) = connect(false);
    // Cancelled before its start: other tests run the main loop too.
    runtime::send(connection, "cancel", &[]);
    runtime::send(connection, "start", &[]);
    run_loop::run_main_loop_until(|| {
        COUNTS_IN_CALLBACK
            .lock()
            .unwrap()
            .iter()
            .any(|entry| entry.0 == failing)
    });
    let heard = COUNTS_IN_CALLBACK.lock().unwrap().clone();
    assert_eq!(
        heard
            .iter()
            .filter(|entry| entry.0 == failing)
            .map(|entry| entry.1)
            .collect::<Vec<_>>(),
        [1],
        "heard once, still held"
    );
    assert!(
        !heard.iter().any(|entry| entry.0 == cancelled),
        "a cancelled connection says nothing"
    );
    assert_eq!((count_of(failing), count_of(cancelled)), (0, 0), "both let go of");
}

#[own_test]
fn url_caches_keep_their_capacities_and_the_shared_one_can_change() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSURLCache");
    let shared = runtime::send(class, "sharedURLCache", &[]);
    assert_ne!(shared, 0);
    assert_eq!(
        runtime::send(shared, "memoryCapacity", &[]),
        DEFAULT_CACHE_MEMORY_BYTES,
        "iOS's default"
    );
    let path = string::make("Cache.db");
    let cache = runtime::send(
        runtime::send(class, "alloc", &[]),
        "initWithMemoryCapacity:diskCapacity:diskPath:",
        &[4096, 1 << 20, path],
    );
    assert_eq!(
        (
            runtime::send(cache, "memoryCapacity", &[]),
            runtime::send(cache, "diskCapacity", &[])
        ),
        (4096, 1 << 20)
    );
    runtime::send(class, "setSharedURLCache:", &[cache]);
    assert_eq!(runtime::send(class, "sharedURLCache", &[]), cache);
    runtime::send(cache, "removeAllCachedResponses", &[]);
    assert_eq!(runtime::send(cache, "currentMemoryUsage", &[]), 0);
    runtime::send(class, "setSharedURLCache:", &[shared]);
}

fn count_of(object: Id) -> isize {
    COUNTS
        .lock()
        .unwrap()
        .iter()
        .find(|(tracked, _)| *tracked == object)
        .map_or(0, |entry| entry.1)
}

fn change_count(object: Id, delta: isize) {
    let mut counts = COUNTS.lock().unwrap();
    match counts.iter_mut().find(|(tracked, _)| *tracked == object) {
        Some(entry) => entry.1 += delta,
        None => counts.push((object, delta)),
    }
}

extern "C" fn counted_retain(this: Id, _selector: Sel) -> Id {
    change_count(this, 1);
    this
}

extern "C" fn counted_release(this: Id, _selector: Sel) {
    change_count(this, -1);
}

extern "C" fn failed(this: Id, _selector: Sel, _connection: Id, _error: Id) {
    COUNTS_IN_CALLBACK.lock().unwrap().push((this, count_of(this)));
}

extern "C" fn delegate_got_response(_this: Id, _selector: Sel, _connection: Id, response: Id) {
    let status = runtime::send(response, "statusCode", &[]);
    RECEIVED_EVENTS.lock().unwrap().push(format!("response:{status}"));
}

extern "C" fn delegate_got_data(_this: Id, _selector: Sel, _connection: Id, chunk: Id) {
    let text = String::from_utf8_lossy(&data::bytes(chunk)).into_owned();
    RECEIVED_EVENTS.lock().unwrap().push(format!("data:{text}"));
}

extern "C" fn delegate_finished(_this: Id, _selector: Sel, _connection: Id) {
    RECEIVED_EVENTS.lock().unwrap().push("finish".into());
}

extern "C" fn session_delegate_data(_this: Id, _selector: Sel, _session: Id, _task: Id, chunk: Id) {
    let text = String::from_utf8_lossy(&data::bytes(chunk)).into_owned();
    RECEIVED_EVENTS.lock().unwrap().push(format!("session_data:{text}"));
}

extern "C" fn session_delegate_download(_this: Id, _selector: Sel, _session: Id, _task: Id, file_url: Id) {
    let path = string::get(runtime::send(file_url, "path", &[]));
    let body = std::fs::read_to_string(&path).unwrap_or_default();
    RECEIVED_EVENTS.lock().unwrap().push(format!("session_download:{body}"));
}

extern "C" fn session_delegate_complete(_this: Id, _selector: Sel, _session: Id, _task: Id, error: Id) {
    RECEIVED_EVENTS
        .lock()
        .unwrap()
        .push(format!("session_complete:{error}"));
}

#[own_test]
fn url_connection_and_session_record_then_replay_offline_without_server() {
    let _offline = take_offline_setting();
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);

    let temporary_root = std::env::temp_dir().join(format!("gb-ios-web-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temporary_root);
    std::fs::create_dir_all(&temporary_root).unwrap();
    // The download goes into the app's home, which needs a game folder: one another test chose,
    // or else the temporary folder.
    if crate::loader::try_app_folder().is_none() {
        crate::loader::set_guest32_app("", &std::env::temp_dir().to_string_lossy());
    }
    let _ = gamebridge_offline::init_global(EngineOptions {
        files_folder: temporary_root.clone(),
        library_folder: None,
        apk_path: None,
        build_id: String::new(),
    });
    gamebridge_offline::set_global_mode(OfflineMode::Record).unwrap();

    // Start a tiny single-shot loopback HTTP server for two requests, then shut it down completely.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        for _ in 0..2 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buffer = [0u8; 2048];
            let count = stream.read(&mut buffer).unwrap_or(0);
            let head = String::from_utf8_lossy(&buffer[..count]);
            let body = if head.contains("/asset.txt") {
                "hello-download"
            } else {
                "hello-recorded"
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });

    let url_one = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make(&format!("http://127.0.0.1:{port}/api/hello"))],
    );
    let url_two = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make(&format!("http://127.0.0.1:{port}/asset.txt"))],
    );
    let request_one = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url_one]);

    // Record both endpoints while the local test server is running.
    let mut response_object: Id = 0;
    let mut error_object: Id = 0;
    let recorded_data = runtime::send(
        runtime::class_named("NSURLConnection"),
        "sendSynchronousRequest:returningResponse:error:",
        &[
            request_one,
            &mut response_object as *mut Id as usize,
            &mut error_object as *mut Id as usize,
        ],
    );
    assert_eq!(error_object, 0);
    assert_eq!(runtime::send(response_object, "statusCode", &[]), 200);
    assert_eq!(data::bytes(recorded_data), b"hello-recorded");

    let recorded_asset = runtime::send(runtime::class_named("NSData"), "dataWithContentsOfURL:", &[url_two]);
    assert_eq!(data::bytes(recorded_asset), b"hello-download");
    server.join().unwrap();

    // Switch to Offline Play after the test server has exited — zero network sockets allowed!
    gamebridge_offline::set_global_mode(OfflineMode::Offline).unwrap();
    RECEIVED_EVENTS.lock().unwrap().clear();

    let delegate_class = define_class("WebOfflineDelegate", "NSObject", 8);
    methods(
        delegate_class,
        &[
            ("connection:didReceiveResponse:", delegate_got_response as usize),
            ("connection:didReceiveData:", delegate_got_data as usize),
            ("connectionDidFinishLoading:", delegate_finished as usize),
            ("URLSession:dataTask:didReceiveData:", session_delegate_data as usize),
            (
                "URLSession:downloadTask:didFinishDownloadingToURL:",
                session_delegate_download as usize,
            ),
            (
                "URLSession:task:didCompleteWithError:",
                session_delegate_complete as usize,
            ),
        ],
    );
    let delegate = runtime::send(runtime::send(delegate_class, "alloc", &[]), "init", &[]);
    let _connection = runtime::send(
        runtime::class_named("NSURLConnection"),
        "connectionWithRequest:delegate:",
        &[request_one, delegate],
    );

    let configuration = runtime::send(
        runtime::class_named("NSURLSessionConfiguration"),
        "defaultSessionConfiguration",
        &[],
    );
    let main_queue = runtime::send(runtime::class_named("NSOperationQueue"), "mainQueue", &[]);
    let session = runtime::send(
        runtime::class_named("NSURLSession"),
        "sessionWithConfiguration:delegate:delegateQueue:",
        &[configuration, delegate, main_queue],
    );
    let data_task = runtime::send(session, "dataTaskWithURL:", &[url_one]);
    runtime::send(data_task, "resume", &[]);
    let download_task = runtime::send(session, "downloadTaskWithURL:", &[url_two]);
    runtime::send(download_task, "resume", &[]);

    run_loop::run_main_loop_until(|| RECEIVED_EVENTS.lock().unwrap().len() >= 7);
    let events = RECEIVED_EVENTS.lock().unwrap().clone();
    assert!(events.contains(&"response:200".to_string()), "got {events:?}");
    assert!(events.contains(&"data:hello-recorded".to_string()), "got {events:?}");
    assert!(events.contains(&"finish".to_string()), "got {events:?}");
    assert!(
        events.contains(&"session_data:hello-recorded".to_string()),
        "got {events:?}"
    );
    assert!(
        events.contains(&"session_download:hello-download".to_string()),
        "got {events:?}"
    );

    let _ = gamebridge_offline::set_global_mode(OfflineMode::Off);
    let _ = std::fs::remove_dir_all(&temporary_root);
}

/// Verifies a large response is handed to `URLSession:dataTask:didReceiveData:` in multiple ordered pieces
/// and that the task's counts remain readable after its finished record is released.
#[own_test]
fn large_session_response_streams_in_order_and_releases_task_record() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static CHUNKS: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());
    static DONE: Mutex<Option<Id>> = Mutex::new(None);
    extern "C" fn got_piece(_this: Id, _selector: Sel, _session: Id, _task: Id, piece: Id) {
        CHUNKS.lock().unwrap().push(data::bytes(piece));
    }
    extern "C" fn finished(_this: Id, _selector: Sel, _session: Id, _task: Id, error: Id) {
        *DONE.lock().unwrap() = Some(error);
    }
    CHUNKS.lock().unwrap().clear();
    *DONE.lock().unwrap() = None;

    let delegate_class = define_class("WebStreamOrderDelegate", "NSObject", 8);
    methods(
        delegate_class,
        &[
            ("URLSession:dataTask:didReceiveData:", got_piece as usize),
            ("URLSession:task:didCompleteWithError:", finished as usize),
        ],
    );
    let delegate = runtime::send(runtime::send(delegate_class, "alloc", &[]), "init", &[]);
    let configuration = runtime::send(
        runtime::class_named("NSURLSessionConfiguration"),
        "defaultSessionConfiguration",
        &[],
    );
    let main_queue = runtime::send(runtime::class_named("NSOperationQueue"), "mainQueue", &[]);
    let session = runtime::send(
        runtime::class_named("NSURLSession"),
        "sessionWithConfiguration:delegate:delegateQueue:",
        &[configuration, delegate, main_queue],
    );
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("http://example.invalid/large.bin")],
    );
    let task = runtime::send(session, "dataTaskWithURL:", &[url]);
    crate::apple::shared::counted::keep(task);
    let expected: Vec<u8> = (0..(super::session_transfer::CHUNK_BYTES * 3 + 1234))
        .map(|index| ((index * 31 + 7) & 0xFF) as u8)
        .collect();
    let response = gamebridge_offline::Response::ok("application/octet-stream", expected.clone());
    let gate = super::session_control::TaskGate::new();
    let started_mark = gate.active_now();
    let producer = std::thread::spawn(move || {
        super::session_transfer::stream_offline_data(
            task,
            url,
            &response,
            &gate,
            started_mark,
            std::time::Duration::from_secs(60),
        )
        .unwrap();
    });
    run_loop::run_main_loop_until(|| DONE.lock().unwrap().is_some());
    producer.join().unwrap();

    let chunks = std::mem::take(&mut *CHUNKS.lock().unwrap());
    assert!(chunks.len() > 1, "expected multiple pieces, got {}", chunks.len());
    let joined: Vec<u8> = chunks.into_iter().flatten().collect();
    assert_eq!(joined, expected, "streamed pieces must reassemble in exact order");
    assert_eq!(*DONE.lock().unwrap(), Some(0));
    assert_eq!(
        runtime::send(task, "countOfBytesReceived", &[]),
        expected.len(),
        "finished task keeps its received byte count"
    );
    assert_eq!(
        runtime::send(task, "state", &[]),
        super::session_delivery::TASK_STATE_COMPLETED
    );
    assert!(
        super::session_delivery::with_task(task, |_| ()).is_none(),
        "finished task record must be released after completion callback"
    );
    crate::apple::shared::counted::release(task);
}
