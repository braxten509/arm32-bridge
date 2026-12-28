//! Tests for proxies, framework class records, protocols, block wrappers, and game fixes.
//!
//! Run by `cargo test` inside `objects::bridge`. Uses `super::test_support`, `super::*`,
//! `crate::apple::core_data::string`, `crate::apple_objects::runtime`, `crate::apple_system::mach`,
//! and `crate::loader::run`.
//!
//! Main parts, in order: CoreGraphics proxy tests, protocol bridging tests, guest framework
//! class chain and unmapped-pointer tests, kept block wrapper tests, missing-argument dispatch
//! tests, and SpellCraft tutorial and news-bar game-fix tests.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::sync::{Mutex, Once};

use guest32_image::{ClassRo32, ClassTarget, ObjcClass32, ObjcMetadata32, ObjcProtocol32};

use crate::apple::core_data::string as apple_string;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;
use crate::loader::run;

use super::super::convert::{HostArgs, HostFrame};
use super::super::{mirror, testing::Fake};
use super::test_support::{class32, host_class, method, send};
use super::{
    dispatch_from_host, in_wrapper_scope, install, is_host_object, set_block_owner, wrapper_guest, Bridge, GuestSide,
    Special, BLOCK_NEEDS_FREE, BLOCK_REFCOUNT_MASK,
};

static HOST_CG: Mutex<Vec<Id>> = Mutex::new(Vec::new());

extern "C" fn host_cg_image(this: Id, _: Sel) -> Id {
    // A CGImage is an object of this layer, kept beside its UIImage.
    unsafe { *((this + 8) as *const Id) }
}

extern "C" fn host_init_with_cg_image(this: Id, _: Sel, image: Id) -> Id {
    HOST_CG.lock().unwrap().push(image);
    this
}

#[own_test]
fn cg_objects_from_getters_cross_as_their_proxies() {
    let class = host_class("G32HostImage");
    {
        let mut runtime_state = runtime::lock();
        let (get, init) = (runtime_state.sel("CGImage"), runtime_state.sel("initWithCGImage:"));
        runtime_state.add_method(class, get, host_cg_image as usize);
        runtime_state.add_method(class, init, host_init_with_cg_image as usize);
    }
    let (image, cg_image) = (
        runtime::alloc_instance(class),
        runtime::alloc_instance(host_class("G32HostCGImage")),
    );
    unsafe { *((image + 8) as *mut Id) = cg_image };
    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap());
    let proxy = bridge.lock().unwrap().guest_object(fake, image).unwrap();
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    // `-CGImage` returns `^{CGImage=}`: a host pointer outside guest memory.
    let guest_cg = send(&bridge, fake, &[proxy, selector("CGImage")]).unwrap() as u32;
    assert_eq!(
        guest_cg,
        bridge.lock().unwrap().guest_object(fake, cg_image).unwrap(),
        "the CG object's own proxy"
    );
    send(&bridge, fake, &[proxy, selector("initWithCGImage:"), guest_cg]).unwrap();
    assert_eq!(*HOST_CG.lock().unwrap(), [cg_image]);
}

