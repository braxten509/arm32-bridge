//! Unit tests for `NSBundle`, `NSUserDefaults`, `NSNotificationCenter`, and `NSProcessInfo`.
//!
//! Run under `cargo test` for `crate::apple::core_data::foundation`. Uses `super::{defaults, post,
//! save_changed_defaults}`, `crate::apple::core_data::{collections, data, plist, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::object`, `crate::apple_objects::runtime`,
//! `crate::apple_system::{mach, system_information}`, and `crate::loader::run`.
//!
//! Main parts, in order: shared test fixtures, bundle/localization tests, notification center
//! observer tests, user defaults persistence/concurrency tests, and Foundation method coverage.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, Once};
use std::thread::ThreadId;

use super::defaults::TEST_DEFAULTS_PATH;
use super::{post, save_changed_defaults};
use crate::apple::core_data::{collections, data, plist, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::test_gate::{open_when_blocking, Gate, HANG_LIMIT};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::apple_system::system_information;
use crate::loader::run;

const GLOBAL_BLOCK_FLAG: i32 = 1 << 28;

static VICTIM: AtomicUsize = AtomicUsize::new(0);
static VICTIM_CALLS: AtomicUsize = AtomicUsize::new(0);
static HEARD_FROM: Mutex<Vec<Id>> = Mutex::new(Vec::new());

/// Serializes defaults tests sharing one temporary preferences file.
static DEFAULTS_TESTS: Mutex<()> = Mutex::new(());

#[repr(C)]
struct HeardBlock {
    header: BlockHeader,
    heard: Mutex<Vec<ThreadId>>,
}

#[repr(C)]
struct LockBlock {
    header: BlockHeader,
    got: AtomicBool,
}

fn center() -> Id {
    runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[])
}

fn defaults_turn() -> MutexGuard<'static, ()> {
    DEFAULTS_TESTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn test_defaults() -> Id {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        let path = std::env::temp_dir().join(format!("gamebridge-defaults-{}.plist", std::process::id()));
        let _ = std::fs::remove_file(&path);
        *TEST_DEFAULTS_PATH.lock().unwrap() = Some(path.to_string_lossy().into_owned());
    });
    runtime::send(runtime::class_named("NSUserDefaults"), "standardUserDefaults", &[])
}

extern "C" fn remove_the_victim(_this: Id, _: Sel, _note: Id) {
    runtime::send(center(), "removeObserver:", &[VICTIM.load(SeqCst)]);
}

extern "C" fn victim_heard(_this: Id, _: Sel, _note: Id) {
    VICTIM_CALLS.fetch_add(1, SeqCst);
}

extern "C" fn note_sender(_this: Id, _: Sel, note: Id) {
    HEARD_FROM.lock().unwrap().push(runtime::send(note, "object", &[]));
}

extern "C" fn heard_on(block: usize, _note: Id) {
    unsafe { &*(block as *const HeardBlock) }
        .heard
        .lock()
        .unwrap()
        .push(std::thread::current().id());
}

fn heard_block() -> &'static HeardBlock {
    let header = BlockHeader {
        isa: 0,
        flags: GLOBAL_BLOCK_FLAG,
        reserved: 0,
        invoke: heard_on as usize,
        descriptor: std::ptr::null(),
    };
    Box::leak(Box::new(HeardBlock {
        header,
        heard: Mutex::new(Vec::new()),
    }))
}

/// Queued observer block attempting to take the 32-bit guest lock while the poster waits.
extern "C" fn needs_guest_lock(block: usize) {
    let block = unsafe { &*(block as *const LockBlock) };
    let got = arm32_bridge::engine::runtime::try_hold_gil(HANG_LIMIT);
    block.got.store(got.is_some(), SeqCst);
}

