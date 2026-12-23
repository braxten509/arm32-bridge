//! 32-bit Objective-C dynamic class pairs and protocol reflection helpers.
//!
//! Companion module to `reflection_extras` used by `objects::functions`. Implements dynamic
//! class-pair creation (`objc_allocateClassPair`, `objc_registerClassPair`, `objc_disposeClassPair`,
//! `objc_readClassPair`) and protocol lookup/conformance (`objc_getProtocol`, `protocol_*`, `class_*Protocol*`).
//!
//! Uses `super::reflection`, `super::reflection_extras::write_word_list`,
//! `super::super::{bridge, classes, mirror}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: 32-bit layout constants and dynamic class registries, dynamic class-pair
//! functions, protocol reflection functions, and guest struct layout helpers.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use crate::apple_objects::runtime;

use super::super::bridge::Bridge;
use super::super::classes::{GuestClass, Super};
use super::super::mirror;
use super::reflection::{
    class_name, class_named, framework_instance_size, CLASS_DATA_OFFSET, CLASS_RO_INSTANCE_SIZE_OFFSET,
    CLASS_RO_META_FLAG, CLASS_RO_NAME_OFFSET, MAX_PROTOCOL_DEPTH,
};
use super::reflection_extras::write_word_list;
use super::{ok, Ctx, Words};

const WORD_BYTES: u32 = 4;
const CLASS_STRUCT_BYTES: u32 = 20;
const CLASS_RO_STRUCT_BYTES: u32 = 40;
const PROTOCOL_STRUCT_BYTES: u32 = 32;
const PROTOCOL_NAME_OFFSET: u32 = 4;
const PROTOCOL_LIST_OFFSET: u32 = 8;
const PROTOCOL_REQUIRED_INSTANCE_METHODS: u32 = 12;
const PROTOCOL_REQUIRED_CLASS_METHODS: u32 = 16;
const PROTOCOL_OPTIONAL_INSTANCE_METHODS: u32 = 20;
const PROTOCOL_OPTIONAL_CLASS_METHODS: u32 = 24;
const METHOD_LIST_HEADER_BYTES: u32 = 8;
const METHOD_DESCRIPTION_BYTES: u32 = 8;
const ROOT_CLASS_FLAG: u32 = 2;
const MAX_SUPERCLASS_DEPTH: usize = 256;

/// Dynamic classes created by `objc_allocateClassPair` that are not yet registered,
/// by game (`Ctx::game`) and address.
static PENDING_CLASSES: Mutex<Option<HashSet<(usize, u32)>>> = Mutex::new(None);
/// Extra bytes allocated past `class_t` for dynamic class pairs, by game and address.
static CLASS_EXTRA_SIZES: Mutex<Option<HashMap<(usize, u32), u32>>> = Mutex::new(None);

/// Reports whether `address` is a dynamically allocated class or metaclass with extra storage.
pub(super) fn is_dynamic_class(context: &Ctx, address: u32) -> bool {
    CLASS_EXTRA_SIZES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|table| table.contains_key(&(context.game(), address)))
}

/// Implements `objc_allocateClassPair(superclass, name, extra_bytes) -> Class`.
pub(super) fn allocate_class_pair(context: &Ctx, words: Words) -> Result<u64, String> {
    let (parent, name_pointer, extra_bytes) = (words(0), words(1), words(2));
    if name_pointer == 0 {
        return ok(0);
    }
    let name = context.cstr(name_pointer);
    if name.is_empty() || class_named(context, &name) != 0 {
        return ok(0);
    }
    let (super_instance, super_meta, instance_size) = resolve_parent_info(context, parent);
    let root_flag = if parent == 0 { ROOT_CLASS_FLAG } else { 0 };
    let name_cstring = context.name(&name);

    let class_address = context.g.alloc_permanent(CLASS_STRUCT_BYTES + extra_bytes);
    let meta_address = context.g.alloc_permanent(CLASS_STRUCT_BYTES + extra_bytes);
    let class_ro = write_class_ro(context, root_flag, instance_size, name_cstring);
    let meta_ro = write_class_ro(
        context,
        CLASS_RO_META_FLAG | root_flag,
        CLASS_STRUCT_BYTES,
        name_cstring,
    );
    let parent_meta = if parent == 0 { 0 } else { context.word(parent) };
    let root_meta = root_metaclass(context, parent_meta, meta_address);

    write_class_header(context, class_address, meta_address, parent, class_ro);
    write_class_header(context, meta_address, root_meta, parent_meta, meta_ro);

    let instance_record = GuestClass {
        address: class_address,
        name: name.clone(),
        meta: false,
        partner: meta_address,
        superclass: super_instance,
        flags: root_flag,
        instance_start: instance_size,
        instance_size,
        ivars: Vec::new(),
        methods: Default::default(),
        properties: Vec::new(),
        protocols: Vec::new(),
    };
    let meta_record = GuestClass {
        address: meta_address,
        name,
        meta: true,
        partner: class_address,
        superclass: super_meta,
        flags: CLASS_RO_META_FLAG | root_flag,
        instance_start: CLASS_STRUCT_BYTES,
        instance_size: CLASS_STRUCT_BYTES,
        ivars: Vec::new(),
        methods: Default::default(),
        properties: Vec::new(),
        protocols: Vec::new(),
    };

    context
        .lock()
        .classes
        .add_dynamic_class_pair(instance_record, meta_record, false);
    PENDING_CLASSES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert((context.game(), class_address));
    let mut extras = CLASS_EXTRA_SIZES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = extras.get_or_insert_with(HashMap::new);
    table.insert((context.game(), class_address), extra_bytes);
    table.insert((context.game(), meta_address), extra_bytes);
    ok(class_address)
}

