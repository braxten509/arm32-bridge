//! `AUParameterNode`, `AUParameterGroup`, and `AUParameterTree` hierarchy and observer registry.
//!
//! Used by `super::{parameter_values, register}` to construct parameter trees, maintain key paths,
//! manage observer tokens, and instantiate parameter groups and templates.
//!
//! Uses `super::parameter_values`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{counted, handler_blocks, object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: observer types and storage, `register`, tree/keypath/observer helpers,
//! and `AUParameterNode` / `AUParameterGroup` / `AUParameterTree` Objective-C methods.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::parameter_values::{
    param_address, param_dependent_parameters, param_flags, param_max_value, param_min_value, param_unit,
    param_unit_name, param_value_strings,
};
use super::unit_parameters::{unit_name_for, UnitParameterInfo};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols;

const OBJECT_INSTANCE_SIZE: usize = 8;
/// Parameter trees nested deeper than this are a loop.
const MOST_DEPTH: usize = 16;
/// `kAudioUnitParameterFlag_IsReadable | kAudioUnitParameterFlag_IsWritable`.
const READ_WRITE_FLAGS: u32 = (1 << 30) | (1 << 31);

/// Description of one parameter of an `AVAudioEngine` node.
pub struct NodeParameter {
    pub address: u64,
    pub identifier: &'static str,
    pub name: &'static str,
    pub minimum: f32,
    pub maximum: f32,
    pub unit: u32,
    pub value: f32,
}

/// `kAudioUnitParameterFlag_CFNameRelease`, stripped on `AUParameter.flags`.
const CF_NAME_RELEASE_FLAG: u32 = 1 << 27;

#[repr(C)]
struct RecordedParameterEvent {
    host_time: u64,
    address: u64,
    value: f32,
    event_type: u32,
}

/// Builds a retained `AUParameterTree` with a `"global"` group for a standalone system Audio Unit.
pub(crate) fn build_global_tree(entries: &[UnitParameterInfo]) -> Id {
    let mut made = Vec::with_capacity(entries.len());
    for entry in entries {
        let parameter = runtime::alloc_instance(runtime::class_named("AUParameter"));
        let id_text = entry.id.to_string();
        property_set_object(parameter, "identifier", string::make(&id_text));
        property_set_object(parameter, "displayName", string::make(entry.name));
        property_set(parameter, "address", u64::from(entry.id));
        property_set(parameter, "minValue", u64::from(entry.min.to_bits()));
        property_set(parameter, "maxValue", u64::from(entry.max.to_bits()));
        property_set(parameter, "value", u64::from(entry.default.to_bits()));
        property_set(parameter, "unit", u64::from(entry.unit));
        property_set_object(parameter, "unitName", string::make(unit_name_for(entry.unit)));
        property_set(parameter, "flags", u64::from(entry.flags & !CF_NAME_RELEASE_FLAG));
        made.push(parameter);
    }
    let group = runtime::alloc_instance(runtime::class_named("AUParameterGroup"));
    property_set_object(group, "identifier", string::make("global"));
    property_set_object(group, "displayName", string::make("Global"));
    let group_children = collections::array_from(&made);
    for parameter in made {
        counted::release(parameter);
    }
    property_set_object(group, "children", group_children);
    counted::release(group_children);

    let tree = runtime::alloc_instance(runtime::class_named("AUParameterTree"));
    let top_children = collections::array_from(&[group]);
    counted::release(group);
    property_set_object(tree, "children", top_children);
    counted::release(top_children);
    for child in collections::array_items(property_get(tree, "children").unwrap_or(0) as Id) {
        property_set(child, "parentNode", tree as u64);
        assign_key_paths(child, "");
    }
    tree
}

