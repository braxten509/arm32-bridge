//! PHASE math, envelopes, distance attenuation, directivity models, materials, and media.
//!
//! Used by `super::{mixers_and_nodes, mod, playback}` to evaluate `PHASEEnvelope` curves,
//! `PHASEGeometricSpreadingDistanceModelParameters`, `PHASEEnvelopeDistanceModelParameters`,
//! directivity subband models, `PHASEMaterial`, and `PHASEMedium`.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: curve constants and SIMD 2D vector types, `EnvelopeData` storage,
//! `register`, public `evaluate_envelope` / `distance_gain` helpers, and Objective-C methods.

// NEON vector types travel in vector registers here, which is what Apple's SIMD types do.
#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::float64x2_t;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Mutex;

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const CURVE_LINEAR: isize = 1_668_435_054; // 'crln'
const CURVE_SQUARED: isize = 1_668_436_849; // 'crsq'
const CURVE_INVERSE_SQUARED: isize = 1_668_434_257; // 'criQ'
const CURVE_CUBED: isize = 1_668_432_757; // 'crcu'
const CURVE_INVERSE_CUBED: isize = 1_668_434_243; // 'criC'
const CURVE_SINE: isize = 1_668_436_846; // 'crsn'
const CURVE_INVERSE_SINE: isize = 1_668_434_259; // 'criS'
const CURVE_SIGMOID: isize = 1_668_436_839; // 'crsg'
const CURVE_INVERSE_SIGMOID: isize = 1_668_434_247; // 'criG'
const CURVE_HOLD: isize = 1_668_434_003; // 'crhS'
const CURVE_JUMP: isize = 1_668_434_501; // 'crjE'

/// A `simd_double2`, which travels in one vector register.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct DoublePair {
    pub(super) x: f64,
    pub(super) y: f64,
}

impl DoublePair {
    fn received(register: float64x2_t) -> DoublePair {
        // SAFETY: the register holds two doubles, x first.
        let [x, y]: [f64; 2] = unsafe { std::mem::transmute(register) };
        DoublePair { x, y }
    }

    fn sent(self) -> float64x2_t {
        // SAFETY: as above.
        unsafe { std::mem::transmute([self.x, self.y]) }
    }
}

#[derive(Clone)]
struct SegmentData {
    end_point: DoublePair,
    curve_type: isize,
}

#[derive(Clone)]
struct EnvelopeData {
    start_point: DoublePair,
    segments: Vec<SegmentData>,
}

static SEGMENTS: Mutex<Option<HashMap<Id, SegmentData>>> = Mutex::new(None);
static ENVELOPES: Mutex<Option<HashMap<Id, EnvelopeData>>> = Mutex::new(None);

