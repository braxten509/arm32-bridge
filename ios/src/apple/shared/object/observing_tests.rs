//! Unit tests for Key-Value Observing (KVO) setters, key paths, derived keys, and thread isolation.
//!
//! Used by `super` under `#[cfg(feature = "own_tests")]`. Uses `super::object_tests` for shared `KvcTestThing` and
//! `KvoNoteWatcher` fixtures, `super::observing` for internal fast-path checks, `crate::apple_objects`,
//! `crate::apple::shared::properties`, and `crate::fw::{collections, exception, misc, string}`.
//!
//! Main parts, in order: imports and constants, KVO test observer callbacks, setter and key-path
//! observing tests, derived-key and proxy tests, and framework-change and multi-thread tests.

use std::sync::mpsc::channel;
use std::sync::Mutex;

use crate::apple::core_data::collections;
use crate::apple::core_data::exception;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::object_tests::{make_thing, note_taker, setup_once, text, thing_child, thing_title};
use super::observing::{observed_setter_key, WALKS};
use super::{class_methods, define_class, methods};

const INSTANCE_HEADER_BYTES: usize = 8;
const OPTION_NEW: usize = 1;
const OPTION_OLD: usize = 2;
const OPTION_INITIAL: usize = 4;
const OPTION_PRIOR: usize = 8;
const BOOL_BYTE_MASK: usize = 0xFF;
const TEST_CONTEXT: usize = 77;

/// Recorded KVO notification: key path, target object, optional `new`/`old` strings, and context.
type Heard = (String, Id, Option<String>, Option<String>, usize);

static HEARD: Mutex<Vec<Heard>> = Mutex::new(Vec::new());
static PATH_HEARD: Mutex<Vec<(String, Id, Option<String>)>> = Mutex::new(Vec::new());
static SET_VALUE_HEARD: Mutex<Vec<(String, Option<String>, Option<String>)>> = Mutex::new(Vec::new());
/// `(prior, isFinished)` pairs observed while an `NSOperation` completes.
static STATE_SEEN: Mutex<Vec<(bool, bool)>> = Mutex::new(Vec::new());

extern "C" fn watcher_observe(_this: Id, _: Sel, path: Id, object: Id, change: Id, context: usize) {
    let entry = |key: &str| {
        let value = collections::dictionary_get(change, string::make(key));
        (value != 0).then(|| {
            if string::is_string(value) {
                string::get(value)
            } else {
                string::describe(value)
            }
        })
    };
    HEARD
        .lock()
        .unwrap()
        .push((string::get(path), object, entry("new"), entry("old"), context));
}

extern "C" fn path_watcher(_this: Id, _: Sel, path: Id, object: Id, change: Id, _context: usize) {
    let new_value = collections::dictionary_get(change, string::make("new"));
    PATH_HEARD.lock().unwrap().push((
        string::get(path),
        object,
        (new_value != 0).then(|| string::get(new_value)),
    ));
}

extern "C" fn set_value_watcher(_this: Id, _: Sel, path: Id, _object: Id, change: Id, _context: usize) {
    let entry = |key: &str| {
        let value = collections::dictionary_get(change, string::make(key));
        (value != 0).then(|| {
            if string::is_string(value) {
                string::get(value)
            } else {
                string::describe(value)
            }
        })
    };
    SET_VALUE_HEARD
        .lock()
        .unwrap()
        .push((string::get(path), entry("new"), entry("old")));
}

extern "C" fn derived_full_title(this: Id, _: Sel) -> Id {
    string::make(&format!("Mr {}", string::get(thing_title(this, 0))))
}

extern "C" fn derived_child_title(this: Id, _: Sel) -> Id {
    let child = thing_child(this, 0);
    string::make(&format!(
        "child {}",
        if child == 0 {
            String::new()
        } else {
            string::get(thing_title(child, 0))
        }
    ))
}

extern "C" fn derived_affecting_full_title(_class: Class, _: Sel) -> Id {
    extras::set_from(&[string::make("title")])
}