/// Builds a retained `AUParameterTree` for an `AVAudioEngine` node.
pub fn build_node_tree(node: Id, entries: &[NodeParameter]) -> Id {
    let mut made = Vec::with_capacity(entries.len());
    for entry in entries {
        let parameter = runtime::alloc_instance(runtime::class_named("AUParameter"));
        let identifier = string::make(entry.identifier);
        let name = string::make(entry.name);
        property_set_object(parameter, "identifier", identifier);
        property_set_object(parameter, "keyPath", identifier);
        property_set_object(parameter, "displayName", name);
        property_set(parameter, "address", entry.address);
        property_set(parameter, "minValue", u64::from(entry.minimum.to_bits()));
        property_set(parameter, "maxValue", u64::from(entry.maximum.to_bits()));
        property_set(parameter, "value", u64::from(entry.value.to_bits()));
        property_set(parameter, "unit", u64::from(entry.unit));
        property_set(parameter, "flags", u64::from(READ_WRITE_FLAGS));
        property_set(parameter, "node", node as u64);
        made.push(parameter);
    }
    let tree = runtime::alloc_instance(runtime::class_named("AUParameterTree"));
    let stored = collections::array_from(&made);
    for parameter in made {
        property_set(parameter, "parentNode", tree as u64);
        counted::release(parameter);
    }
    property_set_object(tree, "children", stored);
    counted::release(stored);
    tree
}

#[derive(Clone, Copy)]
enum ObserverKind {
    Value,
    Recording,
    Automation,
}

struct ObserverEntry {
    token: usize,
    kind: ObserverKind,
    block: usize,
}

static NEXT_OBSERVER_TOKEN: AtomicUsize = AtomicUsize::new(1);
static OBSERVERS: Mutex<Option<HashMap<Id, Vec<ObserverEntry>>>> = Mutex::new(None);

fn observers() -> MutexGuard<'static, Option<HashMap<Id, Vec<ObserverEntry>>>> {
    OBSERVERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers `AUParameterNode`, `AUParameterGroup`, and `AUParameterTree`.
pub(super) fn register() {
    let node = define_class("AUParameterNode", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        node,
        &[
            ("identifier", node_identifier as usize),
            ("keyPath", node_key_path as usize),
            ("displayName", node_display_name as usize),
            ("displayNameWithLength:", node_display_name_with_length as usize),
            ("tokenByAddingParameterObserver:", node_add_value_observer as usize),
            (
                "tokenByAddingParameterRecordingObserver:",
                node_add_recording_observer as usize,
            ),
            (
                "tokenByAddingParameterAutomationObserver:",
                node_add_automation_observer as usize,
            ),
            ("removeParameterObserver:", node_remove_observer as usize),
            ("implementorValueObserver", node_implementor_value_observer as usize),
            (
                "setImplementorValueObserver:",
                node_set_implementor_value_observer as usize,
            ),
            ("implementorValueProvider", node_implementor_value_provider as usize),
            (
                "setImplementorValueProvider:",
                node_set_implementor_value_provider as usize,
            ),
            (
                "implementorStringFromValueCallback",
                node_implementor_string_from_value as usize,
            ),
            (
                "setImplementorStringFromValueCallback:",
                node_set_implementor_string_from_value as usize,
            ),
            (
                "implementorValueFromStringCallback",
                node_implementor_value_from_string as usize,
            ),
            (
                "setImplementorValueFromStringCallback:",
                node_set_implementor_value_from_string as usize,
            ),
            (
                "implementorDisplayNameWithLengthCallback",
                node_implementor_display_name as usize,
            ),
            (
                "setImplementorDisplayNameWithLengthCallback:",
                node_set_implementor_display_name as usize,
            ),
        ],
    );

    let group = define_class("AUParameterGroup", "AUParameterNode", OBJECT_INSTANCE_SIZE);
    methods(
        group,
        &[
            ("children", group_children as usize),
            ("allParameters", group_all_parameters as usize),
            ("valueForUndefinedKey:", group_value_for_undefined_key as usize),
        ],
    );

    let tree = define_class("AUParameterTree", "AUParameterGroup", OBJECT_INSTANCE_SIZE);
    class_methods(
        tree,
        &[
            (
                "createParameterWithIdentifier:name:address:min:max:unit:unitName:flags:valueStrings:dependentParameters:",
                tree_create_parameter as usize,
            ),
            (
                "createGroupWithIdentifier:name:children:",
                tree_create_group as usize,
            ),
            ("createGroupTemplate:", tree_create_group_template as usize),
            (
                "createGroupFromTemplate:identifier:name:addressOffset:",
                tree_create_group_from_template as usize,
            ),
            ("createTreeWithChildren:", tree_create_tree as usize),
        ],
    );
    methods(
        tree,
        &[
            ("children", tree_children as usize),
            ("allParameters", tree_all_parameters as usize),
            ("parameterWithAddress:", tree_parameter_with_address as usize),
            (
                "parameterWithID:scope:element:",
                tree_parameter_with_id_scope_element as usize,
            ),
        ],
    );
    type_ids::bind_counted_class(tree);
}

