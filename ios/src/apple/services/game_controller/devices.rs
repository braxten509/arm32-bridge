//! `GCController`, `GCDeviceBattery`, `GCDeviceHaptics`, and what every `GCDevice` shares.
//!
//! Used by `super::{register, keyboard_mouse, update_button, update_axis, update_dpad}` and host
//! controller integration (`connect_controller`, `disconnect_controller`).
//!
//! Uses `super::{gamepads, profiles, dispatch_on_queue, main_queue_handle}`, `crate::apple::core_data::{collections, foundation, run_loop, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: storage keys and state globals, `register`, public connection entry
//! points, internal device constructors, and Objective-C methods for controllers and devices.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use super::{
    dispatch_on_queue, gamepads, live_input, main_queue_handle, profiles, BATTERY_STATE_FULL, CATEGORY_MFI,
    CATEGORY_TOUCH, CONTROLLER_DID_BECOME_CURRENT, CONTROLLER_DID_CONNECT, CONTROLLER_DID_DISCONNECT,
    CONTROLLER_DID_STOP_CURRENT, FULL_BATTERY_LEVEL, INSTANCE_SIZE, UNSET_PLAYER_INDEX,
};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::services::{extras, haptics};
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods, register_empty_protocol};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_new, property_set_object,
};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

pub(super) const KEY_VENDOR_NAME: &str = "gcVendorName";
pub(super) const KEY_PRODUCT_CATEGORY: &str = "gcProductCategory";
const KEY_ATTACHED: &str = "gcAttachedToDevice";
const KEY_SNAPSHOT: &str = "gcIsSnapshot";
const KEY_HANDLER_QUEUE: &str = "gcHandlerQueue";
const KEY_EXTENDED_GAMEPAD: &str = "gcExtendedGamepad";
const KEY_LEGACY_GAMEPAD: &str = "gcLegacyGamepad";
const KEY_MICRO_GAMEPAD: &str = "gcMicroGamepad";
const KEY_BATTERY: &str = "gcBattery";
const KEY_HAPTICS: &str = "gcHaptics";
/// On a `GCDeviceHaptics`: the number of the controller it makes felt.
const KEY_FELT_DEVICE: &str = "gcFeltDevice";

const HANDLER_PAUSED: &str = "gcControllerPausedHandler";

const SUPPORTED_LOCALITIES: &[&str] = &["Default", "All", "Handles", "Left Handle", "Right Handle"];

#[derive(Default)]
struct ControllerRegistry {
    connected: Vec<Id>,
    current: Id,
    /// The `+controllers` array for `connected`, or `0` until asked for after a change.
    listed: Id,
}

static CONTROLLERS: Mutex<Option<ControllerRegistry>> = Mutex::new(None);
static MONITOR_BACKGROUND: AtomicBool = AtomicBool::new(false);
static DISCOVERING_WIRELESS: AtomicBool = AtomicBool::new(false);

