//! The effect nodes: `AVAudioUnitEQ`, `Reverb`, `Delay`, `Distortion`, `Varispeed` and `TimePitch`.
//!
//! Used by `super::register`. Uses `super::{effects, graph, node_objects}`; the settings are named
//! numbers of the node, so one getter and one setter serve them all.
//!
//! Main parts, in order: registration of the class family, presets, equalizer bands, and the
//! instruments, which are silent here.

use super::effects::{Band, Effect, EffectKind};
use super::graph::{with_node, Kind};
use super::node_objects::{add_mixing, add_single, double, flag, make_node, set_double, set_flag, MIXING};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::stubs;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `preGain` and `wetDryMix` of each `AVAudioUnitDistortionPreset`, as Apple's effect reports them.
const DISTORTIONS: [(f64, f64); 22] = [
    (-0.9, 44.6),
    (-0.3, 100.0),
    (20.0, 100.0),
    (0.4, 100.0),
    (9.9, 100.0),
    (4.5, 100.0),
    (6.5, 100.0),
    (13.2, 100.0),
    (20.0, 100.0),
    (7.2, 62.2),
    (7.2, 100.0),
    (7.2, 100.0),
    (18.0, 100.0),
    (3.8, 100.0),
    (5.8, 100.0),
    (7.8, 100.0),
    (2.4, 100.0),
    (15.3, 100.0),
    (14.6, 100.0),
    (9.9, 100.0),
    (13.9, 100.0),
    (16.6, 100.0),
];

pub(super) fn register() {
    let unit = define_class("AVAudioUnit", "AVAudioNode", 8);
    methods(
        unit,
        &[
            ("name", unit_name as usize),
            ("manufacturerName", maker_name as usize),
            ("version", version as usize),
            ("loadAudioUnitPresetAtURL:error:", no_preset as usize),
        ],
    );
    type_ids::bind_counted_class(unit);
    for (name, bypass) in [
        ("AVAudioUnitEffect", true),
        ("AVAudioUnitTimeEffect", true),
        ("AVAudioUnitGenerator", true),
        ("AVAudioUnitMIDIInstrument", false),
    ] {
        let family = define_class(name, "AVAudioUnit", 8);
        if bypass {
            methods(family, &[("bypass", flag as usize), ("setBypass:", set_flag as usize)]);
        }
        type_ids::bind_counted_class(family);
    }
    let effect = |name: &str, family: &str, init: usize, singles: &[&str]| -> Class {
        let class = define_class(name, family, 8);
        methods(class, &[("init", init)]);
        singles.iter().for_each(|single| add_single(class, single));
        type_ids::bind_counted_class(class);
        class
    };
    let equalizer = effect(
        "AVAudioUnitEQ",
        "AVAudioUnitEffect",
        equalizer_init as usize,
        &["globalGain"],
    );
    methods(
        equalizer,
        &[
            ("initWithNumberOfBands:", equalizer_init_with_bands as usize),
            ("bands", bands as usize),
        ],
    );
    let reverb = effect(
        "AVAudioUnitReverb",
        "AVAudioUnitEffect",
        reverb_init as usize,
        &["wetDryMix"],
    );
    methods(reverb, &[("loadFactoryPreset:", load_room as usize)]);
    let delay = effect(
        "AVAudioUnitDelay",
        "AVAudioUnitEffect",
        delay_init as usize,
        &["feedback", "lowPassCutoff", "wetDryMix"],
    );
    methods(
        delay,
        &[("delayTime", double as usize), ("setDelayTime:", set_double as usize)],
    );
    let distortion = effect(
        "AVAudioUnitDistortion",
        "AVAudioUnitEffect",
        distortion_init as usize,
        &["preGain", "wetDryMix"],
    );
    methods(distortion, &[("loadFactoryPreset:", load_distortion as usize)]);
    effect(
        "AVAudioUnitVarispeed",
        "AVAudioUnitTimeEffect",
        speed_init as usize,
        &["rate"],
    );
    effect(
        "AVAudioUnitTimePitch",
        "AVAudioUnitTimeEffect",
        pitch_init as usize,
        &["rate", "pitch", "overlap"],
    );
    register_band();
    register_sampler();
}