#[own_test]
fn game_protocols_cross_the_bridge_and_game_classes_conform_to_them() {
    // SpellCraft asks `-conformsToProtocol:` with its own protocols: each is a
    // `protocol_t` in the game's image (isa 0 there), which the host's
    // NSObject reads in its own layout, and the class's host mirror must
    // list the protocols the game class adopts.
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let (class, meta) = (fake.alloc_permanent(20), fake.alloc_permanent(20));
    fake.write(class, &meta.to_le_bytes());
    let (drawing, base, other) = (
        fake.alloc_permanent(32),
        fake.alloc_permanent(32),
        fake.alloc_permanent(32),
    );
    let protocol = |address: u32, name: &str, protocols: Vec<u32>| ObjcProtocol32 {
        address,
        name: name.into(),
        protocols,
        instance_methods: vec![method("draw", "v8@0:4", 0)],
        class_methods: vec![],
        optional_instance_methods: vec![],
        optional_class_methods: vec![],
        properties: vec![],
    };
    let metadata = ObjcMetadata32 {
        classes: vec![ObjcClass32 {
            address: class,
            name: "G32Shape".into(),
            superclass: ClassTarget::External("NSObject".into()),
            meta_address: meta,
            meta_isa: ClassTarget::External("NSObject".into()),
            meta_superclass: ClassTarget::External("NSObject".into()),
            instance: ClassRo32 {
                instance_start: 4,
                instance_size: 4,
                protocols: vec![drawing],
                ..Default::default()
            },
            meta: ClassRo32 {
                flags: 1,
                protocols: vec![drawing],
                ..Default::default()
            },
        }],
        protocols_by_address: [
            (drawing, protocol(drawing, "G32Drawing", vec![base])),
            (base, protocol(base, "G32Base", vec![])),
            (other, protocol(other, "G32Other", vec![])),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    };
    let bridge = Mutex::new(Bridge::new(&metadata).unwrap());
    install(&bridge, fake, &metadata).unwrap();
    let host = bridge.lock().unwrap().host_object_for(fake, drawing).unwrap();
    assert_eq!(unsafe { runtime::cstr(*((host + 8) as *const usize)) }, "G32Drawing");
    assert_eq!(
        bridge.lock().unwrap().guest_object(fake, host).unwrap(),
        drawing,
        "the same protocol comes back"
    );
    assert_eq!(runtime::protocol_named("G32Drawing"), host, "objc_getProtocol finds it");
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(&bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let conforms = selector("conformsToProtocol:");
    assert_eq!(send(&bridge, fake, &[object, conforms, drawing]).unwrap() & 0xff, 1);
    assert_eq!(
        send(&bridge, fake, &[object, conforms, base]).unwrap() & 0xff,
        1,
        "a protocol it includes"
    );
    assert_eq!(send(&bridge, fake, &[object, conforms, other]).unwrap() & 0xff, 0);
    assert_eq!(
        send(&bridge, fake, &[class, conforms, drawing]).unwrap() & 0xff,
        1,
        "the class too"
    );
}

#[own_test]
fn framework_classes_are_built_in_guest_memory_with_their_chain() {
    host_class("G32HostBase");
    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap());
    let (class, meta) = bridge.lock().unwrap().framework_class(fake, "G32HostBase");
    // `class_t { isa, superclass, cache, vtable, data }` in 32-bit layout.
    assert_eq!(fake.u32_at(class), meta);
    assert_eq!(fake.u32_at(class + 4), 0);
    let class_ro = fake.u32_at(class + 16);
    let name = fake.u32_at(class_ro + 16);
    assert_eq!(fake.read(name, 12), b"G32HostBase\0");
    // A root metaclass is its own isa, and its superclass is the root class.
    assert_eq!((fake.u32_at(meta), fake.u32_at(meta + 4)), (meta, class));
    assert_eq!(fake.u32_at(fake.u32_at(meta + 16)) & 1, 1);
    // Same class every time; host class objects map to it.
    assert_eq!(bridge.lock().unwrap().framework_class(fake, "G32HostBase").0, class);
    let host = runtime::class_named("G32HostBase");
    assert_eq!(bridge.lock().unwrap().guest_object(fake, host).unwrap(), class);
    // A host instance gets a proxy whose isa is the guest class.
    let object = runtime::alloc_instance(host);
    let proxy = bridge.lock().unwrap().guest_object(fake, object).unwrap();
    assert_eq!(fake.u32_at(proxy), class);
    assert_eq!(bridge.lock().unwrap().host_object(proxy), Some(object));
    let _ = fake.text("");
}

/// Data that only looks like a pointer (Mach's `NDR_record` reads as
/// `0x1_0000_0000`; nothing is mapped there) is not an object, and checking
/// it must not read that memory.
#[own_test]
fn values_pointing_at_unmapped_memory_are_not_host_objects() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    assert!(!is_host_object(0x1_0000_0000));
    let page = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            4096,
            libc::PROT_NONE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    assert_ne!(page, libc::MAP_FAILED);
    assert!(!is_host_object(page as usize), "a page that can't be read");
    let object = runtime::send(runtime::class_named("NSObject"), "new", &[]);
    assert!(is_host_object(object), "a real object still counts");
}