/// Registers `GCDeviceBattery`, `GCDeviceHaptics`, and `GCController`.
///
/// Returns the `GCDevice` protocol, which the other device classes adopt too.
pub(super) fn register() -> usize {
    let device_protocol = register_empty_protocol("GCDevice");

    let battery = define_class("GCDeviceBattery", "NSObject", INSTANCE_SIZE);
    methods(
        battery,
        &[
            ("batteryLevel", battery_level as usize),
            ("batteryState", battery_state as usize),
        ],
    );

    let haptics = define_class("GCDeviceHaptics", "NSObject", INSTANCE_SIZE);
    methods(
        haptics,
        &[
            ("supportedLocalities", haptics_supported_localities as usize),
            ("createEngineWithLocality:", haptics_create_engine as usize),
        ],
    );

    let controller = define_class("GCController", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(controller, &[device_protocol]);
    class_methods(
        controller,
        &[
            ("controllers", controller_list as usize),
            ("current", controller_current as usize),
            ("supportsHIDDevice:", controller_supports_hid as usize),
            ("shouldMonitorBackgroundEvents", controller_monitor_background as usize),
            (
                "setShouldMonitorBackgroundEvents:",
                controller_set_monitor_background as usize,
            ),
            (
                "startWirelessControllerDiscoveryWithCompletionHandler:",
                controller_start_discovery as usize,
            ),
            ("stopWirelessControllerDiscovery", controller_stop_discovery as usize),
            (
                "controllerWithExtendedGamepad",
                controller_with_extended_gamepad as usize,
            ),
            ("controllerWithMicroGamepad", controller_with_micro_gamepad as usize),
        ],
    );
    methods(
        controller,
        &[
            ("init", controller_init as usize),
            ("vendorName", device_vendor_name as usize),
            ("productCategory", device_product_category as usize),
            ("isAttachedToDevice", controller_is_attached as usize),
            ("isSnapshot", controller_is_snapshot as usize),
            ("playerIndex", controller_player_index as usize),
            ("setPlayerIndex:", controller_set_player_index as usize),
            ("handlerQueue", device_handler_queue as usize),
            ("setHandlerQueue:", device_set_handler_queue as usize),
            ("extendedGamepad", controller_extended_gamepad_method as usize),
            ("gamepad", controller_legacy_gamepad as usize),
            ("microGamepad", controller_micro_gamepad as usize),
            ("physicalInputProfile", controller_physical_profile as usize),
            ("input", controller_live_input as usize),
            ("battery", controller_battery as usize),
            ("haptics", controller_haptics as usize),
            ("motion", stubs::return_nil as usize),
            ("light", stubs::return_nil as usize),
            ("controllerPausedHandler", controller_paused_handler as usize),
            ("setControllerPausedHandler:", controller_set_paused_handler as usize),
            ("capture", controller_capture as usize),
        ],
    );
    device_protocol
}

/// A controller the phone found.
pub struct NewController<'a> {
    pub vendor_name: &'a str,
    /// One of Apple's kinds, such as "DualSense".
    pub product_category: &'a str,
    /// Its number for vibration, when it can vibrate.
    pub felt_device: Option<i32>,
}

/// Connects a new host/Android controller, makes it current, and posts connection notifications.
///
/// Safe to call from any thread: the notifications are posted on the main thread.
pub fn connect_controller(new: &NewController) -> Id {
    let controller = build_controller(new.vendor_name, new.product_category, false, true);
    if let Some(device) = new.felt_device {
        let haptics = runtime::alloc_instance(runtime::class_named("GCDeviceHaptics"));
        property_set(haptics, KEY_FELT_DEVICE, i64::from(device) as u64);
        property_set_new(controller, KEY_HAPTICS, haptics);
    }
    let previous_current = {
        let mut guard = registry();
        let state = guard.get_or_insert_with(ControllerRegistry::default);
        state.connected.push(controller);
        state.listed = 0;
        std::mem::replace(&mut state.current, controller)
    };
    run_loop::post(Work::Native(Box::new(move || {
        if previous_current != 0 {
            foundation::post(CONTROLLER_DID_STOP_CURRENT, previous_current, 0);
        }
        foundation::post(CONTROLLER_DID_BECOME_CURRENT, controller, 0);
        foundation::post(CONTROLLER_DID_CONNECT, controller, 0);
    })));
    controller
}

/// Makes `controller` the current one when it was not, as Apple does for the last one used.
pub(super) fn became_used(controller: Id) {
    let previous = {
        let mut guard = registry();
        let Some(state) = guard.as_mut() else {
            return;
        };
        if state.current == controller || !state.connected.contains(&controller) {
            return;
        }
        std::mem::replace(&mut state.current, controller)
    };
    run_loop::post(Work::Native(Box::new(move || {
        if previous != 0 {
            foundation::post(CONTROLLER_DID_STOP_CURRENT, previous, 0);
        }
        foundation::post(CONTROLLER_DID_BECOME_CURRENT, controller, 0);
    })));
}

