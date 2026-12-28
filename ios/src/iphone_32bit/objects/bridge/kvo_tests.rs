//! Tests for automatic/manual KVO notifications and `objc_msgSend` send-lane invalidation.
//!
//! Run by `cargo test` inside `objects::bridge`. Uses `super::test_support`, `super::*`,
//! `arm32_bridge::translator::send_cache::SendCache`, `crate::apple::core_data`,
//! `crate::apple_objects::runtime`, and `crate::loader::run`.
//!
//! Main parts, in order: host KVO observer callbacks, automatic KVO setter test, send-lane
//! population and KVO eviction test, and manual-notification opt-out test.

use std::sync::{Mutex, Once};

use arm32_bridge::translator::send_cache::SendCache;
use guest32_image::{ClassRo32, ClassTarget, ObjcMetadata32};

use crate::apple::core_data::{collections, string as apple_string};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::run;

use super::super::convert::HostFrame;
use super::super::{mirror, testing::Fake};
use super::test_support::{class32, method, send};
use super::{dispatch_from_host, install, send_from_guest, use_lane, Bridge, SendKind};

static KVO_HEARD: Mutex<Vec<(String, Id, Id)>> = Mutex::new(Vec::new());
static MANUAL_KVO_HEARD: Mutex<Vec<(String, Id, Id)>> = Mutex::new(Vec::new());

extern "C" fn host_observe(_this: Id, _: Sel, path: Id, object: Id, change: Id, _context: usize) {
    let new_value = collections::dictionary_get(change, apple_string::make("new"));
    KVO_HEARD
        .lock()
        .unwrap()
        .push((apple_string::get(path), object, new_value));
}

/// For the send-lane test, which needs someone observing but never checks what they hear:
/// recording it in `KVO_HEARD` would leave a stale notice for the setter test.
extern "C" fn host_observe_unchecked(_this: Id, _: Sel, _path: Id, _object: Id, _change: Id, _context: usize) {}

extern "C" fn host_observe_manual(_this: Id, _: Sel, path: Id, object: Id, change: Id, _context: usize) {
    let new_value = collections::dictionary_get(change, apple_string::make("new"));
    MANUAL_KVO_HEARD
        .lock()
        .unwrap()
        .push((apple_string::get(path), object, new_value));
}

/// A game's own setter sent to an object something observes tells the
/// observer, as Apple's automatic KVO does. SpellCraft's wand learns of its
/// new spell this way; without it the wand never charged.
#[own_test]
fn game_setter_on_an_observed_game_object_tells_the_observer() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let watcher_class = {
        let mut runtime_state = runtime::lock();
        let root = runtime_state.by_name["NSObject"];
        let class = runtime_state.define_class("G32KvoWatcher", root, 8);
        let observe = runtime_state.sel("observeValueForKeyPath:ofObject:change:context:");
        runtime_state.add_method(class, observe, host_observe as usize);
        class
    };
    let fake = Fake::new();
    let wand = class32(
        fake,
        "G32Wand",
        ClassTarget::External("NSObject".into()),
        "NSObject",
        vec![
            method("setSpell:", "v12@0:4@8", 0x2401),
            method("spell", "@8@0:4", 0x2411),
        ],
    );
    let class = wand.address;
    let metadata = ObjcMetadata32 {
        classes: vec![wand],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    static SPELL: Mutex<u32> = Mutex::new(0);
    fake.code(0x2401, |words| {
        *SPELL.lock().unwrap() = words[2];
        0
    });
    fake.code(0x2411, |_| u64::from(*SPELL.lock().unwrap()));
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let guest = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let object = send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let watcher = guest(runtime::alloc_instance(watcher_class));
    let hex = apple_string::make("Hex of Chaos");
    send(
        bridge,
        fake,
        &[
            object,
            selector("addObserver:forKeyPath:options:context:"),
            watcher,
            guest(apple_string::make("spell")),
            1,
            0,
        ],
    )
    .unwrap();
    send(bridge, fake, &[object, selector("setSpell:"), guest(hex)]).unwrap();
    let host = bridge.lock().unwrap().host_object(object).unwrap();
    let heard = std::mem::take(&mut *KVO_HEARD.lock().unwrap());
    assert_eq!(heard, [("spell".to_string(), host, hex)]);
}

