//! Built-in Apple Audio Unit parameter tables, unit abbreviations, presets, and tail times.
//!
//! Used by `super::{parameters, parameter_values, unit_extensions, unit_presets}`,
//! `crate::apple::audio::engine::handles`, and `crate::apple::audio::sound::unit_controls`.
//!
//! Shares one source of parameter ranges, units, display flags, and defaults across
//! `AUAudioUnit` trees, `AudioUnitGetProperty`, and the `AUParameter*` C helpers.
//!
//! Main parts, in order: `UnitParameterInfo`, per-unit parameter tables, unit name table,
//! factory preset table, and lookup helpers.

/// Static description of one built-in global Audio Unit parameter.
#[derive(Clone, Copy)]
pub(crate) struct UnitParameterInfo {
    pub id: u32,
    pub name: &'static str,
    pub unit: u32,
    /// Full C `AudioUnitParameterInfo.flags` (including `CFNameRelease` bit `0x0800_0000`).
    pub flags: u32,
    pub min: f32,
    pub max: f32,
    pub default: f32,
}

const fn info(
    id: u32,
    name: &'static str,
    unit: u32,
    flags: u32,
    min: f32,
    max: f32,
    default: f32,
) -> UnitParameterInfo {
    UnitParameterInfo {
        id,
        name,
        unit,
        flags,
        min,
        max,
        default,
    }
}

const BANDPASS: &[UnitParameterInfo] = &[
    info(0, "Center Frequency", 8, 0xc8c0_0000, 20.0, 22_050.0, 5000.0),
    info(1, "Bandwidth", 9, 0xc800_0000, 100.0, 12_000.0, 600.0),
];

const DYNAMICS: &[UnitParameterInfo] = &[
    info(0, "Threshold", 13, 0xc800_0000, -100.0, 20.0, -15.0),
    info(1, "Head Room", 13, 0xc800_0000, 0.1, 40.0, 5.6),
    info(2, "Expansion Ratio", 7, 0xc840_0000, 1.0, 50.0, 1.0),
    info(3, "Expansion Threshold", 13, 0xc800_0000, -120.0, 0.0, -100.0),
    info(4, "Attack Time", 4, 0xc840_0000, 0.001, 0.3, 0.05),
    info(5, "Release Time", 4, 0xc840_0000, 0.01, 3.0, 0.03),
    info(6, "Master Gain", 13, 0xc800_0000, -40.0, 40.0, 0.0),
];

const DELAY: &[UnitParameterInfo] = &[
    info(0, "Dry/Wet Mix", 16, 0xc800_0000, 0.0, 100.0, 50.0),
    info(1, "Delay Time", 4, 0xc980_0000, 0.0001, 2.0, 1.0),
    info(2, "Feedback", 3, 0xc800_0000, -99.9, 99.9, 50.0),
    info(3, "Lowpass Cutoff Frequency", 8, 0xc840_0000, 10.0, 22_050.0, 15_000.0),
];

const DISTORTION: &[UnitParameterInfo] = &[
    info(0, "Delay", 24, 0xc891_0000, 0.1, 500.0, 0.1),
    info(1, "Decay", 7, 0xc891_0000, 0.1, 50.0, 1.0),
    info(2, "Delay Mix", 3, 0xc810_0000, 0.0, 100.0, 50.0),
    info(3, "Decimation", 3, 0xc891_0000, 0.0, 100.0, 50.0),
    info(4, "Rounding", 3, 0xc893_0000, 0.0, 100.0, 0.0),
    info(5, "Decimation Mix", 3, 0xc810_0000, 0.0, 100.0, 50.0),
    info(6, "Linear Term", 14, 0xc810_0000, 0.0, 1.0, 1.0),
    info(7, "Squared Term", 14, 0xc810_0000, 0.0, 20.0, 0.0),
    info(8, "Cubic Term", 14, 0xc810_0000, 0.0, 20.0, 0.0),
    info(9, "Polynomial Mix", 3, 0xc810_0000, 0.0, 100.0, 50.0),
    info(10, "Ring Mod Freq1", 8, 0xc8d0_0000, 0.5, 8000.0, 100.0),
    info(11, "Ring Mod Freq2", 8, 0xc8d0_0000, 0.5, 8000.0, 100.0),
    info(12, "Ring Mod Balance", 3, 0xc810_0000, 0.0, 100.0, 50.0),
    info(13, "Ring Mod Mix", 3, 0xc810_0000, 0.0, 100.0, 0.0),
    info(14, "Soft Clip Gain", 13, 0xc810_0000, -80.0, 20.0, -6.0206),
    info(15, "Final Mix", 3, 0xc810_0000, 0.0, 100.0, 50.0),
];

