//! Objective-C object bridge between 32-bit guest memory and the 64-bit host runtime.
//!
//! Used by `wire`, `functions`, `forward`, `dispatch`, `game_fixes`, and bridge unit tests
//! to pair guest and host objects, build guest copies of framework classes, and send
//! Objective-C messages in both directions. Uses `crate::apple`, `crate::apple_objects`,
//! `guest32_image`, `rustc_hash`, and sibling `objects` modules.
//!
//! Locking rule: the `Bridge` mutex is never held while guest or host code executes because
//! either side may re-enter the bridge with nested messages.
//!
//! Main parts, in order: job submodules and re-exports, `GuestSide` and core enums/constants,
//! the `Bridge` state table and its basic selector/buffer accessors, and test modules.

mod block_signatures;
mod blocks;
mod bound_method;
mod guest_send;
mod host_dispatch;
mod lanes;
mod lifecycle;
mod lookup;
mod proxies;
mod specials;

#[cfg(feature = "own_tests")]
mod dispatch_tests;
#[cfg(feature = "own_tests")]
mod framework_tests;
#[cfg(feature = "own_tests")]
mod kvo_tests;
#[cfg(feature = "own_tests")]
mod lifecycle_tests;
#[cfg(feature = "own_tests")]
mod proxies_tests;
#[cfg(feature = "own_tests")]
mod specials_tests;
#[cfg(feature = "own_tests")]
mod test_support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use guest32_image::ObjcMetadata32;
// FxHash: the bridge's tables are keyed by addresses and short names
// looked up on every message; the default (DoS-proof) hash cost several
// times more there.
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};

use crate::apple::core_data::string as apple_string;
use crate::apple::shared::counted;
use crate::apple_objects::runtime;

use super::classes::GuestClasses;

#[cfg(feature = "own_tests")]
pub(crate) use block_signatures::fallback_block_signature;
pub use blocks::{in_wrapper_scope, set_block_owner};
pub(crate) use blocks::{set_wrapper_fallback_signature, wrapper_guest};
pub(super) use bound_method::call_bound_method;
pub(crate) use guest_send::throw_in_guest;
pub use guest_send::{allow_jump, send_from_guest, take_jump, take_pending_throw};
pub use host_dispatch::{dispatch_from_host, forward_host_message};
pub use lanes::{forget_lanes, use_lane};
pub(crate) use lifecycle::construct_pending;
pub use lifecycle::{install, run_loads, set_dealloc_bridge};
pub use lookup::{framework_row, message_stub};
pub use proxies::is_host_object;
pub use specials::call_host_function;

// Block flags (libclosure).
pub const BLOCK_REFCOUNT_MASK: u32 = 0xfffe;
pub const BLOCK_NEEDS_FREE: u32 = 1 << 24;
pub const BLOCK_HAS_COPY_DISPOSE: u32 = 1 << 25;
pub const BLOCK_IS_GLOBAL: u32 = 1 << 28;
pub const BLOCK_HAS_SIGNATURE: u32 = 1 << 30;

/// How every "the game asked for a method nobody has" error starts, so a
/// run that keeps going can skip just that message (`functions::skip_missing`).
pub const MISSING_METHOD: &str = "missing method ";

