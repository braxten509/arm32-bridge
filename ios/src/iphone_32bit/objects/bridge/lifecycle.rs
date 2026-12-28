//! Class installation, `+load`, `+initialize`, C++ ivar hooks, and game-object `-dealloc`.
//!
//! Used by `wire`, `bridge` dispatch modules, `functions`, and tests to realize game classes,
//! run `+load`/`+initialize` in Apple's order, manage C++ ivars, and route `-dealloc`. Uses
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, `guest32_image`, and
//! sibling `mirror` and `protocols` modules.
//!
//! Main parts, in order: constants and synchronization state, public lifecycle functions
//! (`install`, `run_loads`, `set_dealloc_bridge`), internal `+initialize` and C++ ivar helpers,
//! and `Bridge::own_methods_up`.

use std::cell::RefCell;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;

use guest32_image::{ClassTarget, ObjcClass32, ObjcMetadata32};
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use crate::apple::shared::counted;
use crate::apple_objects::{reflect, runtime};
use crate::iphone_32bit;

use super::super::classes::{GuestClass, Lookup, Super};
use super::super::{mirror, protocols};
use super::guest_send::send_from_guest;
use super::{lock, u32_at, Bridge, GuestSide, SendKind};

pub(super) const CXX_CONSTRUCT: &str = ".cxx_construct";
const CXX_DESTRUCT: &str = ".cxx_destruct";
/// Nested guest calls a `-dealloc` is given room for before it waits for a
/// safe point further out.
const DEALLOC_CALL_ROOM: u32 = 16;

/// Wakes threads waiting for some class's `+initialize` to finish.
static INIT_DONE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

