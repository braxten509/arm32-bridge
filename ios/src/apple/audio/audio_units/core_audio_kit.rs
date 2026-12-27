//! CoreAudioKit view controllers, view configurations, Inter-App Audio views, and `AUAudioUnit` UI category.
//!
//! Used by `super::register` to expose all seven CoreAudioKit classes (`AUAudioUnitViewConfiguration`,
//! `AUViewController`, `AUGenericViewController`, `CABTMIDICentralViewController`,
//! `CABTMIDILocalPeripheralViewController`, `CAInterAppAudioSwitcherView`,
//! `CAInterAppAudioTransportView`) plus `AUAudioUnit` view configuration methods.
//!
//! Uses `crate::apple::shared::{done_blocks, object, properties, stubs}`,
//! `crate::apple_objects::runtime`, and `crate::apple::core_data::collections`.
//!
//! Main parts, in order: `register`, view configuration and controller methods, Inter-App Audio
//! view methods, and `AUAudioUnit` UI category methods.

use crate::apple::core_data::collections;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const VIEW_INSTANCE_SIZE: usize = 16;

/// Registers all CoreAudioKit classes and `AUAudioUnit` UI category methods.
pub(super) fn register() {
    let configuration = define_class("AUAudioUnitViewConfiguration", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        configuration,
        &[
            ("initWithWidth:height:hostHasController:", config_init as usize),
            ("width", config_width as usize),
            ("height", config_height as usize),
            ("hostHasController", config_host_has_controller as usize),
        ],
    );

    let _au_view_controller = define_class("AUViewController", "UIViewController", OBJECT_INSTANCE_SIZE);

    let generic_controller = define_class("AUGenericViewController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        generic_controller,
        &[
            ("auAudioUnit", generic_audio_unit as usize),
            ("setAuAudioUnit:", generic_set_audio_unit as usize),
        ],
    );

    let _bt_central = define_class(
        "CABTMIDICentralViewController",
        "UITableViewController",
        OBJECT_INSTANCE_SIZE,
    );
    let _bt_peripheral = define_class(
        "CABTMIDILocalPeripheralViewController",
        "UIViewController",
        OBJECT_INSTANCE_SIZE,
    );

    let switcher = define_class("CAInterAppAudioSwitcherView", "UIView", VIEW_INSTANCE_SIZE);
    methods(
        switcher,
        &[
            ("isShowingAppNames", switcher_showing_names as usize),
            ("setShowingAppNames:", switcher_set_showing_names as usize),
            ("setOutputAudioUnit:", view_set_output_unit as usize),
            ("contentWidth", switcher_content_width as usize),
        ],
    );

    let transport = define_class("CAInterAppAudioTransportView", "UIView", VIEW_INSTANCE_SIZE);
    methods(
        transport,
        &[
            ("isEnabled", transport_enabled as usize),
            ("setEnabled:", transport_set_enabled as usize),
            ("isPlaying", stubs::return_false as usize),
            ("isRecording", stubs::return_false as usize),
            ("isConnected", stubs::return_false as usize),
            ("labelColor", transport_label_color as usize),
            ("setLabelColor:", transport_set_label_color as usize),
            ("currentTimeLabelFont", transport_time_font as usize),
            ("setCurrentTimeLabelFont:", transport_set_time_font as usize),
            ("rewindButtonColor", transport_rewind_color as usize),
            ("setRewindButtonColor:", transport_set_rewind_color as usize),
            ("playButtonColor", transport_play_color as usize),
            ("setPlayButtonColor:", transport_set_play_color as usize),
            ("pauseButtonColor", transport_pause_color as usize),
            ("setPauseButtonColor:", transport_set_pause_color as usize),
            ("recordButtonColor", transport_record_color as usize),
            ("setRecordButtonColor:", transport_set_record_color as usize),
            ("setOutputAudioUnit:", view_set_output_unit as usize),
        ],
    );

    let audio_unit = runtime::class_named("AUAudioUnit");
    if audio_unit != 0 {
        methods(
            audio_unit,
            &[
                (
                    "requestViewControllerWithCompletionHandler:",
                    unit_request_view_controller as usize,
                ),
                (
                    "supportedViewConfigurations:",
                    unit_supported_view_configurations as usize,
                ),
                ("selectViewConfiguration:", unit_select_view_configuration as usize),
            ],
        );
    }
}

define_property!(generic_audio_unit, generic_set_audio_unit, "auAudioUnit", id, 0);
define_property!(
    switcher_showing_names,
    switcher_set_showing_names,
    "isShowingAppNames",
    bool,
    true
);
define_property!(transport_enabled, transport_set_enabled, "isEnabled", bool, true);
define_property!(transport_label_color, transport_set_label_color, "labelColor", id, 0);
define_property!(
    transport_time_font,
    transport_set_time_font,
    "currentTimeLabelFont",
    id,
    0
);
define_property!(
    transport_rewind_color,
    transport_set_rewind_color,
    "rewindButtonColor",
    id,
    0
);
define_property!(transport_play_color, transport_set_play_color, "playButtonColor", id, 0);
define_property!(
    transport_pause_color,
    transport_set_pause_color,
    "pauseButtonColor",
    id,
    0
);
define_property!(
    transport_record_color,
    transport_set_record_color,
    "recordButtonColor",
    id,
    0
);

extern "C" fn config_init(this: Id, _: Sel, width: f64, height: f64, host_has_controller: bool) -> Id {
    property_set(this, "width", width.to_bits());
    property_set(this, "height", height.to_bits());
    property_set(this, "hostHasController", u64::from(host_has_controller));
    this
}

extern "C" fn config_width(this: Id, _: Sel) -> f64 {
    property_get(this, "width").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn config_height(this: Id, _: Sel) -> f64 {
    property_get(this, "height").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn config_host_has_controller(this: Id, _: Sel) -> bool {
    property_get(this, "hostHasController").unwrap_or(0) != 0
}

extern "C" fn view_set_output_unit(this: Id, _: Sel, output_unit: usize) {
    property_set(this, "outputAudioUnit", output_unit as u64);
}

extern "C" fn switcher_content_width(_: Id, _: Sel) -> f64 {
    0.0
}

extern "C" fn unit_request_view_controller(_: Id, _: Sel, completion: usize) {
    done_blocks::tell(completion, &[0]);
}

extern "C" fn unit_supported_view_configurations(_: Id, _: Sel, _available: Id) -> Id {
    let index_set = runtime::class_named("NSIndexSet");
    if index_set != 0 {
        runtime::send(index_set, "indexSet", &[])
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn unit_select_view_configuration(this: Id, _: Sel, configuration: Id) {
    property_set_object(this, "selectedViewConfiguration", configuration);
}