extern "C" fn derived_affecting_child_title(_class: Class, _: Sel) -> Id {
    extras::set_from(&[string::make("child.title")])
}

extern "C" fn state_observe(_this: Id, _: Sel, _path: Id, object: Id, change: Id, _context: usize) {
    let prior = collections::dictionary_get(change, string::make("notificationIsPrior")) != 0;
    let finished = runtime::send(object, "isFinished", &[]) & BOOL_BYTE_MASK != 0;
    STATE_SEEN.lock().unwrap().push((prior, finished));
}

/// Verifies Foundation KVO behavior for setters, manual will/did pairs, and `Initial`.
///
/// Sending the key's setter through `objc_msgSend` or pairing `-willChangeValueForKey:` with
/// `-didChangeValueForKey:` reports old and new values; unrelated keys and removed observers hear nothing.
#[own_test]
fn observers_hear_setters_and_announced_changes() {
    setup_once();
    let make_string = string::make;
    let watcher_class = define_class("KvoTestWatcher", "NSObject", INSTANCE_HEADER_BYTES);
    methods(
        watcher_class,
        &[(
            "observeValueForKeyPath:ofObject:change:context:",
            watcher_observe as usize,
        )],
    );
    let watcher = runtime::alloc_instance(watcher_class);
    let object = make_thing("before", 0, 0);
    let take = || std::mem::take(&mut *HEARD.lock().unwrap());
    runtime::send(
        object,
        "addObserver:forKeyPath:options:context:",
        &[
            watcher,
            make_string("title"),
            OPTION_NEW | OPTION_OLD | OPTION_INITIAL,
            TEST_CONTEXT,
        ],
    );
    assert_eq!(
        take(),
        [("title".to_string(), object, text("before"), None, TEST_CONTEXT)],
        "Initial: the value now, no old one"
    );
    let send_message: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(runtime::ios_objc_msgSend as usize) };
    send_message(object, runtime::sel("setTitle:"), make_string("after"));
    assert_eq!(
        take(),
        [("title".to_string(), object, text("after"), text("before"), TEST_CONTEXT)]
    );
    runtime::send(object, "willChangeValueForKey:", &[make_string("title")]);
    property_set(object, "title", make_string("quiet") as u64);
    runtime::send(object, "didChangeValueForKey:", &[make_string("title")]);
    assert_eq!(
        take(),
        [("title".to_string(), object, text("quiet"), text("after"), TEST_CONTEXT)]
    );
    send_message(object, runtime::sel("setCount:"), 5);
    assert_eq!(take(), [], "a key nobody observes");
    runtime::send(object, "removeObserver:forKeyPath:", &[watcher, make_string("title")]);
    send_message(object, runtime::sel("setTitle:"), make_string("gone"));
    assert_eq!(take(), [], "removed");
    assert_eq!(string::get(thing_title(object, 0)), "gone");
}

/// An observer of a multi-segment key path hears changes at any link and re-links when middle links swap.
#[own_test]
fn observers_of_key_path_hear_changes_along_it() {
    setup_once();
    let make_string = string::make;
    let watcher_class = define_class("KvoPathWatcher", "NSObject", INSTANCE_HEADER_BYTES);
    methods(
        watcher_class,
        &[("observeValueForKeyPath:ofObject:change:context:", path_watcher as usize)],
    );
    let watcher = runtime::alloc_instance(watcher_class);
    let leaf = make_thing("full", 0, 0);
    let middle = make_thing("middle", 0, leaf);
    let root = make_thing("root", 0, middle);
    let path = "child.child.title".to_string();
    let take = || std::mem::take(&mut *PATH_HEARD.lock().unwrap());
    runtime::send(
        root,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string(&path), OPTION_NEW, 0],
    );
    let send_message: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(runtime::ios_objc_msgSend as usize) };
    send_message(leaf, runtime::sel("setTitle:"), make_string("hit"));
    assert_eq!(
        take(),
        [(path.clone(), root, Some("hit".to_string()))],
        "the last object's key, told as a change of the root's path"
    );
    let other = make_thing("other", 0, 0);
    send_message(middle, runtime::sel("setChild:"), other);
    assert_eq!(
        take(),
        [(path.clone(), root, Some("other".to_string()))],
        "a middle object's key"
    );
    send_message(leaf, runtime::sel("setTitle:"), make_string("left behind"));
    assert_eq!(take(), [], "the old last object is no longer on the path");
    send_message(other, runtime::sel("setTitle:"), make_string("new"));
    assert_eq!(
        take(),
        [(path.clone(), root, Some("new".to_string()))],
        "the new one is"
    );
    runtime::send(root, "removeObserver:forKeyPath:", &[watcher, make_string(&path)]);
    send_message(other, runtime::sel("setTitle:"), make_string("gone"));
    assert_eq!(take(), [], "removed");
}