#[test]
fn bundles_open_existing_folders_only() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSBundle");
    assert!(
        runtime::responds(class, "bundleWithPath:"),
        "+[NSBundle bundleWithPath:] is missing"
    );
    let folder = std::env::temp_dir().join(format!("gamebridge-bundle-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("Art.bundle")).unwrap();
    std::fs::write(folder.join("Art.bundle/hero.png"), b"png").unwrap();
    let path = folder.join("Art.bundle").to_string_lossy().into_owned();
    let bundle = runtime::send(class, "bundleWithPath:", &[string::make(&path)]);
    assert_ne!(bundle, 0);
    assert_eq!(string::get(runtime::send(bundle, "bundlePath", &[])), path);
    let found = runtime::send(
        bundle,
        "pathForResource:ofType:",
        &[string::make("hero"), string::make("png")],
    );
    assert_eq!(string::get(found), format!("{path}/hero.png"));
    let found_url = runtime::send(
        bundle,
        "URLForResource:withExtension:",
        &[string::make("hero"), string::make("png")],
    );
    assert_eq!(
        string::get(runtime::send(found_url, "path", &[])),
        format!("{path}/hero.png")
    );
    assert_eq!(
        runtime::send(
            bundle,
            "URLForResource:withExtension:",
            &[string::make("missing"), string::make("png")],
        ),
        0
    );
    let resource_url = runtime::send(bundle, "resourceURL", &[]);
    assert_eq!(runtime::send(class, "bundleWithURL:", &[resource_url]), bundle);
    // Multi-part suffixes match full file endings.
    std::fs::write(folder.join("Art.bundle/Deck.uispec.plist"), b"plist").unwrap();
    std::fs::write(folder.join("Art.bundle/Info.plist"), b"plist").unwrap();
    let listed = |kind: &str| -> Vec<String> {
        let paths = runtime::send(bundle, "pathsForResourcesOfType:inDirectory:", &[string::make(kind), 0]);
        collections::array_items(paths).into_iter().map(string::get).collect()
    };
    assert_eq!(listed("uispec.plist"), [format!("{path}/Deck.uispec.plist")]);
    assert_eq!(
        listed("plist"),
        [format!("{path}/Deck.uispec.plist"), format!("{path}/Info.plist")]
    );
    let url_paths: Vec<String> = collections::array_items(runtime::send(
        bundle,
        "URLsForResourcesWithExtension:subdirectory:",
        &[string::make("uispec.plist"), 0],
    ))
    .into_iter()
    .map(|url| string::get(runtime::send(url, "path", &[])))
    .collect();
    assert_eq!(url_paths, [format!("{path}/Deck.uispec.plist")]);
    // Same folder returns the same bundle; missing folders and plain files return nil.
    assert_eq!(
        runtime::send(class, "bundleWithPath:", &[string::make(&format!("{path}/"))]),
        bundle
    );
    assert_eq!(
        runtime::send(class, "bundleWithPath:", &[string::make(&format!("{path}/nothing"))]),
        0
    );
    assert_eq!(
        runtime::send(class, "bundleWithPath:", &[string::make(&format!("{path}/hero.png"))]),
        0
    );
    let fresh = runtime::send(
        runtime::alloc_instance(class),
        "initWithPath:",
        &[string::make(&format!("{path}/nothing"))],
    );
    assert_eq!(fresh, 0);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Localized strings load from text UTF-16/UTF-8 and binary `.strings` tables with fallback.
#[test]
fn localized_strings_come_from_the_bundles_tables() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let folder = std::env::temp_dir().join(format!("gamebridge-strings-{}", std::process::id()));
    let lproj = folder.join("Words.bundle/en.lproj");
    std::fs::create_dir_all(&lproj).unwrap();
    let text = "/* the room */\n\"Llb_Dormitory\" = \"Dormitory\";\n// a line comment\nHello = \"Hi \\\"you\\\"\\n\\U00e9\";\n";
    let mut utf16 = vec![0xFF, 0xFE];
    utf16.extend(text.encode_utf16().flat_map(|unit| unit.to_le_bytes()));
    std::fs::write(lproj.join("Localizable.strings"), utf16).unwrap();
    let table = plist::Value::Dict(vec![("Start".into(), plist::Value::String("Begin".into()))]);
    std::fs::write(lproj.join("Menu.strings"), plist::to_binary(&table)).unwrap();
    let path = folder.join("Words.bundle").to_string_lossy().into_owned();
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&path)],
    );
    let look = |key: &str, value: Id, table: Id| {
        string::get(runtime::send(
            bundle,
            "localizedStringForKey:value:table:",
            &[string::make(key), value, table],
        ))
    };
    assert_eq!(look("Llb_Dormitory", 0, 0), "Dormitory");
    assert_eq!(look("Hello", 0, string::make("")), "Hi \"you\"\n\u{e9}");
    assert_eq!(look("Start", 0, string::make("Menu")), "Begin");
    assert_eq!(look("Start", 0, 0), "Start");
    assert_eq!(
        look("Missing", string::make("Fallback"), string::make("Menu")),
        "Fallback"
    );
    assert_eq!(look("Missing", 0, string::make("NoSuchTable")), "Missing");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// An observer removed by an earlier observer during posting is skipped, matching Apple.
