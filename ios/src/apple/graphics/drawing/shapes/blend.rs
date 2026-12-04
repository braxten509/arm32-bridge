//! PDF separable, non-separable, and Quartz Porter-Duff blend mode compositing.
//!
//! Used by `drawing/mod.rs` during pixel blending and transparency-layer compositing. Uses
//! `drawing::over` for default source-over blending.
//!
//! Main parts, in order: `CGBlendMode` constants, drawing-internal `composite()` and
//! `clear_source_counts()`, and `blend_colours()` implementing PDF 32000 11.3.5 formulas.

use super::super::over;

pub const BLEND_NORMAL: i32 = 0;
const BLEND_MULTIPLY: i32 = 1;
const BLEND_SCREEN: i32 = 2;
const BLEND_OVERLAY: i32 = 3;
const BLEND_DARKEN: i32 = 4;
const BLEND_LIGHTEN: i32 = 5;
const BLEND_COLOR_DODGE: i32 = 6;
const BLEND_COLOR_BURN: i32 = 7;
const BLEND_SOFT_LIGHT: i32 = 8;
const BLEND_HARD_LIGHT: i32 = 9;
const BLEND_DIFFERENCE: i32 = 10;
const BLEND_EXCLUSION: i32 = 11;
const BLEND_HUE: i32 = 12;
const BLEND_SATURATION: i32 = 13;
const BLEND_COLOR: i32 = 14;
const BLEND_LUMINOSITY: i32 = 15;
pub const BLEND_CLEAR: i32 = 16;
pub const BLEND_COPY: i32 = 17;
const BLEND_SOURCE_IN: i32 = 18;
const BLEND_SOURCE_OUT: i32 = 19;
const BLEND_SOURCE_ATOP: i32 = 20;
const BLEND_DESTINATION_OVER: i32 = 21;
const BLEND_DESTINATION_IN: i32 = 22;
const BLEND_DESTINATION_OUT: i32 = 23;
const BLEND_DESTINATION_ATOP: i32 = 24;
const BLEND_XOR: i32 = 25;
const BLEND_PLUS_DARKER: i32 = 26;
const BLEND_PLUS_LIGHTER: i32 = 27;

/// `source` drawn on `destination` (both premultiplied RGBA) with CGBlendMode `mode`: the
/// PDF blend formulas for the separable (1-11) and non-separable (12-15)
/// modes, composited source-over, and Quartz's documented Porter-Duff ones
/// (16-27). An unknown mode is normal.
pub(in crate::apple::graphics::drawing) fn composite(mode: i32, source: [f32; 4], destination: [f32; 4]) -> [f32; 4] {
    let (source_alpha, destination_alpha) = (source[3], destination[3]);
    let porter_duff = |source_factor: f32, destination_factor: f32| {
        [0, 1, 2, 3].map(|i| source[i] * source_factor + destination[i] * destination_factor)
    };
    match mode {
        BLEND_CLEAR => [0.0; 4],
        BLEND_COPY => source,
        BLEND_SOURCE_IN => porter_duff(destination_alpha, 0.0),
        BLEND_SOURCE_OUT => porter_duff(1.0 - destination_alpha, 0.0),
        BLEND_SOURCE_ATOP => porter_duff(destination_alpha, 1.0 - source_alpha),
        BLEND_DESTINATION_OVER => porter_duff(1.0 - destination_alpha, 1.0),
        BLEND_DESTINATION_IN => porter_duff(0.0, source_alpha),
        BLEND_DESTINATION_OUT => porter_duff(0.0, 1.0 - source_alpha),
        BLEND_DESTINATION_ATOP => porter_duff(1.0 - destination_alpha, source_alpha),
        BLEND_XOR => porter_duff(1.0 - destination_alpha, 1.0 - source_alpha),
        // Plus darker: MAX(0, 1 - ((1 - D) + (1 - S))); plus lighter: MIN(1, S + D).
        BLEND_PLUS_DARKER => [0, 1, 2, 3].map(|i| (source[i] + destination[i] - 1.0).max(0.0)),
        BLEND_PLUS_LIGHTER => [0, 1, 2, 3].map(|i| (source[i] + destination[i]).min(1.0)),
        BLEND_MULTIPLY..=BLEND_LUMINOSITY => {
            let straight = |color: [f32; 4]| {
                if color[3] > 0.0 {
                    [color[0] / color[3], color[1] / color[3], color[2] / color[3]]
                } else {
                    [0.0; 3]
                }
            };
            let mixed = blend_colours(mode, straight(destination), straight(source));
            let rgb = [0, 1, 2].map(|i| {
                (1.0 - destination_alpha) * source[i]
                    + (1.0 - source_alpha) * destination[i]
                    + source_alpha * destination_alpha * mixed[i]
            });
            [
                rgb[0],
                rgb[1],
                rgb[2],
                source_alpha + destination_alpha - source_alpha * destination_alpha,
            ]
        }
        _ => over(source, destination),
    }
}