/// Sending an observed setter to an unobserved object skips scanning the observer list.
#[own_test]
fn unobserved_object_setter_does_not_walk_observers() {
    setup_once();
    let make_string = string::make;
    let watcher_class = define_class("KvoWalkWatcher", "NSObject", INSTANCE_HEADER_BYTES);
    methods(
        watcher_class,
        &[(
            "observeValueForKeyPath:ofObject:change:context:",
            watcher_observe as usize,
        )],
    );
    let watcher = runtime::alloc_instance(watcher_class);
    let (watched, other) = (make_thing("a", 0, 0), make_thing("b", 0, 0));
    runtime::send(
        watched,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("title"), OPTION_NEW, 0],
    );
    let walks = || WALKS.with(|counter| counter.get());
    let before = walks();
    assert_eq!(observed_setter_key(other, "setTitle:"), None);
    assert_eq!(walks(), before, "no walk for an object nobody observes");
    assert_eq!(observed_setter_key(watched, "setTitle:"), Some("title".to_string()));
    runtime::send(watched, "removeObserver:forKeyPath:", &[watcher, make_string("title")]);
}

/// Key-value coding's setter path announces changes of observed keys just like `objc_msgSend`.
#[own_test]
fn setting_an_observed_key_by_key_value_coding_notifies() {
    setup_once();
    let make_string = string::make;
    let watcher_class = define_class("KvcSetValueWatcher", "NSObject", INSTANCE_HEADER_BYTES);
    methods(
        watcher_class,
        &[(
            "observeValueForKeyPath:ofObject:change:context:",
            set_value_watcher as usize,
        )],
    );
    let watcher = runtime::alloc_instance(watcher_class);
    let object = make_thing("before", 0, 0);
    let take = || std::mem::take(&mut *SET_VALUE_HEARD.lock().unwrap());
    runtime::send(
        object,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("title"), OPTION_NEW | OPTION_OLD, 0],
    );
    runtime::send(
        object,
        "setValue:forKey:",
        &[make_string("after"), make_string("title")],
    );
    assert_eq!(
        take(),
        [("title".to_string(), text("after"), text("before"))],
        "setValue:forKey: tells the observer once"
    );
    runtime::send(
        object,
        "setValue:forKeyPath:",
        &[make_string("last"), make_string("title")],
    );
    assert_eq!(
        take(),
        [("title".to_string(), text("last"), text("after"))],
        "a key path's last key too"
    );
    runtime::send(object, "removeObserver:forKeyPath:", &[watcher, make_string("title")]);
    runtime::send(
        object,
        "setValue:forKey:",
        &[make_string("quiet"), make_string("title")],
    );
    assert_eq!(take(), [], "removed");
    assert_eq!(string::get(thing_title(object, 0)), "quiet");
    assert_eq!(
        string::get(runtime::send(object, "performSelector:", &[runtime::sel("title")])),
        "quiet",
        "performSelector: still answers"
    );
}

