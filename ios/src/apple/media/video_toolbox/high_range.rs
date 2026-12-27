//! HDR per-frame metadata: how bright each frame of high dynamic range video is.
//!
//! Used by `super::register`. Uses `super::pictures`, `crate::apple::media::core_video` and
//! `crate::apple::shared::{held, type_ids}`.
//!
//! Main parts, in order: the signal curves, the light levels, `register`, and the session calls.

use super::converters::PARAMETER_WRONG;
use super::pictures::{self, Picture};
use crate::apple::core_data::{data, string};
use crate::apple::media::core_video::{attach_named, attachment_named};
use crate::apple::shared::held::Kind;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const TRANSFER_KEY: &str = "CVImageBufferTransferFunction";
const LIGHT_LEVEL_KEY: &str = "ContentLightLevelInfo";
/// `kCVAttachmentMode_ShouldPropagate`.
const PROPAGATES: u32 = 1;

/// What light a signal value of `0.0..=1.0` stands for, in nits.
#[derive(Clone, Copy)]
enum Curve {
    /// SMPTE ST 2084, the perceptual quantizer.
    Quantizer,
    /// ITU-R BT.2100 hybrid log-gamma on a 1000 nit screen.
    HybridLog,
    Standard,
}

fn nits(curve: Curve, signal: f32) -> f32 {
    match curve {
        Curve::Quantizer => {
            let powered = signal.powf(32.0 / 2523.0);
            let rise = (powered - 0.8359375).max(0.0);
            10_000.0 * (rise / (2413.0 / 128.0 - 18.6875 * powered)).powf(16384.0 / 2610.0)
        }
        Curve::HybridLog => {
            let scene = if signal <= 0.5 {
                signal * signal / 3.0
            } else {
                (((signal - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0
            };
            1000.0 * scene.powf(1.2)
        }
        Curve::Standard => 100.0 * signal.powf(2.4),
    }
}

/// The brightest pixel and the average one, each by its strongest colour.
fn light_levels(picture: &Picture, curve: Curve) -> (u16, u16) {
    let table: Vec<f32> = (0..=255u8).map(|value| nits(curve, f32::from(value) / 255.0)).collect();
    let mut brightest = 0.0f32;
    let mut sum = 0.0f64;
    for pixel in picture.rgba.chunks_exact(4) {
        let light = table[usize::from(pixel[0].max(pixel[1]).max(pixel[2]))];
        brightest = brightest.max(light);
        sum += f64::from(light);
    }
    let count = (picture.width * picture.height).max(1);
    (brightest.round() as u16, (sum / count as f64).round() as u16)
}

struct Session;

static SESSIONS: Kind<Session> = Kind::new("VTHDRPerFrameMetadataGenerationSession");

/// Registers the metadata generation functions.
pub(super) fn register(registry: &mut Registry) {
    SESSIONS.define();
    for (name, function) in [
        ("VTHDRPerFrameMetadataGenerationSessionGetTypeID", type_id as usize),
        ("VTHDRPerFrameMetadataGenerationSessionCreate", create as usize),
        ("VTHDRPerFrameMetadataGenerationSessionAttachMetadata", attach as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn type_id() -> usize {
    type_ids::register(SESSIONS.class())
}

unsafe extern "C" fn create(_allocator: usize, frames_per_second: f32, _options: Id, out: *mut Id) -> i32 {
    if out.is_null() || frames_per_second.is_nan() || frames_per_second <= 0.0 {
        return PARAMETER_WRONG;
    }
    *out = SESSIONS.make(Session);
    0
}

/// Attaches the frame's content light level: brightest and average nits, big-endian, as video
/// streams carry it.
extern "C" fn attach(session: Id, buffer: Id, _scene_change: bool) -> i32 {
    if SESSIONS.value(session).is_none() {
        return PARAMETER_WRONG;
    }
    let Some(picture) = pictures::read(buffer) else {
        return PARAMETER_WRONG;
    };
    let name = attachment_named(buffer, TRANSFER_KEY)
        .filter(|&value| string::is_string(value))
        .map(string::get)
        .unwrap_or_default();
    let curve = if name.contains("2084") {
        Curve::Quantizer
    } else if name.contains("HLG") {
        Curve::HybridLog
    } else {
        Curve::Standard
    };
    let (brightest, average) = light_levels(&picture, curve);
    let [first, second] = brightest.to_be_bytes();
    let [third, fourth] = average.to_be_bytes();
    let value = data::make(&[first, second, third, fourth]);
    attach_named(buffer, LIGHT_LEVEL_KEY, value, PROPAGATES);
    counted::release(value);
    0
}
