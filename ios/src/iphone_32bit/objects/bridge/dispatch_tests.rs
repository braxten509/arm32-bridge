//! Tests for guest/host message dispatch, super calls, ivar sliding, and send caching.
//!
//! Run by `cargo test` inside `objects::bridge`. Uses `super::test_support`, `super::*`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::report`.
//!
//! Main parts, in order: core guest/host/super dispatch tests, ivar sliding, intermediate
//! super calls, game/host/framework send-cache invalidation, host address reuse, and `-bytes`
//! unlocking across overridden `-length`.

use std::sync::Mutex;

use guest32_image::{ClassRo32, ClassTarget, Ivar32, ObjcMetadata32};

use crate::apple::shared::counted;
use crate::apple_objects::runtime;
use crate::loader::report;

use super::super::convert::{HostArgs, HostFrame, HostRet};
use super::super::{functions, mirror, testing::Fake};
use super::test_support::{class32, game, host_class, method, send, HOST_ALPHA, HOST_BYTES};
use super::{dispatch_from_host, install, send_from_guest, Bridge, GuestSide, SendKind};

#[own_test]
fn guest_messages_reach_game_code_host_code_and_super() {
    let host_view = host_class("G32HostView");
    let fake = Fake::new();
    let (bridge, class, meta) = game(fake);
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);

    // `+[G32Sprite alloc]` goes to the host's alloc with the mirror class; the
    // guest gets a guest instance of the game class (isa = the game class).
    let object = send(&bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    assert_eq!(fake.u32_at(object), class);
    let host = bridge.lock().unwrap().host_object(object).unwrap();
    let mirror_class = runtime::lock().class_of(host);
    assert_eq!(runtime::lock().classes[&mirror_class].superclass, host_view);
    // Identity is stable both ways.
    assert_eq!(bridge.lock().unwrap().guest_object(fake, host).unwrap(), object);
    // Counted from its alloc, for the "would dealloc" log (`counted.rs`).
    assert_eq!(counted::game_count(host), Some(1));

    // A game method runs as guest code with the guest's words.
    fake.code(0x2011, |words| u64::from(words[2] * 3));
    assert_eq!(send(&bridge, fake, &[object, selector("tick:"), 14]).unwrap(), 42);

    // `-setAlpha:` is the game's; it calls `[super setAlpha:]` which must reach
    // the host's implementation (not the mirror's trampoline again).
    let bridge_ref: &'static Mutex<Bridge> = Box::leak(Box::new(bridge));
    let super_struct = fake.alloc_permanent(8);
    fake.code(0x2001, move |words| {
        fake.write(super_struct, &[words[0].to_le_bytes(), class.to_le_bytes()].concat());
        let super_words = [super_struct, words[1], words[2]];
        let get = |i: u32| super_words[i as usize];
        send_from_guest(bridge_ref, fake, SendKind::Super2, &get).unwrap();
        0
    });
    let alpha = bridge_ref.lock().unwrap().guest_selector(fake, "setAlpha:");
    send(bridge_ref, fake, &[object, alpha, 0.5f32.to_bits()]).unwrap();
    assert_eq!(
        HOST_ALPHA
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.0 == host)
            .collect::<Vec<_>>(),
        [&(host, 0.5)]
    );

    // A framework selector the game does not implement goes to the host with
    // converted types: `-frame` (CGRect stret) and `-objectAtIndex:` (id result).
    let output = fake.alloc_permanent(16);
    let frame_selector = bridge_ref.lock().unwrap().guest_selector(fake, "frame");
    let stret_words = [output, object, frame_selector];
    let get = |i: u32| stret_words[i as usize];
    send_from_guest(bridge_ref, fake, SendKind::Stret, &get).unwrap();
    let floats: Vec<f32> = fake
        .read(output, 16)
        .chunks(4)
        .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
        .collect();
    assert_eq!(floats, [1.0, 2.0, 30.0, 40.0]);
    let at = bridge_ref.lock().unwrap().guest_selector(fake, "objectAtIndex:");
    assert_eq!(send(bridge_ref, fake, &[object, at, 0]).unwrap() as u32, object);
    // `-bytes` points into host memory: the guest gets a copy in guest memory.
    let bytes = bridge_ref.lock().unwrap().guest_selector(fake, "bytes");
    let copy = send(bridge_ref, fake, &[object, bytes]).unwrap() as u32;
    assert_eq!(fake.read(copy, 4), HOST_BYTES);

    // A class method of the game runs on the guest class object.
    fake.code(0x2021, move |words| u64::from(words[0]));
    let sprite = bridge_ref.lock().unwrap().guest_selector(fake, "sprite");
    assert_eq!(send(bridge_ref, fake, &[class, sprite]).unwrap() as u32, class);
    let _ = meta;

    // A selector with no encoding and no game method fails loudly with its name.
    let unknown = bridge_ref.lock().unwrap().guest_selector(fake, "frobnicate:");
    let error = send(bridge_ref, fake, &[object, unknown, 1]).unwrap_err();
    assert!(error.contains("frobnicate:"), "{error}");
    // Keeping going (always on the phone): that one message is skipped, the
    // game gets 0 back, and the log and the missing list name it.
    let mut watch = report::LineWatch::now();
    let skipped = functions::skip_missing(
        send_from_guest(bridge_ref, fake, SendKind::Normal, &|i| {
            [object, unknown, 1].get(i as usize).copied().unwrap_or(0)
        }),
        true,
    );
    assert_eq!(skipped.map(|result| (result.r0, result.r1)), Ok((0, 0)));
    assert!(
        watch.wait_for("ERROR: missing method", std::time::Duration::ZERO),
        "an error line in the log"
    );
    assert!(
        runtime::missing_methods()
            .iter()
            .any(|(name, _)| name.contains("frobnicate:")),
        "in the missing list"
    );
    // A failure that isn't a missing method still stops the call.
    assert!(functions::skip_missing(Err("guest object 0x10 is not known to the bridge".into()), true).is_err());

    // The host messages the game object: the trampoline converts and runs guest code.
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge_ref, fake, frame).unwrap();
    }));
    let tick = runtime::sel("tick:");
    let implementation = runtime::imp_for(host, tick).unwrap();
    let mut args = HostArgs::default();
    args.x[..3].copy_from_slice(&[host as u64, tick as u64, 5]);
    let host_ret: HostRet = mirror::call_host(implementation, &args);
    assert_eq!(host_ret.x[0] as u32, 15);
}