/// Disconnects a previously connected controller and posts disconnect notifications.
///
/// Safe to call from any thread: the notifications are posted on the main thread.
pub fn disconnect_controller(controller: Id) {
    let (was_current, replacement) = {
        let mut guard = registry();
        let Some(state) = guard.as_mut() else {
            return;
        };
        let before = state.connected.len();
        state.connected.retain(|&entry| entry != controller);
        if state.connected.len() == before {
            return;
        }
        state.listed = 0;
        let was_current = state.current == controller;
        if was_current {
            state.current = state.connected.last().copied().unwrap_or(0);
        }
        (was_current, state.current)
    };
    run_loop::post(Work::Native(Box::new(move || {
        if was_current {
            foundation::post(CONTROLLER_DID_STOP_CURRENT, controller, 0);
            if replacement != 0 {
                foundation::post(CONTROLLER_DID_BECOME_CURRENT, replacement, 0);
            }
        }
        foundation::post(CONTROLLER_DID_DISCONNECT, controller, 0);
    })));
}

/// Whether this is the controller drawn over the game, which has fewer buttons and no battery.
pub(super) fn is_drawn_on_screen(controller: Id) -> bool {
    let category = property_get(controller, KEY_PRODUCT_CATEGORY).unwrap_or(0) as Id;
    category != 0 && string::get(category) == CATEGORY_TOUCH
}

/// Returns the `GCExtendedGamepad` profile owned by `controller`.
pub(super) fn controller_extended_gamepad(controller: Id) -> Id {
    property_get(controller, KEY_EXTENDED_GAMEPAD).unwrap_or(0) as Id
}

/// Returns all physical input profiles (`extendedGamepad`, `gamepad`, `microGamepad`) on `controller`.
pub(super) fn controller_profiles(controller: Id) -> [Id; 3] {
    [
        property_get(controller, KEY_EXTENDED_GAMEPAD).unwrap_or(0) as Id,
        property_get(controller, KEY_LEGACY_GAMEPAD).unwrap_or(0) as Id,
        property_get(controller, KEY_MICRO_GAMEPAD).unwrap_or(0) as Id,
    ]
}

/// Returns the configured `handlerQueue` for `controller` (defaulting to `_dispatch_main_q`).
pub(super) fn controller_handler_queue(controller: Id) -> Id {
    if controller == 0 {
        return main_queue_handle();
    }
    let stored = property_get(controller, KEY_HANDLER_QUEUE).unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        main_queue_handle()
    }
}

/// Dispatches `controller`'s legacy `controllerPausedHandler` block on `queue`.
pub(super) fn dispatch_paused_handler(controller: Id, queue: Id) {
    let block = handler_blocks::copy_for_call(controller, HANDLER_PAUSED);
    if block == 0 {
        return;
    }
    dispatch_on_queue(
        queue,
        Box::new(move || {
            let header = block as *const BlockHeader;
            let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(block, controller);
            handler_blocks::release(block);
        }),
    );
}

/// Makes a controller; without `extended` it is a micro gamepad only (a remote).
fn build_controller(vendor_name: &str, product_category: &str, snapshot: bool, extended: bool) -> Id {
    let controller = runtime::alloc_instance(runtime::class_named("GCController"));
    populate_controller(controller, vendor_name, product_category, snapshot, extended);
    controller
}

fn populate_controller(controller: Id, vendor_name: &str, product_category: &str, snapshot: bool, extended: bool) {
    if property_get(controller, KEY_MICRO_GAMEPAD).unwrap_or(0) != 0 {
        return;
    }
    property_set_new(controller, KEY_VENDOR_NAME, string::make(vendor_name));
    property_set_new(controller, KEY_PRODUCT_CATEGORY, string::make(product_category));
    property_set(controller, KEY_ATTACHED, 0);
    property_set(controller, KEY_SNAPSHOT, u64::from(snapshot));
    if extended {
        let gamepad = gamepads::create_extended_gamepad(controller, product_category);
        let legacy = gamepads::create_legacy_gamepad(controller);
        property_set_object(controller, KEY_EXTENDED_GAMEPAD, gamepad);
        property_set_object(controller, KEY_LEGACY_GAMEPAD, legacy);
    }
    let micro = gamepads::create_micro_gamepad(controller);
    property_set_object(controller, KEY_MICRO_GAMEPAD, micro);
    // The one drawn on the screen has none.
    if !is_drawn_on_screen(controller) {
        let battery = runtime::alloc_instance(runtime::class_named("GCDeviceBattery"));
        property_set_new(controller, KEY_BATTERY, battery);
    }
}