/// Implements `objc_registerClassPair(class)` by publishing the class and mirroring it on the host.
pub(super) fn register_class_pair(context: &Ctx, words: Words) -> Result<u64, String> {
    let class = words(0);
    let was_pending = PENDING_CLASSES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|pending| pending.remove(&(context.game(), class)));
    if !was_pending {
        return ok(0);
    }
    let mut bridge = context.lock();
    let Some(record) = bridge.classes.class(class).cloned() else {
        return ok(0);
    };
    bridge.classes.publish_class(class);
    let host_super = match &record.superclass {
        Super::Game(parent) => bridge
            .mirror_of(*parent)
            .unwrap_or_else(|| runtime::class_named("NSObject")),
        Super::Framework(name) => Bridge::host_class_named(name, false),
        Super::None => 0,
    };
    let instance_selectors: Vec<String> = bridge
        .classes
        .selectors_of(class)
        .into_iter()
        .map(str::to_string)
        .collect();
    let class_selectors: Vec<String> = bridge
        .classes
        .selectors_of(record.partner)
        .into_iter()
        .map(str::to_string)
        .collect();
    let instance_refs: Vec<&str> = instance_selectors.iter().map(String::as_str).collect();
    let class_refs: Vec<&str> = class_selectors.iter().map(String::as_str).collect();
    if let Ok(mirror_class) = mirror::define_mirror_class(&record.name, host_super, class, &instance_refs, &class_refs)
    {
        bridge.set_mirror(class, mirror_class);
    }
    ok(0)
}

/// Implements `objc_disposeClassPair(class)` for runtime-allocated dynamic class pairs only.
pub(super) fn dispose_class_pair(context: &Ctx, words: Words) -> Result<u64, String> {
    let class = words(0);
    if class == 0 {
        return ok(0);
    }
    let partner = context.lock().classes.class(class).map(|entry| entry.partner);
    let was_dynamic = {
        let mut extras = CLASS_EXTRA_SIZES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let removed = extras
            .as_mut()
            .and_then(|table| table.remove(&(context.game(), class)))
            .is_some();
        if removed {
            if let (Some(table), Some(meta)) = (extras.as_mut(), partner) {
                table.remove(&(context.game(), meta));
            }
        }
        removed
    };
    if !was_dynamic {
        return ok(0);
    }
    if let Some(pending) = PENDING_CLASSES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        pending.remove(&(context.game(), class));
    }
    let mut bridge = context.lock();
    let mirror_class = bridge.take_mirror(class);
    bridge.classes.remove_class_pair(class);
    if let Some(host_class) = mirror_class {
        runtime::lock().dispose_class_pair(host_class);
    }
    ok(0)
}

/// Implements `objc_readClassPair(class, image_info)` for already-realized 32-bit classes.
pub(super) fn read_class_pair(context: &Ctx, words: Words) -> Result<u64, String> {
    let class = words(0);
    if class == 0 {
        return ok(0);
    }
    if context.lock().classes.class(class).is_some() {
        return ok(class);
    }
    ok(0)
}

/// Implements `objc_getProtocol(name) -> Protocol *`.
pub(super) fn get_protocol(context: &Ctx, words: Words) -> Result<u64, String> {
    let name_pointer = words(0);
    if name_pointer == 0 {
        return ok(0);
    }
    let name = context.cstr(name_pointer);
    let host_protocol = runtime::protocol_named(&name);
    if host_protocol == 0 {
        return ok(0);
    }
    let existing = context.lock().guest_protocol(host_protocol);
    if let Some(guest_protocol) = existing {
        return ok(guest_protocol);
    }
    let name_cstring = context.name(&name);
    let guest_protocol = context.g.alloc_permanent(PROTOCOL_STRUCT_BYTES);
    context.g.write(guest_protocol, &[0u8; PROTOCOL_STRUCT_BYTES as usize]);
    context.set_word(guest_protocol + PROTOCOL_NAME_OFFSET, name_cstring);
    context.lock().register_guest_protocol(guest_protocol, host_protocol);
    ok(guest_protocol)
}

