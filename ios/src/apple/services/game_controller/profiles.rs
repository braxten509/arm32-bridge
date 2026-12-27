//! `GCPhysicalInputProfile` base class, element maps, alias lookup, and profile change callbacks.
//!
//! Used by `super::{register, elements, direction_pads, gamepads, devices}` and host input entry
//! points to expose `elements`, `buttons`, `axes`, `dpads`, keyed subscripting,
//! `lastEventTimestamp`, state copying, and the profile's change handlers.
//!
//! Uses `super::{direction_pads, elements, INSTANCE_SIZE}`,
//! `crate::apple::core_data::{collections, run_loop, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{handler_blocks, object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: profile storage keys, `ElementKind`, `View`, and `ProfileMaps`,
//! `register`, internal profile map and state-copy helpers, and Objective-C
//! `GCPhysicalInputProfile` methods.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::{direction_pads, elements, INSTANCE_SIZE};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::extras;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const KEY_DEVICE: &str = "gcProfileDevice";
const KEY_TIMESTAMP: &str = "gcProfileTimestamp";
const HANDLER_PROFILE_VALUE: &str = "gcProfileValueChangedHandler";
const HANDLER_VALUE_DID_CHANGE: &str = "gcProfileValueDidChangeHandler";

#[derive(Clone, Copy)]
pub(super) enum ElementKind {
    Button,
    DirectionPad,
}

/// Which collection object of a profile a getter asks for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum View {
    Elements,
    Buttons,
    Axes,
    DirectionPads,
    AllElements,
    AllButtons,
    AllAxes,
    AllDirectionPads,
}

#[derive(Default)]
struct ProfileMaps {
    elements: Vec<(String, Id)>,
    buttons: Vec<(String, Id)>,
    axes: Vec<(String, Id)>,
    direction_pads: Vec<(String, Id)>,
    aliases: HashMap<String, Id>,
    /// Collections already made, so a game reading one every frame gets the same object.
    views: HashMap<View, Id>,
}

type Table = Option<HashMap<Id, ProfileMaps>>;

static PROFILE_MAPS: Mutex<Table> = Mutex::new(None);

/// Registers `GCPhysicalInputProfile`.
pub(super) fn register() {
    let profile = define_class("GCPhysicalInputProfile", "NSObject", INSTANCE_SIZE);
    methods(
        profile,
        &[
            ("device", profile_device_method as usize),
            ("lastEventTimestamp", profile_last_timestamp as usize),
            ("elements", profile_elements as usize),
            ("buttons", profile_buttons as usize),
            ("axes", profile_axes as usize),
            ("dpads", profile_dpads as usize),
            ("touchpads", profile_touchpads as usize),
            ("allElements", profile_all_elements as usize),
            ("allButtons", profile_all_buttons as usize),
            ("allAxes", profile_all_axes as usize),
            ("allDpads", profile_all_dpads as usize),
            ("allTouchpads", profile_all_touchpads as usize),
            ("objectForKeyedSubscript:", profile_subscript as usize),
            ("capture", profile_capture as usize),
            ("setStateFromPhysicalInput:", profile_set_state as usize),
            ("hasRemappedElements", profile_has_remapped as usize),
            ("mappedElementAliasForPhysicalInputName:", profile_mapped_alias as usize),
            (
                "mappedPhysicalInputNamesForElementAlias:",
                profile_mapped_names as usize,
            ),
            ("valueDidChangeHandler", profile_did_change_handler as usize),
            ("setValueDidChangeHandler:", profile_set_did_change_handler as usize),
        ],
    );
}

/// Sets the owning device on a `GCPhysicalInputProfile` subclass (controller, keyboard, or mouse).
pub(super) fn set_profile_device(profile: Id, device: Id) {
    property_set(profile, KEY_DEVICE, device as u64);
}

/// Returns the owning `GCDevice` for `profile`.
pub(super) fn profile_device(profile: Id) -> Id {
    property_get(profile, KEY_DEVICE).unwrap_or(0) as Id
}