/// `-didChangeValueForKey:` notifies only observers that `-willChangeValueForKey:` recorded.
#[own_test]
fn did_change_tells_only_whom_will_change_found() {
    setup_once();
    let make_string = string::make;
    let (watcher, take) = note_taker();
    let object = make_thing("before", 0, 0);
    runtime::send(
        object,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("title"), OPTION_NEW | OPTION_OLD, 0],
    );
    runtime::send(object, "didChangeValueForKey:", &[make_string("title")]);
    assert_eq!(take(), [], "a did without a will");
    let other = make_thing("other", 0, 0);
    runtime::send(other, "willChangeValueForKey:", &[make_string("title")]);
    runtime::send(
        other,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("title"), OPTION_NEW | OPTION_OLD, 0],
    );
    runtime::send(other, "didChangeValueForKey:", &[make_string("title")]);
    assert_eq!(take(), [], "added between the will and the did");
    runtime::send(object, "willChangeValueForKey:", &[make_string("title")]);
    runtime::send(object, "didChangeValueForKey:", &[make_string("title")]);
    assert_eq!(
        take(),
        [("title".to_string(), text("before"), text("before"), false)],
        "a will/did pair still tells"
    );
}

/// `+keyPathsForValuesAffecting<Key>` makes derived keys receive changes from their dependent paths.
#[own_test]
fn observers_of_derived_key_hear_changes_of_dependent_keys() {
    setup_once();
    let make_string = string::make;
    make_thing("define the parent class", 0, 0);
    let class = define_class("KvoDepThing", "KvcTestThing", INSTANCE_HEADER_BYTES);
    methods(
        class,
        &[
            ("fullTitle", derived_full_title as usize),
            ("childTitle", derived_child_title as usize),
        ],
    );
    class_methods(
        class,
        &[
            (
                "keyPathsForValuesAffectingFullTitle",
                derived_affecting_full_title as usize,
            ),
            (
                "keyPathsForValuesAffectingChildTitle",
                derived_affecting_child_title as usize,
            ),
        ],
    );
    let make_derived = |title: &str, child: Id| {
        let object = runtime::alloc_instance(class);
        property_set(object, "title", make_string(title) as u64);
        property_set(object, "child", child as u64);
        object
    };
    let send_message: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(runtime::ios_objc_msgSend as usize) };
    let (watcher, take) = note_taker();
    let object = make_derived("Al", 0);
    runtime::send(
        object,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("fullTitle"), OPTION_NEW | OPTION_OLD, 0],
    );
    send_message(object, runtime::sel("setTitle:"), make_string("Bob"));
    assert_eq!(
        take(),
        [("fullTitle".to_string(), text("Mr Bob"), text("Mr Al"), false)]
    );

    let (first, second) = (make_thing("one", 0, 0), make_thing("two", 0, 0));
    let parent = make_derived("parent", first);
    runtime::send(
        parent,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("childTitle"), OPTION_NEW, 0],
    );
    send_message(first, runtime::sel("setTitle:"), make_string("uno"));
    assert_eq!(
        take(),
        [("childTitle".to_string(), text("child uno"), None, false)],
        "the end of a dependent key path"
    );
    send_message(parent, runtime::sel("setChild:"), second);
    assert_eq!(
        take(),
        [("childTitle".to_string(), text("child two"), None, false)],
        "a link of it"
    );
    send_message(first, runtime::sel("setTitle:"), make_string("left"));
    assert_eq!(take(), [], "the old child is no longer depended on");
    send_message(second, runtime::sel("setTitle:"), make_string("dos"));
    assert_eq!(
        take(),
        [("childTitle".to_string(), text("child dos"), None, false)],
        "the new one is"
    );

    runtime::send(
        object,
        "removeObserver:forKeyPath:",
        &[watcher, make_string("fullTitle")],
    );
    runtime::send(
        parent,
        "removeObserver:forKeyPath:",
        &[watcher, make_string("childTitle")],
    );
    send_message(object, runtime::sel("setTitle:"), make_string("Cy"));
    send_message(second, runtime::sel("setTitle:"), make_string("tres"));
    assert_eq!(take(), [], "removed");
}