/// Guest memory and guest code, as the bridge needs them.
pub trait GuestSide: Sync {
    fn read(&self, address: u32, length: u32) -> Vec<u8>;
    /// One little-endian word (no heap, unlike `read`).
    fn read_u32(&self, address: u32) -> u32 {
        u32::from_le_bytes(self.read(address, 4).try_into().unwrap())
    }
    fn write(&self, address: u32, data: &[u8]);
    /// The guest's heap (game instances, temporaries).
    fn alloc(&self, size: u32) -> u32;
    fn free(&self, address: u32);
    /// Never freed (classes, selector names, proxies).
    fn alloc_permanent(&self, size: u32) -> u32;
    fn host_address(&self, address: u32) -> usize;
    fn guest_address(&self, host: usize) -> Option<u32>;
    /// The guest address of the runtime function `name` (`objc_msgSend`, ...).
    fn function_address(&self, name: &str) -> u32;
    /// The address of a stand-in for one saved framework implementation.
    fn bound_method_address(&self, name: &str) -> u32 {
        self.function_address(name)
    }
    /// Runs guest code at `implementation` (bit 0 = Thumb) with argument words; `r0 | r1 << 32`.
    fn call(&self, implementation: u32, words: &[u32]) -> Result<u64, String>;
    /// Runs `wait` without this thread holding the guest lock (so other
    /// threads can run guest code meanwhile).
    fn without_guest_lock(&self, wait: &mut dyn FnMut()) {
        wait()
    }
    /// How many more guest calls may nest on this thread now.
    fn nested_calls_left(&self) -> u32 {
        u32::MAX
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendKind {
    /// `objc_msgSend(self, _cmd, ...)`
    Normal,
    /// `objc_msgSend_stret(result, self, _cmd, ...)`
    Stret,
    /// `objc_msgSendSuper2(&{self, current class}, _cmd, ...)`
    Super2,
    /// `objc_msgSendSuper2_stret(result, &{self, current class}, _cmd, ...)`
    Super2Stret,
}

/// Guest objects of special kinds, by their isa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Special {
    ConstantString,
    StackBlock,
    MallocBlock,
    GlobalBlock,
}

impl Special {
    pub fn is_block(self) -> bool {
        matches!(self, Special::StackBlock | Special::MallocBlock | Special::GlobalBlock)
    }
}

pub struct Bridge {
    /// Tells this bridge's kept block wrappers from another's (a second
    /// bridge in the process may have a block at the same guest address).
    pub(super) id: usize,
    pub classes: GuestClasses,
    bound_methods: Vec<bound_method::BoundMethod>,
    bound_addresses: HashMap<(usize, usize, usize), usize>,
    pub(super) to_host: HashMap<u32, usize>,
    pub(super) to_guest: HashMap<usize, u32>,
    /// Host objects whose guest form was checked (`guest_object`): the
    /// guest id, the host class and the guest isa then. While all three
    /// still hold, the full check (runtime lock, class mirror) is skipped.
    pub(super) checked: HashMap<usize, (u32, usize, u32)>,
    /// Game instances whose guest memory the bridge allocated.
    pub(super) game_instances: HashMap<u32, ()>,
    /// Host forms of game objects that were deallocated: nil to the game.
    pub(super) dead: HashSet<usize>,
    pub(super) framework: HashMap<String, (u32, u32)>,
    pub(super) framework_by_guest: HashMap<u32, (String, bool)>,
    /// Host framework class -> its guest class (from `framework`, by name).
    pub(super) framework_isa: HashMap<usize, u32>,
    /// Game class (not metaclass) -> host mirror class.
    pub(super) mirrors: HashMap<u32, usize>,
    /// The game's classes that belong to ad services: messages to them do nothing.
    pub(super) ad_services: HashSet<u32>,
    /// Host protocol -> the game's `protocol_t` (see `protocols.rs`).
    pub(super) protocols: HashMap<usize, u32>,
    pub(super) sel_names: HashMap<u32, String>,
    pub(super) sel_guest: HashMap<String, u32>,
    /// Guest selector -> host selector.
    pub(super) host_sels: HashMap<u32, usize>,
    pub(super) specials: HashMap<u32, Special>,
    /// Host object -> guest copy of its `-bytes` `(address, capacity)`.
    pub(super) buffers: HashMap<usize, (u32, u32)>,
    /// Host object -> guest copies of its `host-bytes` results.
    pub(super) kept_copies: HashMap<usize, Vec<u32>>,
    /// Classes whose `+initialize` is running (on which thread) or done.
    init_state: HashMap<u32, lifecycle::InitState>,
    /// The game has a category `+initialize` on a framework class, so
    /// framework classes (their guest copies) are initialized too.
    pub(super) framework_initializers: bool,
    /// Bytes the next game instance gets past its ivars (`NSAllocateObject`).
    pub(super) extra_bytes: u32,
    /// Cached guest zero-terminated `uint32_t` array for `+[NSString availableStringEncodings]`.
    pub(super) string_encodings: Option<u32>,
}

impl Bridge {
    pub fn new(metadata: &ObjcMetadata32) -> Result<Bridge, String> {
        let classes = GuestClasses::from_metadata(metadata)?;
        let framework_initializers = classes
            .framework_category_entries()
            .iter()
            .any(|(_, meta, selector)| *meta && selector == "initialize");
        counted::set_keep_hook(blocks::keep_wrapper);
        static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
        Ok(Bridge {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            framework_initializers,
            classes,
            bound_methods: Vec::new(),
            bound_addresses: HashMap::default(),
            to_host: HashMap::default(),
            to_guest: HashMap::default(),
            checked: HashMap::default(),
            game_instances: HashMap::default(),
            dead: HashSet::default(),
            framework: HashMap::default(),
            framework_by_guest: HashMap::default(),
            framework_isa: HashMap::default(),
            mirrors: HashMap::default(),
            ad_services: HashSet::default(),
            protocols: HashMap::default(),
            sel_names: HashMap::default(),
            sel_guest: HashMap::default(),
            host_sels: HashMap::default(),
            specials: HashMap::default(),
            buffers: HashMap::default(),
            kept_copies: HashMap::default(),
            init_state: HashMap::default(),
            extra_bytes: 0,
            string_encodings: None,
        })
    }

