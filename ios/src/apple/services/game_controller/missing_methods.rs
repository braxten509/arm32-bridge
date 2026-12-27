//! Missing GameController classes (`GCRacingWheel`), snapshots, `GCPoint2`, and C symbols.
//!
//! Used by `super::register`. Adds `GCRacingWheel`, `GCControllerHomeButtonSettingsManager`,
//! `GCGameControllerActivationContext`, `GCSpatialAccessory.spatialAccessories`, gamepad snapshot
//! serializers/deserializers, `GCMotion` setters, `NSValue` `GCPoint2` boxing, and all missing
//! GameController C functions and constants.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: snapshot structs and constants, `register`, `GCRacingWheel` and extra
//! classes, snapshot and motion methods, and C conversion functions.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const INSTANCE_SIZE: usize = 8;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GamePointTwo {
    x: f32,
    y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct GamepadSnapshotV100 {
    version: u16,
    size: u16,
    dpad_x: f32,
    dpad_y: f32,
    button_a: f32,
    button_b: f32,
    button_x: f32,
    button_y: f32,
    left_shoulder: f32,
    right_shoulder: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ExtendedSnapshotV100 {
    version: u16,
    size: u16,
    dpad_x: f32,
    dpad_y: f32,
    button_a: f32,
    button_b: f32,
    button_x: f32,
    button_y: f32,
    left_shoulder: f32,
    right_shoulder: f32,
    left_thumbstick_x: f32,
    left_thumbstick_y: f32,
    right_thumbstick_x: f32,
    right_thumbstick_y: f32,
    left_trigger: f32,
    right_trigger: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ExtendedSnapshotV2 {
    version: u16,
    size: u16,
    dpad_x: f32,
    dpad_y: f32,
    button_a: f32,
    button_b: f32,
    button_x: f32,
    button_y: f32,
    left_shoulder: f32,
    right_shoulder: f32,
    left_thumbstick_x: f32,
    left_thumbstick_y: f32,
    right_thumbstick_x: f32,
    right_thumbstick_y: f32,
    left_trigger: f32,
    right_trigger: f32,
    supports_clickable_thumbsticks: bool,
    left_thumbstick_button: bool,
    right_thumbstick_button: bool,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MicroSnapshotV100 {
    version: u16,
    size: u16,
    dpad_x: f32,
    dpad_y: f32,
    button_a: f32,
    button_x: f32,
}

const EXTRA_CONSTANTS: &[(&str, &str)] = &[
    ("GCInputBackLeftButton", "Back Left Button"),
    ("GCInputBackRightButton", "Back Right Button"),
    ("GCInputGripButton", "Grip Button"),
    ("GCInputLeftSideButton", "Left Side Button"),
    ("GCInputRightSideButton", "Right Side Button"),
    ("GCInputStylusPrimaryButton", "Stylus Primary Button"),
    ("GCInputStylusSecondaryButton", "Stylus Secondary Button"),
    ("GCInputStylusTip", "Stylus Tip"),
    ("GCInputThumbstick", "Thumbstick"),
    ("GCInputThumbstickButton", "Thumbstick Button"),
    ("GCInputTrigger", "Trigger"),
    ("GCProductCategorySpatialController", "Spatial Controller"),
    ("GCProductCategorySpatialStylus", "Spatial Stylus"),
    (
        "GCSpatialAccessoryDidConnectNotification",
        "GCSpatialAccessoryDidConnectNotification",
    ),
    (
        "GCSpatialAccessoryDidDisconnectNotification",
        "GCSpatialAccessoryDidDisconnectNotification",
    ),
    ("GCStylusDidConnectNotification", "GCStylusDidConnectNotification"),
    ("GCStylusDidDisconnectNotification", "GCStylusDidDisconnectNotification"),
];

/// Registers `GCRacingWheel`, missing GameController classes/methods, and C symbols.
pub(super) fn register(registry: &mut Registry, device_protocol: usize) {
    register_racing_wheel(device_protocol);
    register_extra_classes();
    register_snapshot_and_motion_methods();
    register_symbols(registry);
}

fn register_racing_wheel(device_protocol: usize) {
    let wheel = define_class("GCRacingWheel", "NSObject", INSTANCE_SIZE);
    runtime::add_protocols(wheel, &[device_protocol]);
    class_methods(wheel, &[("connectedRacingWheels", empty_set as usize)]);
    methods(
        wheel,
        &[
            ("acquireDeviceWithError:", return_false_with_error as usize),
            ("releaseDevice", noop as usize),
            ("isAcquired", return_false as usize),
            ("wheelInput", return_nil as usize),
            ("isSnapshot", return_false as usize),
            ("capture", return_self as usize),
            ("vendorName", wheel_vendor_name as usize),
            ("productCategory", wheel_category as usize),
            ("handlerQueue", return_nil as usize),
            ("setHandlerQueue:", noop as usize),
            ("physicalInputProfile", return_nil as usize),
        ],
    );
}

fn register_extra_classes() {
    let settings = define_class("GCControllerHomeButtonSettingsManager", "NSObject", INSTANCE_SIZE);
    methods(
        settings,
        &[
            ("settingsDidChangeHandler", settings_handler as usize),
            ("setSettingsDidChangeHandler:", settings_set_handler as usize),
            (
                "openControllerHomeButtonSettingsForActivity:error:",
                return_false_with_error as usize,
            ),
            (
                "readControllerHomeButtonInAppAction:withError:",
                return_zero_int as usize,
            ),
            (
                "readControllerHomeButtonInAppActionWithError:",
                return_zero_int as usize,
            ),
            (
                "readControllerHomeButtonSystemAction:withError:",
                return_zero_int as usize,
            ),
            (
                "readControllerHomeButtonSystemActionWithError:",
                return_zero_int as usize,
            ),
        ],
    );

    let activation = define_class("GCGameControllerActivationContext", "NSObject", INSTANCE_SIZE);
    methods(
        activation,
        &[("previousApplicationBundleID", activation_bundle_id as usize)],
    );

    let spatial = runtime::class_named("GCSpatialAccessory");
    if spatial != 0 {
        class_methods(spatial, &[("spatialAccessories", empty_array as usize)]);
    }

    let options = runtime::class_named("UISceneConnectionOptions");
    if options != 0 {
        methods(options, &[("gameControllerActivationContext", return_nil as usize)]);
    }

    let collection = runtime::class_named("GCPhysicalInputElementCollection");
    if collection != 0 {
        methods(
            collection,
            &[("elementForAlias:", collection_element_for_alias as usize)],
        );
    }
}

fn register_snapshot_and_motion_methods() {
    for name in [
        "GCExtendedGamepadSnapshot",
        "GCGamepadSnapshot",
        "GCMicroGamepadSnapshot",
    ] {
        let class = runtime::class_named(name);
        if class != 0 {
            methods(
                class,
                &[
                    ("initWithSnapshotData:", snapshot_init_data as usize),
                    (
                        "initWithController:snapshotData:",
                        snapshot_init_controller_data as usize,
                    ),
                    ("snapshotData", snapshot_data as usize),
                    ("setSnapshotData:", snapshot_set_data as usize),
                ],
            );
        }
    }

    let motion = runtime::class_named("GCMotion");
    if motion != 0 {
        methods(
            motion,
            &[
                ("setAttitude:", noop as usize),
                ("setRotationRate:", noop as usize),
                ("setUserAcceleration:", noop as usize),
                ("setStateFromMotion:", noop as usize),
            ],
        );
    }

    let value = runtime::class_named("NSValue");
    if value != 0 {
        class_methods(value, &[("valueWithGCPoint2:", value_with_point2 as usize)]);
        methods(value, &[("GCPoint2Value", value_point2 as usize)]);
    }
}

fn register_symbols(registry: &mut Registry) {
    registry.function("GCInputArcadeButtonName", arcade_button_name as usize);
    registry.function("NSStringFromGCPoint2", string_from_point2 as usize);
    registry.function("GCGamepadSnapShotDataV100FromNSData", gamepad_legacy_from_data as usize);
    registry.function("NSDataFromGCGamepadSnapShotDataV100", data_from_gamepad_legacy as usize);
    registry.function(
        "GCExtendedGamepadSnapShotDataV100FromNSData",
        extended_legacy_from_data as usize,
    );
    registry.function(
        "NSDataFromGCExtendedGamepadSnapShotDataV100",
        data_from_extended_legacy as usize,
    );
    registry.function(
        "GCExtendedGamepadSnapshotDataFromNSData",
        extended_modern_from_data as usize,
    );
    registry.function(
        "NSDataFromGCExtendedGamepadSnapshotData",
        data_from_extended_modern as usize,
    );
    registry.function(
        "GCMicroGamepadSnapShotDataV100FromNSData",
        micro_legacy_from_data as usize,
    );
    registry.function(
        "NSDataFromGCMicroGamepadSnapShotDataV100",
        data_from_micro_legacy as usize,
    );
    registry.function("GCMicroGamepadSnapshotDataFromNSData", micro_legacy_from_data as usize);
    registry.function("NSDataFromGCMicroGamepadSnapshotData", data_from_micro_legacy as usize);

    let zero: &'static GamePointTwo = Box::leak(Box::new(GamePointTwo::default()));
    registry.data("GCPoint2Zero", zero as *const GamePointTwo as usize);

    for &(symbol_name, text) in EXTRA_CONSTANTS {
        registry.data(symbol_name, leak(string::make(text)));
    }
}

extern "C" fn noop(_this: Id, _: Sel) {}
extern "C" fn return_nil(_this: Id, _: Sel) -> Id {
    0
}
extern "C" fn return_self(this: Id, _: Sel) -> Id {
    this
}
extern "C" fn return_false(_this: Id, _: Sel) -> bool {
    false
}
extern "C" fn return_false_with_error(_this: Id, _: Sel, _error_out: usize) -> bool {
    false
}
extern "C" fn return_zero_int(_this: Id, _: Sel) -> isize {
    0
}
extern "C" fn empty_array(_class: Class, _: Sel) -> Id {
    collections::array_from(&[])
}
extern "C" fn empty_set(_class: Class, _: Sel) -> Id {
    runtime::send(runtime::class_named("NSSet"), "set", &[])
}

extern "C" fn wheel_vendor_name(_this: Id, _: Sel) -> Id {
    string::hand_out("Racing Wheel")
}

extern "C" fn wheel_category(_this: Id, _: Sel) -> Id {
    string::hand_out("Racing Wheel")
}

extern "C" fn settings_handler(this: Id, _: Sel) -> usize {
    property_get(this, "gcHomeSettingsHandler").unwrap_or(0) as usize
}

extern "C" fn settings_set_handler(this: Id, _: Sel, handler: usize) {
    property_set(this, "gcHomeSettingsHandler", handler as u64);
}

extern "C" fn activation_bundle_id(this: Id, _: Sel) -> Id {
    property_get(this, "gcPrevBundleID").unwrap_or(0) as Id
}

extern "C" fn collection_element_for_alias(this: Id, _: Sel, alias: Id) -> Id {
    if runtime::responds(this, "objectForKeyedSubscript:") {
        runtime::send(this, "objectForKeyedSubscript:", &[alias])
    } else {
        0
    }
}

extern "C" fn snapshot_init_data(this: Id, _: Sel, snapshot: Id) -> Id {
    property_set_object(this, "gcSnapshotData", snapshot);
    this
}

extern "C" fn snapshot_init_controller_data(this: Id, _: Sel, controller: Id, snapshot: Id) -> Id {
    property_set_object(this, "gcSnapshotController", controller);
    property_set_object(this, "gcSnapshotData", snapshot);
    this
}

extern "C" fn snapshot_data(this: Id, _: Sel) -> Id {
    property_get(this, "gcSnapshotData").unwrap_or(0) as Id
}

extern "C" fn snapshot_set_data(this: Id, _: Sel, snapshot: Id) {
    property_set_object(this, "gcSnapshotData", snapshot);
}

extern "C" fn value_with_point2(class: Class, _: Sel, point: GamePointTwo) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set(instance, "gcPoint2X", point.x.to_bits() as u64);
    property_set(instance, "gcPoint2Y", point.y.to_bits() as u64);
    counted::autorelease(instance)
}

extern "C" fn value_point2(this: Id, _: Sel) -> GamePointTwo {
    GamePointTwo {
        x: property_get(this, "gcPoint2X").map_or(0.0, |raw| f32::from_bits(raw as u32)),
        y: property_get(this, "gcPoint2Y").map_or(0.0, |raw| f32::from_bits(raw as u32)),
    }
}

extern "C" fn arcade_button_name(row: isize, column: isize) -> Id {
    string::hand_out(&format!("Arcade Button {row}_{column}"))
}

extern "C" fn string_from_point2(point: GamePointTwo) -> Id {
    string::hand_out(&format!("{{{}, {}}}", point.x, point.y))
}

unsafe fn copy_from_nsdata<T: Copy>(out: *mut T, nsdata: Id) -> bool {
    if out.is_null() || nsdata == 0 {
        return false;
    }
    let bytes = data::bytes(nsdata);
    let needed = std::mem::size_of::<T>();
    if bytes.len() < needed {
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), out as *mut u8, needed);
    true
}

unsafe fn nsdata_from_struct<T: Copy>(pointer: *const T) -> Id {
    if pointer.is_null() {
        return 0;
    }
    let slice = std::slice::from_raw_parts(pointer as *const u8, std::mem::size_of::<T>());
    counted::autorelease(data::make(slice))
}

extern "C" fn gamepad_legacy_from_data(out: *mut GamepadSnapshotV100, nsdata: Id) -> bool {
    unsafe { copy_from_nsdata(out, nsdata) }
}

extern "C" fn data_from_gamepad_legacy(pointer: *const GamepadSnapshotV100) -> Id {
    unsafe { nsdata_from_struct(pointer) }
}

extern "C" fn extended_legacy_from_data(out: *mut ExtendedSnapshotV100, nsdata: Id) -> bool {
    unsafe { copy_from_nsdata(out, nsdata) }
}

extern "C" fn data_from_extended_legacy(pointer: *const ExtendedSnapshotV100) -> Id {
    unsafe { nsdata_from_struct(pointer) }
}

extern "C" fn extended_modern_from_data(out: *mut ExtendedSnapshotV2, nsdata: Id) -> bool {
    unsafe { copy_from_nsdata(out, nsdata) }
}

extern "C" fn data_from_extended_modern(pointer: *const ExtendedSnapshotV2) -> Id {
    unsafe { nsdata_from_struct(pointer) }
}

extern "C" fn micro_legacy_from_data(out: *mut MicroSnapshotV100, nsdata: Id) -> bool {
    unsafe { copy_from_nsdata(out, nsdata) }
}

extern "C" fn data_from_micro_legacy(pointer: *const MicroSnapshotV100) -> Id {
    unsafe { nsdata_from_struct(pointer) }
}