fn assign_key_paths(node: Id, prefix: &str) {
    let identifier = string::get(node_identifier(node, 0));
    let key_path = if prefix.is_empty() {
        identifier
    } else if identifier.is_empty() {
        prefix.to_string()
    } else {
        format!("{prefix}.{identifier}")
    };
    property_set_object(node, "keyPath", string::make(&key_path));
    if runtime::responds(node, "children") {
        let children = collections::array_items(property_get(node, "children").unwrap_or(0) as Id);
        for child in children {
            property_set(child, "parentNode", node as u64);
            assign_key_paths(child, &key_path);
        }
    }
}

fn collect_group_parameters(node: Id, output: &mut Vec<Id>) {
    let parameter_class = runtime::class_named("AUParameter");
    if runtime::send(node, "isKindOfClass:", &[parameter_class]) != 0 {
        output.push(node);
        return;
    }
    let children = collections::array_items(property_get(node, "children").unwrap_or(0) as Id);
    for child in children {
        collect_group_parameters(child, output);
    }
}

/// The callback set on a parameter, or on the nearest group or tree that holds it.
///
/// The answer is a new reference to call and then release, or 0.
pub(super) fn inherited_block(node: Id, key: &'static str) -> usize {
    let mut current = node;
    for _ in 0..MOST_DEPTH {
        if current == 0 {
            break;
        }
        let block = handler_blocks::copy_for_call(current, key);
        if block != 0 {
            return block;
        }
        current = property_get(current, "parentNode").unwrap_or(0) as Id;
    }
    0
}

pub(super) fn notify_parameter_observers(
    parameter: Id,
    address: u64,
    value: f32,
    originator: usize,
    host_time: u64,
    event_type: u32,
) {
    let mut deliveries: Vec<(ObserverKind, usize)> = Vec::new();
    let mut current = parameter;
    let mut depth = 0usize;
    while current != 0 && depth < MOST_DEPTH {
        let guard = observers();
        if let Some(list) = guard.as_ref().and_then(|table| table.get(&current)) {
            for entry in list {
                if entry.token != originator {
                    let copied = block_copy(entry.block as *mut BlockHeader) as usize;
                    if copied != 0 {
                        deliveries.push((entry.kind, copied));
                    }
                }
            }
        }
        drop(guard);
        current = property_get(current, "parentNode").unwrap_or(0) as Id;
        depth += 1;
    }
    if deliveries.is_empty() {
        return;
    }
    let queue = symbols::lookup("_dispatch_main_q").map_or(0, |(addr, _)| addr);
    done_blocks::run(queue, move || {
        let event = RecordedParameterEvent {
            host_time,
            address,
            value,
            event_type,
        };
        for (kind, copied_block) in deliveries {
            let invoke = unsafe { (*(copied_block as *const BlockHeader)).invoke };
            match kind {
                ObserverKind::Value => {
                    let call: extern "C" fn(usize, u64, f32) = unsafe { std::mem::transmute(invoke) };
                    call(copied_block, address, value);
                }
                ObserverKind::Recording | ObserverKind::Automation => {
                    let call: extern "C" fn(usize, isize, *const RecordedParameterEvent) =
                        unsafe { std::mem::transmute(invoke) };
                    call(copied_block, 1, &event);
                }
            }
            block_release(copied_block as *mut BlockHeader);
        }
    });
}

extern "C" fn node_identifier(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "identifier").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn node_key_path(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "keyPath").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        node_identifier(this, 0)
    }
}

extern "C" fn node_display_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "displayName").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        node_identifier(this, 0)
    }
}

extern "C" fn node_display_name_with_length(this: Id, _: Sel, maximum_length: isize) -> Id {
    let block = inherited_block(this, "implementorDisplayNameWithLengthCallback");
    if block != 0 {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id, isize) -> Id = unsafe { std::mem::transmute(invoke) };
        let custom = call(block, this, maximum_length);
        handler_blocks::release(block);
        if custom != 0 {
            return custom;
        }
    }
    node_display_name(this, 0)
}

