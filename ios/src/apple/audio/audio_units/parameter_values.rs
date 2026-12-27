//! `AUParameter` value access/formatting and AudioToolbox C parameter scaling functions.
//!
//! Used by `super::{parameters, register}` to implement `AUParameter` getters, clamped setters,
//! observer notifications, string formatting/parsing, and `AUParameterValueToLinear` /
//! `AUParameterValueFromLinear` / `AUParameterFormatValue`.
//!
//! Uses `super::parameters::notify_parameter_observers`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::shared::{handler_blocks, object, properties}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: display curve constants, `AudioUnitParameter`, `register`, `AUParameter`
//! Objective-C methods, and C ABI scaling/formatting functions.

use super::parameters::{inherited_block, notify_parameter_observers};
use crate::apple::audio::engine::handle_parameter_range;
use crate::apple::audio::sound::unit_parameter_range;
use crate::apple::core_data::string;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
/// `AudioUnitParameterOptions` that say how a slider's travel maps to values.
const FLAG_DISPLAY_SQUARE_ROOT: u32 = 1 << 16;
const FLAG_DISPLAY_SQUARED: u32 = 2 << 16;
const FLAG_DISPLAY_CUBED: u32 = 3 << 16;
const FLAG_DISPLAY_CUBE_ROOT: u32 = 4 << 16;
const FLAG_DISPLAY_EXPONENTIAL: u32 = 5 << 16;
const FLAG_DISPLAY_LOGARITHMIC: u32 = 1 << 22;
const FLAG_DISPLAY_MASK: u32 = (7 << 16) | FLAG_DISPLAY_LOGARITHMIC;
/// The room Apple promises in the buffer given to `AUParameterFormatValue`, its end mark included.
const FORMAT_BUFFER_BYTES: usize = 32;

#[repr(C)]
struct AudioUnitParameter {
    audio_unit: usize,
    parameter_id: u32,
    scope: u32,
    element: u32,
}

/// Registers `AUParameter` and the C parameter scaling and formatting helpers.
pub(super) fn register(registry: &mut Registry) {
    let parameter = define_class("AUParameter", "AUParameterNode", OBJECT_INSTANCE_SIZE);
    methods(
        parameter,
        &[
            ("minValue", param_min_value as usize),
            ("maxValue", param_max_value as usize),
            ("unit", param_unit as usize),
            ("unitName", param_unit_name as usize),
            ("flags", param_flags as usize),
            ("address", param_address as usize),
            ("valueStrings", param_value_strings as usize),
            ("dependentParameters", param_dependent_parameters as usize),
            ("value", param_value as usize),
            ("setValue:", param_set_value as usize),
            ("setValue:originator:", param_set_value_originator as usize),
            (
                "setValue:originator:atHostTime:",
                param_set_value_originator_time as usize,
            ),
            (
                "setValue:originator:atHostTime:eventType:",
                param_set_value_full as usize,
            ),
            ("stringFromValue:", param_string_from_value as usize),
            ("valueFromString:", param_value_from_string as usize),
        ],
    );
    type_ids::bind_counted_class(parameter);

    registry.function("AUParameterValueToLinear", au_parameter_value_to_linear as usize);
    registry.function("AUParameterValueFromLinear", au_parameter_value_from_linear as usize);
    registry.function("AUParameterFormatValue", au_parameter_format_value as usize);
}

pub(super) extern "C" fn param_min_value(this: Id, _: Sel) -> f32 {
    if let Some(bits) = property_get(this, "minValue") {
        return f32::from_bits(bits as u32);
    }
    0.0
}

pub(super) extern "C" fn param_max_value(this: Id, _: Sel) -> f32 {
    if let Some(bits) = property_get(this, "maxValue") {
        return f32::from_bits(bits as u32);
    }
    1.0
}

pub(super) extern "C" fn param_unit(this: Id, _: Sel) -> u32 {
    property_get(this, "unit").unwrap_or(0) as u32
}

pub(super) extern "C" fn param_unit_name(this: Id, _: Sel) -> Id {
    property_get(this, "unitName").unwrap_or(0) as Id
}

pub(super) extern "C" fn param_flags(this: Id, _: Sel) -> u32 {
    property_get(this, "flags").unwrap_or(0) as u32
}

