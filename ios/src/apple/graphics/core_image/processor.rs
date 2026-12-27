//! Core Image `CIImageProcessorKernel` and its `<CIImageProcessorInput>` and `<CIImageProcessorOutput>` backing classes.
//!
//! Used by `super::register` so apps can run custom CPU pixel processors inside Core Image
//! filter chains. Uses `super::{effect, image, raster, recipe}`, `core_data`, `graphics::geometry`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: format constants, buffer state for processor inputs and outputs,
//! `register`, `CIImageProcessorKernel` class methods, and `Effect` rendering.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::counted_class;
use super::effect::Effect;
use super::image::{new_image, recipe_of};
use super::raster::{to_encoded, to_linear, Area, Raster};
use super::recipe::{covering, is_empty, is_endless, Recipe};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const FORMAT_RGBA8: i32 = 264;
const FORMAT_ARGB8: i32 = 265;
const FORMAT_BGRA8: i32 = 266;
const FORMAT_RGBAF: i32 = 2312;

/// Backing pixel memory handed to a `CIImageProcessorKernel` subclass.
struct ProcessorBuffer {
    region: Rect,
    bytes_per_row: usize,
    format: i32,
    bytes: Vec<u8>,
    roi_tile_index: usize,
    roi_tile_count: usize,
}

/// Recipe effect executing a user `CIImageProcessorKernel` subclass on demand.
struct ProcessorEffect {
    class: Class,
    extent: Rect,
    inputs: Vec<Arc<Recipe>>,
    arguments: Id,
}

unsafe impl Send for ProcessorEffect {}
unsafe impl Sync for ProcessorEffect {}

impl Drop for ProcessorEffect {
    fn drop(&mut self) {
        if self.arguments != 0 {
            counted::release(self.arguments);
        }
    }
}

static BUFFERS: Mutex<Option<HashMap<Id, ProcessorBuffer>>> = Mutex::new(None);

/// Registers `CIImageProcessorKernel`, `_CIImageProcessorInput`, and `_CIImageProcessorOutput`.
pub(super) fn register() {
    let kernel = counted_class("CIImageProcessorKernel");
    class_methods(
        kernel,
        &[
            ("processWithInputs:arguments:output:error:", default_process as usize),
            (
                "processWithInputs:arguments:outputs:error:",
                default_process_outputs as usize,
            ),
            ("roiForInput:arguments:outputRect:", default_roi as usize),
            ("roiTileArrayForInput:arguments:outputRect:", default_roi_tiles as usize),
            ("formatForInputAtIndex:", default_input_format as usize),
            ("outputFormat", default_output_format as usize),
            ("outputFormatAtIndex:arguments:", default_output_format_at as usize),
            ("outputIsOpaque", default_false as usize),
            ("synchronizeInputs", default_true as usize),
            ("applyWithExtent:inputs:arguments:error:", apply_with_extent as usize),
            ("applyWithExtents:inputs:arguments:error:", apply_with_extents as usize),
            (
                "applyWithTiledExtent:inputs:arguments:error:",
                apply_with_tiled_extent as usize,
            ),
        ],
    );

    for class_name in ["_CIImageProcessorInput", "_CIImageProcessorOutput"] {
        let class = counted_class(class_name);
        methods(
            class,
            &[
                ("region", buffer_region as usize),
                ("bytesPerRow", buffer_bytes_per_row as usize),
                ("format", buffer_format as usize),
                ("baseAddress", buffer_base_address as usize),
                ("surface", buffer_null as usize),
                ("pixelBuffer", buffer_null as usize),
                ("metalTexture", buffer_null as usize),
                ("metalCommandBuffer", buffer_null as usize),
                ("digest", buffer_digest as usize),
                ("roiTileIndex", buffer_roi_tile_index as usize),
                ("roiTileCount", buffer_roi_tile_count as usize),
                (
                    "temporaryPixelBufferWithIdentifier:format:width:height:attributes:",
                    buffer_null as usize,
                ),
                (
                    "temporarySurfaceWithIdentifier:format:width:height:",
                    buffer_null as usize,
                ),
            ],
        );
    }
}