/// Whether a clear source pixel changes what is under it in `mode` (copy,
/// source in/out, destination in/atop, plus darker): then clear parts of a
/// drawing count, not just its coloured ones.
pub(in crate::apple::graphics::drawing) fn clear_source_counts(mode: i32) -> bool {
    matches!(
        mode,
        BLEND_COPY
            | BLEND_SOURCE_IN
            | BLEND_SOURCE_OUT
            | BLEND_DESTINATION_IN
            | BLEND_DESTINATION_ATOP
            | BLEND_PLUS_DARKER
    )
}

/// B(Cb, Cs): the backdrop and source colours (straight) mixed by a
/// separable or non-separable blend mode (PDF 32000 11.3.5).
fn blend_colours(mode: i32, backdrop: [f32; 3], source: [f32; 3]) -> [f32; 3] {
    fn hard_light(backdrop_channel: f32, source_channel: f32) -> f32 {
        if source_channel <= 0.5 {
            backdrop_channel * 2.0 * source_channel
        } else {
            let shifted = 2.0 * source_channel - 1.0;
            backdrop_channel + shifted - backdrop_channel * shifted
        }
    }
    fn soft_light(backdrop_channel: f32, source_channel: f32) -> f32 {
        if source_channel <= 0.5 {
            backdrop_channel - (1.0 - 2.0 * source_channel) * backdrop_channel * (1.0 - backdrop_channel)
        } else {
            let curve = if backdrop_channel <= 0.25 {
                ((16.0 * backdrop_channel - 12.0) * backdrop_channel + 4.0) * backdrop_channel
            } else {
                backdrop_channel.sqrt()
            };
            backdrop_channel + (2.0 * source_channel - 1.0) * (curve - backdrop_channel)
        }
    }
    let luminance_of = |color: [f32; 3]| 0.3 * color[0] + 0.59 * color[1] + 0.11 * color[2];
    let set_luminance = |color: [f32; 3], target_luminance: f32| {
        let shift = target_luminance - luminance_of(color);
        let shifted = color.map(|channel| channel + shift);
        let (luminance, lowest, highest) = (
            luminance_of(shifted),
            shifted[0].min(shifted[1]).min(shifted[2]),
            shifted[0].max(shifted[1]).max(shifted[2]),
        );
        shifted.map(|channel| {
            if lowest < 0.0 {
                luminance + (channel - luminance) * luminance / (luminance - lowest)
            } else if highest > 1.0 {
                luminance + (channel - luminance) * (1.0 - luminance) / (highest - luminance)
            } else {
                channel
            }
        })
    };
    let saturation_of = |color: [f32; 3]| color[0].max(color[1]).max(color[2]) - color[0].min(color[1]).min(color[2]);
    let set_saturation = |color: [f32; 3], target_saturation: f32| {
        let mut order = [0, 1, 2];
        order.sort_by(|&first, &second| color[first].total_cmp(&color[second]));
        let [min_index, mid_index, max_index] = order;
        let mut out = [0.0; 3];
        if color[max_index] > color[min_index] {
            out[mid_index] =
                (color[mid_index] - color[min_index]) * target_saturation / (color[max_index] - color[min_index]);
            out[max_index] = target_saturation;
        }
        out
    };
    let each = |combine: fn(f32, f32) -> f32| [0, 1, 2].map(|i| combine(backdrop[i], source[i]));
    match mode {
        BLEND_MULTIPLY => each(|backdrop_channel, source_channel| backdrop_channel * source_channel),
        BLEND_SCREEN => each(|backdrop_channel, source_channel| {
            backdrop_channel + source_channel - backdrop_channel * source_channel
        }),
        BLEND_OVERLAY => each(|backdrop_channel, source_channel| hard_light(source_channel, backdrop_channel)),
        BLEND_DARKEN => each(f32::min),
        BLEND_LIGHTEN => each(f32::max),
        BLEND_COLOR_DODGE => each(|backdrop_channel, source_channel| {
            if backdrop_channel <= 0.0 {
                0.0
            } else if source_channel >= 1.0 {
                1.0
            } else {
                (backdrop_channel / (1.0 - source_channel)).min(1.0)
            }
        }),
        BLEND_COLOR_BURN => each(|backdrop_channel, source_channel| {
            if backdrop_channel >= 1.0 {
                1.0
            } else if source_channel <= 0.0 {
                0.0
            } else {
                1.0 - ((1.0 - backdrop_channel) / source_channel).min(1.0)
            }
        }),
        BLEND_SOFT_LIGHT => each(soft_light),
        BLEND_HARD_LIGHT => each(hard_light),
        BLEND_DIFFERENCE => each(|backdrop_channel, source_channel| (backdrop_channel - source_channel).abs()),
        BLEND_EXCLUSION => each(|backdrop_channel, source_channel| {
            backdrop_channel + source_channel - 2.0 * backdrop_channel * source_channel
        }),
        BLEND_HUE => set_luminance(set_saturation(source, saturation_of(backdrop)), luminance_of(backdrop)),
        BLEND_SATURATION => set_luminance(set_saturation(backdrop, saturation_of(source)), luminance_of(backdrop)),
        BLEND_COLOR => set_luminance(source, luminance_of(backdrop)),
        _ => set_luminance(backdrop, luminance_of(source)),
    }
}
