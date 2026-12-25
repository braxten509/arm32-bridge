//! `AVAudioEnvironmentNode`: the listener of a 3D room, how sound fades with distance, and echo.
//!
//! Used by `super::node_objects::register`. Uses `super::{graph, node_objects, rooms}`.
//!
//! Main parts, in order: registration, the listener, distance settings, and echo settings.

use super::graph::{with_node, Kind, Room};
use super::node_objects::{add_mixing, add_single, room_init, RoomPoint};
use crate::apple::core_data::collections;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

/// The ways of placing sound that `applicableRenderingAlgorithms` lists.
const WAYS: [i64; 4] = [0, 1, 2, 5];

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Facing {
    forward: RoomPoint,
    up: RoomPoint,
}

pub(super) fn register() {
    let room = define_class("AVAudioEnvironmentNode", "AVAudioNode", 8);
    methods(
        room,
        &[
            ("init", room_init as usize),
            ("nextAvailableInputBus", next_input as usize),
            ("listenerPosition", listener_position as usize),
            ("setListenerPosition:", set_listener_position as usize),
            ("listenerVectorOrientation", listener_facing as usize),
            ("setListenerVectorOrientation:", set_listener_facing as usize),
            ("listenerAngularOrientation", listener_angles as usize),
            ("setListenerAngularOrientation:", set_listener_angles as usize),
            ("distanceAttenuationParameters", distance_parameters as usize),
            ("reverbParameters", echo_parameters as usize),
            ("applicableRenderingAlgorithms", ways as usize),
            ("outputType", output_type as usize),
            ("setOutputType:", set_output_type as usize),
        ],
    );
    add_mixing(room);
    add_single(room, "outputVolume");
    type_ids::bind_counted_class(room);
    let distance = define_class("AVAudioEnvironmentDistanceAttenuationParameters", "NSObject", 8);
    methods(
        distance,
        &[
            ("distanceAttenuationModel", model as usize),
            ("setDistanceAttenuationModel:", set_model as usize),
            ("referenceDistance", reference as usize),
            ("setReferenceDistance:", set_reference as usize),
            ("maximumDistance", most as usize),
            ("setMaximumDistance:", set_most as usize),
            ("rolloffFactor", rolloff as usize),
            ("setRolloffFactor:", set_rolloff as usize),
        ],
    );
    let echo = define_class("AVAudioEnvironmentReverbParameters", "NSObject", 8);
    methods(
        echo,
        &[
            ("enable", echoing as usize),
            ("setEnable:", set_echoing as usize),
            ("level", echo_level as usize),
            ("setLevel:", set_echo_level as usize),
            ("loadFactoryReverbPreset:", load_echo as usize),
            ("filterParameters", echo_filter as usize),
        ],
    );
}

/// Works on a room node, or on the room a settings object belongs to.
fn with_room<T: Default>(this: Id, work: impl FnOnce(&mut Room) -> T) -> T {
    let node = property_get(this, "room").map_or(this, |room| room as Id);
    with_node(node, |node| match &mut node.kind {
        Kind::Room(room) => Some(work(room)),
        _ => None,
    })
    .flatten()
    .unwrap_or_default()
}

extern "C" fn next_input(this: Id, _: Sel) -> usize {
    with_node(this, |node| node.free_input()).unwrap_or(0)
}

// ----- The listener -----

extern "C" fn listener_position(this: Id, _: Sel) -> RoomPoint {
    with_room(this, |room| room.listener.place.into())
}

extern "C" fn set_listener_position(this: Id, _: Sel, place: RoomPoint) {
    with_room(this, |room| room.listener.place = place.into());
}

extern "C" fn listener_facing(this: Id, _: Sel) -> Facing {
    with_room(this, |room| Facing {
        forward: room.listener.forward.into(),
        up: room.listener.up.into(),
    })
}

extern "C" fn set_listener_facing(this: Id, _: Sel, facing: Facing) {
    with_room(this, |room| {
        room.listener.forward = facing.forward.into();
        room.listener.up = facing.up.into();
    });
}