/// Observing a key path through an `NSProxy` skips `+keyPathsForValuesAffectingValueForKey:` cleanly.
#[own_test]
fn key_path_through_proxy_observes_without_exception() {
    setup_once();
    let proxy = runtime::alloc_instance(runtime::class_named("NSProxy"));
    let parent = make_thing("parent", 0, proxy);
    let (watcher, _take) = note_taker();
    let path = string::make("child.title");
    let (_, raised) = exception::catching(|| {
        runtime::send(
            parent,
            "addObserver:forKeyPath:options:context:",
            &[watcher, path, OPTION_NEW, 0],
        )
    });
    assert_eq!(
        raised.map(|thrown| string::get(runtime::send(thrown, "reason", &[]))),
        None
    );
    runtime::send(parent, "removeObserver:forKeyPath:", &[watcher, path]);
}

/// Framework-driven changes (`NSOperation` finishing) deliver Prior and old/new change notices.
#[own_test]
fn framework_changes_tell_the_old_value_and_prior() {
    setup_once();
    let make_string = string::make;
    let (watcher, take) = note_taker();
    let operation = runtime::send(runtime::class_named("NSOperation"), "new", &[]);
    runtime::send(
        operation,
        "addObserver:forKeyPath:options:context:",
        &[
            watcher,
            make_string("isFinished"),
            OPTION_NEW | OPTION_OLD | OPTION_PRIOR,
            0,
        ],
    );
    runtime::send(operation, "start", &[]);
    let no = string::describe(collections::number_bool(false));
    let yes = string::describe(collections::number_bool(true));
    assert_eq!(
        take(),
        [
            ("isFinished".to_string(), None, Some(no.clone()), true),
            ("isFinished".to_string(), Some(yes), Some(no), false),
        ]
    );
}

/// A framework change's Prior notice fires while the old state is still visible on the object.
#[own_test]
fn prior_notice_of_framework_change_comes_before_change() {
    setup_once();
    let class = define_class("KvoStateWatcher", "NSObject", INSTANCE_HEADER_BYTES);
    methods(
        class,
        &[(
            "observeValueForKeyPath:ofObject:change:context:",
            state_observe as usize,
        )],
    );
    let watcher = runtime::alloc_instance(class);
    let operation = runtime::send(runtime::class_named("NSOperation"), "new", &[]);
    runtime::send(
        operation,
        "addObserver:forKeyPath:options:context:",
        &[watcher, string::make("isFinished"), OPTION_NEW | OPTION_PRIOR, 0],
    );
    runtime::send(operation, "start", &[]);
    assert_eq!(*STATE_SEEN.lock().unwrap(), [(true, false), (false, true)]);
}

/// Pending `-willChangeValueForKey:` old values are isolated per thread, matching Apple's runtime.
#[own_test]
fn pending_changes_belong_to_their_thread() {
    setup_once();
    let make_string = string::make;
    let (watcher, take) = note_taker();
    let object = make_thing("one", 0, 0);
    runtime::send(
        object,
        "addObserver:forKeyPath:options:context:",
        &[watcher, make_string("title"), OPTION_NEW | OPTION_OLD, 0],
    );
    let (willed_sender, willed_receiver) = channel::<()>();
    let (go_sender, go_receiver) = channel::<()>();
    let other = std::thread::spawn(move || {
        runtime::send(object, "willChangeValueForKey:", &[string::make("title")]);
        willed_sender.send(()).unwrap();
        go_receiver.recv().unwrap();
        runtime::send(object, "didChangeValueForKey:", &[string::make("title")]);
    });
    willed_receiver.recv().unwrap();
    property_set(object, "title", make_string("two") as u64);
    runtime::send(object, "willChangeValueForKey:", &[make_string("title")]);
    go_sender.send(()).unwrap();
    other.join().unwrap();
    assert_eq!(
        take(),
        [("title".to_string(), text("two"), text("one"), false)],
        "the other thread's did tells its own old value"
    );
    runtime::send(object, "didChangeValueForKey:", &[make_string("title")]);
    assert_eq!(
        take(),
        [("title".to_string(), text("two"), text("two"), false)],
        "and this thread's its own"
    );
}
