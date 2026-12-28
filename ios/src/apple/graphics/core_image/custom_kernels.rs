//! Core Image `CIKernel`, `CIColorKernel`, `CIWarpKernel`, and `CIBlendKernel`.
//!
//! Used by `super::register` and `super::render_target`. Uses `super::{kernel_language,
//! kernel_bitcode, shapes, image, color, kernels, effect, raster, recipe}`, `core_data`,
//! `apple_objects::runtime`, and `apple_system::mach` for ROI callback blocks.
//!
//! Main parts, in order: `KernelProgram` and `BlendMode` types, `register`, kernel constructors,
//! application methods, built-in `CIBlendKernel` factories, and `Effect` implementations.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::color::{rgba_of, values_of};
use super::image::{new_image, recipe_of};
use super::kernel_bitcode::{load_metallib_kernel, names_in_metallib, BitcodeKernel};
use super::kernel_effects::*;
use super::kernel_language::{evaluate_kernel, parse_kernels, ParamKind, ParsedKernel, Value};
use super::kernels::Blend;

use super::recipe::{union, Recipe};
use super::shapes::sampler_of;
use super::{copy_is_self, counted_class};
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::graphics::geometry::Rect;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const CORE_IMAGE_ERROR_DOMAIN: &str = "CIKernelErrorDomain";

/// Which flavor of Core Image kernel an instance represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KernelKind {
    General,
    Color,
    Warp,
    Blend,
}

/// Extended blend operation covering all 42 `CIBlendKernel` built-in modes.
#[derive(Clone, Copy)]
pub(super) enum BuiltinBlend {
    Standard(Blend),
    Clear,
    Source,
    Destination,
    DestinationOver,
    DestinationIn,
    DestinationOut,
    DestinationAtop,
    ExclusiveOr,
    HardMix,
    DarkerColor,
    LighterColor,
}

/// Executable backing program for a `CIKernel` instance.
#[derive(Clone)]
pub(super) enum KernelProgram {
    Source(Arc<ParsedKernel>),
    Bitcode(Arc<BitcodeKernel>),
    BuiltinBlend(BuiltinBlend),
}

/// Stored state for a `CIKernel` or subclass instance.
#[derive(Clone)]
pub(super) struct KernelState {
    pub(super) name: String,
    #[allow(dead_code)]
    pub(super) kind: KernelKind,
    pub(super) program: KernelProgram,
}

/// Owned ROI callback block (`CGRect (^)(int index, CGRect destRect)`).
pub(super) struct RoiBlock(pub(super) usize);

unsafe impl Send for RoiBlock {}
unsafe impl Sync for RoiBlock {}

impl RoiBlock {
    fn copy_from(raw: usize) -> Option<Self> {
        if raw == 0 {
            None
        } else {
            Some(Self(block_copy(raw as *mut BlockHeader) as usize))
        }
    }