fn add_observer(this: Id, kind: ObserverKind, block: usize) -> usize {
    if block == 0 {
        return 0;
    }
    let token = NEXT_OBSERVER_TOKEN.fetch_add(1, Ordering::Relaxed);
    let copied = block_copy(block as *mut BlockHeader) as usize;
    observers()
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .push(ObserverEntry {
            token,
            kind,
            block: copied,
        });
    token
}

extern "C" fn node_add_value_observer(this: Id, _: Sel, block: usize) -> usize {
    add_observer(this, ObserverKind::Value, block)
}

extern "C" fn node_add_recording_observer(this: Id, _: Sel, block: usize) -> usize {
    add_observer(this, ObserverKind::Recording, block)
}

extern "C" fn node_add_automation_observer(this: Id, _: Sel, block: usize) -> usize {
    add_observer(this, ObserverKind::Automation, block)
}

extern "C" fn node_remove_observer(this: Id, _: Sel, token: usize) {
    let mut freed = Vec::new();
    if let Some(list) = observers().as_mut().and_then(|table| table.get_mut(&this)) {
        list.retain(|entry| {
            if entry.token == token {
                freed.push(entry.block);
                false
            } else {
                true
            }
        });
    }
    for block in freed {
        block_release(block as *mut BlockHeader);
    }
}

extern "C" fn node_implementor_value_observer(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "implementorValueObserver")
}

extern "C" fn node_set_implementor_value_observer(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "implementorValueObserver", block);
}

extern "C" fn node_implementor_value_provider(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "implementorValueProvider")
}

extern "C" fn node_set_implementor_value_provider(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "implementorValueProvider", block);
}

extern "C" fn node_implementor_string_from_value(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "implementorStringFromValueCallback")
}

extern "C" fn node_set_implementor_string_from_value(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "implementorStringFromValueCallback", block);
}

extern "C" fn node_implementor_value_from_string(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "implementorValueFromStringCallback")
}

extern "C" fn node_set_implementor_value_from_string(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "implementorValueFromStringCallback", block);
}

extern "C" fn node_implementor_display_name(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, "implementorDisplayNameWithLengthCallback")
}

extern "C" fn node_set_implementor_display_name(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, "implementorDisplayNameWithLengthCallback", block);
}

extern "C" fn group_children(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "children").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn group_all_parameters(this: Id, _: Sel) -> Id {
    let mut found = Vec::new();
    collect_group_parameters(this, &mut found);
    collections::array_autoreleased(&found)
}

extern "C" fn group_value_for_undefined_key(this: Id, _: Sel, key: Id) -> Id {
    let wanted = string::get(key);
    let children = collections::array_items(property_get(this, "children").unwrap_or(0) as Id);
    children
        .into_iter()
        .find(|&child| string::get(node_identifier(child, 0)) == wanted)
        .unwrap_or(0)
}

fn check_unique_child_identifiers(children: &[Id]) {
    let mut seen = std::collections::HashSet::new();
    for &child in children {
        let identifier = string::get(node_identifier(child, 0));
        if !identifier.is_empty() && !seen.insert(identifier.clone()) {
            collections::raise_named(
                "AUInvalidNodeInfoException",
                format!("Multiple nodes with identifier '{identifier}'"),
            );
        }
    }
}

extern "C" fn tree_children(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "children").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn tree_all_parameters(this: Id, _: Sel) -> Id {
    group_all_parameters(this, 0)
}

extern "C" fn tree_parameter_with_address(this: Id, _: Sel, target_address: u64) -> Id {
    let list = tree_all_parameters(this, 0);
    collections::array_items(list)
        .into_iter()
        .find(|&item| param_address(item, 0) == target_address)
        .unwrap_or(0)
}

extern "C" fn tree_parameter_with_id_scope_element(
    this: Id,
    _: Sel,
    parameter_id: u32,
    _scope: u32,
    _element: u32,
) -> Id {
    tree_parameter_with_address(this, 0, u64::from(parameter_id))
}