const HIGH_PASS: &[UnitParameterInfo] = &[
    info(0, "Cutoff Frequency", 8, 0xc8c0_0000, 10.0, 22_050.0, 6900.0),
    info(1, "Resonance", 13, 0xc800_0000, -20.0, 40.0, 0.0),
];

const HIGH_SHELF: &[UnitParameterInfo] = &[
    info(0, "Cut Off Frequency", 8, 0xc840_0000, 10_000.0, 22_050.0, 10_000.0),
    info(1, "Gain", 13, 0xc800_0000, -40.0, 40.0, 0.0),
];

const IPOD_EQ: &[UnitParameterInfo] = &[
    info(0, "EQ", 1, 0xc800_0000, -1.0, 58.0, -1.0),
    info(1, "EQ", 1, 0xc800_0000, -1.0, 58.0, -1.0),
    info(2, "EQ", 1, 0xc800_0000, -1.0, 58.0, -1.0),
];

const PEAK_LIMITER: &[UnitParameterInfo] = &[
    info(0, "Attack Time", 4, 0xc940_0000, 0.0005, 0.03, 0.002),
    info(1, "Decay Time", 4, 0xc840_0000, 0.001, 0.04, 0.005),
    info(2, "PreGain", 13, 0xc800_0000, -40.0, 40.0, 0.0),
];

const LOW_PASS: &[UnitParameterInfo] = &[
    info(0, "Cutoff Frequency", 8, 0xc8c0_0000, 10.0, 21_829.5, 6900.0),
    info(1, "Resonance", 13, 0xc800_0000, -20.0, 40.0, 0.0),
];

const LOW_SHELF: &[UnitParameterInfo] = &[
    info(0, "Cutoff Frequency", 8, 0xc840_0000, 10.0, 200.0, 80.0),
    info(1, "Gain", 13, 0xc800_0000, -40.0, 40.0, 0.0),
];

const NEW_PITCH: &[UnitParameterInfo] = &[
    info(1, "Pitch", 9, 0xc880_0000, -2400.0, 2400.0, 0.0),
    info(4, "Overlap", 0, 0xccc0_0000, 3.0, 32.0, 8.0),
    info(6, "Enable Peak Locking", 2, 0xdc00_0000, 0.0, 1.0, 1.0),
    info(7, "Enable Spectral Output", 2, 0xcc00_0000, 0.0, 1.0, 1.0),
];

const PARAMETRIC_EQ: &[UnitParameterInfo] = &[
    info(0, "Center Frequency", 8, 0xc840_0000, 20.0, 21_829.5, 2000.0),
    info(1, "Q", 0, 0xc800_0000, 1.0, 20.0, 10.0),
    info(2, "Gain", 13, 0xc800_0000, -20.0, 20.0, 0.0),
];

const REVERB2: &[UnitParameterInfo] = &[
    info(0, "Dry/Wet Mix", 3, 0xc800_0000, 0.0, 100.0, 50.0),
    info(1, "Gain", 13, 0xc800_0000, -20.0, 20.0, 0.0),
    info(2, "Min Delay Time", 4, 0xc940_0000, 0.0001, 1.0, 0.008),
    info(3, "Max Delay Time", 4, 0xc940_0000, 0.0001, 1.0, 0.05),
    info(4, "Decay Time At 0Hz", 4, 0xc805_0000, 0.001, 20.0, 1.0),
    info(5, "Decay Time At Nyquist", 4, 0xc840_0000, 0.001, 20.0, 1.0),
    info(6, "Randomize Reflections", 0, 0xc900_0000, 1.0, 1000.0, 1.0),
];

const SAMPLE_DELAY: &[UnitParameterInfo] = &[info(0, "Delay Frames", 5, 0xc800_0000, 0.0, 4410.0, 0.0)];