    pub(super) fn query(&self, index: i32, rect: Rect) -> Rect {
        let invoke = unsafe { (*(self.0 as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, i32, Rect) -> Rect = unsafe { std::mem::transmute(invoke) };
        call(self.0, index, rect)
    }
}

impl Drop for RoiBlock {
    fn drop(&mut self) {
        if self.0 != 0 {
            block_release(self.0 as *mut BlockHeader);
        }
    }
}

static KERNELS: Mutex<Option<HashMap<Id, KernelState>>> = Mutex::new(None);

/// Registers `CIKernel`, `CIColorKernel`, `CIWarpKernel`, and `CIBlendKernel`.
pub(super) fn register() {
    let base = counted_class("CIKernel");
    class_methods(
        base,
        &[
            ("kernelsWithString:", kernels_with_string as usize),
            ("kernelWithString:", kernel_with_string as usize),
            ("kernelsWithMetalString:error:", kernels_with_metal_string as usize),
            (
                "kernelWithFunctionName:fromMetalLibraryData:error:",
                kernel_from_metallib as usize,
            ),
            (
                "kernelWithFunctionName:fromMetalLibraryData:outputPixelFormat:error:",
                kernel_from_metallib_format as usize,
            ),
            ("kernelNamesFromMetalLibraryData:", kernel_names_from_metallib as usize),
        ],
    );
    methods(
        base,
        &[
            ("name", kernel_name as usize),
            ("setROISelector:", set_roi_selector as usize),
            ("applyWithExtent:roiCallback:arguments:", apply_general as usize),
            ("copyWithZone:", copy_is_self as usize),
        ],
    );

    let color_class = counted_subclass("CIColorKernel", "CIKernel");
    class_methods(color_class, &[("kernelWithString:", color_kernel_with_string as usize)]);
    methods(color_class, &[("applyWithExtent:arguments:", apply_color as usize)]);

    let warp_class = counted_subclass("CIWarpKernel", "CIKernel");
    class_methods(warp_class, &[("kernelWithString:", warp_kernel_with_string as usize)]);
    methods(
        warp_class,
        &[("applyWithExtent:roiCallback:inputImage:arguments:", apply_warp as usize)],
    );

    let blend_class = counted_subclass("CIBlendKernel", "CIColorKernel");
    class_methods(
        blend_class,
        &[
            ("kernelWithString:", blend_kernel_with_string as usize),
            ("componentAdd", blend_component_add as usize),
            ("componentMultiply", blend_component_multiply as usize),
            ("componentMin", blend_component_min as usize),
            ("componentMax", blend_component_max as usize),
            ("clear", blend_clear as usize),
            ("source", blend_source as usize),
            ("destination", blend_destination as usize),
            ("sourceOver", blend_source_over as usize),
            ("destinationOver", blend_destination_over as usize),
            ("sourceIn", blend_source_in as usize),
            ("destinationIn", blend_destination_in as usize),
            ("sourceOut", blend_source_out as usize),
            ("destinationOut", blend_destination_out as usize),
            ("sourceAtop", blend_source_atop as usize),
            ("destinationAtop", blend_destination_atop as usize),
            ("exclusiveOr", blend_exclusive_or as usize),
            ("multiply", blend_multiply as usize),
            ("screen", blend_screen as usize),
            ("overlay", blend_overlay as usize),
            ("darken", blend_darken as usize),
            ("lighten", blend_lighten as usize),
            ("colorDodge", blend_color_dodge as usize),
            ("colorBurn", blend_color_burn as usize),
            ("hardLight", blend_hard_light as usize),
            ("softLight", blend_soft_light as usize),
            ("difference", blend_difference as usize),
            ("exclusion", blend_exclusion as usize),
            ("hue", blend_hue as usize),
            ("saturation", blend_saturation as usize),
            ("color", blend_color as usize),
            ("luminosity", blend_luminosity as usize),
            ("subtract", blend_subtract as usize),
            ("divide", blend_divide as usize),
            ("linearBurn", blend_linear_burn as usize),
            ("linearDodge", blend_linear_dodge as usize),
            ("linearLight", blend_linear_light as usize),
            ("pinLight", blend_pin_light as usize),
            ("vividLight", blend_vivid_light as usize),
            ("hardMix", blend_hard_mix as usize),
            ("darkerColor", blend_darker_color as usize),
            ("lighterColor", blend_lighter_color as usize),
        ],
    );
    methods(
        blend_class,
        &[
            ("applyWithForeground:background:", apply_blend as usize),
            ("applyWithForeground:background:colorSpace:", apply_blend_space as usize),
        ],
    );
}

/// Applies a `CIBlendKernel` object (if any) to premultiplied foreground and background pixels.
pub(super) fn blend_pixels_with_kernel(kernel: Id, front: [f32; 4], back: [f32; 4]) -> [f32; 4] {
    let Some(state) = kernel_of(kernel) else {
        return Blend::SourceOver.mix(front, back);
    };
    match &state.program {
        KernelProgram::BuiltinBlend(mode) => mix_builtin(*mode, front, back),
        KernelProgram::Source(parsed) => {
            evaluate_kernel(parsed, [0.5, 0.5], &[], &[Value::Vec4(front), Value::Vec4(back)]).as_vec4()
        }
        KernelProgram::Bitcode(bitcode) => bitcode
            .evaluate([0.5, 0.5], &[], &[Value::Vec4(front), Value::Vec4(back)])
            .as_vec4(),
    }
}

fn counted_subclass(name: &str, parent: &str) -> Class {
    let class = crate::apple::shared::object::define_class(name, parent, 8);
    counted::count_class(class);
    class
}

pub(super) fn store_kernel(class: Class, state: KernelState) -> Id {
    let object = runtime::alloc_instance(class);
    KERNELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, state);
    if !counted::is_tracked(object) {
        counted::track(object, free_kernel);
    }
    counted::autorelease(object)
}

fn free_kernel(object: Id) {
    if let Some(table) = KERNELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        table.remove(&object);
    }
}

pub(super) fn kernel_of(object: Id) -> Option<KernelState> {
    KERNELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .cloned()
}