fn make_buffer(class_name: &str, buffer: ProcessorBuffer) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class_name));
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, buffer);
    if !counted::is_tracked(object) {
        counted::track(object, free_buffer);
    }
    object
}

fn free_buffer(object: Id) {
    if let Some(table) = BUFFERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        table.remove(&object);
    }
}

fn bytes_per_pixel(format: i32) -> usize {
    match format {
        FORMAT_RGBAF => 16,
        _ => 4,
    }
}

fn pack_raster(raster: &Raster, format: i32, linear: bool) -> Vec<u8> {
    let width = raster.area.width;
    let height = raster.area.height;
    let pixel_bytes = bytes_per_pixel(format);
    let mut output = vec![0u8; width * height * pixel_bytes];
    if width == 0 || height == 0 {
        return output;
    }
    for (row_index, row) in raster.pixels.chunks_exact(width).rev().enumerate() {
        for (column, &pixel) in row.iter().enumerate() {
            let offset = (row_index * width + column) * pixel_bytes;
            if format == FORMAT_RGBAF {
                for (lane, channel) in pixel.iter().enumerate() {
                    output[offset + lane * 4..offset + lane * 4 + 4].copy_from_slice(&channel.to_le_bytes());
                }
            } else {
                let alpha = pixel[3].clamp(0.0, 1.0);
                let encode = |value: f32| {
                    let converted = if linear && alpha > 0.0 {
                        to_encoded((value / alpha).clamp(0.0, 1.0)) * alpha
                    } else {
                        value
                    };
                    (converted.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
                };
                let rgba = [
                    encode(pixel[0]),
                    encode(pixel[1]),
                    encode(pixel[2]),
                    (alpha * 255.0 + 0.5) as u8,
                ];
                let ordered = match format {
                    FORMAT_BGRA8 => [rgba[2], rgba[1], rgba[0], rgba[3]],
                    FORMAT_ARGB8 => [rgba[3], rgba[0], rgba[1], rgba[2]],
                    _ => rgba,
                };
                output[offset..offset + 4].copy_from_slice(&ordered);
            }
        }
    }
    output
}

fn unpack_to_raster(bytes: &[u8], area: Area, format: i32, linear: bool) -> Option<Raster> {
    let mut raster = Raster::new(area)?;
    let width = area.width;
    let height = area.height;
    let pixel_bytes = bytes_per_pixel(format);
    for row in 0..height {
        let raster_row = height - 1 - row;
        for column in 0..width {
            let offset = (row * width + column) * pixel_bytes;
            let pixel = if format == FORMAT_RGBAF {
                let read = |lane: usize| {
                    let start = offset + lane * 4;
                    f32::from_le_bytes([bytes[start], bytes[start + 1], bytes[start + 2], bytes[start + 3]])
                };
                [read(0), read(1), read(2), read(3)]
            } else {
                let raw = [bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]];
                let rgba = match format {
                    FORMAT_BGRA8 => [raw[2], raw[1], raw[0], raw[3]],
                    FORMAT_ARGB8 => [raw[1], raw[2], raw[3], raw[0]],
                    _ => raw,
                };
                let alpha = rgba[3] as f32 / 255.0;
                let decode = |byte: u8| {
                    let value = byte as f32 / 255.0;
                    if linear && alpha > 0.0 {
                        to_linear((value / alpha).clamp(0.0, 1.0)) * alpha
                    } else {
                        value
                    }
                };
                [decode(rgba[0]), decode(rgba[1]), decode(rgba[2]), alpha]
            };
            raster.pixels[raster_row * width + column] = pixel;
        }
    }
    Some(raster)
}

extern "C" fn default_process(_: Class, _: Sel, _inputs: Id, _arguments: Id, _output: Id, _error: *mut Id) -> bool {
    false
}