/// Registers PHASE numeric pair, envelope, distance model, directivity, material, and medium classes.
pub(super) fn register() {
    let pair = define_class("PHASENumericPair", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        pair,
        &[
            ("initWithFirstValue:secondValue:", pair_init as usize),
            ("first", pair_first as usize),
            ("setFirst:", pair_set_first as usize),
            ("second", pair_second as usize),
            ("setSecond:", pair_set_second as usize),
        ],
    );

    let segment = define_class("PHASEEnvelopeSegment", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        segment,
        &[
            ("initWithEndPoint:curveType:", segment_init as usize),
            ("endPoint", segment_end_point as usize),
            ("setEndPoint:", segment_set_end_point as usize),
            ("curveType", segment_curve_type as usize),
            ("setCurveType:", segment_set_curve_type as usize),
        ],
    );

    let envelope = define_class("PHASEEnvelope", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        envelope,
        &[
            ("initWithStartPoint:segments:", envelope_init as usize),
            ("evaluateForValue:", envelope_evaluate as usize),
            ("startPoint", envelope_start_point as usize),
            ("segments", envelope_segments as usize),
            ("domain", envelope_domain as usize),
            ("range", envelope_range as usize),
        ],
    );

    let fade_out = define_class("PHASEDistanceModelFadeOutParameters", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        fade_out,
        &[
            ("initWithCullDistance:", fade_out_init as usize),
            ("cullDistance", fade_out_cull_distance as usize),
        ],
    );

    let distance_base = define_class("PHASEDistanceModelParameters", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        distance_base,
        &[
            ("fadeOutParameters", distance_fade_out as usize),
            ("setFadeOutParameters:", distance_set_fade_out as usize),
        ],
    );

    let geometric = define_class(
        "PHASEGeometricSpreadingDistanceModelParameters",
        "PHASEDistanceModelParameters",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        geometric,
        &[
            ("init", geometric_init as usize),
            ("rolloffFactor", geometric_rolloff as usize),
            ("setRolloffFactor:", geometric_set_rolloff as usize),
        ],
    );

    let envelope_distance = define_class(
        "PHASEEnvelopeDistanceModelParameters",
        "PHASEDistanceModelParameters",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        envelope_distance,
        &[
            ("initWithEnvelope:", envelope_distance_init as usize),
            ("envelope", envelope_distance_envelope as usize),
        ],
    );

    let _directivity_base = define_class("PHASEDirectivityModelParameters", "NSObject", OBJECT_INSTANCE_SIZE);

    let cardioid_subband = define_class(
        "PHASECardioidDirectivityModelSubbandParameters",
        "NSObject",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        cardioid_subband,
        &[
            ("init", cardioid_subband_init as usize),
            ("frequency", subband_frequency as usize),
            ("setFrequency:", subband_set_frequency as usize),
            ("pattern", cardioid_pattern as usize),
            ("setPattern:", cardioid_set_pattern as usize),
            ("sharpness", cardioid_sharpness as usize),
            ("setSharpness:", cardioid_set_sharpness as usize),
        ],
    );

    let cardioid = define_class(
        "PHASECardioidDirectivityModelParameters",
        "PHASEDirectivityModelParameters",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        cardioid,
        &[
            ("initWithSubbandParameters:", directivity_init_subbands as usize),
            ("subbandParameters", directivity_subbands as usize),
        ],
    );

    let cone_subband = define_class(
        "PHASEConeDirectivityModelSubbandParameters",
        "NSObject",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        cone_subband,
        &[
            ("init", cone_subband_init as usize),
            ("frequency", subband_frequency as usize),
            ("setFrequency:", subband_set_frequency as usize),
            ("innerAngle", cone_inner_angle as usize),
            ("outerAngle", cone_outer_angle as usize),
            ("outerGain", cone_outer_gain as usize),
            ("setOuterGain:", cone_set_outer_gain as usize),
            ("setInnerAngle:outerAngle:", cone_set_angles as usize),
        ],
    );

    let cone = define_class(
        "PHASEConeDirectivityModelParameters",
        "PHASEDirectivityModelParameters",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        cone,
        &[
            ("initWithSubbandParameters:", directivity_init_subbands as usize),
            ("subbandParameters", directivity_subbands as usize),
        ],
    );

    let material = define_class("PHASEMaterial", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(material, &[("initWithEngine:preset:", engine_preset_init as usize)]);

    let medium = define_class("PHASEMedium", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(medium, &[("initWithEngine:preset:", engine_preset_init as usize)]);
}

/// Evaluates `envelope_id` at input value `input` using its stored segments and curve types.
pub(super) fn evaluate_envelope(envelope_id: Id, input: f64) -> f64 {
    let data = ENVELOPES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&envelope_id).cloned());
    let Some(envelope) = data else {
        return input;
    };
    if envelope.segments.is_empty() || input < envelope.start_point.x {
        return envelope.start_point.y;
    }
    let mut previous = envelope.start_point;
    for segment in &envelope.segments {
        if input <= segment.end_point.x {
            let span = segment.end_point.x - previous.x;
            if span <= 0.0 {
                return segment.end_point.y;
            }
            let normalized = ((input - previous.x) / span).clamp(0.0, 1.0);
            let shaped = shape_curve(normalized, segment.curve_type);
            return previous.y + (segment.end_point.y - previous.y) * shaped;
        }
        previous = segment.end_point;
    }
    previous.y
}

/// Computes linear distance attenuation gain for `distance_model` at `distance` meters.
pub(super) fn distance_gain(distance_model: Id, distance: f64) -> f32 {
    if distance_model == 0 {
        return (1.0 / (1.0 + distance.max(0.0))).clamp(0.0, 1.0) as f32;
    }
    let fade_out = distance_fade_out(distance_model, 0);
    if fade_out != 0 {
        let cull = fade_out_cull_distance(fade_out, 0);
        if cull > 0.0 && distance >= cull {
            return 0.0;
        }
    }
    let envelope_class = runtime::class_named("PHASEEnvelopeDistanceModelParameters");
    if envelope_class != 0 && runtime::send(distance_model, "isKindOfClass:", &[envelope_class]) != 0 {
        let envelope = envelope_distance_envelope(distance_model, 0);
        return evaluate_envelope(envelope, distance).clamp(0.0, 1.0) as f32;
    }
    let rolloff = geometric_rolloff(distance_model, 0).max(0.0);
    let base = 1.0 + distance.max(0.0);
    base.powf(-rolloff).clamp(0.0, 1.0) as f32
}