/// A game class whose superclass grew after it was compiled (ivars in the
/// superclass's `@implementation`) gets its ivars moved past the superclass,
/// keeping their alignment, like Apple's runtime does when it realizes classes.
#[own_test]
fn subclass_ivars_slide_past_larger_game_superclass() {
    host_class("G32HostSlideRoot");
    let fake = Fake::new();
    let ivar = |fake: &Fake, offset: u32, alignment: u32, size: u32| Ivar32 {
        offset_address: fake.words(&[offset]),
        offset,
        name: format!("_at{offset}"),
        type_encoding: "@".into(),
        alignment,
        size,
    };
    let mut base = class32(
        fake,
        "G32SlideBase",
        ClassTarget::External("G32HostSlideRoot".into()),
        "G32HostSlideRoot",
        vec![],
    );
    base.instance = ClassRo32 {
        instance_start: 4,
        instance_size: 16,
        ivars: vec![ivar(fake, 4, 2, 4), ivar(fake, 8, 2, 4), ivar(fake, 12, 2, 4)],
        ..Default::default()
    };
    // Compiled seeing only the root: one ivar at 4.
    let mut sub = class32(
        fake,
        "G32SlideSub",
        ClassTarget::Local(base.address),
        "G32HostSlideRoot",
        vec![],
    );
    sub.instance = ClassRo32 {
        instance_start: 4,
        instance_size: 8,
        ivars: vec![ivar(fake, 4, 2, 4)],
        ..Default::default()
    };
    // Below it, a double (8-aligned) compiled at 8: the slide keeps 8-alignment.
    let mut leaf = class32(
        fake,
        "G32SlideLeaf",
        ClassTarget::Local(sub.address),
        "G32HostSlideRoot",
        vec![],
    );
    leaf.instance = ClassRo32 {
        instance_start: 8,
        instance_size: 16,
        ivars: vec![ivar(fake, 8, 3, 8)],
        ..Default::default()
    };
    let (base_ivars, sub_ivar, leaf_ivar) = (
        base.instance.ivars.clone(),
        sub.instance.ivars[0].offset_address,
        leaf.instance.ivars[0].offset_address,
    );
    let (sub_class, leaf_class) = (sub.address, leaf.address);
    let metadata = ObjcMetadata32 {
        classes: vec![leaf, sub, base],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    assert_eq!(
        base_ivars
            .iter()
            .map(|ivar| fake.u32_at(ivar.offset_address))
            .collect::<Vec<_>>(),
        [4, 8, 12],
        "the superclass keeps its layout"
    );
    assert_eq!(fake.u32_at(sub_ivar), 16, "past the superclass's 16 bytes");
    assert_eq!(fake.u32_at(leaf_ivar), 24, "20 rounded up to the double's 8");
    let state = bridge.lock().unwrap();
    assert_eq!(
        state
            .classes
            .class(sub_class)
            .map(|class| (class.instance_start, class.instance_size)),
        Some((16, 20))
    );
    assert_eq!(
        state
            .classes
            .class(leaf_class)
            .map(|class| (class.instance_start, class.instance_size, class.ivars[0].offset)),
        Some((24, 32, 24))
    );
}

#[own_test]
fn super_calls_pass_through_intermediate_game_classes() {
    host_class("G32HostPanel");
    let fake = Fake::new();
    // G32Leaf : G32Middle : G32HostPanel; only G32Leaf has `-setAlpha:`, which
    // calls `[super setAlpha:]`. That must reach the host's method once.
    let middle = class32(
        fake,
        "G32Middle",
        ClassTarget::External("G32HostPanel".into()),
        "G32HostPanel",
        vec![],
    );
    let leaf = class32(
        fake,
        "G32Leaf",
        ClassTarget::Local(middle.address),
        "G32HostPanel",
        vec![method("setAlpha:", "v12@0:4f8", 0x2101)],
    );
    let leaf_class = leaf.address;
    let metadata = ObjcMetadata32 {
        classes: vec![middle, leaf],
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
    let entries: &'static Mutex<u32> = Box::leak(Box::new(Mutex::new(0)));
    let super_struct = fake.alloc_permanent(8);
    fake.code(0x2101, move |words| {
        *entries.lock().unwrap() += 1;
        if *entries.lock().unwrap() > 1 {
            return 0; // re-entered: the super call came back here
        }
        fake.write(
            super_struct,
            &[words[0].to_le_bytes(), leaf_class.to_le_bytes()].concat(),
        );
        let super_words = [super_struct, words[1], words[2]];
        send_from_guest(bridge, fake, SendKind::Super2, &|i| super_words[i as usize]).unwrap();
        0
    });
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(bridge, fake, &[leaf_class, selector("alloc")]).unwrap() as u32;
    let host = bridge.lock().unwrap().host_object(object).unwrap();
    send(bridge, fake, &[object, selector("setAlpha:"), 0.25f32.to_bits()]).unwrap();
    assert_eq!(*entries.lock().unwrap(), 1);
    assert!(HOST_ALPHA.lock().unwrap().contains(&(host, 0.25)));
}

#[own_test]
fn repeated_game_message_uses_the_remembered_method_until_the_game_adds_one() {
    // SpellCraft's fights stalled ~70 ms twice a second: every message
    // looked its method up again by name. The answer is now remembered per
    // (class, selector), and forgotten when the game adds a method.
    host_class("G32HostCachePanel");
    let fake = Fake::new();
    let base = class32(
        fake,
        "G32CacheBase",
        ClassTarget::External("G32HostCachePanel".into()),
        "G32HostCachePanel",
        vec![method("spin", "i8@0:4", 0x2201)],
    );
    let leaf = class32(
        fake,
        "G32CacheLeaf",
        ClassTarget::Local(base.address),
        "G32HostCachePanel",
        vec![],
    );
    let leaf_class = leaf.address;
    let metadata = ObjcMetadata32 {
        classes: vec![base, leaf],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    fake.code(0x2201, |_| 1);
    fake.code(0x2211, |_| 2);
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(&bridge, fake, &[leaf_class, selector("alloc")]).unwrap() as u32;
    let spin = selector("spin");
    assert_eq!(send(&bridge, fake, &[object, spin]).unwrap(), 1);
    assert!(
        bridge.lock().unwrap().classes.cached_send(leaf_class, spin).is_some(),
        "the answer is remembered"
    );
    assert_eq!(send(&bridge, fake, &[object, spin]).unwrap(), 1);
    // `class_addMethod`: the leaf's own `-spin` answers from now on.
    assert!(bridge
        .lock()
        .unwrap()
        .classes
        .add_method(leaf_class, "spin", 0x2211, "i8@0:4"));
    assert_eq!(send(&bridge, fake, &[object, spin]).unwrap(), 2);
}

#[own_test]
fn repeated_host_call_into_game_method_is_remembered_until_the_game_replaces_it() {
    // Card flips spent ~1.3 ms per burst finding the same game methods by
    // name for the host's calls. The answer is now remembered per (class,
    // selector), and forgotten when the game's methods change.
    host_class("G32HostEntryPanel");
    let fake = Fake::new();
    let card = class32(
        fake,
        "G32EntryCard",
        ClassTarget::External("G32HostEntryPanel".into()),
        "G32HostEntryPanel",
        vec![method("flip:", "i12@0:4i8", 0x2301)],
    );
    let class = card.address;
    let metadata = ObjcMetadata32 {
        classes: vec![card],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    fake.code(0x2301, |words| u64::from(words[2]) + 1);
    fake.code(0x2311, |words| u64::from(words[2]) + 100);
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(&bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let host = bridge.lock().unwrap().host_object(object).unwrap();
    let flip = runtime::sel("flip:");
    let call = |argument: u64| {
        let mut frame = HostFrame {
            x: [host as u64, flip as u64, argument, 0, 0, 0, 0, 0, 0],
            ..Default::default()
        };
        dispatch_from_host(&bridge, fake, &mut frame).unwrap();
        frame.ret.x[0]
    };
    assert_eq!(call(1), 2);
    assert!(
        bridge.lock().unwrap().classes.cached_guest_entry(class, flip).is_some(),
        "the answer is remembered"
    );
    assert_eq!(call(2), 3);
    // The game swaps the method's code: the new code runs from now on.
    assert_eq!(
        bridge.lock().unwrap().classes.replace_method(class, "flip:", 0x2311),
        Some(0x2301)
    );
    assert_eq!(call(3), 103);
}

#[own_test]
fn host_address_reused_by_another_class_gets_its_own_game_object() {
    // A freed object's address can come back as another class's object:
    // the game object remembered for the address must not be handed out.
    let other = host_class("G32HostReusePanel");
    let fake = Fake::new();
    let card = class32(
        fake,
        "G32ReuseCard",
        ClassTarget::External("G32HostReusePanel".into()),
        "G32HostReusePanel",
        vec![],
    );
    let class = card.address;
    let metadata = ObjcMetadata32 {
        classes: vec![card],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(&bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let mut state = bridge.lock().unwrap();
    let host = state.host_object(object).unwrap();
    assert_eq!(state.guest_object(fake, host).unwrap(), object);
    assert_eq!(state.guest_object(fake, host).unwrap(), object, "asked again");
    unsafe { *(host as *mut usize) = other };
    assert_ne!(state.guest_object(fake, host).unwrap(), object);
}

#[own_test]
fn bytes_asks_game_override_of_length_without_holding_the_bridge() {
    host_class("G32HostBlobBase");
    let fake = Fake::new();
    // G32Blob : G32HostBlobBase overrides `-length` in guest code (2 bytes).
    let blob = class32(
        fake,
        "G32Blob",
        ClassTarget::External("G32HostBlobBase".into()),
        "G32HostBlobBase",
        vec![method("length", "I8@0:4", 0x2201)],
    );
    let class = blob.address;
    let metadata = ObjcMetadata32 {
        classes: vec![blob],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    fake.code(0x2201, |_| 2);
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let bytes = selector("bytes");
    let (done, result) = std::sync::mpsc::channel();
    std::thread::spawn(move || done.send(send(bridge, fake, &[object, bytes])).unwrap());
    let copy = result
        .recv_timeout(crate::apple::shared::test_gate::HANG_LIMIT)
        .expect("-bytes deadlocked on the bridge lock")
        .unwrap() as u32;
    assert_eq!(fake.read(copy, 2), &HOST_BYTES[..2]);
}

#[own_test]
fn repeated_framework_message_is_remembered_and_still_reaches_the_host() {
    // SpellCraft's HUD sends ~700 messages twice a second, most to the
    // framework: each repeat looked its target and types up by name again.
    // The answer is remembered per (class, selector), and forgotten when
    // the game adds a method.
    host_class("G32HostRememberPanel");
    let fake = Fake::new();
    let leaf = class32(
        fake,
        "G32RememberLeaf",
        ClassTarget::External("G32HostRememberPanel".into()),
        "G32HostRememberPanel",
        vec![],
    );
    let class = leaf.address;
    let metadata = ObjcMetadata32 {
        classes: vec![leaf],
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(&bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let host = bridge.lock().unwrap().host_object(object).unwrap();
    let alpha = selector("setAlpha:");
    let seen = || {
        HOST_ALPHA
            .lock()
            .unwrap()
            .iter()
            .filter(|entry| entry.0 == host)
            .map(|entry| entry.1)
            .collect::<Vec<_>>()
    };
    send(&bridge, fake, &[object, alpha, 0.25f32.to_bits()]).unwrap();
    assert!(
        bridge.lock().unwrap().classes.cached_host_send(class, alpha).is_some(),
        "the answer is remembered"
    );
    send(&bridge, fake, &[object, alpha, 0.5f32.to_bits()]).unwrap();
    assert_eq!(seen(), [0.25, 0.5], "the repeat reaches the host with its own argument");
    // A struct result (stret) and an id result answer from memory alike.
    let (output, frame) = (fake.alloc_permanent(16), selector("frame"));
    for _ in 0..2 {
        fake.write(output, &[0; 16]);
        send_from_guest(&bridge, fake, SendKind::Stret, &|i| [output, object, frame][i as usize]).unwrap();
        let floats: Vec<f32> = fake
            .read(output, 16)
            .chunks(4)
            .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
            .collect();
        assert_eq!(floats, [1.0, 2.0, 30.0, 40.0]);
    }
    let at = selector("objectAtIndex:");
    for _ in 0..2 {
        assert_eq!(send(&bridge, fake, &[object, at, 0]).unwrap() as u32, object);
    }
    // `class_addMethod`: the game's own `-setAlpha:` answers from now on.
    fake.code(0x2301, |_| 0);
    assert!(bridge
        .lock()
        .unwrap()
        .classes
        .add_method(class, "setAlpha:", 0x2301, "v12@0:4f8"));
    send(&bridge, fake, &[object, alpha, 0.75f32.to_bits()]).unwrap();
    assert_eq!(seen(), [0.25, 0.5], "the game's method, not the host's");
}