#[test]
fn apple_observer_removed_during_post_is_not_called() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("TestRemovingListener", "NSObject", 8);
    methods(
        class,
        &[
            ("removeVictim:", remove_the_victim as usize),
            ("victimHeard:", victim_heard as usize),
        ],
    );
    let (remover, victim) = (runtime::alloc_instance(class), runtime::alloc_instance(class));
    VICTIM.store(victim, SeqCst);
    let name = string::make("TestRemovedDuringPost");
    runtime::send(
        center(),
        "addObserver:selector:name:object:",
        &[remover, runtime::sel("removeVictim:") as usize, name, 0],
    );
    runtime::send(
        center(),
        "addObserver:selector:name:object:",
        &[victim, runtime::sel("victimHeard:") as usize, name, 0],
    );
    runtime::send(center(), "postNotificationName:object:", &[name, 0]);
    assert_eq!(VICTIM_CALLS.load(SeqCst), 0);
}

/// `-removeObserver:name:object:` removes only entries matching that sender.
#[test]
fn apple_removing_an_observer_for_one_sender_keeps_the_others() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = define_class("TestSenderListener", "NSObject", 8);
    methods(class, &[("heard:", note_sender as usize)]);
    let listener = runtime::alloc_instance(class);
    let (one, two) = (runtime::alloc_instance(class), runtime::alloc_instance(class));
    let name = string::make("TestPerSender");
    for sender in [one, two] {
        runtime::send(
            center(),
            "addObserver:selector:name:object:",
            &[listener, runtime::sel("heard:") as usize, name, sender],
        );
    }
    runtime::send(center(), "removeObserver:name:object:", &[listener, name, one]);
    runtime::send(center(), "postNotificationName:object:", &[name, one]);
    runtime::send(center(), "postNotificationName:object:", &[name, two]);
    assert_eq!(*HEARD_FROM.lock().unwrap(), [two]);
}

/// `NSUserDefaults` stores an immutable property-list copy and rejects non-plist objects.
#[test]
fn apple_defaults_keep_copy() {
    let _turn = defaults_turn();
    let defaults = test_defaults();
    let list = runtime::send(collections::array_from(&[string::make("a")]), "mutableCopy", &[]);
    runtime::send(defaults, "setObject:forKey:", &[list, string::make("TestCopiedList")]);
    runtime::send(list, "addObject:", &[string::make("b")]);
    let saved = runtime::send(defaults, "objectForKey:", &[string::make("TestCopiedList")]);
    assert_eq!(
        collections::array_items(saved).len(),
        1,
        "the later change isn't in the defaults"
    );
    assert_eq!(
        runtime::send(saved, "isKindOfClass:", &[runtime::class_named("NSMutableArray")]) & 0xFF,
        0
    );
    let odd = runtime::alloc_instance(runtime::class_named("NSObject"));
    runtime::send(defaults, "setObject:forKey:", &[odd, string::make("TestNotAList")]);
    assert_eq!(
        runtime::send(defaults, "objectForKey:", &[string::make("TestNotAList")]),
        0
    );
}