pub(super) extern "C" fn param_address(this: Id, _: Sel) -> u64 {
    property_get(this, "address").unwrap_or(0)
}

pub(super) extern "C" fn param_value_strings(this: Id, _: Sel) -> Id {
    property_get(this, "valueStrings").unwrap_or(0) as Id
}

pub(super) extern "C" fn param_dependent_parameters(this: Id, _: Sel) -> Id {
    property_get(this, "dependentParameters").unwrap_or(0) as Id
}

extern "C" fn param_value(this: Id, _: Sel) -> f32 {
    let node = property_get(this, "node").unwrap_or(0) as Id;
    if node != 0 {
        let addr = param_address(this, 0) as u32;
        if let Some(live) = crate::apple::audio::engine::read_node_parameter(node, addr) {
            return live;
        }
    }
    let provider = inherited_block(this, "implementorValueProvider");
    if provider != 0 {
        let invoke = unsafe { (*(provider as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id) -> f32 = unsafe { std::mem::transmute(invoke) };
        let provided = call(provider, this);
        handler_blocks::release(provider);
        return provided;
    }
    property_get(this, "value")
        .map(|bits| f32::from_bits(bits as u32))
        .unwrap_or_else(|| param_min_value(this, 0))
}

extern "C" fn param_set_value(this: Id, selector: Sel, value: f32) {
    param_set_value_full(this, selector, value, 0, 0, 0);
}

extern "C" fn param_set_value_originator(this: Id, selector: Sel, value: f32, originator: usize) {
    param_set_value_full(this, selector, value, originator, 0, 0);
}

extern "C" fn param_set_value_originator_time(this: Id, selector: Sel, value: f32, originator: usize, host_time: u64) {
    param_set_value_full(this, selector, value, originator, host_time, 0);
}

extern "C" fn param_set_value_full(this: Id, _: Sel, value: f32, originator: usize, host_time: u64, event_type: u8) {
    property_set(this, "value", u64::from(value.to_bits()));
    let address = param_address(this, 0);
    let node = property_get(this, "node").unwrap_or(0) as Id;
    if node != 0 {
        crate::apple::audio::engine::write_node_parameter(node, address as u32, value);
    }
    let observer = inherited_block(this, "implementorValueObserver");
    if observer != 0 {
        let invoke = unsafe { (*(observer as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id, f32) = unsafe { std::mem::transmute(invoke) };
        call(observer, this, value);
        handler_blocks::release(observer);
    }
    notify_parameter_observers(this, address, value, originator, host_time, u32::from(event_type));
}

fn format_general_six(value: f32) -> String {
    let clean = if value == 0.0 { 0.0f64 } else { f64::from(value) };
    let mut buffer = [0u8; 64];
    let written = unsafe {
        libc::snprintf(
            buffer.as_mut_ptr().cast::<libc::c_char>(),
            buffer.len(),
            c"%.6g".as_ptr(),
            clean,
        )
    };
    let length = if written > 0 {
        (written as usize).min(buffer.len() - 1)
    } else {
        0
    };
    String::from_utf8_lossy(&buffer[..length]).into_owned()
}

extern "C" fn param_string_from_value(this: Id, _: Sel, value_pointer: *const f32) -> Id {
    let block = inherited_block(this, "implementorStringFromValueCallback");
    if block != 0 {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id, *const f32) -> Id = unsafe { std::mem::transmute(invoke) };
        let formatted = call(block, this, value_pointer);
        handler_blocks::release(block);
        if formatted != 0 {
            return formatted;
        }
    }
    let current = if value_pointer.is_null() {
        param_value(this, 0)
    } else {
        unsafe { *value_pointer }
    };
    string::make(&format_general_six(current))
}

extern "C" fn param_value_from_string(this: Id, _: Sel, text: Id) -> f32 {
    let block = inherited_block(this, "implementorValueFromStringCallback");
    if block != 0 {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id, Id) -> f32 = unsafe { std::mem::transmute(invoke) };
        let parsed = call(block, this, text);
        handler_blocks::release(block);
        return parsed;
    }
    0.0
}

fn parameter_range_and_flags(info: *const AudioUnitParameter) -> (f32, f32, u32) {
    if info.is_null() {
        return (0.0, 1.0, 0);
    }
    let parameter = unsafe { &*info };
    let (unit, id) = (parameter.audio_unit, parameter.parameter_id);
    handle_parameter_range(unit, id)
        .or_else(|| unit_parameter_range(unit, id, parameter.scope))
        .unwrap_or((0.0, 1.0, 0))
}

extern "C" fn au_parameter_value_to_linear(value: f32, info: *const AudioUnitParameter) -> f32 {
    let (minimum, maximum, flags) = parameter_range_and_flags(info);
    let span = maximum - minimum;
    if span.abs() < f32::EPSILON {
        return 0.0;
    }
    let linear = ((value - minimum) / span).clamp(0.0, 1.0);
    match flags & FLAG_DISPLAY_MASK {
        FLAG_DISPLAY_LOGARITHMIC if minimum > 0.0 && maximum > minimum => {
            (value.clamp(minimum, maximum) / minimum).ln() / (maximum / minimum).ln()
        }
        FLAG_DISPLAY_SQUARE_ROOT => linear.sqrt(),
        FLAG_DISPLAY_SQUARED => linear * linear,
        FLAG_DISPLAY_CUBED => linear * linear * linear,
        FLAG_DISPLAY_CUBE_ROOT => linear.cbrt(),
        FLAG_DISPLAY_EXPONENTIAL => {
            let low = f64::from(minimum);
            let high = f64::from(maximum);
            let clamped = f64::from(value.clamp(minimum, maximum));
            let floor_ratio = (low - high).exp();
            (((clamped - high).exp() - floor_ratio) / (1.0 - floor_ratio)) as f32
        }
        _ => linear,
    }
}

extern "C" fn au_parameter_value_from_linear(linear: f32, info: *const AudioUnitParameter) -> f32 {
    let (minimum, maximum, flags) = parameter_range_and_flags(info);
    let clamped = linear.clamp(0.0, 1.0);
    match flags & FLAG_DISPLAY_MASK {
        FLAG_DISPLAY_LOGARITHMIC if minimum > 0.0 && maximum > minimum => minimum * (maximum / minimum).powf(clamped),
        FLAG_DISPLAY_SQUARE_ROOT => minimum + (maximum - minimum) * (clamped * clamped),
        FLAG_DISPLAY_SQUARED => minimum + (maximum - minimum) * clamped.sqrt(),
        FLAG_DISPLAY_CUBED => minimum + (maximum - minimum) * clamped.cbrt(),
        FLAG_DISPLAY_CUBE_ROOT => minimum + (maximum - minimum) * (clamped * clamped * clamped),
        FLAG_DISPLAY_EXPONENTIAL => {
            let low = f64::from(minimum);
            let high = f64::from(maximum);
            let ratio = f64::from(clamped);
            let floor_ratio = (low - high).exp();
            (high + (ratio + (1.0 - ratio) * floor_ratio).ln()) as f32
        }
        _ => minimum + (maximum - minimum) * clamped,
    }
}

/// Writes a parameter's value into the caller's 32-byte buffer using Apple's significant-digit rule.
///
/// Without a parameter to describe, Apple writes an empty text.
extern "C" fn au_parameter_format_value(
    value: f64,
    info: *const AudioUnitParameter,
    buffer: *mut libc::c_char,
    digits: u32,
) -> *mut libc::c_char {
    if buffer.is_null() {
        return buffer;
    }
    let mut formatted = if info.is_null() {
        String::new()
    } else if !value.is_finite() {
        if value.is_nan() {
            String::from("nan")
        } else if value.is_sign_negative() {
            String::from("-inf")
        } else {
            String::from("inf")
        }
    } else {
        let (minimum, maximum, flags) = parameter_range_and_flags(info);
        let integer_digits = if (flags & FLAG_DISPLAY_LOGARITHMIC) != 0 {
            if value > 0.0 {
                (value.log10() as i32) + 1
            } else {
                -5
            }
        } else {
            let span = f64::from((maximum - minimum).abs());
            if span > 0.0 {
                (span.log10().floor() as i32) + 1
            } else {
                1
            }
        };
        let precision = (digits as i32 - integer_digits).max(0) as usize;
        format!("{value:.precision$}")
    };
    formatted.truncate(FORMAT_BUFFER_BYTES - 1);
    let bytes = formatted.as_bytes();
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer.cast::<u8>(), bytes.len());
        *buffer.add(bytes.len()) = 0;
    }
    buffer
}
