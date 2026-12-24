//! Objective-C class, ivar, property, method, and protocol reflection for 32-bit games.
//!
//! Used by `objects::functions` (and re-exported to `objects::exceptions` for `class_name` and
//! `superclass`). Serves `objc_getClass`, `class_get*`, `class_addMethod`, `class_copyPropertyList`,
//! `protocol_getMethodDescription`, and `NSStringFromClass`/`NSStringFromSelector`.
//! Uses `objects::{bridge, classes, mirror}`, `apple::core_data::string`, and `apple_objects::runtime`.
//!
//! Main parts, in order: 32-bit ABI layout constants, class/superclass lookups, ivar and
//! property table accessors, method and protocol queries, and private cache/traversal helpers.

use super::super::bridge::{framework_row, message_stub, Bridge};
use super::super::classes::{Lookup, Super};
use super::super::mirror;
use super::{ok, Ctx, Words};
use crate::apple::core_data::string;
use crate::apple_objects::runtime;
use guest32_image::{Ivar32, Property32};
use std::collections::HashMap;
use std::sync::Mutex;

/// Offset of the `data` (`class_ro_t *`) pointer inside 32-bit `class_t`.
pub(super) const CLASS_DATA_OFFSET: u32 = 16;
/// Mask clearing low flag bits on `class_t.data`.
pub(super) const CLASS_DATA_MASK: u32 = !3;
/// Offset of `instanceSize` inside 32-bit `class_ro_t`.
pub(super) const CLASS_RO_INSTANCE_SIZE_OFFSET: u32 = 8;
/// Offset of `name` inside 32-bit `class_ro_t`.
pub(super) const CLASS_RO_NAME_OFFSET: u32 = 16;
/// `RO_META` flag bit in `class_ro_t.flags`.
pub(super) const CLASS_RO_META_FLAG: u32 = 1;
/// Size in bytes of a 32-bit `ivar_t` record.
const IVAR_ENTRY_BYTES: u32 = 20;
/// Size in bytes of a 32-bit `property_t` record (`{ name, attributes }`).
const PROPERTY_ENTRY_BYTES: u32 = 8;
/// Size in bytes of a 32-bit `method_t` record (`{ name, types, imp }`).
const METHOD_ENTRY_BYTES: u32 = 12;
/// Offset of `imp` inside a 32-bit `method_t` record.
const METHOD_IMP_OFFSET: u32 = 8;
/// Maximum superclass walk iterations in `class_getProperty`.
const MAX_SUPERCLASS_DEPTH: usize = 256;
/// Maximum protocol inheritance depth in `protocol_getMethodDescription`.
pub(super) const MAX_PROTOCOL_DEPTH: u32 = 16;

/// `ivar_t` records handed out, by game (`Ctx::game`), class and name.
static IVARS: Mutex<Option<HashMap<(usize, u32, String), u32>>> = Mutex::new(None);
/// `method_t` records handed out, by game, class and selector name.
static METHODS: Mutex<Option<HashMap<(usize, u32, String), u32>>> = Mutex::new(None);
/// The class and selector name of each handed-out `method_t`, by game and address.
static METHOD_OWNERS: Mutex<Option<HashMap<(usize, u32), (u32, String)>>> = Mutex::new(None);

/// Looks up a class by name: the game's own class, else a host framework class copy, else `0`.
pub(super) fn class_named(context: &Ctx, name: &str) -> u32 {
    let mut bridge = context.lock();
    if let Some(class) = bridge.classes.class_named(name) {
        return class.address;
    }
    if runtime::existing_class(name, false).is_some() {
        return bridge.framework_class(context.g, name).0;
    }
    0
}

/// Returns the Objective-C class name for a game or framework 32-bit class pointer.
pub(in super::super) fn class_name(context: &Ctx, class: u32) -> String {
    let bridge = context.lock();
    if let Some(entry) = bridge.classes.class(class) {
        return entry.name.clone();
    }
    drop(bridge);
    if class == 0 {
        return "nil".into();
    }
    let read_only = context.word(class + CLASS_DATA_OFFSET) & CLASS_DATA_MASK;
    context.cstr(context.word(read_only + CLASS_RO_NAME_OFFSET))
}