fn make_effect(this: Id, kind: EffectKind, bands: usize, numbers: &[(&'static str, f64)]) -> Id {
    let mut all = vec![("bypass", 0.0)];
    all.extend_from_slice(numbers);
    make_node(this, Kind::Effect(Box::new(Effect::new(kind, bands))), &all)
}

fn set_numbers(this: Id, numbers: &[(&str, f64)]) {
    with_node(this, |node| {
        for &(name, value) in numbers {
            node.numbers.set(name, value);
        }
    });
}

extern "C" fn unit_name(this: Id, _: Sel) -> Id {
    let name = {
        let state = runtime::lock();
        state.class_name(state.class_of(this))
    };
    string::make(name.trim_start_matches("AVAudioUnit"))
}

extern "C" fn maker_name(_: Id, _: Sel) -> Id {
    string::make("Apple")
}

extern "C" fn version(_: Id, _: Sel) -> usize {
    1
}

extern "C" fn no_preset(_: Id, _: Sel, _url: Id, error: *mut Id) -> bool {
    const ERROR_WRONG_FILE: i32 = -10863;
    super::trouble::report(error, ERROR_WRONG_FILE, "sound effect preset files are not read here")
}

// ----- Presets -----

extern "C" fn reverb_init(this: Id, _: Sel) -> Id {
    const MEDIUM_HALL: f64 = 3.0;
    make_effect(
        this,
        EffectKind::Reverb,
        0,
        &[("wetDryMix", 0.5), ("preset", MEDIUM_HALL)],
    )
}

extern "C" fn load_room(this: Id, _: Sel, preset: isize) {
    set_numbers(this, &[("preset", preset as f64)]);
}

extern "C" fn delay_init(this: Id, _: Sel) -> Id {
    const HIGHEST_TONE: f64 = 15_000.0;
    let numbers = [
        ("delayTime", 1.0),
        ("feedback", 50.0),
        ("lowPassCutoff", HIGHEST_TONE),
        ("wetDryMix", 50.0),
    ];
    make_effect(this, EffectKind::Delay, 0, &numbers)
}

extern "C" fn distortion_init(this: Id, _: Sel) -> Id {
    let (gain, mix) = DISTORTIONS[0];
    let numbers = [("preGain", gain), ("wetDryMix", mix), ("preset", 0.0)];
    make_effect(this, EffectKind::Distortion, 0, &numbers)
}

extern "C" fn load_distortion(this: Id, _: Sel, preset: isize) {
    let Some(&(gain, mix)) = DISTORTIONS.get(preset as usize) else {
        return;
    };
    set_numbers(
        this,
        &[("preGain", gain), ("wetDryMix", mix), ("preset", preset as f64)],
    );
}

extern "C" fn speed_init(this: Id, _: Sel) -> Id {
    make_effect(this, EffectKind::Speed, 0, &[("rate", 1.0)])
}

extern "C" fn pitch_init(this: Id, _: Sel) -> Id {
    let numbers = [("rate", 1.0), ("pitch", 0.0), ("overlap", 8.0)];
    make_effect(this, EffectKind::SpeedAndPitch, 0, &numbers)
}

// ----- Equalizer bands -----

extern "C" fn equalizer_init(this: Id, selector: Sel) -> Id {
    equalizer_init_with_bands(this, selector, 1)
}

extern "C" fn equalizer_init_with_bands(this: Id, _: Sel, count: usize) -> Id {
    const MOST_BANDS: usize = 256;
    let count = count.min(MOST_BANDS);
    make_effect(this, EffectKind::Equalizer, count, &[("globalGain", 0.0)]);
    let bands: Vec<Id> = (0..count)
        .map(|index| {
            let band = runtime::alloc_instance(runtime::class_named("AVAudioUnitEQFilterParameters"));
            property_set(band, "equalizer", this as u64);
            property_set(band, "index", index as u64);
            band
        })
        .collect();
    property_set_held(this, "bands", collections::array_from(&bands));
    this
}

extern "C" fn bands(this: Id, _: Sel) -> Id {
    property_get(this, "bands").unwrap_or(0) as Id
}

fn register_band() {
    let band = define_class("AVAudioUnitEQFilterParameters", "NSObject", 8);
    methods(
        band,
        &[
            ("filterType", band_kind as usize),
            ("setFilterType:", set_band_kind as usize),
            ("frequency", band_frequency as usize),
            ("setFrequency:", set_band_frequency as usize),
            ("bandwidth", band_width as usize),
            ("setBandwidth:", set_band_width as usize),
            ("gain", band_gain as usize),
            ("setGain:", set_band_gain as usize),
            ("bypass", band_bypass as usize),
            ("setBypass:", set_band_bypass as usize),
        ],
    );
}

fn with_band<T: Default>(this: Id, work: impl FnOnce(&mut Band) -> T) -> T {
    let index = property_get(this, "index").unwrap_or(0) as usize;
    let equalizer = property_get(this, "equalizer").unwrap_or(0) as Id;
    with_node(equalizer, |node| match &mut node.kind {
        Kind::Effect(effect) => effect.bands.get_mut(index).map(work),
        _ => None,
    })
    .flatten()
    .unwrap_or_default()
}

extern "C" fn band_kind(this: Id, _: Sel) -> isize {
    with_band(this, |band| band.kind as isize)
}

extern "C" fn set_band_kind(this: Id, _: Sel, kind: isize) {
    with_band(this, |band| band.kind = kind as i64);
}

extern "C" fn band_frequency(this: Id, _: Sel) -> f32 {
    with_band(this, |band| band.frequency)
}

extern "C" fn set_band_frequency(this: Id, _: Sel, frequency: f32) {
    with_band(this, |band| band.frequency = finite(frequency, band.frequency));
}

extern "C" fn band_width(this: Id, _: Sel) -> f32 {
    with_band(this, |band| band.width)
}

extern "C" fn set_band_width(this: Id, _: Sel, width: f32) {
    with_band(this, |band| band.width = finite(width, band.width));
}

extern "C" fn band_gain(this: Id, _: Sel) -> f32 {
    with_band(this, |band| band.gain)
}

extern "C" fn set_band_gain(this: Id, _: Sel, gain: f32) {
    with_band(this, |band| band.gain = finite(gain, band.gain));
}

extern "C" fn band_bypass(this: Id, _: Sel) -> bool {
    with_band(this, |band| band.bypass)
}

extern "C" fn set_band_bypass(this: Id, _: Sel, bypass: u8) {
    with_band(this, |band| band.bypass = bypass != 0);
}

/// A number that is not one would stay in a filter's memory for good.
fn finite(wanted: f32, before: f32) -> f32 {
    match wanted.is_finite() {
        true => wanted,
        false => before,
    }
}

// ----- Instruments -----

fn register_sampler() {
    let sampler = define_class("AVAudioUnitSampler", "AVAudioUnitMIDIInstrument", 8);
    let nothing = stubs::return_nothing as usize;
    methods(
        sampler,
        &[
            ("init", sampler_init as usize),
            ("startNote:withVelocity:onChannel:", nothing),
            ("stopNote:onChannel:", nothing),
            ("sendController:withValue:onChannel:", nothing),
            ("sendPitchBend:onChannel:", nothing),
            ("sendPressure:onChannel:", nothing),
            ("sendProgramChange:onChannel:", nothing),
            ("sendProgramChange:bankMSB:bankLSB:onChannel:", nothing),
            (
                "loadSoundBankInstrumentAtURL:program:bankMSB:bankLSB:error:",
                sampler_load as usize,
            ),
            ("loadInstrumentAtURL:error:", sampler_load as usize),
            ("loadAudioFilesAtURLs:error:", sampler_load as usize),
        ],
    );
    for single in ["masterGain", "overallGain", "stereoPan", "globalTuning"] {
        add_single(sampler, single);
    }
    add_mixing(sampler);
    type_ids::bind_counted_class(sampler);
}

extern "C" fn sampler_init(this: Id, _: Sel) -> Id {
    crate::log!("AVAudioUnitSampler: instruments make no sound here yet");
    let mut numbers = MIXING.to_vec();
    numbers.extend(["masterGain", "overallGain", "stereoPan", "globalTuning"].map(|name| (name, 0.0)));
    make_node(this, Kind::Quiet, &numbers)
}

extern "C" fn sampler_load(_: Id, _: Sel, _url: Id) -> bool {
    true
}
