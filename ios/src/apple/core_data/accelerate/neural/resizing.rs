//! The BNNS resize layer and the crop-and-resize functions, with nearest or linear sampling.
//!
//! Used by `super::register`. Uses `super::filters` for `Filter`, `super::layer_kinds` for `Taps`,
//! `super` for tensors and `loader::symbols`.
//!
//! Images are `[width, height, channels, batch]`. Every operation here is a list of taps.
//!
//! Main parts, in order: sampling one axis, resize, crop-and-resize, its two functions and `register`.

use super::filters::{finish, Filter, FilterParameters, Work};
use super::layer_kinds::{Layer, Taps};
use super::{described, Activation, NdArray, Shape};
use crate::loader::symbols::Registry;

/// `BNNSInterpolationMethodNearest`; linear is 1.
const NEAREST: u32 = 0;

/// Apple's `BNNSLayerParametersResize`.
#[repr(C)]
#[derive(Clone, Copy)]
struct ResizeParameters {
    method: u32,
    input: NdArray,
    output: NdArray,
    align_corners: bool,
}

/// Apple's `BNNSLayerParametersCropResize`.
#[repr(C)]
#[derive(Clone, Copy)]
struct CropParameters {
    normalized_coordinates: bool,
    spatial_scale: f32,
    extrapolation_value: f32,
    /// 1 aligns the corners of the box with those of the output.
    sampling_mode: u32,
    /// Corners height first, corners width first, centres height first, centres width first.
    box_coordinate_mode: u32,
    method: u32,
}

/// The source places and weights that make up position `at`, clamped to the `length` there is.
fn sample(at: f32, length: usize, method: u32) -> [(usize, f32); 2] {
    let last = length as f32 - 1.0;
    let at = at.clamp(0.0, last);
    if method == NEAREST {
        return [(at.round() as usize, 1.0), (0, 0.0)];
    }
    let low = at.floor();
    let part = at - low;
    [(low as usize, 1.0 - part), ((low as usize + 1).min(length - 1), part)]
}

/// Where output position `index` of `made` falls on a source axis of `length`.
fn position(index: usize, made: usize, length: usize, method: u32, align_corners: bool) -> f32 {
    if align_corners && made > 1 {
        index as f32 * (length - 1) as f32 / (made - 1) as f32
    } else if method == NEAREST {
        (index as f32 * length as f32 / made as f32).floor()
    } else {
        (index as f32 + 0.5) * length as f32 / made as f32 - 0.5
    }
}

fn resize_taps(input: &Shape, output: &Shape, method: u32, align_corners: bool) -> Option<Taps> {
    let (width, height) = (input.size(0), input.size(1));
    let (made_width, made_height) = (output.size(0), output.size(1));
    let planes = output.count() / (made_width * made_height);
    (planes == input.count() / (width * height) && method <= 1).then_some(())?;
    let mut taps = Vec::new();
    for plane in 0..planes {
        for y in 0..made_height {
            let rows = sample(position(y, made_height, height, method, align_corners), height, method);
            for x in 0..made_width {
                let columns = sample(position(x, made_width, width, method, align_corners), width, method);
                let target = (plane * made_height + y) * made_width + x;
                for (row, down) in rows {
                    for (column, across) in columns {
                        if down * across != 0.0 {
                            taps.push((target, (plane * height + row) * width + column, down * across));
                        }
                    }
                }
            }
        }
    }
    Some(Taps {
        base: vec![0.0; output.count()],
        taps,
    })
}

/// A box as `(batch entry, left, top, right, bottom)` in input pixels.
fn box_of(values: &[f32], layer: &CropParameters, width: usize, height: usize) -> Option<(usize, [f32; 4])> {
    let (entry, corners) = match values.len() {
        4 => (0, values),
        5 => (values[0].max(0.0) as usize, &values[1..]),
        _ => return None,
    };
    let [a, b, c, d] = [corners[0], corners[1], corners[2], corners[3]];
    let [left, top, right, bottom] = match layer.box_coordinate_mode {
        0 => [b, a, d, c],
        1 => [a, b, c, d],
        2 => [b - d / 2.0, a - c / 2.0, b + d / 2.0, a + c / 2.0],
        3 => [a - c / 2.0, b - d / 2.0, a + c / 2.0, b + d / 2.0],
        _ => return None,
    };
    let (across, down) = if layer.normalized_coordinates {
        ((width - 1) as f32, (height - 1) as f32)
    } else {
        (layer.spatial_scale, layer.spatial_scale)
    };
    Some((entry, [left * across, top * down, right * across, bottom * down]))
}

