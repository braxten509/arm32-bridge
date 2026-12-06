//! Tests for class `+load`, `+initialize`, framework categories, C++ ivars, and `-dealloc`.
//!
//! Run by `cargo test` inside `objects::bridge`. Uses `super::test_support`, `super::*`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and `crate::loader::run`.
//!
//! Main parts, in order: `+load` and `+initialize` ordering and concurrency tests, framework
//! category inheritance tests, C++ `.cxx_construct` / `.cxx_destruct` tests, and reference-counted
//! `-dealloc` and deep-chain tests.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once};

use guest32_image::{ClassTarget, ObjcCategory32, ObjcMetadata32};

use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

use super::super::convert::{HostArgs, HostFrame};
use super::super::{mirror, testing::Fake};
use super::test_support::{class32, host_alloc, host_class, method, send};
use super::{dispatch_from_host, install, run_loads, send_from_guest, set_dealloc_bridge, Bridge, GuestSide, SendKind};

static CXX_EVENTS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static DYING_EVENTS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

extern "C" fn host_tag_code(_: Id, _: Sel) -> usize {
    7
}

extern "C" fn host_new(class: Class, _: Sel) -> Id {
    let object = runtime::send(class, "alloc", &[]);
    runtime::send(object, "init", &[])
}

extern "C" fn host_dealloc(_: Id, _: Sel) {
    CXX_EVENTS.lock().unwrap().push("host dealloc");
}

