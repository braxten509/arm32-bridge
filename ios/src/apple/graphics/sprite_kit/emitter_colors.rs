//! How the colors of an `SKEmitterNode`'s particles vary and change, by numbers or by keyframe sequences.
//!
//! Used by `super::emitters`, which steps the particles. Uses `super::{emitters, keyframes}`,
//! `shared::{object, properties, stored_settings}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the ranges and speeds, the sequences, and `register`.

use std::sync::Arc;

use super::emitters::{read_emitter, with_emitter_mut};
use super::keyframes::track_of;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Declares the getter and setter of a number in an emitter's state.
macro_rules! emitter_number {
    ($get:ident, $set:ident, $($place:tt)+) => {
        extern "C" fn $get(this: Id, _: Sel) -> f64 {
            read_emitter(this, |state| state.$($place)+, 0.0)
        }
        extern "C" fn $set(this: Id, _: Sel, value: f64) {
            with_emitter_mut(this, |state| state.$($place)+ = value);
        }
    };
}

emitter_number!(red_range, set_red_range, color_range[0]);
emitter_number!(red_speed, set_red_speed, color_speed[0]);
emitter_number!(green_range, set_green_range, color_range[1]);
emitter_number!(green_speed, set_green_speed, color_speed[1]);
emitter_number!(blue_range, set_blue_range, color_range[2]);
emitter_number!(blue_speed, set_blue_speed, color_speed[2]);
emitter_number!(alpha_range, set_alpha_range, color_range[3]);
emitter_number!(alpha_speed, set_alpha_speed, color_speed[3]);
emitter_number!(blend_range, set_blend_range, color_blend_range);
emitter_number!(blend_speed, set_blend_speed, color_blend_speed);

/// Declares the getter and setter of one of an emitter's sequences.
macro_rules! emitter_sequence {
    ($get:ident, $set:ident, $key:expr, $place:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            property_get(this, $key).unwrap_or(0) as Id
        }
        extern "C" fn $set(this: Id, _: Sel, sequence: Id) {
            let track = track_of(sequence).map(Arc::new);
            property_set_object(this, $key, sequence);
            with_emitter_mut(this, |state| state.tracks[$place] = track);
        }
    };
}

emitter_sequence!(color_track, set_color_track, "particleColorSequence", 0);
emitter_sequence!(blend_track, set_blend_track, "particleColorBlendFactorSequence", 1);
emitter_sequence!(alpha_track, set_alpha_track, "particleAlphaSequence", 2);
emitter_sequence!(scale_track, set_scale_track, "particleScaleSequence", 3);

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("particleColorRedRange", red_range as usize),
            ("setParticleColorRedRange:", set_red_range as usize),
            ("particleColorRedSpeed", red_speed as usize),
            ("setParticleColorRedSpeed:", set_red_speed as usize),
            ("particleColorGreenRange", green_range as usize),
            ("setParticleColorGreenRange:", set_green_range as usize),
            ("particleColorGreenSpeed", green_speed as usize),
            ("setParticleColorGreenSpeed:", set_green_speed as usize),
            ("particleColorBlueRange", blue_range as usize),
            ("setParticleColorBlueRange:", set_blue_range as usize),
            ("particleColorBlueSpeed", blue_speed as usize),
            ("setParticleColorBlueSpeed:", set_blue_speed as usize),
            ("particleColorAlphaRange", alpha_range as usize),
            ("setParticleColorAlphaRange:", set_alpha_range as usize),
            ("particleColorAlphaSpeed", alpha_speed as usize),
            ("setParticleColorAlphaSpeed:", set_alpha_speed as usize),
            ("particleColorBlendFactorRange", blend_range as usize),
            ("setParticleColorBlendFactorRange:", set_blend_range as usize),
            ("particleColorBlendFactorSpeed", blend_speed as usize),
            ("setParticleColorBlendFactorSpeed:", set_blend_speed as usize),
            ("particleColorSequence", color_track as usize),
            ("setParticleColorSequence:", set_color_track as usize),
            ("particleColorBlendFactorSequence", blend_track as usize),
            ("setParticleColorBlendFactorSequence:", set_blend_track as usize),
            ("particleAlphaSequence", alpha_track as usize),
            ("setParticleAlphaSequence:", set_alpha_track as usize),
            ("particleScaleSequence", scale_track as usize),
            ("setParticleScaleSequence:", set_scale_track as usize),
        ],
    );
    stored_settings(
        class,
        &[
            ("particleZPosition", Setting::Number(0.0)),
            ("particleZPositionRange", Setting::Number(0.0)),
            ("particleZPositionSpeed", Setting::Number(0.0)),
            ("particleRenderOrder", Setting::Integer(0)),
            ("particleAction", Setting::Copied),
            ("fieldBitMask", Setting::Integer(0)),
            ("shader", Setting::Object),
            ("attributeValues", Setting::Copied),
        ],
    );
}