/// Translated code jumps straight to what `objc_msgSend`'s lane holds
/// (`translator::send_cache`). A game method the bridge found goes in, and a
/// method change empties it; a setter KVO announces must keep coming back
/// to the bridge, so observing it empties the lane and it stays out.
#[own_test]
fn remembered_game_methods_go_into_the_send_lane_but_not_observed_setters() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let watcher_class = {
        let mut runtime_state = runtime::lock();
        let root = runtime_state.by_name["NSObject"];
        let class = runtime_state.define_class("G32LaneWatcher", root, 8);
        let observe = runtime_state.sel("observeValueForKeyPath:ofObject:change:context:");
        runtime_state.add_method(class, observe, host_observe_unchecked as usize);
        class
    };
    let fake = Fake::new();
    let wand = class32(
        fake,
        "G32LaneWand",
        ClassTarget::External("NSObject".into()),
        "NSObject",
        vec![
            method("setCharm:", "v12@0:4@8", 0x2501),
            method("charm", "@8@0:4", 0x2511),
        ],
    );
    let class = wand.address;
    let metadata = ObjcMetadata32 {
        classes: vec![wand],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let lane = SendCache::leaked();
    use_lane(&mut bridge.lock().unwrap(), lane);
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    static CHARM: Mutex<u32> = Mutex::new(0);
    fake.code(0x2501, |words| {
        *CHARM.lock().unwrap() = words[2];
        0
    });
    fake.code(0x2511, |_| u64::from(*CHARM.lock().unwrap()));
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let guest = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let object = send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let (set_charm, charm) = (selector("setCharm:"), selector("charm"));
    send(bridge, fake, &[object, charm]).unwrap();
    send(bridge, fake, &[object, set_charm, 0]).unwrap();
    assert_eq!(
        (lane.get(class, charm), lane.get(class, set_charm)),
        (Some(0x2511), Some(0x2501))
    );
    let watcher = guest(runtime::alloc_instance(watcher_class));
    let key = guest(apple_string::make("charm"));
    send(
        bridge,
        fake,
        &[
            object,
            selector("addObserver:forKeyPath:options:context:"),
            watcher,
            key,
            1,
            0,
        ],
    )
    .unwrap();
    assert_eq!(lane.get(class, set_charm), None, "observing the key empties the lane");
    send(bridge, fake, &[object, set_charm, 0]).unwrap();
    send(bridge, fake, &[object, charm]).unwrap();
    assert_eq!(
        (lane.get(class, charm), lane.get(class, set_charm)),
        (Some(0x2511), None),
        "the observed setter stays out"
    );
    send(
        bridge,
        fake,
        &[object, selector("removeObserver:forKeyPath:"), watcher, key],
    )
    .unwrap();
    assert!(bridge
        .lock()
        .unwrap()
        .classes
        .add_method(class, "glow", 0x2521, "v8@0:4"));
    assert_eq!(lane.get(class, charm), None, "a new method empties the lane");
}

/// A game class may turn the automatic notice off and announce changes
/// itself (`+automaticallyNotifiesObserversForKey:` returning NO). The
/// bridge must ask the game's own class method: inheriting NSObject's YES
/// would announce every change a second time.
#[own_test]
fn game_that_announces_its_own_changes_is_not_announced_for_twice() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let watcher_class = {
        let mut runtime_state = runtime::lock();
        let root = runtime_state.by_name["NSObject"];
        let class = runtime_state.define_class("G32ManualKvoWatcher", root, 8);
        let observe = runtime_state.sel("observeValueForKeyPath:ofObject:change:context:");
        runtime_state.add_method(class, observe, host_observe_manual as usize);
        class
    };
    let fake = Fake::new();
    let mut wand = class32(
        fake,
        "G32ManualWand",
        ClassTarget::External("NSObject".into()),
        "NSObject",
        vec![
            method("setSpell:", "v12@0:4@8", 0x2401),
            method("spell", "@8@0:4", 0x2411),
        ],
    );
    wand.meta = ClassRo32 {
        flags: 1,
        methods: vec![method("automaticallyNotifiesObserversForKey:", "c12@0:4@8", 0x2421)],
        ..Default::default()
    };
    let class = wand.address;
    let metadata = ObjcMetadata32 {
        classes: vec![wand],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let guest = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let key = guest(apple_string::make("spell"));
    let (will, did) = (selector("willChangeValueForKey:"), selector("didChangeValueForKey:"));
    static SPELL: Mutex<u32> = Mutex::new(0);
    static OVERRIDE_ASKED: Mutex<Option<Id>> = Mutex::new(None);
    fake.code(0x2401, move |words| {
        let announce = |selector_word: u32| {
            let notice_words = [words[0], selector_word, key];
            let get = |i: u32| notice_words.get(i as usize).copied().unwrap_or(0);
            send_from_guest(bridge, fake, SendKind::Normal, &get).unwrap();
        };
        announce(will);
        *SPELL.lock().unwrap() = words[2];
        announce(did);
        0
    });
    fake.code(0x2411, |_| u64::from(*SPELL.lock().unwrap()));
    // NO for the observed key; the key it was asked about is kept.
    fake.code(0x2421, move |words| {
        let asked = bridge.lock().unwrap().host_object(words[2]).unwrap_or(0);
        *OVERRIDE_ASKED.lock().unwrap() = Some(asked);
        0
    });
    let object = send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let watcher = guest(runtime::alloc_instance(watcher_class));
    let hex = apple_string::make("Hex of Chaos");
    send(
        bridge,
        fake,
        &[
            object,
            selector("addObserver:forKeyPath:options:context:"),
            watcher,
            key,
            1,
            0,
        ],
    )
    .unwrap();
    send(bridge, fake, &[object, selector("setSpell:"), guest(hex)]).unwrap();
    let host = bridge.lock().unwrap().host_object(object).unwrap();
    let heard = std::mem::take(&mut *MANUAL_KVO_HEARD.lock().unwrap());
    assert_eq!(heard, [("spell".to_string(), host, hex)], "one notice, the game's own");
    let asked = OVERRIDE_ASKED
        .lock()
        .unwrap()
        .expect("the game's own class method was asked");
    assert_eq!(apple_string::get(asked), "spell", "asked about the observed key");
    assert_eq!(
        send(bridge, fake, &[object, selector("spell")]).unwrap() as u32,
        guest(hex)
    );
}