/// Dirty defaults flush automatically on background and termination notifications.
#[test]
fn apple_defaults_save_on_entering_the_background() {
    let _turn = defaults_turn();
    let defaults = test_defaults();
    runtime::send(
        defaults,
        "setObject:forKey:",
        &[string::make("kept"), string::make("TestSavedLater")],
    );
    post("UIApplicationDidEnterBackgroundNotification", 0, 0);
    let path = TEST_DEFAULTS_PATH.lock().unwrap().clone().unwrap();
    let saved = std::fs::read(&path).ok().and_then(|bytes| plist::parse(&bytes));
    assert!(
        matches!(saved.as_ref().and_then(|parsed| parsed.get("TestSavedLater")), Some(plist::Value::String(text)) if text == "kept"),
        "{saved:?}"
    );
    runtime::send(
        defaults,
        "setObject:forKey:",
        &[string::make("posted"), string::make("TestSavedLater")],
    );
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    runtime::send(
        center,
        "postNotificationName:object:",
        &[string::make("UIApplicationWillTerminateNotification"), 0],
    );
    let saved = std::fs::read(&path).ok().and_then(|bytes| plist::parse(&bytes));
    assert!(
        matches!(saved.as_ref().and_then(|parsed| parsed.get("TestSavedLater")), Some(plist::Value::String(text)) if text == "posted"),
        "{saved:?}"
    );
}

/// A failed save preserves the dirty flag so the next save writes the pending change.
#[test]
fn apple_defaults_keep_change_whose_save_failed() {
    let _turn = defaults_turn();
    let defaults = test_defaults();
    let path = TEST_DEFAULTS_PATH.lock().unwrap().clone().unwrap();
    *TEST_DEFAULTS_PATH.lock().unwrap() = Some("/nonexistent-gamebridge-folder/settings.plist".into());
    runtime::send(
        defaults,
        "setObject:forKey:",
        &[string::make("late"), string::make("TestSavedAfterFailure")],
    );
    let saved = runtime::send(defaults, "synchronize", &[]) & 0xFF;
    *TEST_DEFAULTS_PATH.lock().unwrap() = Some(path.clone());
    assert_eq!(saved, 0, "the first save can't be written");
    save_changed_defaults();
    let file = std::fs::read(&path).ok().and_then(|bytes| plist::parse(&bytes));
    assert!(
        matches!(file.as_ref().and_then(|parsed| parsed.get("TestSavedAfterFailure")), Some(plist::Value::String(text)) if text == "late"),
        "{file:?}"
    );
}

/// Concurrent defaults edits and synchronizations leave an intact, readable plist file.
#[test]
fn apple_defaults_saved_from_two_threads_stay_whole() {
    let _turn = defaults_turn();
    let defaults = test_defaults();
    let workers: Vec<_> = (0..2)
        .map(|worker| {
            std::thread::spawn(move || {
                for round in 0..60 {
                    let key = string::make(&format!("TestThread{worker}"));
                    runtime::send(defaults, "setInteger:forKey:", &[round, key]);
                    runtime::send(defaults, "synchronize", &[]);
                }
            })
        })
        .collect();
    workers.into_iter().for_each(|worker| worker.join().unwrap());
    let path = TEST_DEFAULTS_PATH.lock().unwrap().clone().unwrap();
    let file = std::fs::read(&path).ok().and_then(|bytes| plist::parse(&bytes));
    for worker in 0..2 {
        assert!(
            matches!(
                file.as_ref()
                    .and_then(|parsed| parsed.get(&format!("TestThread{worker}"))),
                Some(plist::Value::Integer(59))
            ),
            "{file:?}"
        );
    }
}