extern "C" fn default_process_outputs(
    class: Class,
    _: Sel,
    inputs: Id,
    arguments: Id,
    outputs: Id,
    error: *mut Id,
) -> bool {
    let first_output = collections::array_items(outputs).into_iter().next().unwrap_or(0);
    runtime::send(
        class,
        "processWithInputs:arguments:output:error:",
        &[inputs, arguments, first_output, error as usize],
    ) & 0xFF
        != 0
}

extern "C" fn default_roi(_: Class, _: Sel, _input: i32, _arguments: Id, output_rect: Rect) -> Rect {
    output_rect
}

extern "C" fn default_roi_tiles(_: Class, _: Sel, _input: i32, _arguments: Id, output_rect: Rect) -> Id {
    let vector = super::color::new_vector(&[
        output_rect.origin.x,
        output_rect.origin.y,
        output_rect.size.width,
        output_rect.size.height,
    ]);
    counted::autorelease(collections::array_from(&[vector]))
}

extern "C" fn default_input_format(_: Class, _: Sel, _index: i32) -> i32 {
    FORMAT_RGBA8
}

extern "C" fn default_output_format(_: Class, _: Sel) -> i32 {
    FORMAT_RGBA8
}

extern "C" fn default_output_format_at(class: Class, _: Sel, _index: i32, _arguments: Id) -> i32 {
    runtime::send(class, "outputFormat", &[]) as i32
}

extern "C" fn default_false(_: Class, _: Sel) -> bool {
    false
}

extern "C" fn default_true(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn apply_with_extent(class: Class, _: Sel, extent: Rect, inputs: Id, arguments: Id, _error: *mut Id) -> Id {
    let recipes: Vec<Arc<Recipe>> = if inputs != 0 {
        collections::array_items(inputs)
            .into_iter()
            .filter_map(recipe_of)
            .collect()
    } else {
        Vec::new()
    };
    let kept_arguments = if arguments != 0 { counted::retain(arguments) } else { 0 };
    let effect = ProcessorEffect {
        class,
        extent,
        inputs: recipes,
        arguments: kept_arguments,
    };
    new_image(Arc::new(Recipe::Made(Box::new(effect))))
}

extern "C" fn apply_with_extents(
    class: Class,
    selector: Sel,
    extents: Id,
    inputs: Id,
    arguments: Id,
    error: *mut Id,
) -> Id {
    let items = if extents != 0 {
        collections::array_items(extents)
    } else {
        Vec::new()
    };
    let results: Vec<Id> = items
        .into_iter()
        .map(|vector| {
            let values = super::color::values_of(vector).unwrap_or_default();
            let rect = Rect::new(
                values.first().copied().unwrap_or(0.0),
                values.get(1).copied().unwrap_or(0.0),
                values.get(2).copied().unwrap_or(0.0),
                values.get(3).copied().unwrap_or(0.0),
            );
            apply_with_extent(class, selector, rect, inputs, arguments, error)
        })
        .collect();
    counted::autorelease(collections::array_from(&results))
}

extern "C" fn apply_with_tiled_extent(
    class: Class,
    selector: Sel,
    extent: Rect,
    inputs: Id,
    arguments: Id,
    error: *mut Id,
) -> Id {
    apply_with_extent(class, selector, extent, inputs, arguments, error)
}

extern "C" fn buffer_region(this: Id, _: Sel) -> Rect {
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or_else(Rect::default, |buffer| buffer.region)
}

extern "C" fn buffer_bytes_per_row(this: Id, _: Sel) -> usize {
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0, |buffer| buffer.bytes_per_row)
}

extern "C" fn buffer_format(this: Id, _: Sel) -> i32 {
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(FORMAT_RGBA8, |buffer| buffer.format)
}

extern "C" fn buffer_base_address(this: Id, _: Sel) -> *mut u8 {
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
        .map_or(std::ptr::null_mut(), |buffer| buffer.bytes.as_mut_ptr())
}