/// Returns the superclass pointer for a game or framework 32-bit class.
pub(in super::super) fn superclass(context: &Ctx, class: u32) -> u32 {
    if class == 0 {
        return 0;
    }
    let mut bridge = context.lock();
    match bridge
        .classes
        .class(class)
        .map(|entry| (entry.superclass.clone(), entry.meta))
    {
        Some((Super::Game(parent), _)) => parent,
        Some((Super::Framework(name), meta)) => {
            let (instance_class, metaclass) = bridge.framework_class(context.g, &name);
            if meta {
                metaclass
            } else {
                instance_class
            }
        }
        Some((Super::None, _)) => 0,
        None => {
            drop(bridge);
            context.word(class + 4)
        }
    }
}

/// Reads `instanceSize` from a framework class copy's `class_ro_t`.
pub(super) fn framework_instance_size(context: &Ctx, class: u32) -> u32 {
    if class == 0 {
        return 0;
    }
    context.word((context.word(class + CLASS_DATA_OFFSET) & CLASS_DATA_MASK) + CLASS_RO_INSTANCE_SIZE_OFFSET)
}

/// Implements `class_getInstanceVariable(class, name)` by caching a guest `ivar_t` record.
pub(super) fn instance_variable(context: &Ctx, words: Words) -> Result<u64, String> {
    let (mut class, name) = (words(0), context.cstr(words(1)));
    let found = {
        let bridge = context.lock();
        let mut matched = None;
        while let Some(entry) = bridge.classes.class(class) {
            if let Some(ivar) = entry.ivars.iter().find(|item| item.name == name) {
                matched = Some((class, ivar.clone()));
                break;
            }
            match entry.superclass {
                Super::Game(parent) => class = parent,
                _ => break,
            }
        }
        matched
    };
    let Some((owner, ivar)) = found else { return ok(0) };
    ok(ivar_entry(context, owner, &ivar))
}

/// Returns or caches a permanent 32-bit `ivar_t` record for `(owner, ivar)`.
pub(super) fn ivar_entry(context: &Ctx, owner: u32, ivar: &Ivar32) -> u32 {
    let mut cache_guard = IVARS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = cache_guard.get_or_insert_with(HashMap::new);
    let key = (context.game(), owner, ivar.name.clone());
    if let Some(&existing) = cache.get(&key) {
        return existing;
    }
    let (name_cstring, type_cstring) = (context.name(&ivar.name), context.name(&ivar.type_encoding));
    let entry = context.g.alloc_permanent(IVAR_ENTRY_BYTES);
    let fields = [
        ivar.offset_address,
        name_cstring,
        type_cstring,
        ivar.alignment,
        ivar.size,
    ];
    context.g.write(
        entry,
        &fields.iter().flat_map(|word| word.to_le_bytes()).collect::<Vec<_>>(),
    );
    cache.insert(key, entry);
    entry
}

/// Implements `class_copyPropertyList(class, *count)` using the game's property metadata.
///
/// Returns a `NULL`-terminated heap array that the caller frees (or `NULL` when empty);
/// framework classes report no properties because the host layer stores no property declarations.
pub(super) fn copy_property_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let (class, count_pointer) = (words(0), words(1));
    let properties = context
        .lock()
        .classes
        .class(class)
        .map(|entry| entry.properties.clone())
        .unwrap_or_default();
    if count_pointer != 0 {
        context.set_word(count_pointer, properties.len() as u32);
    }
    if properties.is_empty() {
        return ok(0);
    }
    let entries: Vec<u32> = properties
        .iter()
        .map(|property| property_entry(context, class, property))
        .chain([0])
        .collect();
    let list = context.g.alloc(4 * entries.len() as u32);
    context.g.write(
        list,
        &entries.iter().flat_map(|entry| entry.to_le_bytes()).collect::<Vec<_>>(),
    );
    ok(list)
}

/// Implements `class_getProperty(class, name)`, searching superclasses as well.
pub(super) fn class_property(context: &Ctx, words: Words) -> Result<u64, String> {
    let (mut class, name) = (words(0), context.cstr(words(1)));
    for _ in 0..MAX_SUPERCLASS_DEPTH {
        let (found, parent) = {
            let bridge = context.lock();
            let Some(entry) = bridge.classes.class(class) else {
                return ok(0);
            };
            (
                entry.properties.iter().find(|property| property.name == name).cloned(),
                entry.superclass.clone(),
            )
        };
        match (found, parent) {
            (Some(property), _) => return ok(property_entry(context, class, &property)),
            (None, Super::Game(next)) => class = next,
            _ => break,
        }
    }
    ok(0)
}