/// A game block put in a framework collection stays the collection's (as
/// Apple's retain of a heap block does): reading it back later gives the
/// game its own block, alive. SpellCraft's purchase handlers wait in a
/// dictionary in an array until the purchase ends.
#[own_test]
fn game_blocks_kept_by_framework_collections_come_back_alive() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let malloc_isa = fake.words(&[0; 5]);
    bridge.lock().unwrap().set_special(malloc_isa, Special::MallocBlock);
    let descriptor = fake.words(&[0, 20]);
    let heap = |invoke: u32| fake.words(&[malloc_isa, BLOCK_NEEDS_FREE | 2, 0, invoke, descriptor]);
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let guest = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let count = |block: u32| fake.u32_at(block + 4) & BLOCK_REFCOUNT_MASK;

    // `dictionaryWithObjectsAndKeys:(handler, @"handler", nil)`, then `objectForKey:`.
    let handler = heap(0x4501);
    let key = guest(apple_string::make("handler"));
    let class = bridge.lock().unwrap().framework_class(fake, "NSMutableDictionary").0;
    let dictionary = send(
        bridge,
        fake,
        &[class, selector("dictionaryWithObjectsAndKeys:"), handler, key, 0],
    )
    .unwrap() as u32;
    assert_eq!(count(handler), 4, "the dictionary holds its own reference");
    assert_eq!(
        send(bridge, fake, &[dictionary, selector("objectForKey:"), key]).unwrap() as u32,
        handler
    );

    // `addObject:`, then `objectAtIndex:`; the same block is found again.
    let other = heap(0x4502);
    let list = guest(runtime::send(runtime::class_named("NSMutableArray"), "new", &[]));
    send(bridge, fake, &[list, selector("addObject:"), other]).unwrap();
    assert_eq!(
        send(bridge, fake, &[list, selector("objectAtIndex:"), 0]).unwrap() as u32,
        other
    );
    assert_eq!(
        send(bridge, fake, &[list, selector("containsObject:"), other]).unwrap() as u8,
        1
    );
    assert_eq!(count(other), 4);
    assert!(!fake.freed.lock().unwrap().contains(&other));
    // A queue that ran the kept wrapper and lets go of it (its dispose
    // helper) leaves the collection's reference alone.
    let kept = bridge.lock().unwrap().host_object_for(fake, other).unwrap();
    let dispose: extern "C" fn(usize) =
        unsafe { std::mem::transmute(*((*((kept + 24) as *const usize) + 24) as *const usize)) };
    dispose(kept);
    assert_eq!(count(other), 4);
    assert_eq!(
        send(bridge, fake, &[list, selector("objectAtIndex:"), 0]).unwrap() as u32,
        other
    );
}

