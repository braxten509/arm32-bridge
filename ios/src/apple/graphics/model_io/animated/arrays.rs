//! The methods of the animated arrays and the matrix array.
//!
//! Used by `super` (`animated`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn array_init_count(this: Id, _: Sel, element_count: usize) -> Id {
    TRACKS.with(this, |state| state.element_count = element_count);
    this
}

pub(super) extern "C" fn quat_array_init_count(this: Id, _: Sel, element_count: usize) -> Id {
    TRACKS.with(this, |state| {
        state.element_count = element_count;
        state.is_quaternion = true;
    });
    this
}

pub(super) extern "C" fn array_element_count(this: Id, _: Sel) -> usize {
    TRACKS.read(this, |state| state.element_count).unwrap_or(0)
}

pub(super) extern "C" fn scalar_array_set_float(this: Id, _: Sel, values: *const f32, count: usize, time: f64) {
    if values.is_null() {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(values, count) };
    upsert_sample(
        this,
        time,
        slice.iter().map(|&item| f64::from(item)).collect(),
        PRECISION_FLOAT,
        false,
    );
}

pub(super) extern "C" fn scalar_array_set_double(this: Id, _: Sel, values: *const f64, count: usize, time: f64) {
    if values.is_null() {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(values, count) };
    upsert_sample(this, time, slice.to_vec(), PRECISION_DOUBLE, false);
}

pub(super) extern "C" fn scalar_array_get_float_at(
    this: Id,
    _: Sel,
    output: *mut f32,
    max_count: usize,
    time: f64,
) -> usize {
    if output.is_null() {
        return 0;
    }
    let sample = sample_track(this, time, &[]);
    let count = sample.len().min(max_count);
    for (index, &value) in sample.iter().take(count).enumerate() {
        unsafe { *output.add(index) = value as f32 };
    }
    count
}

pub(super) extern "C" fn scalar_array_get_double_at(
    this: Id,
    _: Sel,
    output: *mut f64,
    max_count: usize,
    time: f64,
) -> usize {
    if output.is_null() {
        return 0;
    }
    let sample = sample_track(this, time, &[]);
    let count = sample.len().min(max_count);
    unsafe { std::ptr::copy_nonoverlapping(sample.as_ptr(), output, count) };
    count
}

pub(super) extern "C" fn scalar_array_reset_float(
    this: Id,
    _: Sel,
    values: *const f32,
    values_count: usize,
    times: *const f64,
    times_count: usize,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() || times_count == 0 {
        return;
    }
    let per_sample = values_count / times_count;
    for step in 0..times_count {
        let start = step * per_sample;
        let slice = unsafe { std::slice::from_raw_parts(values.add(start), per_sample) };
        let time = unsafe { *times.add(step) };
        upsert_sample(
            this,
            time,
            slice.iter().map(|&item| f64::from(item)).collect(),
            PRECISION_FLOAT,
            false,
        );
    }
}

pub(super) extern "C" fn scalar_array_reset_double(
    this: Id,
    _: Sel,
    values: *const f64,
    values_count: usize,
    times: *const f64,
    times_count: usize,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() || times_count == 0 {
        return;
    }
    let per_sample = values_count / times_count;
    for step in 0..times_count {
        let start = step * per_sample;
        let slice = unsafe { std::slice::from_raw_parts(values.add(start), per_sample) };
        let time = unsafe { *times.add(step) };
        upsert_sample(this, time, slice.to_vec(), PRECISION_DOUBLE, false);
    }
}