/// Shapes normalized progress `[0, 1]` according to a `PHASECurveType`.
pub(super) fn shape_curve(progress: f64, curve_type: isize) -> f64 {
    let clamped = progress.clamp(0.0, 1.0);
    match curve_type {
        CURVE_LINEAR => clamped,
        CURVE_SQUARED => clamped * clamped,
        CURVE_INVERSE_SQUARED => 1.0 - (1.0 - clamped) * (1.0 - clamped),
        CURVE_CUBED => clamped * clamped * clamped,
        CURVE_INVERSE_CUBED => 1.0 - (1.0 - clamped).powi(3),
        CURVE_SINE => (clamped * 0.5 * PI).sin(),
        CURVE_INVERSE_SINE => 1.0 - (clamped * 0.5 * PI).cos(),
        CURVE_SIGMOID => 0.5 - 0.5 * (clamped * PI).cos(),
        CURVE_INVERSE_SIGMOID => {
            if clamped <= 0.5 {
                0.5 * (clamped * PI).sin()
            } else {
                1.0 - 0.5 * ((1.0 - clamped) * PI).sin()
            }
        }
        CURVE_HOLD => 0.0,
        CURVE_JUMP => 1.0,
        _ => clamped,
    }
}

define_property!(pair_first, pair_set_first, "first", f64, 0.0);
define_property!(pair_second, pair_set_second, "second", f64, 0.0);
define_property!(distance_fade_out, distance_set_fade_out, "fadeOutParameters", id, 0);

extern "C" fn geometric_rolloff(this: Id, _: Sel) -> f64 {
    property_get(this, "rolloffFactor").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn geometric_set_rolloff(this: Id, _: Sel, value: f64) {
    property_set(this, "rolloffFactor", value.max(0.0).to_bits());
}

extern "C" fn subband_frequency(this: Id, _: Sel) -> f64 {
    property_get(this, "frequency").map(f64::from_bits).unwrap_or(1000.0)
}

extern "C" fn subband_set_frequency(this: Id, _: Sel, value: f64) {
    property_set(this, "frequency", value.clamp(20.0, 20_000.0).to_bits());
}

extern "C" fn cardioid_pattern(this: Id, _: Sel) -> f64 {
    property_get(this, "pattern").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn cardioid_set_pattern(this: Id, _: Sel, value: f64) {
    property_set(this, "pattern", value.clamp(0.0, 1.0).to_bits());
}

extern "C" fn cardioid_sharpness(this: Id, _: Sel) -> f64 {
    property_get(this, "sharpness").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn cardioid_set_sharpness(this: Id, _: Sel, value: f64) {
    property_set(this, "sharpness", value.max(1.0).to_bits());
}

extern "C" fn cone_outer_gain(this: Id, _: Sel) -> f64 {
    property_get(this, "outerGain").map(f64::from_bits).unwrap_or(1.0)
}

extern "C" fn cone_set_outer_gain(this: Id, _: Sel, value: f64) {
    property_set(this, "outerGain", value.clamp(0.0, 1.0).to_bits());
}

extern "C" fn pair_init(this: Id, _: Sel, first: f64, second: f64) -> Id {
    property_set(this, "first", first.to_bits());
    property_set(this, "second", second.to_bits());
    this
}

extern "C" fn segment_init(this: Id, _: Sel, end_point: float64x2_t, curve_type: isize) -> Id {
    let end_point = DoublePair::received(end_point);
    SEGMENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(this, SegmentData { end_point, curve_type });
    this
}

fn end_point_of(segment: Id) -> DoublePair {
    SEGMENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&segment))
        .map(|segment| segment.end_point)
        .unwrap_or_default()
}

extern "C" fn segment_end_point(this: Id, _: Sel) -> float64x2_t {
    end_point_of(this).sent()
}

extern "C" fn segment_set_end_point(this: Id, _: Sel, end_point: float64x2_t) {
    let end_point = DoublePair::received(end_point);
    let mut guard = SEGMENTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_insert(SegmentData {
            end_point,
            curve_type: CURVE_LINEAR,
        });
    entry.end_point = end_point;
}

extern "C" fn segment_curve_type(this: Id, _: Sel) -> isize {
    SEGMENTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|segment| segment.curve_type)
        .unwrap_or(CURVE_LINEAR)
}

extern "C" fn segment_set_curve_type(this: Id, _: Sel, curve_type: isize) {
    let mut guard = SEGMENTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard
        .get_or_insert_with(HashMap::new)
        .entry(this)
        .or_insert(SegmentData {
            end_point: DoublePair::default(),
            curve_type,
        });
    entry.curve_type = curve_type;
}