    /// Marks guest objects whose isa is `isa` (e.g. `__CFConstantStringClassReference`).
    pub fn set_special(&mut self, isa: u32, kind: Special) {
        self.specials.insert(isa, kind);
    }

    /// Records the host mirror class for a runtime-created guest class.
    pub(crate) fn set_mirror(&mut self, guest_class: u32, host_mirror: usize) {
        self.mirrors.insert(guest_class, host_mirror);
    }

    /// Removes and returns the host mirror class recorded for a disposed guest class.
    pub(crate) fn take_mirror(&mut self, guest_class: u32) -> Option<usize> {
        let host = self.mirrors.remove(&guest_class)?;
        self.to_host.remove(&guest_class);
        self.to_guest.remove(&host);
        Some(host)
    }

    /// Returns all guest `protocol_t` addresses registered with this bridge.
    pub(crate) fn guest_protocols(&self) -> Vec<u32> {
        let mut list: Vec<u32> = self.protocols.values().copied().collect();
        list.sort_unstable();
        list.dedup();
        list
    }

    /// Returns the guest `protocol_t` address for `host_protocol`, if paired.
    pub(crate) fn guest_protocol(&self, host_protocol: usize) -> Option<u32> {
        self.protocols.get(&host_protocol).copied()
    }

    /// Pairs a guest `protocol_t` address with its host `protocol_t` mirror.
    pub(crate) fn register_guest_protocol(&mut self, guest_protocol: u32, host_protocol: usize) {
        self.to_host.insert(guest_protocol, host_protocol);
        self.to_guest.insert(host_protocol, guest_protocol);
        self.protocols.insert(host_protocol, guest_protocol);
    }

    pub fn special(&self, isa: u32) -> Option<Special> {
        self.specials.get(&isa).copied()
    }

    /// The isa registered for a special kind.
    pub fn special_isa(&self, kind: Special) -> Option<u32> {
        self.specials
            .iter()
            .find(|(_, value)| **value == kind)
            .map(|(isa, _)| *isa)
    }

    /// The host mirror class of a game class.
    pub fn mirror_of(&self, guest_class: u32) -> Option<usize> {
        self.mirrors.get(&guest_class).copied()
    }

    /// Frees the guest copies of `host-bytes` results kept for host object
    /// `host` (it is finished with).
    pub fn release_host_copies(&mut self, guest: &dyn GuestSide, host: usize) {
        for copy in self.kept_copies.remove(&host).unwrap_or_default() {
            guest.free(copy);
        }
    }

    /// Text of a guest string object; for a format with wordings per number, the codes of its values.
    pub fn object_text(&mut self, guest: &dyn GuestSide, object: u32) -> Option<String> {
        let host = self.host_object_for(guest, object).ok()?;
        (host != 0).then(|| apple_string::argument_codes(host))
    }

    pub fn selector_name(&mut self, guest: &dyn GuestSide, selector: u32) -> String {
        self.selector_text(guest, selector).to_string()
    }