thread_local! {
    /// Game objects whose guest form was just made on this thread and whose
    /// C++ ivars still need constructing (see `construct_pending`).
    static UNCONSTRUCTED: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InitState {
    Running(ThreadId),
    Done,
}

/// What `+initialize` of a class resolves through.
enum Initializer {
    /// A game class: its metaclass's chain, then framework categories.
    Game(u32),
    /// A framework class: game categories on it or its host superclasses.
    Framework(String),
}

/// Slides game ivars past grown superclasses, defines the host mirror of
/// every game class (parents first) and makes every selector reference
/// point at one string per selector name.
pub fn install(bridge: &Mutex<Bridge>, guest: &dyn GuestSide, metadata: &ObjcMetadata32) -> Result<(), String> {
    iphone_32bit::register_bridge_hooks();
    let mut state = lock(bridge);
    // The game's code reads the offset variables: they move with the ivars.
    for (variable, diff) in state.classes.slide_ivars() {
        guest.write(variable, &(u32_at(guest, variable) + diff).to_le_bytes());
    }
    state.ad_services = ad_service_classes(&state.classes.classes_parents_first());
    let order: Vec<(u32, String, Super, u32)> = state
        .classes
        .classes_parents_first()
        .into_iter()
        .map(|class| {
            (
                class.address,
                class.name.clone(),
                class.superclass.clone(),
                class.partner,
            )
        })
        .collect();
    for (address, name, superclass, meta) in order {
        let host_super = match superclass {
            Super::Game(parent) => *state.mirrors.get(&parent).ok_or("superclass mirror missing")?,
            Super::Framework(name) => Bridge::host_class_named(&name, false),
            Super::None => 0,
        };
        let instance: Vec<String> = state
            .classes
            .selectors_of(address)
            .into_iter()
            .map(str::to_string)
            .collect();
        // `+load` and `+initialize` are the bridge's to run (`run_loads`, `initialize`):
        // the host runtime's own `+initialize` must not reach the game's again.
        let class: Vec<String> = state
            .classes
            .selectors_of(meta)
            .into_iter()
            .filter(|selector| !matches!(*selector, "load" | "initialize"))
            .map(str::to_string)
            .collect();
        let instance: Vec<&str> = instance.iter().map(String::as_str).collect();
        let class: Vec<&str> = class.iter().map(String::as_str).collect();
        let mirror = mirror::define_mirror_class(&name, host_super, address, &instance, &class)?;
        state.mirrors.insert(address, mirror);
        // The types of properties a game leaves to Core Data are told by nothing else.
        let own = state
            .classes
            .class(address)
            .map(|entry| protocols::property_list(&entry.properties));
        reflect::add_category_properties(mirror, own.unwrap_or(0));
    }
    // Game protocols: a host form each way, and the classes adopt theirs
    // (categories' too, on game and framework classes).
    let protocol_map = protocols::host_protocols(metadata);
    for (&guest_protocol, &host_protocol) in &protocol_map {
        state.pair(guest_protocol, host_protocol);
        state.protocols.insert(host_protocol, guest_protocol);
    }
    let hosts_of = |list: &[u32]| -> Vec<usize> {
        list.iter()
            .filter_map(|protocol| protocol_map.get(protocol).copied())
            .collect()
    };
    for class in &metadata.classes {
        if let Some(&mirror) = state.mirrors.get(&class.address) {
            runtime::add_protocols(mirror, &hosts_of(&class.instance.protocols));
        }
    }
    for category in &metadata.categories {
        let class = match &category.class {
            ClassTarget::Local(address) => state.mirrors.get(address).copied().unwrap_or(0),
            ClassTarget::External(name) => Bridge::host_class_named(name, false),
            _ => 0,
        };
        runtime::add_protocols(class, &hosts_of(&category.protocols));
    }
    // Game category methods on framework classes answer host messages too.
    for (class, meta, selector) in state.classes.framework_category_entries() {
        // `+initialize` too: the host runtime's own `+initialize` of a host class
        // then reaches the bridge, which runs it once (`dispatch_from_host`).
        if selector != "load" {
            mirror::add_mirror_method(Bridge::host_class_named(&class, meta), &selector);
        }
    }
    for selector_ref in &metadata.selector_refs {
        let current = u32_at(guest, selector_ref.slot);
        let canonical = *state.sel_guest.entry(selector_ref.name.clone()).or_insert(current);
        state.sel_names.insert(canonical, selector_ref.name.clone());
        state.host_sels.remove(&canonical);
        if canonical != current {
            guest.write(selector_ref.slot, &canonical.to_le_bytes());
        }
    }
    Ok(())
}

/// The classes that belong to ad services, parents too (`runtime::AdServices`).
fn ad_service_classes(parents_first: &[&GuestClass]) -> HashSet<u32> {
    let services = runtime::AdServices::in_game(|name| parents_first.iter().any(|class| class.name == name));
    let mut found = HashSet::default();
    for class in parents_first {
        let parent_belongs = match class.superclass {
            Super::Game(parent) => found.contains(&parent),
            _ => true,
        };
        if parent_belongs && services.own(&class.name) {
            found.insert(class.address);
        }
    }
    found
}

/// Runs `+load` of every game class and category that defines one, in
/// Apple's order: superclasses before subclasses, classes before
/// categories, otherwise image order. Before the image's C++ initializers.
pub fn run_loads(bridge: &Mutex<Bridge>, guest: &dyn GuestSide, metadata: &ObjcMetadata32) -> Result<(), String> {
    fn visit<'a>(
        class: &'a ObjcClass32,
        by_address: &HashMap<u32, &'a ObjcClass32>,
        done: &mut HashSet<u32>,
        order: &mut Vec<(u32, u32)>,
    ) {
        if !done.insert(class.address) {
            return;
        }
        if let ClassTarget::Local(parent) = &class.superclass {
            if let Some(parent) = by_address.get(parent) {
                visit(parent, by_address, done, order);
            }
        }
        if let Some(load) = class.meta.methods.iter().find(|method| method.name == "load") {
            order.push((load.imp, class.address));
        }
    }
    let by_address: HashMap<u32, &ObjcClass32> = metadata.classes.iter().map(|class| (class.address, class)).collect();
    let (mut done, mut order) = (HashSet::default(), Vec::new());
    for class in &metadata.classes {
        visit(class, &by_address, &mut done, &mut order);
    }
    for category in &metadata.categories {
        let Some(load) = category.class_methods.iter().find(|method| method.name == "load") else {
            continue;
        };
        let class = match &category.class {
            ClassTarget::Local(class) => *class,
            ClassTarget::External(name) => lock(bridge).framework_class(guest, name).0,
            _ => continue,
        };
        order.push((load.imp, class));
    }
    let selector = lock(bridge).guest_selector(guest, "load");
    order.retain(|(_, class)| !lock(bridge).ad_services.contains(class));
    for (implementation, class) in order {
        guest.call(implementation, &[class, selector])?;
    }
    Ok(())
}