extern "C" fn envelope_init(this: Id, _: Sel, start_point: float64x2_t, segments_array: Id) -> Id {
    let start_point = DoublePair::received(start_point);
    let items = collections::array_items(segments_array);
    let stored_array = collections::array_from(&items);
    property_set_object(this, "segments", stored_array);
    counted::release(stored_array);
    let collected: Vec<SegmentData> = items
        .iter()
        .map(|&item| SegmentData {
            end_point: end_point_of(item),
            curve_type: segment_curve_type(item, 0),
        })
        .collect();
    ENVELOPES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            this,
            EnvelopeData {
                start_point,
                segments: collected,
            },
        );
    this
}

extern "C" fn envelope_evaluate(this: Id, _: Sel, input: f64) -> f64 {
    evaluate_envelope(this, input)
}

extern "C" fn envelope_start_point(this: Id, _: Sel) -> float64x2_t {
    ENVELOPES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|envelope| envelope.start_point)
        .unwrap_or_default()
        .sent()
}

extern "C" fn envelope_segments(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "segments").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

fn make_numeric_pair(first: f64, second: f64) -> Id {
    let pair = runtime::alloc_instance(runtime::class_named("PHASENumericPair"));
    property_set(pair, "first", first.to_bits());
    property_set(pair, "second", second.to_bits());
    counted::autorelease(pair)
}

extern "C" fn envelope_domain(this: Id, _: Sel) -> Id {
    let (low, high) = ENVELOPES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|envelope| {
            let start = envelope.start_point.x;
            let end = envelope.segments.last().map_or(start, |segment| segment.end_point.x);
            (start.min(end), start.max(end))
        })
        .unwrap_or((0.0, 0.0));
    make_numeric_pair(low, high)
}

extern "C" fn envelope_range(this: Id, _: Sel) -> Id {
    let (low, high) = ENVELOPES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|envelope| {
            let mut minimum = envelope.start_point.y;
            let mut maximum = envelope.start_point.y;
            for segment in &envelope.segments {
                minimum = minimum.min(segment.end_point.y);
                maximum = maximum.max(segment.end_point.y);
            }
            (minimum, maximum)
        })
        .unwrap_or((0.0, 0.0));
    make_numeric_pair(low, high)
}

extern "C" fn fade_out_init(this: Id, _: Sel, cull_distance: f64) -> Id {
    property_set(this, "cullDistance", cull_distance.max(1.0).to_bits());
    this
}

extern "C" fn fade_out_cull_distance(this: Id, _: Sel) -> f64 {
    property_get(this, "cullDistance").map(f64::from_bits).unwrap_or(0.0)
}

extern "C" fn geometric_init(this: Id, _: Sel) -> Id {
    property_set(this, "rolloffFactor", 1.0f64.to_bits());
    this
}

extern "C" fn envelope_distance_init(this: Id, _: Sel, envelope: Id) -> Id {
    property_set_object(this, "envelope", envelope);
    this
}

extern "C" fn envelope_distance_envelope(this: Id, _: Sel) -> Id {
    property_get(this, "envelope").unwrap_or(0) as Id
}

extern "C" fn cardioid_subband_init(this: Id, _: Sel) -> Id {
    property_set(this, "frequency", 1000.0f64.to_bits());
    property_set(this, "pattern", 0.0f64.to_bits());
    property_set(this, "sharpness", 1.0f64.to_bits());
    this
}

extern "C" fn cone_subband_init(this: Id, _: Sel) -> Id {
    property_set(this, "frequency", 1000.0f64.to_bits());
    property_set(this, "innerAngle", 360.0f64.to_bits());
    property_set(this, "outerAngle", 360.0f64.to_bits());
    property_set(this, "outerGain", 1.0f64.to_bits());
    this
}

extern "C" fn cone_inner_angle(this: Id, _: Sel) -> f64 {
    property_get(this, "innerAngle").map(f64::from_bits).unwrap_or(360.0)
}

extern "C" fn cone_outer_angle(this: Id, _: Sel) -> f64 {
    property_get(this, "outerAngle").map(f64::from_bits).unwrap_or(360.0)
}

extern "C" fn cone_set_angles(this: Id, _: Sel, inner_angle: f64, outer_angle: f64) {
    let outer = outer_angle.clamp(0.0, 360.0);
    let inner = inner_angle.clamp(0.0, outer);
    property_set(this, "innerAngle", inner.to_bits());
    property_set(this, "outerAngle", outer.to_bits());
}

extern "C" fn directivity_init_subbands(this: Id, _: Sel, subbands: Id) -> Id {
    let stored = collections::array_from(&collections::array_items(subbands));
    property_set_object(this, "subbandParameters", stored);
    counted::release(stored);
    this
}

extern "C" fn directivity_subbands(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "subbandParameters").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn engine_preset_init(this: Id, _: Sel, engine: Id, preset: isize) -> Id {
    property_set(this, "engine", engine as u64);
    property_set(this, "preset", preset as u64);
    this
}