extern "C" fn buffer_null(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn buffer_digest(this: Id, _: Sel) -> u64 {
    this as u64
}

extern "C" fn buffer_roi_tile_index(this: Id, _: Sel) -> usize {
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(0, |buffer| buffer.roi_tile_index)
}

extern "C" fn buffer_roi_tile_count(this: Id, _: Sel) -> usize {
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map_or(1, |buffer| buffer.roi_tile_count)
}

impl Effect for ProcessorEffect {
    fn extent(&self) -> Rect {
        self.extent
    }

    fn render(&self, area: Area, linear: bool) -> Option<Raster> {
        let out_rect = Rect::new(area.x as f64, area.y as f64, area.width as f64, area.height as f64);
        let out_format = {
            let format = runtime::send(self.class, "outputFormat", &[]) as i32;
            if format == 0 {
                FORMAT_RGBA8
            } else {
                format
            }
        };
        let mut input_objects = Vec::with_capacity(self.inputs.len());
        for (index, recipe) in self.inputs.iter().enumerate() {
            let roi = if let Some(implementation) =
                runtime::imp_for(self.class, runtime::sel("roiForInput:arguments:outputRect:"))
            {
                let query: extern "C" fn(Class, Sel, i32, Id, Rect) -> Rect =
                    unsafe { std::mem::transmute(implementation) };
                query(
                    self.class,
                    runtime::sel("roiForInput:arguments:outputRect:"),
                    index as i32,
                    self.arguments,
                    out_rect,
                )
            } else {
                out_rect
            };
            let input_area = if is_endless(roi) || is_empty(roi) {
                area
            } else {
                covering(roi)
            };
            let input_format = {
                let format = runtime::send(self.class, "formatForInputAtIndex:", &[index]) as i32;
                if format == 0 {
                    FORMAT_RGBA8
                } else {
                    format
                }
            };
            let raster = recipe.render(input_area, linear)?;
            let bytes = pack_raster(&raster, input_format, linear);
            let bytes_per_row = input_area.width * bytes_per_pixel(input_format);
            let input_region = Rect::new(
                input_area.x as f64,
                input_area.y as f64,
                input_area.width as f64,
                input_area.height as f64,
            );
            input_objects.push(make_buffer(
                "_CIImageProcessorInput",
                ProcessorBuffer {
                    region: input_region,
                    bytes_per_row,
                    format: input_format,
                    bytes,
                    roi_tile_index: 0,
                    roi_tile_count: 1,
                },
            ));
        }
        let inputs_array = collections::array_from(&input_objects);
        // Validate output dimensions against the raster pixel limit before allocating output bytes.
        let _ = Raster::new(area)?;
        let pixel_bytes = bytes_per_pixel(out_format);
        let output_bytes_per_row = area.width.checked_mul(pixel_bytes)?;
        let output_len = output_bytes_per_row.checked_mul(area.height)?;
        let mut output_storage = Vec::new();
        output_storage.try_reserve_exact(output_len).ok()?;
        output_storage.resize(output_len, 0u8);
        let output_object = make_buffer(
            "_CIImageProcessorOutput",
            ProcessorBuffer {
                region: out_rect,
                bytes_per_row: output_bytes_per_row,
                format: out_format,
                bytes: output_storage,
                roi_tile_index: 0,
                roi_tile_count: 1,
            },
        );
        let mut error_slot: Id = 0;
        let succeeded = runtime::send(
            self.class,
            "processWithInputs:arguments:output:error:",
            &[
                inputs_array,
                self.arguments,
                output_object,
                &mut error_slot as *mut Id as usize,
            ],
        ) & 0xFF
            != 0;
        let output_bytes = if succeeded {
            BUFFERS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_ref()
                .and_then(|table| table.get(&output_object))
                .map(|buffer| buffer.bytes.clone())
        } else {
            None
        };
        counted::release(inputs_array);
        for item in input_objects {
            counted::release(item);
        }
        counted::release(output_object);
        let bytes = output_bytes?;
        unpack_to_raster(&bytes, area, out_format, linear)
    }
}