const PITCH: &[UnitParameterInfo] = &[
    info(1, "Pitch", 9, 0xc880_0000, -2400.0, 2400.0, 0.0),
    info(2, "Effect Blend", 16, 0xc880_0000, 0.0, 100.0, 100.0),
    info(3, "Tightness", 3, 0xd800_0000, 0.0, 100.0, 50.0),
    info(4, "Smoothness", 3, 0xd800_0000, 0.0, 100.0, 50.0),
    info(5, "Max Delay", 24, 0xdc00_0000, 20.0, 120.0, 60.0),
    info(6, "Overlap", 0, 0xcc40_0000, 2.0, 20.0, 4.0),
    info(7, "Window Size", 1, 0xdc00_0000, 0.0, 7.0, 1.0),
    info(8, "Peak Locking", 1, 0xcc00_0000, 0.0, 10.0, 2.0),
    info(9, "Peak Detection", 0, 0xcc00_0000, 0.0, 1.0, 0.0),
    info(10, "Peak Threshold", 0, 0xcc40_0000, 1.0, 4.0, 1.25),
    info(11, "Peak Neighbor", 0, 0xcc40_0000, 1.0, 4.0, 1.25),
    info(12, "Transient Sensitivity", 0, 0xcc00_0000, 0.0, 1.0, 0.75),
    info(13, "Transient Weight", 0, 0xdc00_0000, 0.1, 8.0, 1.5),
    info(14, "Transient Threshold", 0, 0xdc40_0000, 0.25, 4.0, 1.0),
    info(15, "Transient Blend", 3, 0xdc00_0000, 0.0, 100.0, 0.0),
    info(16, "Spectral Floor", 25, 0xdc40_0000, 0.0001, 1.0, 1.0),
    info(17, "Frequency Spread", 0, 0xcc40_0000, 1.0, 500.0, 10.0),
    info(18, "Phase Attack", 0, 0xcc40_0000, 0.001, 40.0, 2.0),
    info(19, "Phase Release", 0, 0xcc40_0000, 0.001, 40.0, 4.0),
    info(20, "Phase Decay", 0, 0xcc40_0000, 0.001, 500.0, 4.0),
    info(21, "High Frequency Cutoff", 8, 0xcc40_0000, 10.0, 22_050.0, 2000.0),
    info(22, "Enable Transient Detection", 2, 0xcc00_0000, 0.0, 1.0, 1.0),
    info(23, "Enable Peak Locking", 2, 0xcc00_0000, 0.0, 1.0, 1.0),
    info(24, "Enable Phase Reset", 2, 0xdc00_0000, 0.0, 1.0, 1.0),
];

const SOUND_ISOLATION: &[UnitParameterInfo] = &[
    info(0, "Wet/Dry Mix", 3, 0xc800_0000, -100.0, 100.0, 100.0),
    info(1, "Mode", 1, 0xc800_0000, 0.0, 1.0, 1.0),
];

const SPATIAL_MIXER: &[UnitParameterInfo] = &[
    info(9, "Global Gain", 13, 0xca00_0000, -40.0, 40.0, 0.0),
    info(14, "Reverb Blend", 8, 0xca40_0000, 10.0, 10_000.0, 800.0),
    info(15, "Reverb Width", 21, 0xca00_0000, 0.05, 4.0, 3.0),
    info(16, "Reverb Gain", 13, 0xca00_0000, -18.0, 18.0, 0.0),
    info(17, "Reverb Preset", 1, 0xc800_0000, 0.0, 10.0, 0.0),
    info(18, "Reverb Enable", 2, 0xc800_0000, 0.0, 1.0, 1.0),
    info(19, "Listener Yaw", 15, 0xca00_0000, -180.0, 180.0, 0.0),
    info(20, "Listener Pitch", 15, 0xca00_0000, -90.0, 90.0, 0.0),
    info(21, "Listener Roll", 15, 0xca00_0000, -180.0, 180.0, 0.0),
    info(36, "Listener Position X", 19, 0xca80_0000, -10_000.0, 10_000.0, 0.0),
    info(37, "Listener Position Y", 19, 0xca80_0000, -10_000.0, 10_000.0, 0.0),
    info(38, "Listener Position Z", 19, 0xca80_0000, -10_000.0, 10_000.0, 0.0),
];

const REVERB_PRESETS: &[(isize, &str)] = &[
    (0, "Small Room"),
    (1, "Medium Room"),
    (2, "Large Room"),
    (3, "Medium Hall"),
    (4, "Large Hall"),
    (5, "Plate"),
    (6, "Medium Chamber"),
    (7, "Large Chamber"),
    (8, "Cathedral"),
    (9, "Large Room 2"),
    (10, "Medium Hall 2"),
    (11, "Medium Hall 3"),
    (12, "Large Hall 2"),
];

const fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