/// A host copy of a game block (`_Block_copy`) that a collection keeps lives
/// on through the host's own release of it, as Apple's retain by the
/// collection keeps it. A kept block belongs to its bridge: another bridge
/// with a block at the same guest address doesn't get it.
#[own_test]
fn kept_host_copy_outlives_its_release_and_belongs_to_its_bridge() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let make = || {
        let fake = Fake::new();
        let bridge: &'static Mutex<Bridge> =
            Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
        let malloc_isa = fake.words(&[0; 5]);
        bridge.lock().unwrap().set_special(malloc_isa, Special::MallocBlock);
        let descriptor = fake.words(&[0, 20]);
        (
            fake,
            bridge,
            fake.words(&[malloc_isa, BLOCK_NEEDS_FREE | 2, 0, 0x4601, descriptor]),
        )
    };
    let (fake, bridge, block) = make();
    set_block_owner(fake);
    let list = runtime::send(runtime::class_named("NSMutableArray"), "new", &[]);
    let copy = in_wrapper_scope(fake, || {
        let wrapper = bridge.lock().unwrap().host_object_for(fake, block)?;
        let copy = mach::block_copy(wrapper as *mut _) as usize;
        runtime::send(list, "addObject:", &[copy]);
        // The host's release (`apple_system`'s real `_Block_release`) doesn't end it.
        mach::block_release(copy as *mut _);
        Ok(copy)
    })
    .unwrap();
    mach::block_release(copy as *mut _);
    assert_eq!(wrapper_guest(copy), Some(block), "still a live wrapper");
    let guest_list = bridge.lock().unwrap().guest_object(fake, list).unwrap();
    let at = bridge.lock().unwrap().guest_selector(fake, "objectAtIndex:");
    assert_eq!(send(bridge, fake, &[guest_list, at, 0]).unwrap() as u32, block);

    // The game keeps it too (its wrapper lives on); a second bridge with a
    // block at the same guest address gets its own.
    let add = bridge.lock().unwrap().guest_selector(fake, "addObject:");
    send(bridge, fake, &[guest_list, add, block]).unwrap();
    let kept = in_wrapper_scope(fake, || bridge.lock().unwrap().host_object_for(fake, block)).unwrap();
    assert_eq!(wrapper_guest(kept), Some(block));
    let (other_fake, other_bridge, other_block) = make();
    assert_eq!(other_block, block, "the same address in the other guest");
    let other = in_wrapper_scope(other_fake, || {
        other_bridge.lock().unwrap().host_object_for(other_fake, other_block)
    })
    .unwrap();
    assert_ne!(other, kept);
}

/// `performSelector:withObject:` on a game method that takes three objects
/// (SpellCraft's `encounterCardSlidOff:finished:context:`): as on iOS it runs,
/// and the arguments the sender didn't pass are nil, not whatever the
/// argument registers last held.
#[own_test]
fn game_method_sent_fewer_arguments_than_it_takes_runs_with_nil_for_the_rest() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static SEEN: AtomicU64 = AtomicU64::new(u64::MAX);
    let fake = Fake::new();
    let class = class32(
        fake,
        "G32CardSlider",
        ClassTarget::External("NSObject".into()),
        "NSObject",
        vec![method("slidOff:finished:context:", "v20@0:4@8@12@16", 0x2601)],
    );
    let metadata = ObjcMetadata32 {
        classes: vec![class.clone()],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    fake.code(0x2601, |words| {
        SEEN.store(u64::from(words[2]) | u64::from(words[3] | words[4]) << 32, SeqCst);
        0
    });
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(bridge, fake, &[class.address, selector("new")]).unwrap() as u32;
    let host = bridge.lock().unwrap().host_object(object).unwrap();
    let card = runtime::send(runtime::class_named("NSObject"), "new", &[]);
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    static FAILED: Mutex<Option<String>> = Mutex::new(None);
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        if let Err(error) = dispatch_from_host(bridge, fake, frame) {
            *FAILED.lock().unwrap() = Some(error);
        }
    }));
    runtime::send(
        host,
        "performSelector:withObject:",
        &[runtime::sel("slidOff:finished:context:"), card],
    );
    assert_eq!(FAILED.lock().unwrap().take(), None);
    let guest_card = bridge.lock().unwrap().guest_object(fake, card).unwrap();
    assert_eq!(
        SEEN.load(SeqCst),
        u64::from(guest_card),
        "it ran, with nil for finished: and context:"
    );
}