fn registry() -> MutexGuard<'static, Option<ControllerRegistry>> {
    CONTROLLERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The one empty array answered for device lists that never have entries.
pub(super) fn empty_array() -> Id {
    static EMPTY: OnceLock<Id> = OnceLock::new();
    *EMPTY.get_or_init(|| collections::array_from(&[]))
}

define_property!(
    controller_player_index,
    controller_set_player_index,
    "gcPlayerIndex",
    isize,
    UNSET_PLAYER_INDEX
);

extern "C" fn battery_level(_this: Id, _: Sel) -> f32 {
    FULL_BATTERY_LEVEL
}

extern "C" fn battery_state(_this: Id, _: Sel) -> isize {
    BATTERY_STATE_FULL
}

extern "C" fn haptics_supported_localities(_this: Id, _: Sel) -> Id {
    static LOCALITIES: OnceLock<Id> = OnceLock::new();
    *LOCALITIES.get_or_init(|| {
        let names: Vec<Id> = SUPPORTED_LOCALITIES.iter().map(|name| string::hand_out(name)).collect();
        extras::set_autoreleased(&names)
    })
}

extern "C" fn haptics_create_engine(this: Id, _: Sel, _locality: Id) -> Id {
    let engine_class = runtime::class_named("CHHapticEngine");
    if engine_class == 0 {
        return 0;
    }
    let allocated = runtime::send(engine_class, "alloc", &[]);
    let engine = runtime::send(allocated, "initAndReturnError:", &[0]);
    if engine != 0 {
        if let Some(device) = property_get(this, KEY_FELT_DEVICE) {
            haptics::play_on_device(engine, device as i64 as i32);
        }
        counted::autorelease(engine)
    } else {
        0
    }
}

extern "C" fn controller_list(_class: Class, _: Sel) -> Id {
    let connected = {
        let guard = registry();
        match guard.as_ref() {
            Some(state) if state.listed != 0 => return state.listed,
            Some(state) => state.connected.clone(),
            None => Vec::new(),
        }
    };
    if connected.is_empty() {
        return empty_array();
    }
    let listed = collections::array_from(&connected);
    if let Some(state) = registry().as_mut() {
        if state.connected == connected {
            state.listed = listed;
        }
    }
    listed
}

extern "C" fn controller_current(_class: Class, _: Sel) -> Id {
    registry().as_ref().map_or(0, |state| state.current)
}

extern "C" fn controller_supports_hid(_class: Class, _: Sel, _device: usize) -> bool {
    false
}

extern "C" fn controller_monitor_background(_class: Class, _: Sel) -> bool {
    MONITOR_BACKGROUND.load(Ordering::Relaxed)
}

extern "C" fn controller_set_monitor_background(_class: Class, _: Sel, enabled: u8) {
    MONITOR_BACKGROUND.store(enabled != 0, Ordering::Relaxed);
}

extern "C" fn controller_start_discovery(_class: Class, _: Sel, completion: usize) {
    DISCOVERING_WIRELESS.store(true, Ordering::SeqCst);
    if completion == 0 {
        return;
    }
    let copied = block_copy(completion as *mut BlockHeader) as usize;
    run_loop::post(Work::Native(Box::new(move || {
        DISCOVERING_WIRELESS.store(false, Ordering::SeqCst);
        let header = copied as *const BlockHeader;
        let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(copied);
        block_release(copied as *mut BlockHeader);
    })));
}

