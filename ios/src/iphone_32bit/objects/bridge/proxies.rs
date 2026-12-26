//! Guest-host object pairing, guest copies of framework classes, and `Boundary` conversion.
//!
//! Used by `bridge` submodules, `wire`, and `functions` to map objects between 32-bit guest
//! memory and the 64-bit host runtime, materialize 32-bit `class_t` records for framework
//! classes, and allocate or release game instances. Uses `crate::apple`, `crate::apple_objects`,
//! `crate::iphone_32bit::apple`, `crate::loader::report`, and `super::super::mirror`.
//!
//! Main parts, in order: layout constants, `Session` (`Boundary` adapter), `is_host_object`,
//! and `Bridge` methods (`forget`, `framework_class`, `guest_object`, `allocate`,
//! `host_object_for`, and `guest_isa_matches`).

use crate::apple::core_data::string as apple_string;
use crate::apple::shared::{counted, object as shared_object};
use crate::apple_objects::runtime;
use crate::iphone_32bit::apple as guest_apple;
use crate::loader::report;

use super::super::convert::Boundary;
use super::super::mirror;
use super::blocks::wrapper_guest;
use super::lifecycle::{queue_unconstructed, CXX_CONSTRUCT};
use super::{u32_at, Bridge, GuestSide, Special};

const CLASS_STRUCT_BYTES: u32 = 20;
const CLASS_RO_BYTES: u32 = 40;
const PROXY_OBJECT_BYTES: u32 = 8;
const CONSTANT_STRING_UTF16_FLAG: u32 = 0x10;
const MIN_HOST_POINTER: usize = 0x10000;
const MAX_HOST_POINTER: usize = 1 << 48;
/// Clears ARM64 top-byte-ignore tags (such as Android Scudo `0xb4`) before bounds checks.
const ADDRESS_TAG_MASK: usize = 0x00ff_ffff_ffff_ffff;

/// Converts with the bridge state and guest memory (see `convert`).
pub(super) struct Session<'a> {
    pub(super) bridge: &'a mut Bridge,
    pub(super) guest: &'a dyn GuestSide,
}

impl Boundary for Session<'_> {
    fn read(&self, address: u32, length: u32) -> Vec<u8> {
        self.guest.read(address, length)
    }

    fn write(&mut self, address: u32, data: &[u8]) {
        self.guest.write(address, data)
    }

    fn alloc(&mut self, size: u32) -> u32 {
        self.guest.alloc(size)
    }

    fn free(&mut self, address: u32) {
        self.guest.free(address)
    }

    fn host_address(&self, address: u32) -> usize {
        self.guest.host_address(address)
    }

    fn guest_address(&self, host: usize) -> Option<u32> {
        self.guest.guest_address(host)
    }

    fn id_to_host(&mut self, guest_object: u32) -> Result<usize, String> {
        self.bridge.host_object_for(self.guest, guest_object)
    }

    fn id_to_guest(&mut self, host: usize) -> Result<u32, String> {
        self.bridge.guest_object(self.guest, host)
    }

    fn sel_to_host(&mut self, guest_selector: u32) -> Result<usize, String> {
        Ok(self.bridge.host_sel(self.guest, guest_selector))
    }

    fn sel_to_guest(&mut self, host_selector: usize) -> Result<u32, String> {
        let name = unsafe { runtime::cstr(host_selector) };
        Ok(self.bridge.guest_selector(self.guest, &name))
    }

    fn object_text(&mut self, guest_object: u32) -> Option<String> {
        let host = self.bridge.host_object_for(self.guest, guest_object).ok()?;
        Some(apple_string::argument_codes(host))
    }

    /// Host objects (`CG` objects are objects in this layer) get their proxy,
    /// so C functions (`iphone_32bit::apple`, through the same pair table) and
    /// messages agree; other host pointers get a handle from the C layer's table.
    fn opaque_to_guest(&mut self, host: usize) -> Result<u32, String> {
        if is_host_object(host) {
            self.bridge.guest_object(self.guest, host)
        } else {
            Ok(guest_apple::handle_to_guest(host))
        }
    }

    fn opaque_to_host(&mut self, guest_object: u32) -> Option<usize> {
        self.bridge
            .host_object(guest_object)
            .or_else(|| Some(guest_apple::handle_to_host(guest_object)).filter(|handle| *handle != 0))
    }
}

/// Whether host pointer `value` is an object of the host runtime (checked
/// as a plausible pointer before its class is read).
pub fn is_host_object(value: usize) -> bool {
    let untagged = value & ADDRESS_TAG_MASK;
    if !(MIN_HOST_POINTER..MAX_HOST_POINTER).contains(&untagged) || !untagged.is_multiple_of(8) {
        return false;
    }
    // Data that only looks like a pointer (NDR_record, handles) may point at
    // nothing, so the class word is read without faulting.
    let Some(isa) = report::read_word(value) else {
        return false;
    };
    runtime::lock().classes.contains_key(&isa)
}