/// Records `element` inside `profile`'s typed maps and alias lookup table.
pub(super) fn register_profile_element(
    profile: Id,
    primary_key: &str,
    aliases: &[&str],
    element: Id,
    kind: ElementKind,
) {
    // Message sends happen before the table is locked.
    let children = match kind {
        ElementKind::Button => Vec::new(),
        ElementKind::DirectionPad => [
            ("X Axis", "xAxis"),
            ("Y Axis", "yAxis"),
            ("Up", "up"),
            ("Down", "down"),
            ("Left", "left"),
            ("Right", "right"),
        ]
        .into_iter()
        .map(|(suffix, getter)| (format!("{primary_key} {suffix}"), runtime::send(element, getter, &[])))
        .collect(),
    };
    let mut table = table();
    let maps = table.get_or_insert_with(HashMap::new).entry(profile).or_default();
    maps.views.clear();
    maps.elements.push((primary_key.to_string(), element));
    maps.aliases.insert(primary_key.to_string(), element);
    for alias in aliases {
        maps.aliases.insert((*alias).to_string(), element);
    }
    match kind {
        ElementKind::Button => maps.buttons.push((primary_key.to_string(), element)),
        ElementKind::DirectionPad => maps.direction_pads.push((primary_key.to_string(), element)),
    }
    for (index, (child_key, child)) in children.into_iter().enumerate() {
        // The first two children are the axes; the other four are the directional buttons.
        if index < 2 {
            maps.axes.push((child_key.clone(), child));
        } else {
            maps.buttons.push((child_key.clone(), child));
        }
        maps.elements.push((child_key.clone(), child));
        maps.aliases.insert(child_key, child);
    }
}

/// Looks up an input element on `profile` by Apple constant name or alias.
pub(super) fn lookup_element(profile: Id, name: &str) -> Id {
    if profile == 0 {
        return 0;
    }
    table()
        .as_ref()
        .and_then(|table| table.get(&profile))
        .and_then(|maps| maps.aliases.get(name).copied())
        .unwrap_or(0)
}

/// Returns `(buttons, axes, dpads)` entries registered on `profile`.
pub(super) fn profile_element_entries(profile: Id) -> (Vec<(String, Id)>, Vec<(String, Id)>, Vec<(String, Id)>) {
    table()
        .as_ref()
        .and_then(|table| table.get(&profile))
        .map(|maps| (maps.buttons.clone(), maps.axes.clone(), maps.direction_pads.clone()))
        .unwrap_or_default()
}

/// Updates `lastEventTimestamp` on `profile` to the current monotonic media time.
pub(super) fn touch_timestamp(profile: Id) {
    if profile != 0 {
        property_set(profile, KEY_TIMESTAMP, run_loop::media_time().to_bits());
    }
}

/// Invokes the profile's change handlers with `(profile, element)` outside any lock.
pub(super) fn notify_profile_element_changed(profile: Id, element: Id) {
    if profile == 0 || element == 0 {
        return;
    }
    for key in [HANDLER_PROFILE_VALUE, HANDLER_VALUE_DID_CHANGE] {
        let block = handler_blocks::copy_for_call(profile, key);
        if block == 0 {
            continue;
        }
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, profile, element);
        handler_blocks::release(block);
    }
}

/// Copies every element value of `source` onto the element of the same name in `destination`.
///
/// With `notify` the destination's handlers run, as for `setStateFrom...`; without it the copy
/// is silent, as for a snapshot.
pub(super) fn transfer_state(source: Id, destination: Id, notify: bool) {
    let (buttons, axes, pads) = table()
        .as_ref()
        .and_then(|table| table.get(&source))
        .map(|maps| (maps.buttons.clone(), maps.axes.clone(), maps.direction_pads.clone()))
        .unwrap_or_default();
    // A direction pad's own axes and buttons are set through the pad, so its handler runs once.
    let owned_by_pad = |element: Id| {
        let parent = elements::element_parent(element);
        notify && pads.iter().any(|&(_, pad)| pad == parent)
    };
    for (name, element) in &buttons {
        let target = lookup_element(destination, name);
        if target == 0 || owned_by_pad(*element) {
            continue;
        }
        if notify {
            let (value, pressed, touched) = elements::read_button_state(*element);
            elements::apply_button_input(target, value, pressed, touched, 0);
        } else {
            elements::copy_button_state(*element, target);
        }
    }
    for (name, element) in &axes {
        let target = lookup_element(destination, name);
        if target != 0 && !owned_by_pad(*element) {
            elements::set_axis_raw(target, elements::read_axis_value(*element));
        }
    }
    if notify {
        for (name, pad) in &pads {
            let target = lookup_element(destination, name);
            if target != 0 {
                let (x, y) = direction_pads::dpad_xy_values(*pad);
                direction_pads::apply_dpad_input(target, x, y, 0);
            }
        }
    }
}

/// Shared `device` / `controller` Objective-C getter for profile subclasses.
pub(super) extern "C" fn profile_device_method(this: Id, _: Sel) -> Id {
    profile_device(this)
}

/// Shared `valueChangedHandler` getter for gamepad profile subclasses.
pub(super) extern "C" fn profile_value_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_PROFILE_VALUE)
}

/// Shared `setValueChangedHandler:` setter for gamepad profile subclasses.
pub(super) extern "C" fn profile_set_value_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_PROFILE_VALUE, block);
}