extern "C" fn controller_stop_discovery(_class: Class, _: Sel) {
    DISCOVERING_WIRELESS.store(false, Ordering::SeqCst);
}

extern "C" fn controller_with_extended_gamepad(_class: Class, _: Sel) -> Id {
    build_controller("ExtendedGamepad", CATEGORY_MFI, true, true)
}

extern "C" fn controller_with_micro_gamepad(_class: Class, _: Sel) -> Id {
    build_controller("MicroGamepad", "Siri Remote", true, false)
}

extern "C" fn controller_init(this: Id, _: Sel) -> Id {
    populate_controller(this, "Generic Controller", CATEGORY_MFI, false, true);
    this
}

pub(super) extern "C" fn device_vendor_name(this: Id, _: Sel) -> Id {
    property_get(this, KEY_VENDOR_NAME).unwrap_or(0) as Id
}

pub(super) extern "C" fn device_product_category(this: Id, _: Sel) -> Id {
    property_get(this, KEY_PRODUCT_CATEGORY).unwrap_or(0) as Id
}

extern "C" fn controller_is_attached(this: Id, _: Sel) -> bool {
    property_get(this, KEY_ATTACHED).is_some_and(|value| value != 0)
}

extern "C" fn controller_is_snapshot(this: Id, _: Sel) -> bool {
    property_get(this, KEY_SNAPSHOT).is_some_and(|value| value != 0)
}

pub(super) extern "C" fn device_handler_queue(this: Id, _: Sel) -> Id {
    controller_handler_queue(this)
}

pub(super) extern "C" fn device_set_handler_queue(this: Id, _: Sel, queue: Id) {
    let target = if queue == 0 { main_queue_handle() } else { queue };
    property_set_object(this, KEY_HANDLER_QUEUE, target);
}

extern "C" fn controller_extended_gamepad_method(this: Id, _: Sel) -> Id {
    controller_extended_gamepad(this)
}

extern "C" fn controller_legacy_gamepad(this: Id, _: Sel) -> Id {
    property_get(this, KEY_LEGACY_GAMEPAD).unwrap_or(0) as Id
}

extern "C" fn controller_micro_gamepad(this: Id, _: Sel) -> Id {
    property_get(this, KEY_MICRO_GAMEPAD).unwrap_or(0) as Id
}

extern "C" fn controller_physical_profile(this: Id, _: Sel) -> Id {
    match controller_extended_gamepad(this) {
        0 => controller_micro_gamepad(this, 0),
        gamepad => gamepad,
    }
}

extern "C" fn controller_live_input(this: Id, _: Sel) -> Id {
    live_input::live_input_for(this)
}

extern "C" fn controller_battery(this: Id, _: Sel) -> Id {
    property_get(this, KEY_BATTERY).unwrap_or(0) as Id
}

extern "C" fn controller_haptics(this: Id, _: Sel) -> Id {
    property_get(this, KEY_HAPTICS).unwrap_or(0) as Id
}

extern "C" fn controller_paused_handler(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, HANDLER_PAUSED)
}

extern "C" fn controller_set_paused_handler(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, HANDLER_PAUSED, block);
}

extern "C" fn controller_capture(this: Id, _: Sel) -> Id {
    let vendor = match device_vendor_name(this, 0) {
        0 => "Generic Controller".to_string(),
        name => string::get(name),
    };
    let category = match device_product_category(this, 0) {
        0 => CATEGORY_MFI.to_string(),
        name => string::get(name),
    };
    let extended = controller_extended_gamepad(this) != 0;
    let snapshot = build_controller(&vendor, &category, true, extended);
    let source_profiles = controller_profiles(this);
    let target_profiles = controller_profiles(snapshot);
    for (source, target) in source_profiles.into_iter().zip(target_profiles) {
        if source != 0 && target != 0 {
            profiles::transfer_state(source, target, false);
        }
    }
    controller_set_player_index(snapshot, 0, controller_player_index(this, 0));
    snapshot
}