/// Implements `class_addMethod(class, sel, imp, types)` for game and framework classes.
pub(super) fn add_method(context: &Ctx, words: Words) -> Result<u64, String> {
    let (class, selector, implementation) = (words(0), words(1), words(2));
    let types = context.cstr(words(3));
    let mut bridge = context.lock();
    let name = bridge.selector_name(context.g, selector);
    if let Some((meta, partner)) = bridge.classes.class(class).map(|entry| (entry.meta, entry.partner)) {
        let added = bridge.classes.add_method(class, &name, implementation, &types);
        if added {
            let mirror_class = bridge.mirror_of(if meta { partner } else { class });
            if let Some(mirror_class) = mirror_class {
                let host = if meta {
                    runtime::lock().classes[&mirror_class].partner
                } else {
                    mirror_class
                };
                mirror::add_mirror_method(host, &name);
            }
        }
        return ok(u32::from(added));
    }
    let (framework_name, is_meta) = {
        let read_only = context.word(class + CLASS_DATA_OFFSET) & CLASS_DATA_MASK;
        (
            context.cstr(context.word(read_only + CLASS_RO_NAME_OFFSET)),
            context.word(read_only) & CLASS_RO_META_FLAG != 0,
        )
    };
    let added = bridge
        .classes
        .add_framework_method(&framework_name, is_meta, &name, implementation, &types);
    if added {
        mirror::add_mirror_method(Bridge::host_class_named(&framework_name, is_meta), &name);
    }
    ok(u32::from(added))
}

/// Implements `class_getInstanceMethod` / `class_getClassMethod` via a cached `method_t` copy.
pub(super) fn method(context: &Ctx, class: u32, selector: u32) -> Result<u64, String> {
    if class == 0 || selector == 0 {
        return ok(0);
    }
    let mut bridge = context.lock();
    let name = bridge.selector_name(context.g, selector);
    let found = if bridge.classes.class(class).is_some() {
        enum Resolved {
            Guest(u32, u32, String),
            Framework(String, bool, String),
        }
        let resolved = match bridge.classes.lookup_with_owner(class, &name) {
            (declaring, Lookup::Guest(entry)) => Some(Resolved::Guest(declaring, entry.imp, entry.types.clone())),
            (_, Lookup::Framework { class: owner, meta }) => {
                framework_row(&owner, &name).map(|row| Resolved::Framework(owner, meta, row.encoding.to_string()))
            }
            (_, Lookup::Missing) => None,
        };
        resolved.map(|item| match item {
            Resolved::Guest(declaring, imp, types) => (declaring, imp, types),
            Resolved::Framework(owner, meta, types) => {
                let (instance_class, meta_class) = bridge.framework_class(context.g, &owner);
                let owner_class = if meta { meta_class } else { instance_class };
                (owner_class, message_stub(context.g, Some(&types)), types)
            }
        })
    } else {
        // Framework class: look up its class-specific row first, matching normal dispatch.
        let (owner, _) = bridge.class_display(class);
        framework_row(&owner, &name).map(|row| {
            (
                class,
                message_stub(context.g, Some(row.encoding)),
                row.encoding.to_string(),
            )
        })
    };
    let Some((owner_class, implementation, types)) = found else {
        return ok(0);
    };
    let entry = cache_method_entry(context, &mut bridge, owner_class, &name, implementation, &types);
    ok(entry)
}