/// Turn, nod and tilt in degrees.
extern "C" fn listener_angles(this: Id, _: Sel) -> RoomPoint {
    with_room(this, |room| room.listener.angles().into())
}

extern "C" fn set_listener_angles(this: Id, _: Sel, angles: RoomPoint) {
    let [turn, nod, tilt] = angles.into();
    with_room(this, |room| room.listener.face(turn, nod, tilt));
}

extern "C" fn ways(_: Id, _: Sel) -> Id {
    let ways: Vec<Id> = WAYS.iter().map(|&way| collections::number_int(way)).collect();
    collections::array_from(&ways)
}

extern "C" fn output_type(this: Id, _: Sel) -> isize {
    property_get(this, "outputType").unwrap_or(0) as isize
}

extern "C" fn set_output_type(this: Id, _: Sel, kind: isize) {
    property_set(this, "outputType", kind as u64);
}

// ----- Distance -----

/// The settings object of `this` kept under `key`, made on the first ask.
fn settings_object(this: Id, key: &'static str, class: &str) -> Id {
    if let Some(known) = property_get(this, key) {
        return known as Id;
    }
    let made = runtime::alloc_instance(runtime::class_named(class));
    property_set(made, "room", this as u64);
    property_set_held(this, key, made);
    made
}

extern "C" fn distance_parameters(this: Id, _: Sel) -> Id {
    settings_object(this, "distance", "AVAudioEnvironmentDistanceAttenuationParameters")
}

extern "C" fn model(this: Id, _: Sel) -> isize {
    with_room(this, |room| room.falloff.model as isize)
}

extern "C" fn set_model(this: Id, _: Sel, model: isize) {
    with_room(this, |room| room.falloff.model = model as i64);
}

extern "C" fn reference(this: Id, _: Sel) -> f32 {
    with_room(this, |room| room.falloff.reference)
}

extern "C" fn set_reference(this: Id, _: Sel, distance: f32) {
    if distance.is_finite() {
        with_room(this, |room| room.falloff.reference = distance);
    }
}

extern "C" fn most(this: Id, _: Sel) -> f32 {
    with_room(this, |room| room.falloff.most)
}

extern "C" fn set_most(this: Id, _: Sel, distance: f32) {
    if distance.is_finite() {
        with_room(this, |room| room.falloff.most = distance);
    }
}

extern "C" fn rolloff(this: Id, _: Sel) -> f32 {
    with_room(this, |room| room.falloff.rolloff)
}

extern "C" fn set_rolloff(this: Id, _: Sel, factor: f32) {
    if factor.is_finite() {
        with_room(this, |room| room.falloff.rolloff = factor);
    }
}

// ----- Echo -----

extern "C" fn echo_parameters(this: Id, _: Sel) -> Id {
    settings_object(this, "echo", "AVAudioEnvironmentReverbParameters")
}

extern "C" fn echoing(this: Id, _: Sel) -> bool {
    with_room(this, |room| room.echoing)
}

extern "C" fn set_echoing(this: Id, _: Sel, echoing: u8) {
    with_room(this, |room| room.echoing = echoing != 0);
}

extern "C" fn echo_level(this: Id, _: Sel) -> f32 {
    with_room(this, |room| room.echo_level)
}

extern "C" fn set_echo_level(this: Id, _: Sel, level: f32) {
    if level.is_finite() {
        with_room(this, |room| room.echo_level = level);
    }
}

extern "C" fn load_echo(this: Id, _: Sel, kind: isize) {
    with_room(this, |room| room.echo_kind = kind as i64);
}

/// A band whose numbers are kept but not heard: the echo is already dull like a real room's.
extern "C" fn echo_filter(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, "filter") {
        return known as Id;
    }
    let band = runtime::alloc_instance(runtime::class_named("AVAudioUnitEQFilterParameters"));
    property_set_held(this, "filter", band);
    band
}