fn kind_for_class(class: Class) -> KernelKind {
    let blend = runtime::class_named("CIBlendKernel");
    let color = runtime::class_named("CIColorKernel");
    let warp = runtime::class_named("CIWarpKernel");
    let state = runtime::lock();
    if state.is_subclass(class, blend) {
        KernelKind::Blend
    } else if state.is_subclass(class, color) {
        KernelKind::Color
    } else if state.is_subclass(class, warp) {
        KernelKind::Warp
    } else {
        KernelKind::General
    }
}

fn write_error(error_out: *mut Id, message: &str) {
    if !error_out.is_null() {
        let error = counted::autorelease(extras::error(CORE_IMAGE_ERROR_DOMAIN, 1, message));
        unsafe { *error_out = error };
    }
}

fn make_from_source(class: Class, text: Id, kind: KernelKind, error_out: *mut Id) -> Id {
    let source = string::get(text);
    match parse_kernels(&source) {
        Ok(list) => {
            let first = list.into_iter().next().unwrap();
            if kind == KernelKind::Warp && first.return_components != 2 {
                write_error(error_out, "warp kernel must return vec2");
                return 0;
            }
            if matches!(kind, KernelKind::Color | KernelKind::Blend) && first.return_components != 4 {
                write_error(error_out, "color kernel must return vec4");
                return 0;
            }
            let name = first.name.clone();
            store_kernel(
                class,
                KernelState {
                    name,
                    kind,
                    program: KernelProgram::Source(Arc::new(first)),
                },
            )
        }
        Err(reason) => {
            write_error(error_out, &reason);
            0
        }
    }
}