pub(super) extern "C" fn scalar_array_get_float_all(this: Id, _: Sel, output: *mut f32, max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let mut written = 0;
            for sample in &state.samples {
                for &value in sample {
                    if written >= max_count {
                        return written;
                    }
                    unsafe { *output.add(written) = value as f32 };
                    written += 1;
                }
            }
            written
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn scalar_array_get_double_all(this: Id, _: Sel, output: *mut f64, max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let mut written = 0;
            for sample in &state.samples {
                for &value in sample {
                    if written >= max_count {
                        return written;
                    }
                    unsafe { *output.add(written) = value };
                    written += 1;
                }
            }
            written
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn vector3_array_set_float(this: Id, _: Sel, values: *const [f32; 4], count: usize, time: f64) {
    set_packed4_array_float(this, values, count, time, false);
}

pub(super) extern "C" fn vector3_array_set_double(this: Id, _: Sel, values: *const [f64; 4], count: usize, time: f64) {
    set_packed4_array_double(this, values, count, time, false);
}

pub(super) extern "C" fn vector3_array_get_float_at(
    this: Id,
    _: Sel,
    output: *mut [f32; 4],
    max_count: usize,
    time: f64,
) -> usize {
    get_packed4_array_float_at(this, output, max_count, time)
}

pub(super) extern "C" fn vector3_array_get_double_at(
    this: Id,
    _: Sel,
    output: *mut [f64; 4],
    max_count: usize,
    time: f64,
) -> usize {
    get_packed4_array_double_at(this, output, max_count, time)
}

pub(super) extern "C" fn vector3_array_reset_float(
    this: Id,
    _: Sel,
    values: *const [f32; 4],
    values_count: usize,
    times: *const f64,
    times_count: usize,
) {
    reset_packed4_array_float(this, values, values_count, times, times_count, false);
}

pub(super) extern "C" fn vector3_array_reset_double(
    this: Id,
    _: Sel,
    values: *const [f64; 4],
    values_count: usize,
    times: *const f64,
    times_count: usize,
) {
    reset_packed4_array_double(this, values, values_count, times, times_count, false);
}

pub(super) extern "C" fn vector3_array_get_float_all(
    this: Id,
    _: Sel,
    output: *mut [f32; 4],
    max_count: usize,
) -> usize {
    get_packed4_array_float_all(this, output, max_count)
}

pub(super) extern "C" fn vector3_array_get_double_all(
    this: Id,
    _: Sel,
    output: *mut [f64; 4],
    max_count: usize,
) -> usize {
    get_packed4_array_double_all(this, output, max_count)
}

pub(super) extern "C" fn quat_array_set_float(this: Id, _: Sel, values: *const [f32; 4], count: usize, time: f64) {
    set_packed4_array_float(this, values, count, time, true);
}

pub(super) extern "C" fn quat_array_set_double(this: Id, _: Sel, values: *const [f64; 4], count: usize, time: f64) {
    set_packed4_array_double(this, values, count, time, true);
}

pub(super) extern "C" fn quat_array_get_float_at(
    this: Id,
    _: Sel,
    output: *mut [f32; 4],
    max_count: usize,
    time: f64,
) -> usize {
    get_packed4_array_float_at(this, output, max_count, time)
}

pub(super) extern "C" fn quat_array_get_double_at(
    this: Id,
    _: Sel,
    output: *mut [f64; 4],
    max_count: usize,
    time: f64,
) -> usize {
    get_packed4_array_double_at(this, output, max_count, time)
}

pub(super) extern "C" fn quat_array_reset_float(
    this: Id,
    _: Sel,
    values: *const [f32; 4],
    values_count: usize,
    times: *const f64,
    times_count: usize,
) {
    reset_packed4_array_float(this, values, values_count, times, times_count, true);
}

pub(super) extern "C" fn quat_array_reset_double(
    this: Id,
    _: Sel,
    values: *const [f64; 4],
    values_count: usize,
    times: *const f64,
    times_count: usize,
) {
    reset_packed4_array_double(this, values, values_count, times, times_count, true);
}

pub(super) extern "C" fn quat_array_get_float_all(this: Id, _: Sel, output: *mut [f32; 4], max_count: usize) -> usize {
    get_packed4_array_float_all(this, output, max_count)
}

pub(super) extern "C" fn quat_array_get_double_all(this: Id, _: Sel, output: *mut [f64; 4], max_count: usize) -> usize {
    get_packed4_array_double_all(this, output, max_count)
}

pub(super) fn set_packed4_array_float(this: Id, values: *const [f32; 4], count: usize, time: f64, is_quat: bool) {
    if values.is_null() {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(values, count) };
    let flat: Vec<f64> = slice
        .iter()
        .flat_map(|item| item.iter().map(|&lane| f64::from(lane)))
        .collect();
    upsert_sample(this, time, flat, PRECISION_FLOAT, is_quat);
}

pub(super) fn set_packed4_array_double(this: Id, values: *const [f64; 4], count: usize, time: f64, is_quat: bool) {
    if values.is_null() {
        return;
    }
    let slice = unsafe { std::slice::from_raw_parts(values, count) };
    let flat: Vec<f64> = slice.iter().flat_map(|item| item.iter().copied()).collect();
    upsert_sample(this, time, flat, PRECISION_DOUBLE, is_quat);
}

pub(super) fn get_packed4_array_float_at(this: Id, output: *mut [f32; 4], max_count: usize, time: f64) -> usize {
    if output.is_null() {
        return 0;
    }
    let sample = sample_track(this, time, &[]);
    let count = (sample.len() / 4).min(max_count);
    for index in 0..count {
        let base = index * 4;
        unsafe {
            *output.add(index) = [
                sample[base] as f32,
                sample[base + 1] as f32,
                sample[base + 2] as f32,
                sample[base + 3] as f32,
            ];
        }
    }
    count
}

pub(super) fn get_packed4_array_double_at(this: Id, output: *mut [f64; 4], max_count: usize, time: f64) -> usize {
    if output.is_null() {
        return 0;
    }
    let sample = sample_track(this, time, &[]);
    let count = (sample.len() / 4).min(max_count);
    for index in 0..count {
        let base = index * 4;
        unsafe {
            *output.add(index) = [sample[base], sample[base + 1], sample[base + 2], sample[base + 3]];
        }
    }
    count
}

pub(super) fn reset_packed4_array_float(
    this: Id,
    values: *const [f32; 4],
    values_count: usize,
    times: *const f64,
    times_count: usize,
    is_quat: bool,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() || times_count == 0 {
        return;
    }
    let per_sample = values_count / times_count;
    for step in 0..times_count {
        let slice = unsafe { std::slice::from_raw_parts(values.add(step * per_sample), per_sample) };
        let flat: Vec<f64> = slice
            .iter()
            .flat_map(|item| item.iter().map(|&lane| f64::from(lane)))
            .collect();
        upsert_sample(this, unsafe { *times.add(step) }, flat, PRECISION_FLOAT, is_quat);
    }
}

pub(super) fn reset_packed4_array_double(
    this: Id,
    values: *const [f64; 4],
    values_count: usize,
    times: *const f64,
    times_count: usize,
    is_quat: bool,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() || times_count == 0 {
        return;
    }
    let per_sample = values_count / times_count;
    for step in 0..times_count {
        let slice = unsafe { std::slice::from_raw_parts(values.add(step * per_sample), per_sample) };
        let flat: Vec<f64> = slice.iter().flat_map(|item| item.iter().copied()).collect();
        upsert_sample(this, unsafe { *times.add(step) }, flat, PRECISION_DOUBLE, is_quat);
    }
}

pub(super) fn get_packed4_array_float_all(this: Id, output: *mut [f32; 4], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let mut written = 0;
            for sample in &state.samples {
                for chunk in sample.chunks_exact(4) {
                    if written >= max_count {
                        return written;
                    }
                    unsafe {
                        *output.add(written) = [chunk[0] as f32, chunk[1] as f32, chunk[2] as f32, chunk[3] as f32];
                    }
                    written += 1;
                }
            }
            written
        })
        .unwrap_or(0)
}