/// The taps of cutting each box of `roi` out of the input and resizing it to the output's size.
unsafe fn crop_taps(layer: &CropParameters, input: &Shape, roi: *const NdArray, output: &Shape) -> Option<Taps> {
    let (roi, boxes) = described(roi)?;
    (!roi.data.is_null() && layer.method <= 1).then_some(())?;
    let values = boxes.load(roi.data);
    let (width, height, channels) = (input.size(0), input.size(1), input.size(2));
    let (made_width, made_height) = (output.size(0), output.size(1));
    let entries = input.count() / (width * height * channels);
    (output.size(2) == channels).then_some(())?;
    let plane = made_width * made_height * channels;
    let mut made = Taps {
        base: vec![layer.extrapolation_value; output.count()],
        taps: Vec::new(),
    };
    let align = layer.sampling_mode == 1;
    let along = |from: f32, to: f32, index: usize, count: usize| {
        if align {
            from + (to - from) * index as f32 / (count.max(2) - 1) as f32
        } else {
            from + (index as f32 + 0.5) * (to - from) / count as f32 - 0.5
        }
    };
    let inside = |at: f32, length: usize| at >= -0.5 && at <= length as f32 - 0.5;
    for (number, values) in values.chunks(boxes.size(0)).take(output.count() / plane).enumerate() {
        let (entry, [left, top, right, bottom]) = box_of(values, layer, width, height)?;
        (entry < entries).then_some(())?;
        for channel in 0..channels {
            for y in 0..made_height {
                let at_y = along(top, bottom, y, made_height);
                for x in 0..made_width {
                    let at_x = along(left, right, x, made_width);
                    if !inside(at_x, width) || !inside(at_y, height) {
                        continue;
                    }
                    let target = number * plane + (channel * made_height + y) * made_width + x;
                    made.base[target] = 0.0;
                    let base = (entry * channels + channel) * height;
                    for (row, down) in sample(at_y, height, layer.method) {
                        for (column, across) in sample(at_x, width, layer.method) {
                            if down * across != 0.0 {
                                made.taps.push((target, (base + row) * width + column, down * across));
                            }
                        }
                    }
                }
            }
        }
    }
    Some(made)
}

unsafe extern "C" fn create_resize(
    layer: *const ResizeParameters,
    _parameters: *const FilterParameters,
) -> *mut Filter {
    if layer.is_null() {
        return std::ptr::null_mut();
    }
    let layer = layer.read_unaligned();
    finish((|| {
        let (input, output) = (Shape::of(&layer.input)?, Shape::of(&layer.output)?);
        let taps = resize_taps(&input, &output, layer.method, layer.align_corners)?;
        Some(Filter {
            inputs: vec![input],
            output,
            activation: Activation::NONE,
            work: Work::Layer(Box::new(taps)),
        })
    })())
}

unsafe extern "C" fn crop_resize(
    layer: *const CropParameters,
    input: *const NdArray,
    roi: *const NdArray,
    output: *const NdArray,
    _parameters: *const FilterParameters,
) -> i32 {
    let done = (|| {
        let layer = layer.as_ref()?;
        let ((from, input), (to, output)) = (described(input)?, described(output)?);
        (!from.data.is_null() && !to.data.is_null()).then_some(())?;
        let taps = crop_taps(layer, &input, roi, &output)?;
        output.store(to.data, &taps.forward(&[input.load(from.data)])?);
        Some(())
    })();
    if done.is_some() {
        0
    } else {
        -1
    }
}

/// From the gradient of the crops, the gradient of the input they were cut from.
unsafe extern "C" fn crop_resize_backward(
    layer: *const CropParameters,
    input_delta: *const NdArray,
    roi: *const NdArray,
    output_delta: *const NdArray,
    _parameters: *const FilterParameters,
) -> i32 {
    let done = (|| {
        let layer = layer.as_ref()?;
        let ((to, input), (from, output)) = (described(input_delta)?, described(output_delta)?);
        (!to.data.is_null() && !from.data.is_null()).then_some(())?;
        let taps = crop_taps(layer, &input, roi, &output)?;
        let zeros = vec![vec![0.0; input.count()]];
        let made = taps.backward(&[zeros], &[output.load(from.data)])?;
        input.store(to.data, made.inputs.first()?.first()?);
        Some(())
    })();
    if done.is_some() {
        0
    } else {
        -1
    }
}

/// Registers the resizing functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("BNNSFilterCreateLayerResize", create_resize as usize);
    registry.function("BNNSCropResize", crop_resize as usize);
    registry.function("BNNSCropResizeBackward", crop_resize_backward as usize);
}
