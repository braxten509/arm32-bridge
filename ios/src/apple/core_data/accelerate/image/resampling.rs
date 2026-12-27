//! Resampling kernels: Lanczos by default or a program's own function, and `ResamplingFilter`.
//!
//! Used by `super::geometry` and `super::register`. Uses `loader::symbols`.
//!
//! A filter is plain memory, so a program may also keep one in a buffer of its own.
//!
//! Main parts, in order: `Filter`, its weights, the functions that make filters, and `register`.

use super::{HIGH_QUALITY_RESAMPLING, NO_ERROR, NULL_POINTER_ARGUMENT};
use crate::loader::symbols::Registry;

/// `void (*)(const float *positions, float *weights, unsigned long count, void *userData)`.
type KernelFunction = extern "C" fn(*const f32, *mut f32, usize, usize);

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Filter {
    /// Destination pixels per source pixel.
    pub(super) scale: f32,
    /// How far the kernel reaches, in source pixels at a scale of one or more.
    radius: f32,
    function: Option<KernelFunction>,
    user_data: usize,
}

impl Filter {
    /// Lanczos with three lobes, or five for high quality.
    pub(super) fn lanczos(scale: f32, flags: u32) -> Filter {
        Filter {
            scale,
            radius: if flags & HIGH_QUALITY_RESAMPLING != 0 { 5.0 } else { 3.0 },
            function: None,
            user_data: 0,
        }
    }

    /// Shrinking widens the kernel so every source pixel counts.
    fn stretch(&self) -> f32 {
        self.scale.abs().clamp(1.0e-4, 1.0)
    }

    pub(super) fn reach(&self) -> f32 {
        self.radius / self.stretch()
    }

    /// The first source index near `center` and the weights from there, adding up to one.
    ///
    /// `center` counts so that pixel `i` has its middle at `i`.
    pub(super) fn weights(&self, center: f32, weights: &mut Vec<f32>) -> isize {
        let reach = self.reach();
        let first = (center - reach).ceil();
        let count = ((center + reach).floor() - first) as usize + 1;
        let stretch = self.stretch();
        weights.clear();
        weights.extend((0..count).map(|index| (first + index as f32 - center) * stretch));
        match self.function {
            Some(function) => {
                let positions = weights.clone();
                function(positions.as_ptr(), weights.as_mut_ptr(), count, self.user_data);
            }
            None => {
                let lobes = self.radius;
                for weight in weights.iter_mut() {
                    *weight = lanczos(*weight, lobes);
                }
            }
        }
        let total: f32 = weights.iter().sum();
        if total.abs() > 1.0e-6 {
            weights.iter_mut().for_each(|weight| *weight /= total);
        }
        first as isize
    }
}

fn lanczos(x: f32, lobes: f32) -> f32 {
    if x.abs() < 1.0e-6 {
        return 1.0;
    }
    if x.abs() >= lobes {
        return 0.0;
    }
    let angle = std::f32::consts::PI * x;
    lobes * angle.sin() * (angle / lobes).sin() / (angle * angle)
}

extern "C" fn new_filter(scale: f32, flags: u32) -> *mut Filter {
    Box::into_raw(Box::new(Filter::lanczos(scale, flags)))
}

unsafe extern "C" fn destroy_filter(filter: *mut Filter) {
    if !filter.is_null() {
        drop(Box::from_raw(filter));
    }
}

extern "C" fn filter_size(_scale: f32, _function: usize, _width: f32, _flags: u32) -> usize {
    size_of::<Filter>()
}

unsafe extern "C" fn filter_for_function(
    filter: *mut Filter,
    scale: f32,
    function: Option<KernelFunction>,
    width: f32,
    user_data: usize,
    flags: u32,
) -> isize {
    if filter.is_null() {
        return NULL_POINTER_ARGUMENT;
    }
    let mut made = Filter::lanczos(scale, flags);
    if function.is_some() {
        (made.radius, made.function, made.user_data) = (width, function, user_data);
    }
    filter.write_unaligned(made);
    NO_ERROR
}

/// How many source pixels past a region's edge the filter reads.
unsafe extern "C" fn filter_extent(filter: *const Filter, _flags: u32) -> usize {
    if filter.is_null() {
        return 0;
    }
    filter.read_unaligned().reach().ceil() as usize
}

/// Registers the resampling filter functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("vImageNewResamplingFilter", new_filter as usize);
    registry.function("vImageDestroyResamplingFilter", destroy_filter as usize);
    registry.function("vImageGetResamplingFilterSize", filter_size as usize);
    registry.function(
        "vImageNewResamplingFilterForFunctionUsingBuffer",
        filter_for_function as usize,
    );
    registry.function("vImageGetResamplingFilterExtent", filter_extent as usize);
}