impl Bridge {
    /// Forgets a game object whose host form was deallocated; frees its guest
    /// memory. The host form (never freed) is nil to the game from now on.
    pub fn forget(&mut self, guest: &dyn GuestSide, object: u32) {
        if let Some(host) = self.to_host.remove(&object) {
            self.to_guest.remove(&host);
            self.checked.remove(&host);
            counted::forget_game_object(host);
            shared_object::kvo_object_gone(host);
            if self.game_instances.contains_key(&object) {
                self.dead.insert(host);
            }
        }
        if self.game_instances.remove(&object).is_some() {
            guest.free(object);
        }
    }

    /// The guest copy of framework class `name`: `(class, metaclass)`.
    pub fn framework_class(&mut self, guest: &dyn GuestSide, name: &str) -> (u32, u32) {
        if let Some(&pair) = self.framework.get(name) {
            return pair;
        }
        let host = Self::host_class_named(name, false);
        let super_name = {
            let runtime_state = runtime::lock();
            let superclass = runtime_state
                .classes
                .get(&host)
                .map(|record| record.superclass)
                .unwrap_or(0);
            (superclass != 0).then(|| runtime_state.class_name(superclass))
        };
        let parent = super_name.map(|parent_name| self.framework_class(guest, &parent_name));
        let name_address = guest.alloc_permanent(name.len() as u32 + 1);
        guest.write(name_address, &[name.as_bytes(), &[0]].concat());
        let (class, meta) = (
            guest.alloc_permanent(CLASS_STRUCT_BYTES),
            guest.alloc_permanent(CLASS_STRUCT_BYTES),
        );
        // A root metaclass is its own isa; others use their hierarchy's root metaclass.
        let root_meta = match parent {
            Some((_, parent_meta)) => u32_at(guest, parent_meta),
            None => meta,
        };
        let (super_class, super_meta) = match parent {
            Some((parent_class, parent_meta)) => (parent_class, parent_meta),
            None => (0, class),
        };
        let root_flag = if parent.is_none() { guest32_image::RO_ROOT } else { 0 };
        let build_ro = |meta_flag: u32, size: u32| -> Vec<u8> {
            [meta_flag | root_flag, size, size, 0, name_address, 0, 0, 0, 0, 0]
                .iter()
                .flat_map(|word| word.to_le_bytes())
                .collect()
        };
        let (class_ro, meta_ro) = (
            guest.alloc_permanent(CLASS_RO_BYTES),
            guest.alloc_permanent(CLASS_RO_BYTES),
        );
        guest.write(class_ro, &build_ro(0, 4));
        guest.write(meta_ro, &build_ro(guest32_image::RO_META, CLASS_STRUCT_BYTES));
        let encode_words = |words: [u32; 5]| -> Vec<u8> { words.iter().flat_map(|word| word.to_le_bytes()).collect() };
        guest.write(class, &encode_words([meta, super_class, 0, 0, class_ro]));
        guest.write(meta, &encode_words([root_meta, super_meta, 0, 0, meta_ro]));
        self.framework.insert(name.to_string(), (class, meta));
        self.framework_by_guest.insert(class, (name.to_string(), false));
        self.framework_by_guest.insert(meta, (name.to_string(), true));
        (class, meta)
    }

    /// The guest object for a host object (made on first sight).
    pub fn guest_object(&mut self, guest: &dyn GuestSide, host: usize) -> Result<u32, String> {
        if host == 0 || self.dead.contains(&host) {
            return Ok(0);
        }
        if let Some(&(guest_id, class, isa)) = self.checked.get(&host) {
            // The same pair, object class and guest class as last time.
            if self.to_guest.get(&host) == Some(&guest_id)
                && unsafe { *(host as *const usize) } == class
                && u32_at(guest, guest_id) == isa
            {
                return Ok(guest_id);
            }
            self.checked.remove(&host);
        }
        if let Some(block) = wrapper_guest(host) {
            return Ok(block);
        }
        // A protocol (no class to read) goes back as the game's own.
        if let Some(&protocol) = self.protocols.get(&host) {
            return Ok(protocol);
        }
        let (class, is_class, meta, partner) = {
            let runtime_state = runtime::lock();
            let is_class = runtime_state.classes.contains_key(&host);
            let class = if is_class { host } else { runtime_state.class_of(host) };
            let record = runtime_state
                .classes
                .get(&class)
                .ok_or_else(|| format!("host object {host:#x} has unknown class {class:#x}"))?;
            (class, is_class, record.meta, record.partner)
        };
        if let Some(&guest_id) = self.to_guest.get(&host) {
            // A host address can be reused after its object is freed: keep the
            // proxy only while its guest isa still names the same class.
            if is_class {
                return Ok(guest_id);
            }
            if self.guest_isa_matches(guest, guest_id, class) {
                self.checked.insert(host, (guest_id, class, u32_at(guest, guest_id)));
                return Ok(guest_id);
            }
            self.to_guest.remove(&host);
            self.to_host.remove(&guest_id);
        }
        let name = runtime::lock().class_name(class);
        if is_class {
            let mirror_of = mirror::mirror_guest_class(if meta { partner } else { class });
            return Ok(match mirror_of {
                Some(guest_class) if meta => self
                    .classes
                    .class(guest_class)
                    .map(|record| record.partner)
                    .unwrap_or(0),
                Some(guest_class) => guest_class,
                None => {
                    let (class_address, meta_address) = self.framework_class(guest, &name);
                    if meta {
                        meta_address
                    } else {
                        class_address
                    }
                }
            });
        }
        let guest_id = match mirror::mirror_guest_class(class) {
            Some(guest_class) => {
                let size = self
                    .classes
                    .class(guest_class)
                    .map(|record| record.instance_size)
                    .unwrap_or(4)
                    .max(4)
                    + std::mem::take(&mut self.extra_bytes);
                let object = guest.alloc(size);
                guest.write(object, &vec![0u8; size as usize]);
                guest.write(object, &guest_class.to_le_bytes());
                self.game_instances.insert(object, ());
                counted::watch_game_object(host);
                if !self.own_methods_up(guest_class, CXX_CONSTRUCT).is_empty() {
                    queue_unconstructed(object);
                }
                object
            }
            None => {
                let (guest_class, _) = self.framework_class(guest, &name);
                let proxy = guest.alloc_permanent(PROXY_OBJECT_BYTES);
                guest.write(proxy, &[guest_class.to_le_bytes(), [0; 4]].concat());
                proxy
            }
        };
        self.pair(guest_id, host);
        Ok(guest_id)
    }