#[test]
fn load_runs_parents_first_then_categories_and_initialize_runs_once_before_first_message() {
    host_class("G32HostRoot");
    let fake = Fake::new();
    let mut base = class32(
        fake,
        "G32Base",
        ClassTarget::External("G32HostRoot".into()),
        "G32HostRoot",
        vec![],
    );
    base.meta.methods = vec![method("load", "v8@0:4", 0x2311), method("initialize", "v8@0:4", 0x2301)];
    let mut sub = class32(fake, "G32Sub", ClassTarget::Local(base.address), "G32HostRoot", vec![]);
    sub.meta.methods = vec![method("load", "v8@0:4", 0x2321)];
    let (base_class, sub_class) = (base.address, sub.address);
    let category = ObjcCategory32 {
        address: fake.alloc_permanent(4),
        name: "Extras".into(),
        class: ClassTarget::Local(sub_class),
        instance_methods: vec![],
        class_methods: vec![method("load", "v8@0:4", 0x2331)],
        protocols: vec![],
        instance_properties: vec![],
    };
    // The subclass comes first in the image; its superclass still loads first.
    let metadata = ObjcMetadata32 {
        classes: vec![sub, base],
        categories: vec![category],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let calls: &'static Mutex<Vec<(u32, u32)>> = Box::leak(Box::new(Mutex::new(Vec::new())));
    for implementation in [0x2301, 0x2311, 0x2321, 0x2331] {
        fake.code(implementation, move |words| {
            calls.lock().unwrap().push((implementation, words[0]));
            0
        });
    }
    run_loads(bridge, fake, &metadata).unwrap();
    assert_eq!(
        *calls.lock().unwrap(),
        [(0x2311, base_class), (0x2321, sub_class), (0x2331, sub_class)]
    );
    calls.lock().unwrap().clear();
    // The first message to G32Sub initializes G32Base, then G32Sub (inheriting
    // `+initialize`, as on Apple's runtime); later messages don't.
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let object = send(bridge, fake, &[sub_class, selector("alloc")]).unwrap() as u32;
    let _ = object;
    send(bridge, fake, &[sub_class, selector("alloc")]).unwrap();
    send(bridge, fake, &[base_class, selector("alloc")]).unwrap();
    assert_eq!(*calls.lock().unwrap(), [(0x2301, base_class), (0x2301, sub_class)]);
}

#[test]
fn other_threads_wait_for_initialize_and_the_owner_may_reenter() {
    host_class("G32HostRootI");
    let fake = Fake::new();
    let mut base = class32(
        fake,
        "G32InitBase",
        ClassTarget::External("G32HostRootI".into()),
        "G32HostRootI",
        vec![],
    );
    base.meta.methods = vec![
        method("initialize", "v8@0:4", 0x2601),
        method("ping:", "v12@0:4i8", 0x2611),
    ];
    let class = base.address;
    let metadata = ObjcMetadata32 {
        classes: vec![base],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let ping = bridge.lock().unwrap().guest_selector(fake, "ping:");
    let log: &'static Mutex<Vec<u32>> = Box::leak(Box::new(Mutex::new(Vec::new())));
    let (started, release): (&'static AtomicBool, &'static AtomicBool) = (
        Box::leak(Box::new(AtomicBool::new(false))),
        Box::leak(Box::new(AtomicBool::new(false))),
    );
    fake.code(0x2611, move |words| {
        log.lock().unwrap().push(words[2]);
        0
    });
    // `+initialize` messages its own class (the owner re-enters), then waits.
    fake.code(0x2601, move |words| {
        log.lock().unwrap().push(100);
        send(bridge, fake, &[words[0], ping, 1]).unwrap();
        started.store(true, Ordering::SeqCst);
        while !release.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        log.lock().unwrap().push(101);
        0
    });
    let first_thread = std::thread::spawn(move || send(bridge, fake, &[class, ping, 0]).unwrap());
    while !started.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let second_thread = std::thread::spawn(move || send(bridge, fake, &[class, ping, 2]).unwrap());
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        !log.lock().unwrap().contains(&2),
        "thread B ran a method before +initialize finished"
    );
    release.store(true, Ordering::SeqCst);
    first_thread.join().unwrap();
    second_thread.join().unwrap();
    let log = log.lock().unwrap().clone();
    let end = log.iter().position(|&entry| entry == 101).unwrap();
    assert_eq!(&log[..end + 1], [100, 1, 101]);
    assert!(log[end + 1..].contains(&2) && log[end + 1..].contains(&0));
}

#[test]
fn framework_category_initialize_runs_for_the_class_and_its_subclasses() {
    let root = host_class("G32HostRootC");
    let leaf = runtime::lock().define_class("G32HostLeafC", root, 16);
    let fake = Fake::new();
    // A game category on G32HostRootC with `+initialize`; G32Kid : G32HostRootC has none.
    let category = ObjcCategory32 {
        address: fake.alloc_permanent(4),
        name: "Setup".into(),
        class: ClassTarget::External("G32HostRootC".into()),
        instance_methods: vec![],
        class_methods: vec![method("initialize", "v8@0:4", 0x2701)],
        protocols: vec![],
        instance_properties: vec![],
    };
    let kid = class32(
        fake,
        "G32Kid",
        ClassTarget::External("G32HostRootC".into()),
        "G32HostRootC",
        vec![],
    );
    let kid_class = kid.address;
    let metadata = ObjcMetadata32 {
        classes: vec![kid],
        categories: vec![category],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let calls: &'static Mutex<Vec<u32>> = Box::leak(Box::new(Mutex::new(Vec::new())));
    fake.code(0x2701, move |words| {
        calls.lock().unwrap().push(words[0]);
        0
    });
    let root_guest = bridge.lock().unwrap().framework_class(fake, "G32HostRootC").0;
    // The game subclass's first message: the framework class, then the subclass
    // (inheriting the category's `+initialize`).
    let alloc = bridge.lock().unwrap().guest_selector(fake, "alloc");
    send(bridge, fake, &[kid_class, alloc]).unwrap();
    send(bridge, fake, &[kid_class, alloc]).unwrap();
    assert_eq!(*calls.lock().unwrap(), [root_guest, kid_class]);
    // The host runtime's own `+initialize` of a host subclass reaches it once.
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    let initialize_selector = runtime::sel("initialize");
    let implementation =
        runtime::imp_for(leaf, initialize_selector).expect("the category's +initialize is on the host class");
    let mut args = HostArgs::default();
    args.x[..2].copy_from_slice(&[leaf as u64, initialize_selector as u64]);
    mirror::call_host(implementation, &args);
    mirror::call_host(implementation, &args);
    let leaf_guest = bridge.lock().unwrap().framework_class(fake, "G32HostLeafC").0;
    assert_eq!(*calls.lock().unwrap(), [root_guest, kid_class, leaf_guest]);
}

#[test]
fn framework_categories_reach_subclasses_from_guest_and_host() {
    let parent = host_class("G32HostObj");
    let sub = runtime::lock().define_class("G32HostStr", parent, 16);
    // The subclass has its own `-tagCode`, which beats the parent's category method.
    {
        let mut runtime_state = runtime::lock();
        let tag_code = runtime_state.sel("tagCode");
        runtime_state.add_method(sub, tag_code, host_tag_code as usize);
    }
    let fake = Fake::new();
    // A game category on G32HostObj adds `-twice:` and `-tagCode`; G32HostStr inherits `-twice:`.
    let category = ObjcCategory32 {
        address: fake.alloc_permanent(4),
        name: "Twice".into(),
        class: ClassTarget::External("G32HostObj".into()),
        instance_methods: vec![
            method("twice:", "i12@0:4i8", 0x2401),
            method("tagCode", "i8@0:4", 0x2402),
        ],
        class_methods: vec![],
        protocols: vec![],
        instance_properties: vec![],
    };
    let metadata = ObjcMetadata32 {
        categories: vec![category],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    fake.code(0x2401, |words| u64::from(words[2] * 2));
    let host = runtime::alloc_instance(sub);
    let proxy = bridge.lock().unwrap().guest_object(fake, host).unwrap();
    // From the guest: found on the parent class.
    let twice = bridge.lock().unwrap().guest_selector(fake, "twice:");
    assert_eq!(send(bridge, fake, &[proxy, twice, 21]).unwrap(), 42);
    fake.code(0x2402, |_| 99);
    let tag_code = bridge.lock().unwrap().guest_selector(fake, "tagCode");
    assert_eq!(
        send(bridge, fake, &[proxy, tag_code]).unwrap(),
        7,
        "the subclass's own method is nearer"
    );
    let parent_proxy = bridge
        .lock()
        .unwrap()
        .guest_object(fake, runtime::alloc_instance(parent))
        .unwrap();
    assert_eq!(send(bridge, fake, &[parent_proxy, tag_code]).unwrap(), 99);
    // From the host: the host class answers through the trampoline.
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    let selector = runtime::sel("twice:");
    let implementation = runtime::imp_for(host, selector).expect("the host class has the category method");
    let mut args = HostArgs::default();
    args.x[..3].copy_from_slice(&[host as u64, selector as u64, 8]);
    assert_eq!(mirror::call_host(implementation, &args).x[0] as u32, 16);
}

#[test]
fn cxx_constructors_run_after_alloc_parents_first_and_destructors_at_dealloc_children_first() {
    {
        let mut runtime_state = runtime::lock();
        let class = runtime_state.define_class("G32HostCxxRoot", 0, 16);
        let meta = runtime_state.classes[&class].partner;
        let (alloc, new_selector, dealloc) = (
            runtime_state.sel("alloc"),
            runtime_state.sel("new"),
            runtime_state.sel("dealloc"),
        );
        runtime_state.add_method(meta, alloc, host_alloc as usize);
        runtime_state.add_method(meta, new_selector, host_new as usize);
        runtime_state.add_method(class, dealloc, host_dealloc as usize);
    }
    let fake = Fake::new();
    // G32CxxLeaf : G32CxxBase : G32HostCxxRoot. Both game classes have C++
    // ivars (`.cxx_construct` / `.cxx_destruct`); the leaf has `-init` and a
    // `-dealloc` that calls `[super dealloc]`.
    let base = class32(
        fake,
        "G32CxxBase",
        ClassTarget::External("G32HostCxxRoot".into()),
        "G32HostCxxRoot",
        vec![
            method(".cxx_construct", "@8@0:4", 0x2401),
            method(".cxx_destruct", "v8@0:4", 0x2402),
        ],
    );
    let leaf = class32(
        fake,
        "G32CxxLeaf",
        ClassTarget::Local(base.address),
        "G32HostCxxRoot",
        vec![
            method(".cxx_construct", "@8@0:4", 0x2411),
            method(".cxx_destruct", "v8@0:4", 0x2412),
            method("init", "@8@0:4", 0x2413),
            method("dealloc", "v8@0:4", 0x2414),
        ],
    );
    let leaf_class = leaf.address;
    let metadata = ObjcMetadata32 {
        classes: vec![base, leaf],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let note = |event: &'static str| {
        move |words: &[u32]| {
            CXX_EVENTS.lock().unwrap().push(event);
            u64::from(words[0])
        }
    };
    fake.code(0x2401, note("construct base"));
    fake.code(0x2411, note("construct leaf"));
    fake.code(0x2402, note("destruct base"));
    fake.code(0x2412, note("destruct leaf"));
    fake.code(0x2413, note("init"));
    let super_struct = fake.alloc_permanent(8);
    fake.code(0x2414, move |words| {
        CXX_EVENTS.lock().unwrap().push("dealloc");
        fake.write(
            super_struct,
            &[words[0].to_le_bytes(), leaf_class.to_le_bytes()].concat(),
        );
        let super_words = [super_struct, words[1]];
        send_from_guest(bridge, fake, SendKind::Super2, &|i| super_words[i as usize]).unwrap();
        0
    });
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let events = || std::mem::take(&mut *CXX_EVENTS.lock().unwrap());

    // `+alloc`: the constructors run, superclass first, before the guest sees the object.
    let object = send(bridge, fake, &[leaf_class, selector("alloc")]).unwrap() as u32;
    assert_eq!(events(), ["construct base", "construct leaf"]);
    // `+new` (alloc then init in the host): constructed before `-init` runs.
    send(bridge, fake, &[leaf_class, selector("new")]).unwrap();
    assert_eq!(events(), ["construct base", "construct leaf", "init"]);
    // `-dealloc`: the game's body, then at `[super dealloc]` the destructors,
    // subclass first, then the framework's dealloc; the guest memory goes.
    send(bridge, fake, &[object, selector("dealloc")]).unwrap();
    assert_eq!(events(), ["dealloc", "destruct leaf", "destruct base", "host dealloc"]);
    assert!(fake.freed.lock().unwrap().contains(&object));
}

/// Verifies that a game object runs `-dealloc` only when its last holder releases it.
///
/// Superviews and collections retain the object so the game's release is not the
/// last; once the final holder releases it, `-dealloc` and `[super dealloc]` free it,
/// later framework messages do nothing, and the bridge returns nil to the game.
#[test]
fn game_object_deallocs_when_its_last_holder_lets_go() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let dying = class32(
        fake,
        "G32DyingView",
        ClassTarget::External("UIView".into()),
        "NSObject",
        vec![method("dealloc", "v8@0:4", 0x2601), method("poke", "v8@0:4", 0x2611)],
    );
    let class = dying.address;
    let metadata = ObjcMetadata32 {
        classes: vec![dying],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let record_event = |name: &'static str| DYING_EVENTS.lock().unwrap().push(name);
    let super_struct = fake.alloc_permanent(8);
    fake.code(0x2601, move |words| {
        record_event("dealloc");
        fake.write(super_struct, &[words[0].to_le_bytes(), class.to_le_bytes()].concat());
        let super_words = [super_struct, words[1]];
        send_from_guest(bridge, fake, SendKind::Super2, &|i| super_words[i as usize]).unwrap();
        0
    });
    fake.code(0x2611, move |_| {
        record_event("poke");
        0
    });
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    mirror::set_dispatch(Box::new(move |frame: &mut HostFrame| {
        dispatch_from_host(bridge, fake, frame).unwrap();
    }));
    set_dealloc_bridge(bridge, fake);
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let guest = |host: Id| bridge.lock().unwrap().guest_object(fake, host).unwrap();
    let events = || std::mem::take(&mut *DYING_EVENTS.lock().unwrap());
    let new_instance = |name: &str| runtime::send(runtime::send(runtime::class_named(name), "alloc", &[]), "init", &[]);
    let (superview, array) = (guest(new_instance("UIView")), guest(new_instance("NSMutableArray")));

    // Held by its superview: the game's release is not the last.
    let view = send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32;
    let host = bridge.lock().unwrap().host_object(view).unwrap();
    send(bridge, fake, &[superview, selector("addSubview:"), view]).unwrap();
    send(bridge, fake, &[view, selector("release")]).unwrap();
    assert_eq!(events(), Vec::<&str>::new(), "the superview holds it");
    // Held by an array too: leaving the superview is not the last either.
    send(bridge, fake, &[array, selector("addObject:"), view]).unwrap();
    send(bridge, fake, &[view, selector("removeFromSuperview")]).unwrap();
    assert_eq!(events(), Vec::<&str>::new(), "the array holds it");
    // The last holder lets go: `-dealloc` runs at once and frees it.
    send(bridge, fake, &[array, selector("removeAllObjects")]).unwrap();
    assert_eq!(events(), ["dealloc"]);
    assert!(fake.freed.lock().unwrap().contains(&view), "[super dealloc] freed it");
    // A framework's late message to it reaches nothing; the game sees nil.
    runtime::send(host, "poke", &[]);
    assert_eq!(events(), Vec::<&str>::new(), "no game code runs on a freed object");
    assert_eq!(guest(host), 0);
    // A view's `-dealloc` lets go of its subviews (UIKit's), and a controller's
    // of its view: the last release frees all three.
    let controller = guest(new_instance("UIViewController"));
    let (parent, child) = (
        send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32,
        send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32,
    );
    send(bridge, fake, &[parent, selector("addSubview:"), child]).unwrap();
    send(bridge, fake, &[child, selector("release")]).unwrap();
    send(bridge, fake, &[controller, selector("setView:"), parent]).unwrap();
    send(bridge, fake, &[parent, selector("release")]).unwrap();
    assert_eq!(events(), Vec::<&str>::new(), "the controller holds its view");
    let host_controller = bridge.lock().unwrap().host_object(controller).unwrap();
    runtime::send(host_controller, "dealloc", &[]);
    counted::dealloc_pending();
    assert_eq!(events(), ["dealloc", "dealloc"]);
}

/// A long chain of game objects, each freeing the next in its `-dealloc` (as
/// SpellCraft's item slots do): Apple's `-dealloc` just nests on the stack.
/// Near the translator's nesting limit one waits for the safe point a level
/// up instead of failing, so every link is still freed.
#[test]
fn long_chain_of_deallocs_frees_every_link() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static NEXT: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
    static FREED_LINKS: Mutex<usize> = Mutex::new(0);
    let fake = Fake::new();
    let link = class32(
        fake,
        "G32ChainLink",
        ClassTarget::External("NSObject".into()),
        "NSObject",
        vec![method("dealloc", "v8@0:4", 0x2801)],
    );
    let class = link.address;
    let metadata = ObjcMetadata32 {
        classes: vec![link],
        ..Default::default()
    };
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let super_struct = fake.alloc_permanent(8);
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let release = selector("release");
    fake.code(0x2801, move |words| {
        *FREED_LINKS.lock().unwrap() += 1;
        let next = NEXT
            .lock()
            .unwrap()
            .iter()
            .find(|entry| entry.0 == words[0])
            .map(|entry| entry.1);
        if let Some(next) = next {
            send_from_guest(bridge, fake, SendKind::Normal, &|i| [next, release][i as usize]).unwrap();
        }
        fake.write(super_struct, &[words[0].to_le_bytes(), class.to_le_bytes()].concat());
        let super_words = [super_struct, words[1]];
        send_from_guest(bridge, fake, SendKind::Super2, &|i| super_words[i as usize]).unwrap();
        0
    });
    let _hook = mirror::DISPATCH_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    set_dealloc_bridge(bridge, fake);
    fake.depth_limit.store(40, Ordering::SeqCst);
    let links: Vec<u32> = (0..100)
        .map(|_| send(bridge, fake, &[class, selector("alloc")]).unwrap() as u32)
        .collect();
    // Each link's own +1 is now its holder's: the one before it.
    NEXT.lock()
        .unwrap()
        .extend(links.windows(2).map(|pair| (pair[0], pair[1])));
    send(bridge, fake, &[links[0], release]).unwrap();
    counted::dealloc_pending();
    assert_eq!(*FREED_LINKS.lock().unwrap(), 100, "every link's -dealloc ran");
    let freed = fake.freed.lock().unwrap().clone();
    assert!(
        links.iter().all(|link| freed.contains(link)),
        "and every link was freed"
    );
}