pub(super) fn get_packed4_array_double_all(this: Id, output: *mut [f64; 4], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let mut written = 0;
            for sample in &state.samples {
                for chunk in sample.chunks_exact(4) {
                    if written >= max_count {
                        return written;
                    }
                    unsafe { *output.add(written) = [chunk[0], chunk[1], chunk[2], chunk[3]] };
                    written += 1;
                }
            }
            written
        })
        .unwrap_or(0)
}

// ----- MDLMatrix4x4Array -----

pub(super) extern "C" fn matrix_array_init(this: Id, _: Sel, element_count: usize) -> Id {
    MATRIX_ARRAYS.set(
        this,
        MatrixArrayState {
            elements: vec![IDENTITY_DOUBLE4X4; element_count],
            precision: PRECISION_UNDEFINED,
        },
    );
    this
}

pub(super) extern "C" fn matrix_array_count(this: Id, _: Sel) -> usize {
    MATRIX_ARRAYS.read(this, |state| state.elements.len()).unwrap_or(0)
}

pub(super) extern "C" fn matrix_array_precision(this: Id, _: Sel) -> usize {
    MATRIX_ARRAYS
        .read(this, |state| state.precision)
        .unwrap_or(PRECISION_UNDEFINED)
}

pub(super) extern "C" fn matrix_array_clear(this: Id, _: Sel) {
    MATRIX_ARRAYS.with(this, |state| {
        for element in &mut state.elements {
            *element = IDENTITY_DOUBLE4X4;
        }
        state.precision = PRECISION_UNDEFINED;
    });
}

pub(super) extern "C" fn matrix_array_set_float(this: Id, _: Sel, values: *const [[f32; 4]; 4], count: usize) {
    if values.is_null() {
        return;
    }
    MATRIX_ARRAYS.with(this, |state| {
        state.precision = PRECISION_FLOAT;
        let copy_count = count.min(state.elements.len());
        for index in 0..copy_count {
            state.elements[index] = float4x4_to_double(unsafe { *values.add(index) });
        }
    });
}

pub(super) extern "C" fn matrix_array_set_double(this: Id, _: Sel, values: *const [[f64; 4]; 4], count: usize) {
    if values.is_null() {
        return;
    }
    MATRIX_ARRAYS.with(this, |state| {
        state.precision = PRECISION_DOUBLE;
        let copy_count = count.min(state.elements.len());
        for index in 0..copy_count {
            state.elements[index] = unsafe { *values.add(index) };
        }
    });
}

pub(super) extern "C" fn matrix_array_get_float(
    this: Id,
    _: Sel,
    output: *mut [[f32; 4]; 4],
    max_count: usize,
) -> usize {
    if output.is_null() {
        return 0;
    }
    MATRIX_ARRAYS
        .read(this, |state| {
            let count = state.elements.len().min(max_count);
            for index in 0..count {
                unsafe { *output.add(index) = double4x4_to_float(state.elements[index]) };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn matrix_array_get_double(
    this: Id,
    _: Sel,
    output: *mut [[f64; 4]; 4],
    max_count: usize,
) -> usize {
    if output.is_null() {
        return 0;
    }
    MATRIX_ARRAYS
        .read(this, |state| {
            let count = state.elements.len().min(max_count);
            for index in 0..count {
                unsafe { *output.add(index) = state.elements[index] };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn matrix_array_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_model("MDLMatrix4x4Array");
    if let Some(state) = MATRIX_ARRAYS.read(this, Clone::clone) {
        MATRIX_ARRAYS.set(cloned, state);
    }
    cloned
}