    /// `NSAllocateObject`: a new zeroed instance of guest class `class`, the
    /// root allocator's way (no `+alloc` runs), with `extra` more bytes after a
    /// game class's ivars (a framework object is its usual proxy). Its C++
    /// constructors wait for `construct_pending`.
    pub fn allocate(&mut self, guest: &dyn GuestSide, class: u32, extra: u32) -> Result<u32, String> {
        let host = runtime::alloc_instance(self.host_object_for(guest, class)?);
        self.extra_bytes = extra;
        let object = self.guest_object(guest, host);
        self.extra_bytes = 0;
        object
    }

    /// The host object for a guest object (a host form is made for game
    /// objects, constant strings and classes on first sight).
    pub fn host_object_for(&mut self, guest: &dyn GuestSide, object: u32) -> Result<usize, String> {
        if object == 0 {
            return Ok(0);
        }
        if let Some(&host) = self.to_host.get(&object) {
            return Ok(host);
        }
        if let Some(record) = self.classes.class(object) {
            let (class, meta) = if record.meta {
                (record.partner, true)
            } else {
                (record.address, false)
            };
            let mirror = *self
                .mirrors
                .get(&class)
                .ok_or_else(|| format!("game class {} has no host mirror", record.name))?;
            return Ok(if meta {
                runtime::lock().classes[&mirror].partner
            } else {
                mirror
            });
        }
        if let Some((name, meta)) = self.framework_by_guest.get(&object) {
            return Ok(Self::host_class_named(name, *meta));
        }
        let isa = u32_at(guest, object);
        if let Some(record) = self.classes.class(isa) {
            if !record.meta {
                let mirror = *self
                    .mirrors
                    .get(&isa)
                    .ok_or_else(|| format!("game class {} has no host mirror", record.name))?;
                let host = runtime::alloc_instance(mirror);
                self.pair(object, host);
                return Ok(host);
            }
        }
        match self.specials.get(&isa) {
            Some(Special::ConstantString) => {
                let words: Vec<u32> = (0..4).map(|i| u32_at(guest, object + 4 * i)).collect();
                let (flags, chars, length) = (words[1], words[2], words[3]);
                let text = if flags & CONSTANT_STRING_UTF16_FLAG != 0 {
                    let raw = guest.read(chars, length * 2);
                    String::from_utf16_lossy(
                        &raw.chunks(2)
                            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                            .collect::<Vec<_>>(),
                    )
                } else {
                    String::from_utf8_lossy(&guest.read(chars, length)).into_owned()
                };
                let host = apple_string::make(&text);
                self.pair(object, host);
                Ok(host)
            }
            // Stack blocks are copied before they reach here (`send_from_guest`,
            // `functions::block_to_host`); a stray one is wrapped as it is.
            Some(Special::StackBlock | Special::MallocBlock | Special::GlobalBlock) => {
                Ok(self.host_block(guest, object))
            }
            None => Err(format!(
                "guest object {object:#x} (isa {isa:#x}) is not known to the bridge"
            )),
        }
    }

    fn guest_isa_matches(&mut self, guest: &dyn GuestSide, object: u32, host_class: usize) -> bool {
        let isa = u32_at(guest, object);
        match mirror::mirror_guest_class(host_class) {
            Some(guest_class) => isa == guest_class,
            None => {
                if let Some(&known) = self.framework_isa.get(&host_class) {
                    return isa == known;
                }
                let name = runtime::lock().class_name(host_class);
                let known = self.framework.get(&name).map(|pair| pair.0);
                if let Some(known) = known {
                    self.framework_isa.insert(host_class, known);
                }
                known == Some(isa)
            }
        }
    }
}