/// Connects reference-count deallocations of game objects to guest `-dealloc`.
pub fn set_dealloc_bridge(bridge: &'static Mutex<Bridge>, guest: &'static dyn GuestSide) {
    counted::set_dealloc_hook(
        Arc::new(move |host| {
            if let Err(error) = dealloc_game_object(bridge, guest, host) {
                crate::log!("32-bit Objective-C: -dealloc of {host:#x} failed: {error}");
            }
        }),
        // Room for the `-dealloc`'s own calls (`[super dealloc]`, C++ destructors, releases).
        Arc::new(move || guest.nested_calls_left() > DEALLOC_CALL_ROOM),
    );
}

/// Apple's `object_cxxConstructFromClass` for the game objects made since the
/// last call: each game class's own `.cxx_construct`, superclass first. Runs
/// before guest code next sees them (the bridge lock is not held then).
pub(crate) fn construct_pending(bridge: &Mutex<Bridge>, guest: &dyn GuestSide) -> Result<(), String> {
    loop {
        let Some(object) = UNCONSTRUCTED.with(|pending| pending.borrow_mut().pop()) else {
            return Ok(());
        };
        let (selector, constructors) = {
            let mut state = lock(bridge);
            (
                state.guest_selector(guest, CXX_CONSTRUCT),
                state.own_methods_up(u32_at(guest, object), CXX_CONSTRUCT),
            )
        };
        for implementation in constructors.into_iter().rev() {
            if guest.call(implementation, &[object, selector])? as u32 == 0 {
                crate::log!("32-bit Objective-C: a .cxx_construct of object {object:#x} failed");
                break;
            }
        }
    }
}

pub(super) fn queue_unconstructed(object: u32) {
    UNCONSTRUCTED.with(|pending| pending.borrow_mut().push(object));
}

/// Apple's `object_cxxDestructFromClass`: each game class's own
/// `.cxx_destruct`, subclass first (at the framework's `-dealloc`).
pub(super) fn destruct(bridge: &Mutex<Bridge>, guest: &dyn GuestSide, object: u32) -> Result<(), String> {
    let (selector, destructors) = {
        let mut state = lock(bridge);
        (
            state.guest_selector(guest, CXX_DESTRUCT),
            state.own_methods_up(u32_at(guest, object), CXX_DESTRUCT),
        )
    };
    for implementation in destructors {
        guest.call(implementation, &[object, selector])?;
    }
    Ok(())
}

/// The class (a game class, or a framework class's guest copy when the game
/// has framework category initializers) whose `+initialize` must be done
/// before a message to an object whose isa is `isa`.
pub(super) fn class_to_initialize(bridge: &Bridge, isa: u32) -> Option<u32> {
    let class = match bridge.classes.class(isa) {
        Some(record) if record.meta => record.partner,
        Some(_) => isa,
        None if bridge.framework_initializers => bridge.framework.get(&bridge.framework_by_guest.get(&isa)?.0)?.0,
        None => return None,
    };
    (bridge.init_state.get(&class) != Some(&InitState::Done)).then_some(class)
}