#[own_test]
fn tutorial_waiting_for_skipped_story_box_goes_on() {
    // SpellCraft: a story box can line up a next box that shows only once.
    // After a quit mid-tutorial that next box was seen already, so the game
    // skips it, and the tutorial (which waits for that box to close) kept
    // the map locked. Nothing showing or lined up after a box with a next
    // box closes: the tutorial is told to go on.
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    host_class("G32HostStoryBase");
    let fake = Fake::new();
    let base = || ClassTarget::External("G32HostStoryBase".into());
    let class = |name: &str, methods| class32(fake, name, base(), "G32HostStoryBase", methods);
    let alert = class(
        "SCAlertController",
        vec![
            method("dialogViewDidClose:", "v12@0:4@8", 0x2301),
            method("currentAlert", "@8@0:4", 0x2311),
            method("alertQueue", "@8@0:4", 0x2321),
        ],
    );
    let mut tutorial = class(
        "SCTutorialController",
        vec![
            method("tutorialUnderway", "c8@0:4", 0x2341),
            method("beginStageInteraction", "v8@0:4", 0x2351),
        ],
    );
    tutorial.meta.methods = vec![method("tutorialController", "@8@0:4", 0x2331)];
    let dialog = class("G32StoryDialog", vec![method("spec", "@8@0:4", 0x2361)]);
    let spec = class("G32StorySpec", vec![method("stringValueForKey:", "@12@0:4@8", 0x2371)]);
    let text = class("G32StoryText", vec![method("length", "I8@0:4", 0x2381)]);
    let queue = class("G32StoryQueue", vec![method("count", "I8@0:4", 0x2391)]);
    let classes = [&alert, &tutorial, &dialog, &spec, &text, &queue].map(|entry| entry.address);
    let metadata = ObjcMetadata32 {
        classes: vec![alert, tutorial, dialog, spec, text, queue],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let [alert, tutorial, dialog, spec, text, queue] =
        classes.map(|address| send(bridge, fake, &[address, selector("alloc")]).unwrap() as u32);
    static SHOWING: AtomicU32 = AtomicU32::new(0);
    static NEXT_NAME: AtomicU32 = AtomicU32::new(0);
    static BEGUN: AtomicU32 = AtomicU32::new(0);
    fake.code(0x2301, |_| 0);
    fake.code(0x2311, |_| u64::from(SHOWING.load(SeqCst)));
    fake.code(0x2321, move |_| u64::from(queue));
    fake.code(0x2391, |_| 0);
    fake.code(0x2331, move |_| u64::from(tutorial));
    fake.code(0x2341, |_| 1);
    fake.code(0x2351, |_| u64::from(BEGUN.fetch_add(1, SeqCst)));
    fake.code(0x2361, move |_| u64::from(spec));
    fake.code(0x2371, move |_| u64::from(text));
    fake.code(0x2381, |_| u64::from(NEXT_NAME.load(SeqCst)));
    let close = || send(bridge, fake, &[alert, selector("dialogViewDidClose:"), dialog]).unwrap();
    // No next box: the tutorial's own `-dialogViewDidClose:` goes on.
    close();
    assert_eq!(BEGUN.load(SeqCst), 0);
    // A next box that is showing: the tutorial waits for it.
    NEXT_NAME.store(9, SeqCst);
    SHOWING.store(dialog, SeqCst);
    close();
    assert_eq!(BEGUN.load(SeqCst), 0);
    // A next box that was skipped: told to go on (each time, not only the first).
    SHOWING.store(0, SeqCst);
    close();
    close();
    assert_eq!(BEGUN.load(SeqCst), 2);
}

#[own_test]
fn spellcrafts_news_bar_is_hidden_when_it_joins_window() {
    // SpellCraft: its news bar (AELiveBarView) can only say "Offline" now that
    // its server is gone; the owner asked for it gone. It is hidden as it
    // joins a window, and left alone as it leaves one; also when our UIKit
    // (the host) tells it, as it does when the game adds it to a view.
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let base = host_class("G32HostNewsBarBase");
    let fake = Fake::new();
    let bar = class32(
        fake,
        "AELiveBarView",
        ClassTarget::External("G32HostNewsBarBase".into()),
        "G32HostNewsBarBase",
        vec![
            method("willMoveToWindow:", "v12@0:4@8", 0x2a01),
            method("setHidden:", "v12@0:4c8", 0x2a11),
        ],
    );
    let class = bar.address;
    let metadata = ObjcMetadata32 {
        classes: vec![bar],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let view = send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    static HIDDEN: AtomicU32 = AtomicU32::new(0);
    static MOVES: AtomicU32 = AtomicU32::new(0);
    fake.code(0x2a01, |_| u64::from(MOVES.fetch_add(1, SeqCst)));
    fake.code(0x2a11, |words| u64::from(HIDDEN.fetch_add(words[2] & 0xff, SeqCst)));
    // Leaving a window: the game's own method only.
    send(bridge, fake, &[view, selector("willMoveToWindow:"), 0]).unwrap();
    assert_eq!((MOVES.load(SeqCst), HIDDEN.load(SeqCst)), (1, 0));
    // Joining one: the game's method, then hidden.
    send(bridge, fake, &[view, selector("willMoveToWindow:"), 0x5000]).unwrap();
    assert_eq!((MOVES.load(SeqCst), HIDDEN.load(SeqCst)), (2, 1));
    // From the host.
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    let host = bridge.lock().unwrap().host_object(view).unwrap();
    let host_selector = runtime::sel("willMoveToWindow:");
    let implementation = runtime::imp_for(host, host_selector).expect("the game's method answers the host");
    let mut args = HostArgs::default();
    args.x[..3].copy_from_slice(&[host as u64, host_selector as u64, runtime::alloc_instance(base) as u64]);
    mirror::call_host(implementation, &args);
    assert_eq!((MOVES.load(SeqCst), HIDDEN.load(SeqCst)), (3, 2));
}

/// Guest `performSelector:withObject:` targeting a host `void` setter (such as AdMob's
/// `-[GADWebView performSelector:@selector(setMediaPlaybackAllowsAirPlay:) withObject:nil]`)
/// must use the target selector's void/scalar encoding instead of boxing stale `x0` as an object.
#[own_test]
fn perform_selector_from_guest_uses_target_void_and_object_signatures() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let metadata = ObjcMetadata32::default();
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let web_class = bridge.lock().unwrap().framework_class(fake, "UIWebView").0;
    let allocated = send(bridge, fake, &[web_class, selector("alloc")]).unwrap() as u32;
    let web_view = send(bridge, fake, &[allocated, selector("init")]).unwrap() as u32;
    let airplay_setter = selector("setMediaPlaybackAllowsAirPlay:");
    let airplay_getter = selector("mediaPlaybackAllowsAirPlay");

    let setter_result = send(
        bridge,
        fake,
        &[web_view, selector("performSelector:withObject:"), airplay_setter, 0],
    )
    .expect("void setter via performSelector:withObject: must not fail");
    assert_eq!(setter_result, 0);
    let getter_after_no = send(bridge, fake, &[web_view, selector("performSelector:"), airplay_getter]).unwrap();
    assert_eq!(getter_after_no & 0xff, 0);

    send(
        bridge,
        fake,
        &[web_view, selector("performSelector:withObject:"), airplay_setter, 1],
    )
    .expect("scalar YES via performSelector:withObject: must reach bool setter");
    let getter_after_yes = send(bridge, fake, &[web_view, selector("performSelector:"), airplay_getter]).unwrap();
    assert_eq!(getter_after_yes & 0xff, 1);

    let description = send(
        bridge,
        fake,
        &[web_view, selector("performSelector:"), selector("description")],
    )
    .expect("object-returning selector via performSelector: must still return a guest object")
        as u32;
    assert_ne!(description, 0);
}
