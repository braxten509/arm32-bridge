//! Where a sound is heard in a 3D room: how loud, and how much in each ear.
//!
//! Used by `super::graph` for `AVAudioEnvironmentNode` inputs. The rules were measured on Apple's
//! own engine from the outside: full to one side from 45 degrees on, the same behind as in front.
//!
//! Main parts, in order: `Vector`, `Listener` with its axes, `Falloff` over distance, and `ears`.

use std::f32::consts::FRAC_PI_4;

pub type Vector = [f32; 3];

/// Closer than this a sound has no direction.
const NO_DISTANCE: f32 = 1e-6;
/// How much of a sound at one side the far ear still gets in the head-like ways of placing.
const FAR_EAR: f32 = 0.33;

/// `AVAudio3DMixingRenderingAlgorithm` values.
const WAY_EQUAL_POWER: i64 = 0;
const WAY_SOUND_FIELD: i64 = 3;
const WAY_STEREO_HEAD: i64 = 4;
const WAY_NOT_PLACED: i64 = 5;
const WAY_HIGH_QUALITY: i64 = 6;
const WAY_AUTO: i64 = 7;

/// `AVAudioEnvironmentDistanceAttenuationModel` values.
const MODEL_EXPONENTIAL: i64 = 1;
const MODEL_LINEAR: i64 = 3;

#[derive(Clone, Copy, Debug)]
pub struct Listener {
    pub place: Vector,
    pub forward: Vector,
    pub up: Vector,
}

impl Default for Listener {
    fn default() -> Listener {
        Listener {
            place: [0.0; 3],
            forward: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
        }
    }
}

impl Listener {
    /// Faces the listener by turn, nod and tilt in degrees; turning right is positive.
    pub fn face(&mut self, turn: f32, nod: f32, tilt: f32) {
        let ((turn_sine, turn_cosine), (nod_sine, nod_cosine), (tilt_sine, tilt_cosine)) = (
            turn.to_radians().sin_cos(),
            nod.to_radians().sin_cos(),
            tilt.to_radians().sin_cos(),
        );
        let forward = [turn_sine * nod_cosine, nod_sine, -turn_cosine * nod_cosine];
        let level_up = [-turn_sine * nod_sine, nod_cosine, turn_cosine * nod_sine];
        let right = cross(forward, level_up);
        self.forward = forward;
        self.up = [0, 1, 2].map(|axis| level_up[axis] * tilt_cosine + right[axis] * tilt_sine);
    }

    /// Turn, nod and tilt in degrees.
    pub fn angles(&self) -> [f32; 3] {
        let [x, y, z] = self.forward;
        let (turn, nod) = (x.atan2(-z), y.clamp(-1.0, 1.0).asin());
        let level_right = [turn.cos(), 0.0, turn.sin()];
        let level_up = cross(level_right, self.forward);
        let tilt = dot(self.up, level_right).atan2(dot(self.up, level_up));
        [turn, nod, tilt].map(|angle| angle.to_degrees() + 0.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Falloff {
    pub model: i64,
    pub reference: f32,
    pub most: f32,
    pub rolloff: f32,
}

impl Default for Falloff {
    fn default() -> Falloff {
        Falloff {
            model: 2,
            reference: 1.0,
            most: 100_000.0,
            rolloff: 1.0,
        }
    }
}

impl Falloff {
    fn gain(&self, distance: f32) -> f32 {
        let (reference, rolloff) = (self.reference.max(NO_DISTANCE), self.rolloff.max(0.0));
        let distance = distance.max(reference).min(self.most.max(reference));
        let beyond = distance - reference;
        let gain = match self.model {
            MODEL_EXPONENTIAL => (distance / reference).powf(-rolloff),
            MODEL_LINEAR if self.most > reference => 1.0 - rolloff * beyond / (self.most - reference),
            MODEL_LINEAR => 1.0,
            _ => reference / (reference + rolloff * beyond),
        };
        gain.clamp(0.0, 1.0)
    }
}

/// How loud a one-channel sound at `place` is in the left and the right ear.
pub fn ears(place: Vector, listener: &Listener, falloff: &Falloff, way: i64) -> (f32, f32) {
    if way == WAY_NOT_PLACED {
        return (1.0, 1.0);
    }
    let away = [0, 1, 2].map(|axis| place[axis] - listener.place[axis]);
    let distance = dot(away, away).sqrt();
    let gain = falloff.gain(distance);
    let mut angle = 0.0;
    if distance > NO_DISTANCE {
        let sideways = dot(away, cross(listener.forward, listener.up));
        let ahead = dot(away, listener.forward).abs();
        angle = match sideways.abs().max(ahead) > distance * NO_DISTANCE {
            true => sideways.atan2(ahead).clamp(-FRAC_PI_4, FRAC_PI_4),
            // Straight above or below: Apple gives it to the left ear.
            false => -FRAC_PI_4,
        };
    }
    let (right, left) = (angle + FRAC_PI_4).sin_cos();
    let (left, right) = (left.max(0.0), right.max(0.0));
    if way == WAY_EQUAL_POWER {
        return (left * gain, right * gain);
    }
    let near = left.max(right);
    match way {
        WAY_STEREO_HEAD | WAY_AUTO => (left.max(near * 0.04) * gain, right.max(near * 0.04) * gain),
        WAY_HIGH_QUALITY => (
            left.max(near * 0.90) * gain * 0.68,
            right.max(near * 0.90) * gain * 0.68,
        ),
        WAY_SOUND_FIELD => (
            left.max(near * FAR_EAR) * gain * 1.06,
            right.max(near * FAR_EAR) * gain * 1.06,
        ),
        _ => (left.max(near * FAR_EAR) * gain, right.max(near * FAR_EAR) * gain),
    }
}

fn dot(one: Vector, other: Vector) -> f32 {
    one[0] * other[0] + one[1] * other[1] + one[2] * other[2]
}

fn cross(one: Vector, other: Vector) -> Vector {
    [
        one[1] * other[2] - one[2] * other[1],
        one[2] * other[0] - one[0] * other[2],
        one[0] * other[1] - one[1] * other[0],
    ]
}