/// Sends `+initialize` to a class once, running superclasses first.
///
/// Like Apple's runtime it behaves as a message, so subclasses inherit their
/// superclass's or framework category's `+initialize`. The owning thread may
/// re-enter while other threads wait without holding the bridge or guest lock.
pub(super) fn initialize(bridge: &Mutex<Bridge>, guest: &dyn GuestSide, class: u32) -> Result<(), String> {
    let current_thread = std::thread::current().id();
    let read_state = |state: &Bridge| state.init_state.get(&class).copied();
    let (parent, initializer, selector) = loop {
        let mut state = lock(bridge);
        match read_state(&state) {
            Some(InitState::Done) => return Ok(()),
            Some(InitState::Running(owner)) if owner == current_thread => return Ok(()),
            Some(InitState::Running(_)) => {
                drop(state);
                guest.without_guest_lock(&mut || {
                    let mut waiting = INIT_DONE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    while matches!(read_state(&lock(bridge)), Some(InitState::Running(_))) {
                        #[cfg(feature = "own_tests")]
                        crate::apple::shared::test_gate::about_to_block();
                        waiting = INIT_DONE
                            .1
                            .wait(waiting)
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                    }
                });
            }
            None => {
                let framework_parent = |state: &mut Bridge, name: &str| {
                    state
                        .framework_initializers
                        .then(|| state.framework_class(guest, name).0)
                };
                let (parent, initializer) = if let Some(record) = state.classes.class(class) {
                    let (superclass, meta) = (record.superclass.clone(), record.partner);
                    let parent = match superclass {
                        Super::Game(parent) => Some(parent),
                        Super::Framework(name) => framework_parent(&mut state, &name),
                        Super::None => None,
                    };
                    (parent, Initializer::Game(meta))
                } else if let Some((name, _)) = state.framework_by_guest.get(&class).cloned() {
                    let host = runtime::existing_class(&name, false).unwrap_or(0);
                    let superclass = {
                        let runtime_state = runtime::lock();
                        runtime_state
                            .classes
                            .get(&host)
                            .map(|record| record.superclass)
                            .filter(|superclass| *superclass != 0)
                            .map(|superclass| runtime_state.class_name(superclass))
                    };
                    let parent = superclass.and_then(|parent_name| framework_parent(&mut state, &parent_name));
                    (parent, Initializer::Framework(name))
                } else {
                    return Err(format!("+initialize of unknown class {class:#x}"));
                };
                state.init_state.insert(class, InitState::Running(current_thread));
                break (parent, initializer, state.guest_selector(guest, "initialize"));
            }
        }
    };
    let result = (|| {
        if let Some(parent) = parent {
            initialize(bridge, guest, parent)?;
        }
        let implementation = {
            let state = lock(bridge);
            match &initializer {
                Initializer::Game(meta) => match state.classes.lookup(*meta, "initialize") {
                    Lookup::Guest(method) => Some(method.imp),
                    Lookup::Framework { class, meta } => state
                        .framework_category(&class, meta, "initialize")
                        .map(|method| method.0),
                    Lookup::Missing => None,
                },
                Initializer::Framework(name) => state
                    .framework_category(name, true, "initialize")
                    .map(|method| method.0),
            }
        };
        if let Some(implementation) = implementation {
            guest.call(implementation, &[class, selector])?;
        }
        Ok(())
    })();
    // Done even after a failure: waiting threads must not hang.
    lock(bridge).init_state.insert(class, InitState::Done);
    let _wake = INIT_DONE.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    INIT_DONE.1.notify_all();
    result
}

impl Bridge {
    /// The imps of the game classes' own `selector` methods from `class` up
    /// through its game superclasses, nearest first (not inherited ones).
    pub(super) fn own_methods_up(&self, mut class: u32, selector: &str) -> Vec<u32> {
        let mut found = Vec::new();
        while let Some(record) = self.classes.class(class) {
            found.extend(record.methods.get(selector).map(|method| method.imp));
            match record.superclass {
                Super::Game(parent) => class = parent,
                _ => break,
            }
        }
        found
    }
}

/// Sends `-dealloc` to a game object as the game would: its own `-dealloc` (whose
/// `[super dealloc]` frees it), or the framework's for a class without one.
/// An object this bridge doesn't know (another bridge's) is left alone.
fn dealloc_game_object(bridge: &Mutex<Bridge>, guest: &dyn GuestSide, host: usize) -> Result<(), String> {
    let words = {
        let mut state = lock(bridge);
        let Some(&guest_object) = state.to_guest.get(&host) else {
            return Ok(());
        };
        if !state.game_instances.contains_key(&guest_object) {
            return Ok(());
        }
        [guest_object, state.guest_selector(guest, "dealloc")]
    };
    send_from_guest(bridge, guest, SendKind::Normal, &|i| {
        words.get(i as usize).copied().unwrap_or(0)
    })?;
    Ok(())
}