/// Implements `objc_copyProtocolList(out_count) -> Protocol **`.
pub(super) fn copy_protocol_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let protocols = context.lock().guest_protocols();
    ok(write_word_list(context, &protocols, words(0)))
}

/// Copies the directly adopted protocols in an Objective-C 2 protocol record.
pub(super) fn protocol_copy_protocol_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let (protocol, count_pointer) = (words(0), words(1));
    let mut protocols = Vec::new();
    if protocol != 0 {
        let list = context.word(protocol + PROTOCOL_LIST_OFFSET);
        if list != 0 {
            let count = context.word(list);
            protocols.extend((0..count).map(|index| context.word(list + WORD_BYTES + index * WORD_BYTES)));
        }
    }
    ok(write_word_list(context, &protocols, count_pointer))
}

/// Copies selector and type pairs for the requested category of protocol methods.
pub(super) fn protocol_copy_method_descriptions(context: &Ctx, words: Words) -> Result<u64, String> {
    let (protocol, required, instance, count_pointer) = (words(0), words(1) != 0, words(2) != 0, words(3));
    let offset = match (required, instance) {
        (true, true) => PROTOCOL_REQUIRED_INSTANCE_METHODS,
        (true, false) => PROTOCOL_REQUIRED_CLASS_METHODS,
        (false, true) => PROTOCOL_OPTIONAL_INSTANCE_METHODS,
        (false, false) => PROTOCOL_OPTIONAL_CLASS_METHODS,
    };
    let list = if protocol == 0 {
        0
    } else {
        context.word(protocol + offset)
    };
    let count = if list == 0 { 0 } else { context.word(list + WORD_BYTES) };
    if count_pointer != 0 {
        context.set_word(count_pointer, count);
    }
    if count == 0 {
        return ok(0);
    }
    let stride = context.word(list) & !3;
    let result = context.g.alloc((count + 1) * METHOD_DESCRIPTION_BYTES);
    for index in 0..count {
        let entry = list + METHOD_LIST_HEADER_BYTES + index * stride;
        let description = result + index * METHOD_DESCRIPTION_BYTES;
        context.set_word(description, context.word(entry));
        context.set_word(description + WORD_BYTES, context.word(entry + WORD_BYTES));
    }
    let end = result + count * METHOD_DESCRIPTION_BYTES;
    context.set_word(end, 0);
    context.set_word(end + WORD_BYTES, 0);
    ok(result)
}

/// Implements `protocol_getName(protocol) -> const char *`.
pub(super) fn protocol_get_name(context: &Ctx, words: Words) -> Result<u64, String> {
    let protocol = words(0);
    if protocol == 0 {
        return ok(context.name("nil"));
    }
    ok(context.word(protocol + PROTOCOL_NAME_OFFSET))
}

/// Implements `protocol_isEqual(first, second) -> BOOL`.
pub(super) fn protocol_is_equal(context: &Ctx, words: Words) -> Result<u64, String> {
    let (first, second) = (words(0), words(1));
    if first == second {
        return ok(1);
    }
    if first == 0 || second == 0 {
        return ok(0);
    }
    let left = context.cstr(context.word(first + PROTOCOL_NAME_OFFSET));
    let right = context.cstr(context.word(second + PROTOCOL_NAME_OFFSET));
    ok(u32::from(left == right))
}

/// Implements `protocol_conformsToProtocol(protocol, other) -> BOOL`.
pub(super) fn protocol_conforms_to_protocol(context: &Ctx, words: Words) -> Result<u64, String> {
    let (protocol, other) = (words(0), words(1));
    if protocol == 0 || other == 0 {
        return ok(0);
    }
    let target = context.cstr(context.word(other + PROTOCOL_NAME_OFFSET));
    ok(u32::from(guest_protocol_matches(context, protocol, &target, 0)))
}

/// Implements `class_copyProtocolList(class, out_count) -> Protocol **`.
pub(super) fn class_copy_protocol_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let (class, count_pointer) = (words(0), words(1));
    let protocols = context
        .lock()
        .classes
        .class(class)
        .map(|entry| entry.protocols.clone())
        .unwrap_or_default();
    ok(write_word_list(context, &protocols, count_pointer))
}

/// Implements `class_addProtocol(class, protocol) -> BOOL`.
pub(super) fn class_add_protocol(context: &Ctx, words: Words) -> Result<u64, String> {
    let (class, protocol) = (words(0), words(1));
    if class == 0 || protocol == 0 {
        return ok(0);
    }
    let mut bridge = context.lock();
    let added = bridge.classes.add_protocol(class, protocol);
    if added {
        if let Some(mirror_class) = bridge.mirror_of(class) {
            if let Ok(host_protocol) = bridge.host_object_for(context.g, protocol) {
                runtime::add_protocols(mirror_class, &[host_protocol]);
            }
        }
    }
    ok(u32::from(added))
}