#[allow(clippy::too_many_arguments)]
extern "C" fn tree_create_parameter(
    _: Class,
    _: Sel,
    identifier: Id,
    name: Id,
    address: u64,
    minimum: f32,
    maximum: f32,
    unit: u32,
    unit_name: Id,
    flags: u32,
    value_strings: Id,
    dependent_parameters: Id,
) -> Id {
    let parameter = runtime::alloc_instance(runtime::class_named("AUParameter"));
    property_set_object(parameter, "identifier", identifier);
    property_set_object(parameter, "keyPath", identifier);
    property_set_object(parameter, "displayName", name);
    property_set(parameter, "address", address);
    property_set(parameter, "minValue", u64::from(minimum.to_bits()));
    property_set(parameter, "maxValue", u64::from(maximum.to_bits()));
    property_set(parameter, "value", u64::from(minimum.to_bits()));
    property_set(parameter, "unit", u64::from(unit));
    let resolved_unit_name = if unit_name != 0 {
        unit_name
    } else {
        string::make(unit_name_for(unit))
    };
    property_set_object(parameter, "unitName", resolved_unit_name);
    property_set(parameter, "flags", u64::from(flags));
    if value_strings != 0 {
        let copied = collections::array_from(&collections::array_items(value_strings));
        property_set_object(parameter, "valueStrings", copied);
        counted::release(copied);
    }
    if dependent_parameters != 0 {
        let copied = collections::array_from(&collections::array_items(dependent_parameters));
        property_set_object(parameter, "dependentParameters", copied);
        counted::release(copied);
    }
    counted::autorelease(parameter)
}

extern "C" fn tree_create_group(_: Class, _: Sel, identifier: Id, name: Id, children: Id) -> Id {
    let items = collections::array_items(children);
    check_unique_child_identifiers(&items);
    let group = runtime::alloc_instance(runtime::class_named("AUParameterGroup"));
    property_set_object(group, "identifier", identifier);
    property_set_object(group, "displayName", name);
    let stored = collections::array_from(&items);
    property_set_object(group, "children", stored);
    counted::release(stored);
    assign_key_paths(group, "");
    counted::autorelease(group)
}

extern "C" fn tree_create_group_template(_: Class, selector: Sel, children: Id) -> Id {
    tree_create_group(0, selector, string::make(""), string::make(""), children)
}

fn clone_node_with_offset(source: Id, address_offset: u64) -> Id {
    let parameter_class = runtime::class_named("AUParameter");
    if runtime::send(source, "isKindOfClass:", &[parameter_class]) != 0 {
        return tree_create_parameter(
            0,
            0,
            node_identifier(source, 0),
            node_display_name(source, 0),
            param_address(source, 0).wrapping_add(address_offset),
            param_min_value(source, 0),
            param_max_value(source, 0),
            param_unit(source, 0),
            param_unit_name(source, 0),
            param_flags(source, 0),
            param_value_strings(source, 0),
            param_dependent_parameters(source, 0),
        );
    }
    let children: Vec<Id> = collections::array_items(group_children(source, 0))
        .into_iter()
        .map(|child| clone_node_with_offset(child, address_offset))
        .collect();
    let list = collections::array_from(&children);
    let group = tree_create_group(0, 0, node_identifier(source, 0), node_display_name(source, 0), list);
    counted::release(list);
    group
}

extern "C" fn tree_create_group_from_template(
    _: Class,
    _: Sel,
    template_group: Id,
    identifier: Id,
    name: Id,
    address_offset: u64,
) -> Id {
    let cloned_children: Vec<Id> = collections::array_items(group_children(template_group, 0))
        .into_iter()
        .map(|child| clone_node_with_offset(child, address_offset))
        .collect();
    let list = collections::array_from(&cloned_children);
    let group = tree_create_group(0, 0, identifier, name, list);
    counted::release(list);
    group
}

extern "C" fn tree_create_tree(_: Class, _: Sel, children: Id) -> Id {
    let items = collections::array_items(children);
    check_unique_child_identifiers(&items);
    let tree = runtime::alloc_instance(runtime::class_named("AUParameterTree"));
    let stored = collections::array_from(&items);
    property_set_object(tree, "children", stored);
    counted::release(stored);
    for child in items {
        property_set(child, "parentNode", tree as u64);
        assign_key_paths(child, "");
    }
    counted::autorelease(tree)
}