    /// The selector's name without a copy.
    pub fn selector_text(&mut self, guest: &dyn GuestSide, selector: u32) -> &str {
        match self.sel_names.entry(selector) {
            std::collections::hash_map::Entry::Occupied(known) => known.into_mut(),
            std::collections::hash_map::Entry::Vacant(new_entry) => {
                let name = guest_cstr(guest, selector);
                self.sel_guest.entry(name.clone()).or_insert(selector);
                new_entry.insert(name)
            }
        }
    }

    /// The host selector for a guest one (found by name once).
    pub fn host_sel(&mut self, guest: &dyn GuestSide, selector: u32) -> usize {
        if let Some(&host) = self.host_sels.get(&selector) {
            return host;
        }
        let host = runtime::sel(self.selector_text(guest, selector));
        self.host_sels.insert(selector, host);
        host
    }

    /// The one guest selector for `name` (the game's own string if it has one).
    pub fn guest_selector(&mut self, guest: &dyn GuestSide, name: &str) -> u32 {
        if let Some(&selector) = self.sel_guest.get(name) {
            return selector;
        }
        let selector = guest.alloc_permanent(name.len() as u32 + 1);
        guest.write(selector, &[name.as_bytes(), &[0]].concat());
        self.sel_guest.insert(name.to_string(), selector);
        self.sel_names.insert(selector, name.to_string());
        selector
    }

    pub fn host_object(&self, object: u32) -> Option<usize> {
        self.to_host.get(&object).copied()
    }

    pub(crate) fn host_class_named(name: &str, meta: bool) -> usize {
        runtime::existing_class(name, meta).unwrap_or_else(|| runtime::placeholder_class(name, meta))
    }

    /// A guest class (or framework class's guest copy): whether it is a
    /// metaclass and its partner (the class for a metaclass, the metaclass
    /// for a class).
    pub(crate) fn class_pair(&self, class: u32) -> Option<(bool, u32)> {
        if let Some(record) = self.classes.class(class) {
            return Some((record.meta, record.partner));
        }
        let (name, meta) = self.framework_by_guest.get(&class)?;
        self.framework
            .get(name)
            .map(|&(class_address, meta_address)| (*meta, if *meta { class_address } else { meta_address }))
    }

    /// The name of the class the guest sees for a receiver's isa, and whether
    /// that isa is a metaclass (the receiver is the class itself).
    pub(crate) fn class_display(&self, isa: u32) -> (String, bool) {
        if let Some(record) = self.classes.class(isa) {
            return (record.name.clone(), record.meta);
        }
        match self.framework_by_guest.get(&isa) {
            Some((name, meta)) => (name.clone(), *meta),
            None => (format!("isa {isa:#x}"), false),
        }
    }

    /// A guest buffer of at least `length` bytes kept for host object `host`
    /// (the copy of its `-bytes`), grown when needed.
    pub(super) fn guest_buffer(&mut self, guest: &dyn GuestSide, host: usize, length: u32) -> u32 {
        match self.buffers.get(&host) {
            Some(&(address, capacity)) if capacity >= length.max(1) => address,
            old => {
                if let Some(&(address, _)) = old {
                    guest.free(address);
                }
                let address = guest.alloc(length.max(1));
                self.buffers.insert(host, (address, length.max(1)));
                address
            }
        }
    }

    pub(super) fn pair(&mut self, guest_object: u32, host: usize) {
        self.to_host.insert(guest_object, host);
        self.to_guest.insert(host, guest_object);
    }

    pub(super) fn describe(&self, isa: u32) -> String {
        match self.classes.class(isa) {
            Some(record) => format!("{}[{} ", if record.meta { "+" } else { "-" }, record.name),
            None => format!("[{isa:#x} "),
        }
    }
}

pub(crate) fn u32_at(guest: &dyn GuestSide, address: u32) -> u32 {
    guest.read_u32(address)
}

pub(super) fn guest_cstr(guest: &dyn GuestSide, address: u32) -> String {
    if address == 0 {
        return String::new();
    }
    unsafe { runtime::cstr(guest.host_address(address)) }
}

pub(super) fn lock(bridge: &Mutex<Bridge>) -> MutexGuard<'_, Bridge> {
    bridge.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