/// Returns the built-in global parameters for a system Audio Unit component description.
pub(crate) fn parameters_for_subtype(kind: u32, subtype: u32) -> Vec<UnitParameterInfo> {
    if kind == code(b"aufx") && subtype == code(b"nbeq") {
        let mut list = Vec::with_capacity(41);
        list.push(info(0, "Global Gain", 13, 0xc800_0000, -96.0, 24.0, 0.0));
        for band in 0..8u32 {
            list.push(info(1000 + band, "Bypass Band", 2, 0xc810_0000, 0.0, 1.0, 1.0));
            list.push(info(2000 + band, "Filter Type", 1, 0xd810_0000, 0.0, 10.0, 0.0));
            list.push(info(3000 + band, "Frequency", 8, 0xc810_0000, 10.0, 21_609.0, 1000.0));
            list.push(info(4000 + band, "Gain", 13, 0xc810_0000, -96.0, 24.0, 0.0));
            list.push(info(5000 + band, "Bandwidth", 21, 0xc810_0000, 0.05, 5.0, 0.5));
        }
        return list;
    }
    let slice: &[UnitParameterInfo] = match (kind, subtype) {
        (k, s) if k == code(b"aufx") && s == code(b"bpas") => BANDPASS,
        (k, s) if k == code(b"aufx") && s == code(b"dcmp") => DYNAMICS,
        (k, s) if k == code(b"aufx") && s == code(b"dely") => DELAY,
        (k, s) if k == code(b"aufx") && s == code(b"dist") => DISTORTION,
        (k, s) if k == code(b"aufx") && s == code(b"hpas") => HIGH_PASS,
        (k, s) if k == code(b"aufx") && s == code(b"hshf") => HIGH_SHELF,
        (k, s) if k == code(b"aufx") && s == code(b"ipeq") => IPOD_EQ,
        (k, s) if k == code(b"aufx") && s == code(b"lmtr") => PEAK_LIMITER,
        (k, s) if k == code(b"aufx") && s == code(b"lpas") => LOW_PASS,
        (k, s) if k == code(b"aufx") && s == code(b"lshf") => LOW_SHELF,
        (k, s) if k == code(b"aufx") && s == code(b"nutp") => NEW_PITCH,
        (k, s) if k == code(b"aufx") && s == code(b"pmeq") => PARAMETRIC_EQ,
        (k, s) if k == code(b"aufx") && s == code(b"rvb2") => REVERB2,
        (k, s) if k == code(b"aufx") && s == code(b"sdly") => SAMPLE_DELAY,
        (k, s) if k == code(b"aufx") && s == code(b"tmpt") => PITCH,
        (k, s) if k == code(b"aufx") && s == code(b"vois") => SOUND_ISOLATION,
        (k, s) if k == code(b"aumx") && s == code(b"3dem") => SPATIAL_MIXER,
        _ => &[],
    };
    slice.to_vec()
}

/// Looks up one built-in global parameter by unit kind, subtype, and parameter ID.
pub(crate) fn parameter_info(kind: u32, subtype: u32, id: u32) -> Option<UnitParameterInfo> {
    parameters_for_subtype(kind, subtype)
        .into_iter()
        .find(|entry| entry.id == id)
}

/// Returns the factory presets for a built-in Audio Unit component description.
pub(super) fn factory_presets_for(kind: u32, subtype: u32) -> &'static [(isize, &'static str)] {
    if kind == code(b"aufx") && subtype == code(b"rvb2") {
        REVERB_PRESETS
    } else {
        &[]
    }
}

/// Returns the default `tailTime` for a built-in Audio Unit component description.
pub(super) fn tail_time_for(kind: u32, subtype: u32) -> f64 {
    if kind == code(b"aufx") && subtype == code(b"dely") {
        20.931_569
    } else {
        0.0
    }
}

/// Returns Apple's default unit abbreviation string for an `AudioUnitParameterUnit` code.
pub(super) fn unit_name_for(unit: u32) -> &'static str {
    match unit {
        2 => "T/F",
        3 => "%",
        4 => "Secs",
        5 => "Samps",
        6 | 15 => "°",
        8 => "Hz",
        9 | 20 => "Cents",
        10 => "S-T",
        11 | 12 | 27 => "MIDI",
        13 => "dB",
        14 => "Gain",
        18 => "L/R",
        19 => "Mtrs",
        21 => "8ve",
        22 => "BPM",
        23 => "Beats",
        24 => "msecs",
        _ => "",
    }
}