/// Implements `class_conformsToProtocol(class, protocol) -> BOOL`.
pub(super) fn class_conforms_to_protocol(context: &Ctx, words: Words) -> Result<u64, String> {
    let (mut class, protocol) = (words(0), words(1));
    if class == 0 || protocol == 0 {
        return ok(0);
    }
    let target = context.cstr(context.word(protocol + PROTOCOL_NAME_OFFSET));
    for _ in 0..MAX_SUPERCLASS_DEPTH {
        let found = {
            let bridge = context.lock();
            bridge
                .classes
                .class(class)
                .map(|entry| (entry.protocols.clone(), entry.superclass.clone(), entry.meta))
        };
        let Some((protocols, next, is_meta)) = found else {
            let read_only = context.word(class + CLASS_DATA_OFFSET) & super::reflection::CLASS_DATA_MASK;
            let meta = read_only != 0 && context.word(read_only) & CLASS_RO_META_FLAG != 0;
            let host_class = Bridge::host_class_named(&class_name(context, class), meta);
            let host_protocol = runtime::protocol_named(&target);
            return ok(u32::from(
                host_class != 0 && host_protocol != 0 && runtime::conforms(host_class, host_protocol),
            ));
        };
        if protocols
            .into_iter()
            .any(|adopted| guest_protocol_matches(context, adopted, &target, 0))
        {
            return ok(1);
        }
        match next {
            Super::Game(parent) => class = parent,
            Super::Framework(name) => {
                let host_class = Bridge::host_class_named(&name, is_meta);
                let host_protocol = runtime::protocol_named(&target);
                return ok(u32::from(
                    host_class != 0 && host_protocol != 0 && runtime::conforms(host_class, host_protocol),
                ));
            }
            Super::None => break,
        }
    }
    ok(0)
}

fn resolve_parent_info(context: &Ctx, parent: u32) -> (Super, Super, u32) {
    if parent == 0 {
        return (Super::None, Super::None, WORD_BYTES);
    }
    let bridge = context.lock();
    if let Some(entry) = bridge.classes.class(parent) {
        return (
            Super::Game(parent),
            Super::Game(entry.partner),
            entry.instance_size.max(WORD_BYTES),
        );
    }
    drop(bridge);
    let parent_name = class_name(context, parent);
    let size = framework_instance_size(context, parent).max(WORD_BYTES);
    (
        Super::Framework(parent_name.clone()),
        Super::Framework(parent_name),
        size,
    )
}

fn root_metaclass(context: &Ctx, mut current: u32, fallback: u32) -> u32 {
    for _ in 0..MAX_SUPERCLASS_DEPTH {
        if current == 0 {
            return fallback;
        }
        let next = context.word(current + WORD_BYTES);
        if next == 0 || next == current {
            return current;
        }
        current = next;
    }
    fallback
}

fn write_class_ro(context: &Ctx, flags: u32, instance_size: u32, name_cstring: u32) -> u32 {
    let read_only = context.g.alloc_permanent(CLASS_RO_STRUCT_BYTES);
    context.g.write(read_only, &[0u8; CLASS_RO_STRUCT_BYTES as usize]);
    context.set_word(read_only, flags);
    context.set_word(read_only + WORD_BYTES, instance_size);
    context.set_word(read_only + CLASS_RO_INSTANCE_SIZE_OFFSET, instance_size);
    context.set_word(read_only + CLASS_RO_NAME_OFFSET, name_cstring);
    read_only
}

fn write_class_header(context: &Ctx, address: u32, isa: u32, superclass: u32, read_only: u32) {
    context.g.write(address, &[0u8; CLASS_STRUCT_BYTES as usize]);
    context.set_word(address, isa);
    context.set_word(address + WORD_BYTES, superclass);
    context.set_word(address + CLASS_DATA_OFFSET, read_only);
}

fn guest_protocol_matches(context: &Ctx, protocol: u32, target: &str, depth: u32) -> bool {
    if protocol == 0 || depth > MAX_PROTOCOL_DEPTH {
        return false;
    }
    if context.cstr(context.word(protocol + PROTOCOL_NAME_OFFSET)) == target {
        return true;
    }
    let parents = context.word(protocol + PROTOCOL_LIST_OFFSET);
    if parents != 0 {
        let count = context.word(parents);
        for index in 0..count {
            let child = context.word(parents + WORD_BYTES + index * WORD_BYTES);
            if guest_protocol_matches(context, child, target, depth + 1) {
                return true;
            }
        }
    }
    false
}