extern "C" fn kernels_with_string(class: Class, _: Sel, text: Id) -> Id {
    let source = string::get(text);
    let Ok(list) = parse_kernels(&source) else {
        return 0;
    };
    let items: Vec<Id> = list
        .into_iter()
        .map(|parsed| {
            let (target_class, kind) = if parsed.return_components == 2 {
                (runtime::class_named("CIWarpKernel"), KernelKind::Warp)
            } else if parsed.params.iter().any(|param| param.kind == ParamKind::Sampler) {
                (class, KernelKind::General)
            } else {
                (runtime::class_named("CIColorKernel"), KernelKind::Color)
            };
            let name = parsed.name.clone();
            store_kernel(
                target_class,
                KernelState {
                    name,
                    kind,
                    program: KernelProgram::Source(Arc::new(parsed)),
                },
            )
        })
        .collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn kernel_with_string(class: Class, _: Sel, text: Id) -> Id {
    make_from_source(class, text, kind_for_class(class), std::ptr::null_mut())
}

extern "C" fn color_kernel_with_string(class: Class, _: Sel, text: Id) -> Id {
    make_from_source(class, text, KernelKind::Color, std::ptr::null_mut())
}

extern "C" fn warp_kernel_with_string(class: Class, _: Sel, text: Id) -> Id {
    make_from_source(class, text, KernelKind::Warp, std::ptr::null_mut())
}

extern "C" fn blend_kernel_with_string(class: Class, _: Sel, text: Id) -> Id {
    make_from_source(class, text, KernelKind::Blend, std::ptr::null_mut())
}

extern "C" fn kernels_with_metal_string(class: Class, _: Sel, text: Id, error_out: *mut Id) -> Id {
    let source = string::get(text);
    match parse_kernels(&source) {
        Ok(list) => {
            let items: Vec<Id> = list
                .into_iter()
                .map(|parsed| {
                    let kind = kind_for_class(class);
                    let name = parsed.name.clone();
                    store_kernel(
                        class,
                        KernelState {
                            name,
                            kind,
                            program: KernelProgram::Source(Arc::new(parsed)),
                        },
                    )
                })
                .collect();
            counted::autorelease(collections::array_from(&items))
        }
        Err(reason) => {
            write_error(error_out, &reason);
            0
        }
    }
}

extern "C" fn kernel_from_metallib(class: Class, _: Sel, name: Id, library_data: Id, error_out: *mut Id) -> Id {
    let function_name = string::get(name);
    let bytes = data::bytes(library_data);
    match load_metallib_kernel(&bytes, &function_name) {
        Ok(loaded) => store_kernel(
            class,
            KernelState {
                name: function_name,
                kind: kind_for_class(class),
                program: KernelProgram::Bitcode(Arc::new(loaded)),
            },
        ),
        Err(reason) => {
            write_error(error_out, &reason);
            0
        }
    }
}

extern "C" fn kernel_from_metallib_format(
    class: Class,
    selector: Sel,
    name: Id,
    library_data: Id,
    _format: i32,
    error_out: *mut Id,
) -> Id {
    kernel_from_metallib(class, selector, name, library_data, error_out)
}

extern "C" fn kernel_names_from_metallib(_: Class, _: Sel, library_data: Id) -> Id {
    let bytes = data::bytes(library_data);
    let items: Vec<Id> = names_in_metallib(&bytes)
        .into_iter()
        .map(|name| string::make(&name))
        .collect();
    counted::autorelease(collections::array_from(&items))
}

extern "C" fn kernel_name(this: Id, _: Sel) -> Id {
    let name = kernel_of(this).map_or_else(String::new, |state| state.name);
    counted::autorelease(string::make(&name))
}

extern "C" fn set_roi_selector(_this: Id, _: Sel, _selector: Sel) {}

fn bind_arguments(arguments: Id) -> Vec<BoundArg> {
    if arguments == 0 {
        return Vec::new();
    }
    let ui_color = runtime::class_named("UIColor");
    let cg_color = runtime::class_named("CGColor");
    collections::array_items(arguments)
        .into_iter()
        .map(|item| {
            if let Some(sampler) = sampler_of(item) {
                if runtime::is_kind_of(item, runtime::class_named("CISampler")) {
                    BoundArg::Sampler(sampler)
                } else {
                    BoundArg::Image(sampler.recipe)
                }
            } else if collections::is_number(item) {
                BoundArg::Value(Value::Float(collections::number_as_f64(item) as f32))
            } else if let Some(values) = values_of(item) {
                let lanes: Vec<f32> = values.iter().map(|&number| number as f32).collect();
                let value = match lanes.len() {
                    0 => Value::Float(0.0),
                    1 => Value::Float(lanes[0]),
                    2 => Value::Vec2([lanes[0], lanes[1]]),
                    3 => Value::Vec3([lanes[0], lanes[1], lanes[2]]),
                    _ => Value::Vec4([lanes[0], lanes[1], lanes[2], lanes[3]]),
                };
                BoundArg::Value(value)
            } else if let Some(rgba) = rgba_of(item).or_else(|| {
                if runtime::is_kind_of(item, ui_color) || runtime::is_kind_of(item, cg_color) {
                    color_rgba(item)
                } else {
                    None
                }
            }) {
                BoundArg::Value(Value::Vec4(rgba.map(|channel| channel as f32)))
            } else {
                BoundArg::Value(Value::Float(0.0))
            }
        })
        .collect()
}

extern "C" fn apply_general(this: Id, _: Sel, extent: Rect, roi_callback: usize, arguments: Id) -> Id {
    let Some(state) = kernel_of(this) else { return 0 };
    let effect = GeneralKernelEffect {
        extent,
        program: state.program,
        arguments: bind_arguments(arguments),
        roi_block: RoiBlock::copy_from(roi_callback).map(Arc::new),
    };
    new_image(Arc::new(Recipe::Made(Box::new(effect))))
}

extern "C" fn apply_color(this: Id, _: Sel, extent: Rect, arguments: Id) -> Id {
    let Some(state) = kernel_of(this) else { return 0 };
    let effect = ColorKernelEffect {
        extent,
        program: state.program,
        arguments: bind_arguments(arguments),
    };
    new_image(Arc::new(Recipe::Made(Box::new(effect))))
}

extern "C" fn apply_warp(this: Id, _: Sel, extent: Rect, roi_callback: usize, input: Id, arguments: Id) -> Id {
    let Some(state) = kernel_of(this) else { return 0 };
    let Some(recipe) = recipe_of(input) else { return 0 };
    let effect = WarpKernelEffect {
        extent,
        program: state.program,
        input: recipe,
        arguments: bind_arguments(arguments),
        roi_block: RoiBlock::copy_from(roi_callback).map(Arc::new),
    };
    new_image(Arc::new(Recipe::Made(Box::new(effect))))
}

extern "C" fn apply_blend(this: Id, _: Sel, foreground: Id, background: Id) -> Id {
    let Some(state) = kernel_of(this) else { return 0 };
    let Some(front) = recipe_of(foreground) else { return 0 };
    let Some(back) = recipe_of(background) else { return 0 };
    match state.program {
        KernelProgram::BuiltinBlend(blend) => new_image(Arc::new(Recipe::Made(Box::new(BuiltinBlendEffect {
            front,
            back,
            blend,
        })))),
        other => {
            let extent = union(front.extent(), back.extent());
            let effect = ColorKernelEffect {
                extent,
                program: other,
                arguments: vec![BoundArg::Image(front), BoundArg::Image(back)],
            };
            new_image(Arc::new(Recipe::Made(Box::new(effect))))
        }
    }
}

extern "C" fn apply_blend_space(this: Id, selector: Sel, foreground: Id, background: Id, _space: Id) -> Id {
    apply_blend(this, selector, foreground, background)
}