/// Allocates or updates a cached 32-bit `method_t` record for `(class, name)`.
pub(super) fn cache_method_entry(
    context: &Ctx,
    bridge: &mut Bridge,
    class: u32,
    name: &str,
    implementation: u32,
    types: &str,
) -> u32 {
    let mut cache_guard = METHODS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let cache = cache_guard.get_or_insert_with(HashMap::new);
    let key = (context.game(), class, name.to_string());
    let entry = *cache
        .entry(key)
        .or_insert_with(|| context.g.alloc_permanent(METHOD_ENTRY_BYTES));
    METHOD_OWNERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert((context.game(), entry), (class, name.to_string()));
    let types_cstring = bridge.guest_selector(context.g, types);
    let canonical = bridge.guest_selector(context.g, name);
    context.g.write(
        entry,
        &[canonical, types_cstring, implementation]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    entry
}

/// Updates the `imp` field of a cached `method_t` entry for `(class, name)` if one exists.
pub(super) fn update_cached_method_imp(context: &Ctx, class: u32, name: &str, implementation: u32) {
    let entry = METHODS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|cache| cache.get(&(context.game(), class, name.to_string())).copied());
    if let Some(entry) = entry {
        context.set_word(entry + METHOD_IMP_OFFSET, implementation);
    }
}

/// Returns the `(class, selector_name)` owning cached `method_t` handle `entry`, if tracked.
pub(super) fn method_owner(context: &Ctx, entry: u32) -> Option<(u32, String)> {
    METHOD_OWNERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|owners| owners.get(&(context.game(), entry)).cloned())
}

/// Implements `protocol_getMethodDescription(result, protocol, sel, required, instance)`.
pub(super) fn method_description(context: &Ctx, words: Words) -> Result<u64, String> {
    let (output, protocol, selector, required, instance) =
        (words(0), words(1), words(2), words(3) & 0xff != 0, words(4) & 0xff != 0);
    let name = context.lock().selector_name(context.g, selector);
    let found = find_in_protocol(context, protocol, &name, required, instance, 0);
    let (selector_out, types) = found
        .map(|type_address| (context.name(&name), type_address))
        .unwrap_or((0, 0));
    context
        .g
        .write(output, &[selector_out.to_le_bytes(), types.to_le_bytes()].concat());
    ok(output)
}

/// Allocates a host `NSString` for `text` and wraps it as a guest object handle.
pub(super) fn make_string(context: &Ctx, text: &str) -> Result<u64, String> {
    let host = string::make(text);
    ok(context.lock().guest_object(context.g, host)?)
}

/// Returns the guest `property_t` address for `property`, preserving the image's own address.
///
/// Metadata entries without an image address get a single permanent 8-byte record per declaration.
fn property_entry(context: &Ctx, class: u32, property: &Property32) -> u32 {
    static ENTRIES: Mutex<Option<HashMap<(usize, u32, String, String), u32>>> = Mutex::new(None);
    if property.address != 0 {
        return property.address;
    }
    let key = (
        context.game(),
        class,
        property.name.clone(),
        property.attributes.clone(),
    );
    if let Some(&entry) = ENTRIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .get(&key)
    {
        return entry;
    }
    let (name, attributes) = (context.name(&property.name), context.name(&property.attributes));
    let entry = context.g.alloc_permanent(PROPERTY_ENTRY_BYTES);
    context
        .g
        .write(entry, &[name.to_le_bytes(), attributes.to_le_bytes()].concat());
    *ENTRIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(key)
        .or_insert(entry)
}

/// Searches 32-bit `protocol_t` and its inherited protocol list for `name`.
fn find_in_protocol(
    context: &Ctx,
    protocol: u32,
    name: &str,
    required: bool,
    instance: bool,
    depth: u32,
) -> Option<u32> {
    if protocol == 0 || depth > MAX_PROTOCOL_DEPTH {
        return None;
    }
    // protocol_t layout: isa, name, protocols, instanceMethods, classMethods,
    // optionalInstanceMethods, optionalClassMethods.
    let field = match (required, instance) {
        (true, true) => 3,
        (true, false) => 4,
        (false, true) => 5,
        (false, false) => 6,
    };
    let list = context.word(protocol + 4 * field);
    if list != 0 {
        let (entry_size, count) = (context.word(list) & !3, context.word(list + 4));
        for i in 0..count {
            let address = list + 8 + i * entry_size;
            if context.cstr(context.word(address)) == name {
                return Some(context.word(address + 4));
            }
        }
    }
    let parents = context.word(protocol + 8);
    if parents != 0 {
        for i in 0..context.word(parents) {
            let parent = context.word(parents + 4 + 4 * i);
            if let Some(found) = find_in_protocol(context, parent, name, required, instance, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}