/// Block observers targeting an `NSOperationQueue` execute on that queue before post returns.
#[test]
fn apple_queued_block_observers_run_on_their_queue_before_the_post_returns() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let queues = runtime::class_named("NSOperationQueue");
    let new_queue = || runtime::send(runtime::send(queues, "alloc", &[]), "init", &[]);
    let observe = |name: Id, queue: Id, block: &'static HeardBlock| {
        runtime::send(
            center(),
            "addObserverForName:object:queue:usingBlock:",
            &[name, 0, queue, block as *const HeardBlock as usize],
        );
    };
    let name = string::make("TestQueuedNote");
    let block = heard_block();
    observe(name, new_queue(), block);
    runtime::send(center(), "postNotificationName:object:", &[name, 0]);
    let heard = block.heard.lock().unwrap().clone();
    assert_eq!(heard.len(), 1, "the post waited for the block");
    assert_ne!(heard[0], std::thread::current().id(), "it ran on its queue");

    // Main-queue observers posted on the main thread run inline without deadlocking.
    let name = string::make("TestMainQueueNote");
    let block = heard_block();
    observe(name, runtime::send(queues, "mainQueue", &[]), block);
    runtime::send(center(), "postNotificationName:object:", &[name, 0]);
    assert_eq!(
        block.heard.lock().unwrap().len(),
        1,
        "the main queue's own thread runs it without waiting"
    );

    // Suspended queues block the poster until resumed.
    let stuck = new_queue();
    runtime::send(stuck, "setSuspended:", &[1]);
    let name = string::make("TestSuspendedQueueNote");
    let block = heard_block();
    observe(name, stuck, block);
    let (done, finished) = mpsc::channel();
    // Opened when the poster blocks, and again when its post returns.
    let gate = Arc::new(Gate::new());
    let poster_gate = gate.clone();
    std::thread::spawn(move || {
        open_when_blocking(&poster_gate);
        runtime::send(center(), "postNotificationName:object:", &[name, 0]);
        let _ = done.send(());
        poster_gate.open();
    });
    gate.wait();
    assert!(
        finished.try_recv().is_err(),
        "the post returned before its queue could run the block"
    );
    assert!(
        block.heard.lock().unwrap().is_empty(),
        "the block ran on the poster instead"
    );
    runtime::send(stuck, "setSuspended:", &[0]);
    assert!(
        finished.recv_timeout(HANG_LIMIT).is_ok(),
        "resuming the queue lets the post finish"
    );
    assert_eq!(block.heard.lock().unwrap().len(), 1, "the block ran once, on the queue");
}

/// Waiting on a queued notification observer releases the 32-bit guest lock in GIL mode.
#[test]
#[ignore = "GIL mode: test-pc.sh runs it with ARM32_PARALLEL=0"]
fn queued_block_gets_guest_lock_while_post_waits() {
    assert!(
        !arm32_bridge::engine::runtime::parallel(),
        "run with ARM32_PARALLEL=0 (test-pc.sh does)"
    );
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        run::setup();
        arm32_bridge::engine::runtime::init(false);
    });
    let block = Box::leak(Box::new(LockBlock {
        header: BlockHeader {
            isa: 0,
            flags: GLOBAL_BLOCK_FLAG,
            reserved: 0,
            invoke: needs_guest_lock as usize,
            descriptor: std::ptr::null(),
        },
        got: AtomicBool::new(false),
    }));
    let queue = runtime::send(
        runtime::send(runtime::class_named("NSOperationQueue"), "alloc", &[]),
        "init",
        &[],
    );
    let name = string::make("TestGuestLockNote");
    runtime::send(
        center(),
        "addObserverForName:object:queue:usingBlock:",
        &[name, 0, queue, block as *const LockBlock as usize],
    );
    let _gil = arm32_bridge::engine::runtime::hold_gil();
    runtime::send(center(), "postNotificationName:object:", &[name, 0]);
    assert!(block.got.load(SeqCst), "the observer's block never got the guest lock");
}