/// Shared `capture` / `saveSnapshot` method returning a frozen copy of this profile.
pub(super) extern "C" fn profile_capture(this: Id, _: Sel) -> Id {
    let class = runtime::lock().class_of(this);
    let made = runtime::send(class, "alloc", &[]);
    // Known before `init`, which gives each kind of controller its own buttons.
    set_profile_device(made, profile_device(this));
    let snapshot = runtime::send(made, "init", &[]);
    set_profile_device(snapshot, profile_device(this));
    transfer_state(this, snapshot, false);
    snapshot
}

/// Shared `setStateFrom...:` method: takes over another profile's values, running handlers.
pub(super) extern "C" fn profile_set_state(this: Id, _: Sel, other: Id) {
    if other == 0 || other == this {
        return;
    }
    transfer_state(other, this, true);
    touch_timestamp(this);
}

fn table() -> MutexGuard<'static, Table> {
    PROFILE_MAPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Returns `profile`'s cached dictionary or set for `view`, making it on first use.
fn view(profile: Id, view: View) -> Id {
    let entries: Vec<(String, Id)> = {
        let table = table();
        let maps = table.as_ref().and_then(|table| table.get(&profile));
        if let Some(&made) = maps.and_then(|maps| maps.views.get(&view)) {
            return made;
        }
        maps.map(|maps| {
            match view {
                View::Elements | View::AllElements => &maps.elements,
                View::Buttons | View::AllButtons => &maps.buttons,
                View::Axes | View::AllAxes => &maps.axes,
                View::DirectionPads | View::AllDirectionPads => &maps.direction_pads,
            }
            .clone()
        })
        .unwrap_or_default()
    };
    let made = match view {
        View::Elements | View::Buttons | View::Axes | View::DirectionPads => {
            let pairs: Vec<(Id, Id)> = entries
                .iter()
                .map(|(name, element)| (string::hand_out(name), *element))
                .collect();
            collections::dictionary_from(&pairs)
        }
        View::AllElements | View::AllButtons | View::AllAxes | View::AllDirectionPads => {
            let list: Vec<Id> = entries.iter().map(|(_, element)| *element).collect();
            extras::set_from(&list)
        }
    };
    match table().as_mut().and_then(|table| table.get_mut(&profile)) {
        Some(maps) => *maps.views.entry(view).or_insert(made),
        None => made,
    }
}

extern "C" fn profile_last_timestamp(this: Id, _: Sel) -> f64 {
    property_get(this, KEY_TIMESTAMP).map_or(0.0, f64::from_bits)
}

extern "C" fn profile_elements(this: Id, _: Sel) -> Id {
    view(this, View::Elements)
}

extern "C" fn profile_buttons(this: Id, _: Sel) -> Id {
    view(this, View::Buttons)
}

extern "C" fn profile_axes(this: Id, _: Sel) -> Id {
    view(this, View::Axes)
}

extern "C" fn profile_dpads(this: Id, _: Sel) -> Id {
    view(this, View::DirectionPads)
}

/// No profile made here has `GCControllerTouchpad` elements, so this is always empty.
extern "C" fn profile_touchpads(_this: Id, _: Sel) -> Id {
    collections::dictionary_from(&[])
}

extern "C" fn profile_all_elements(this: Id, _: Sel) -> Id {
    view(this, View::AllElements)
}

extern "C" fn profile_all_buttons(this: Id, _: Sel) -> Id {
    view(this, View::AllButtons)
}

extern "C" fn profile_all_axes(this: Id, _: Sel) -> Id {
    view(this, View::AllAxes)
}

extern "C" fn profile_all_dpads(this: Id, _: Sel) -> Id {
    view(this, View::AllDirectionPads)
}

extern "C" fn profile_all_touchpads(_this: Id, _: Sel) -> Id {
    extras::set_autoreleased(&[])
}

extern "C" fn profile_subscript(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    lookup_element(this, &string::get(key))
}

extern "C" fn profile_has_remapped(_this: Id, _: Sel) -> bool {
    false
}

/// Nothing is remapped, so an input the profile has keeps its own name.
extern "C" fn profile_mapped_alias(this: Id, _: Sel, name: Id) -> Id {
    if name != 0 && lookup_element(this, &string::get(name)) != 0 {
        name
    } else {
        0
    }
}

extern "C" fn profile_mapped_names(this: Id, _: Sel, alias: Id) -> Id {
    if alias != 0 && lookup_element(this, &string::get(alias)) != 0 {
        extras::set_autoreleased(&[alias])
    } else {
        extras::set_autoreleased(&[])
    }
}

extern "C" fn profile_did_change_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_VALUE_DID_CHANGE)
}

extern "C" fn profile_set_did_change_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_VALUE_DID_CHANGE, block);
}
