//! Where the phone's sound goes (speaker, headphones, Bluetooth), and telling the game when it changes.
//!
//! Used by `super::audio_session` and the Android app (`audio_route_changed`). Uses
//! `crate::apple::core_data::foundation` for the notification.
//!
//! Main parts, in order: `register` (names), `audio_route_changed`, and the route's description objects.

use std::sync::atomic::{AtomicU64, Ordering};

use super::audio_session::{has_recording_category, notify_route_listeners, session_shared};
use crate::apple::audio::microphone;
use crate::apple::core_data::{collections, foundation, run_loop, string};
use crate::apple::shared::{
    counted,
    properties::{property_get, property_set},
};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const ROUTE_CHANGE: &str = "AVAudioSessionRouteChangeNotification";
const REASON: &str = "AVAudioSessionRouteChangeReasonKey";
const PREVIOUS: &str = "AVAudioSessionRouteChangePreviousRouteKey";
const SPEAKER: u64 = 1;
/// The phone's own microphone, numbered apart from the Android app's kinds of output.
const MICROPHONE: u64 = 100;
static ROUTE: AtomicU64 = AtomicU64::new(SPEAKER);

pub(super) fn register(registry: &mut Registry) {
    for (symbol, value) in [
        (ROUTE_CHANGE, ROUTE_CHANGE),
        (REASON, REASON),
        (PREVIOUS, PREVIOUS),
        ("AVAudioSessionPortBuiltInSpeaker", "Speaker"),
        ("AVAudioSessionPortBuiltInReceiver", "Receiver"),
        ("AVAudioSessionPortHeadphones", "Headphones"),
        ("AVAudioSessionPortBluetoothA2DP", "BluetoothA2DPOutput"),
        ("AVAudioSessionPortBluetoothHFP", "BluetoothHFPOutput"),
        ("AVAudioSessionPortBluetoothLE", "BluetoothLEOutput"),
    ] {
        registry.data(symbol, leak(string::make(value)));
    }
}

fn names(route: u64) -> (&'static str, &'static str) {
    match route as u32 {
        2 => ("Headphones", "Headphones"),
        3 => ("BluetoothA2DPOutput", "Bluetooth"),
        4 => ("BluetoothHFPOutput", "Bluetooth Headset"),
        5 => ("BluetoothLEOutput", "Bluetooth LE"),
        6 => ("Receiver", "Receiver"),
        7 => ("USBOutput", "USB Audio"),
        8 => ("HDMIOutput", "HDMI"),
        // Apple's simulator names the port by its type; an iPhone says what it is.
        100 if microphone::pretending() => ("MicrophoneBuiltIn", "MicrophoneBuiltIn"),
        100 => ("MicrophoneBuiltIn", "iPhone Microphone"),
        _ => ("Speaker", "Speaker"),
    }
}

pub fn audio_route_changed(kind: u32, device: u32, reason: u32) {
    if kind == 0 {
        return;
    }
    let route = (u64::from(device) << 32) | u64::from(kind);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let old = ROUTE.swap(route, Ordering::AcqRel);
        if reason == 0 || old == route {
            return;
        }
        let session = session_shared(0, 0);
        foundation::post(
            ROUTE_CHANGE,
            session,
            collections::dictionary_from(&[
                (string::hand_out(REASON), collections::number_int(i64::from(reason))),
                (string::hand_out(PREVIOUS), description(old)),
            ]),
        );
        notify_route_listeners(collections::dictionary_from(&[
            (
                string::hand_out("OutputDeviceDidChange_Reason"),
                collections::number_int(i64::from(reason)),
            ),
            (
                string::hand_out("ActiveAudioRouteDidChange_OldDetailedRoute"),
                detailed(old),
            ),
            (
                string::hand_out("ActiveAudioRouteDidChange_NewDetailedRoute"),
                detailed(route),
            ),
        ]));
    })));
}

fn described(class: &str, route: u64) -> Id {
    let object = counted::autorelease(runtime::alloc_instance(runtime::class_named(class)));
    property_set(object, "outputRoute", route);
    object
}

fn description(route: u64) -> Id {
    described("AVAudioSessionRouteDescription", route)
}

fn route_value(object: Id) -> u64 {
    property_get(object, "outputRoute").unwrap_or(SPEAKER)
}

pub(super) extern "C" fn current_route(_: Id, _: Sel) -> Id {
    description(ROUTE.load(Ordering::Acquire))
}

pub(super) extern "C" fn route_outputs(route: Id, _: Sel) -> Id {
    let port = described("AVAudioSessionPortDescription", route_value(route));
    collections::array_autoreleased(&[port])
}

pub(super) extern "C" fn port_type(port: Id, _: Sel) -> Id {
    string::make(names(route_value(port)).0)
}

pub(super) extern "C" fn port_name(port: Id, _: Sel) -> Id {
    string::make(names(route_value(port)).1)
}

/// The port of the built-in microphone, autoreleased.
pub(super) fn microphone_port() -> Id {
    described("AVAudioSessionPortDescription", MICROPHONE)
}

/// The microphone while the session's category records, otherwise nothing.
fn input_ports() -> Vec<Id> {
    match microphone::present() && has_recording_category() {
        true => vec![microphone_port()],
        false => Vec::new(),
    }
}

pub(super) extern "C" fn route_inputs(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&input_ports())
}

pub(super) extern "C" fn port_identifier(port: Id, _: Sel) -> Id {
    let route = route_value(port);
    if route == MICROPHONE {
        return string::make("Built-In Microphone");
    }
    string::make(&format!("{}-{}", names(route).0, route >> 32))
}

pub(super) fn legacy_name() -> Id {
    string::make(names(ROUTE.load(Ordering::Acquire)).0)
}

pub(super) fn legacy_description() -> Id {
    detailed(ROUTE.load(Ordering::Acquire))
}

fn detailed(route: u64) -> Id {
    let described_port = |route: u64| {
        collections::dictionary_from(&[
            (
                string::hand_out("RouteDetailedDescription_PortType"),
                string::hand_out(names(route).0),
            ),
            (
                string::hand_out("RouteDetailedDescription_Name"),
                string::hand_out(names(route).1),
            ),
        ])
    };
    let port = described_port(route);
    let inputs: Vec<Id> = match input_ports().is_empty() {
        true => Vec::new(),
        false => vec![described_port(MICROPHONE)],
    };
    collections::dictionary_from(&[
        (
            string::hand_out("RouteDetailedDescription_Inputs"),
            collections::array_from(&inputs),
        ),
        (
            string::hand_out("RouteDetailedDescription_Outputs"),
            collections::array_from(&[port]),
        ),
    ])
}