/// `pathForResource:` prefers device-specific suffixes and searches nested `.lproj` folders.
#[test]
fn apple_resources_prefer_device_variants_and_folder_languages() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let folder = std::env::temp_dir().join(format!("gamebridge-variants-{}", std::process::id()));
    let root = folder.join("Game.bundle");
    std::fs::create_dir_all(root.join("Art/en.lproj")).unwrap();
    let device = if system_information::device_model().starts_with("iPad") {
        "ipad"
    } else {
        "iphone"
    };
    for name in [
        "hero.png".to_string(),
        format!("hero~{device}.png"),
        "Art/en.lproj/words.plist".to_string(),
    ] {
        std::fs::write(root.join(name), b"x").unwrap();
    }
    let path = root.to_string_lossy().into_owned();
    let bundle = runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&path)],
    );
    let found = runtime::send(
        bundle,
        "pathForResource:ofType:",
        &[string::make("hero"), string::make("png")],
    );
    assert_eq!(string::get(found), format!("{path}/hero~{device}.png"));
    let found = runtime::send(
        bundle,
        "pathForResource:ofType:inDirectory:",
        &[string::make("words"), string::make("plist"), string::make("Art")],
    );
    assert_eq!(string::get(found), format!("{path}/Art/en.lproj/words.plist"));
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Verifies common Foundation helper methods expected by games respond and return expected values.
#[test]
fn apple_small_foundation_methods_answer() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let info = runtime::send(runtime::class_named("NSProcessInfo"), "processInfo", &[]);
    let date = extras::date(100.0);
    let zone = runtime::alloc_instance(runtime::class_named("NSTimeZone"));
    let data_object = runtime::send(runtime::class_named("NSMutableData"), "data", &[]);
    let object = runtime::alloc_instance(runtime::class_named("NSObject"));
    let missing: Vec<&str> = [
        (info, "operatingSystem"),
        (runtime::class_named("NSObject"), "version"),
        (object, "classForCoder"),
        (object, "classForKeyedArchiver"),
        (date, "addTimeInterval:"),
        (zone, "initWithName:"),
        (data_object, "setData:"),
    ]
    .into_iter()
    .filter(|&(receiver, name)| !runtime::responds(receiver, name))
    .map(|(_, name)| name)
    .collect();
    assert!(missing.is_empty(), "missing: {missing:?}");
    assert_eq!(runtime::send(info, "operatingSystem", &[]), 5, "NSMACHOperatingSystem");
    assert_eq!(runtime::send(runtime::class_named("NSObject"), "version", &[]), 0);
    assert_eq!(
        runtime::send(object, "classForCoder", &[]),
        runtime::class_named("NSObject")
    );
    assert_eq!(
        runtime::send(object, "classForKeyedArchiver", &[]),
        runtime::class_named("NSObject")
    );
    let add: extern "C" fn(Id, Sel, f64) -> Id = unsafe {
        std::mem::transmute(runtime::imp_for(date, runtime::sel("addTimeInterval:")).expect("addTimeInterval:"))
    };
    assert_eq!(extras::date_value(add(date, 0, 5.0)), 105.0);
    let zone = runtime::send(zone, "initWithName:", &[string::make("UTC")]);
    assert_eq!(runtime::send(zone, "secondsFromGMT", &[]), 0);
    runtime::send(data_object, "setData:", &[data::make(b"abc")]);
    assert_eq!(data::bytes(data_object), b"abc");
    assert!(runtime::responds(
        runtime::alloc_instance(runtime::class_named("NSURLConnection")),
        "currentRequest"
    ));
}

/// Key-value coding on `NSUserDefaults` resolves through `-valueForKey:` and `-setValue:forKey:`.
#[test]
fn defaults_answer_value_for_key() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let defaults = runtime::send(runtime::class_named("NSUserDefaults"), "standardUserDefaults", &[]);
    assert!(
        runtime::responds(defaults, "valueForKey:"),
        "-[NSUserDefaults valueForKey:] is missing"
    );
    assert!(runtime::responds(defaults, "setValue:forKey:"));
}
