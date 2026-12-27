//! The methods of the animated scalars, vectors and matrices.
//!
//! Used by `super` (`animated`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn scalar_set_float(this: Id, _: Sel, value: f32, time: f64) {
    upsert_sample(this, time, vec![f64::from(value)], PRECISION_FLOAT, false);
}

pub(super) extern "C" fn scalar_set_double(this: Id, _: Sel, value: f64, time: f64) {
    upsert_sample(this, time, vec![value], PRECISION_DOUBLE, false);
}

pub(super) extern "C" fn scalar_float_at(this: Id, _: Sel, time: f64) -> f32 {
    sample_track(this, time, &[0.0])[0] as f32
}

pub(super) extern "C" fn scalar_double_at(this: Id, _: Sel, time: f64) -> f64 {
    sample_track(this, time, &[0.0])[0]
}

pub(super) extern "C" fn scalar_reset_float(this: Id, _: Sel, values: *const f32, times: *const f64, count: usize) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let value = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(this, time, vec![f64::from(value)], PRECISION_FLOAT, false);
    }
}

pub(super) extern "C" fn scalar_reset_double(this: Id, _: Sel, values: *const f64, times: *const f64, count: usize) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let value = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(this, time, vec![value], PRECISION_DOUBLE, false);
    }
}

pub(super) extern "C" fn scalar_get_float(this: Id, _: Sel, output: *mut f32, max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                unsafe { *output.add(index) = state.samples[index].first().copied().unwrap_or(0.0) as f32 };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn scalar_get_double(this: Id, _: Sel, output: *mut f64, max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                unsafe { *output.add(index) = state.samples[index].first().copied().unwrap_or(0.0) };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn vector2_set_float(this: Id, _: Sel, value: float32x2_t, time: f64) {
    let lanes = from_float2(value);
    upsert_sample(
        this,
        time,
        vec![f64::from(lanes[0]), f64::from(lanes[1])],
        PRECISION_FLOAT,
        false,
    );
}

pub(super) extern "C" fn vector2_set_double(this: Id, _: Sel, value: float64x2_t, time: f64) {
    let lanes = from_double2(value);
    upsert_sample(this, time, vec![lanes[0], lanes[1]], PRECISION_DOUBLE, false);
}

pub(super) extern "C" fn vector2_float_at(this: Id, _: Sel, time: f64) -> float32x2_t {
    let lanes = sample_track(this, time, &[0.0, 0.0]);
    to_float2([lanes[0] as f32, lanes[1] as f32])
}

pub(super) extern "C" fn vector2_double_at(this: Id, _: Sel, time: f64) -> float64x2_t {
    let lanes = sample_track(this, time, &[0.0, 0.0]);
    to_double2([lanes[0], lanes[1]])
}

pub(super) extern "C" fn vector2_reset_float(
    this: Id,
    _: Sel,
    values: *const [f32; 2],
    times: *const f64,
    count: usize,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let lanes = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(
            this,
            time,
            vec![f64::from(lanes[0]), f64::from(lanes[1])],
            PRECISION_FLOAT,
            false,
        );
    }
}

pub(super) extern "C" fn vector2_reset_double(
    this: Id,
    _: Sel,
    values: *const [f64; 2],
    times: *const f64,
    count: usize,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let lanes = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(this, time, vec![lanes[0], lanes[1]], PRECISION_DOUBLE, false);
    }
}

pub(super) extern "C" fn vector2_get_float(this: Id, _: Sel, output: *mut [f32; 2], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                let sample = &state.samples[index];
                unsafe { *output.add(index) = [sample[0] as f32, sample[1] as f32] };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn vector2_get_double(this: Id, _: Sel, output: *mut [f64; 2], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                let sample = &state.samples[index];
                unsafe { *output.add(index) = [sample[0], sample[1]] };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn vector3_set_float(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float3(value);
    upsert_sample(
        this,
        time,
        vec![f64::from(lanes[0]), f64::from(lanes[1]), f64::from(lanes[2])],
        PRECISION_FLOAT,
        false,
    );
}

pub(super) extern "C" fn vector3_set_double(this: Id, _: Sel, value: Double4, time: f64) {
    let lanes = from_double4(value);
    upsert_sample(this, time, vec![lanes[0], lanes[1], lanes[2]], PRECISION_DOUBLE, false);
}

pub(super) extern "C" fn vector3_float_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let lanes = sample_track(this, time, &[0.0, 0.0, 0.0]);
    to_float3([lanes[0] as f32, lanes[1] as f32, lanes[2] as f32])
}

pub(super) extern "C" fn vector3_double_at(this: Id, _: Sel, time: f64) -> Double4 {
    let lanes = sample_track(this, time, &[0.0, 0.0, 0.0]);
    to_double4([lanes[0], lanes[1], lanes[2], 0.0])
}

pub(super) extern "C" fn vector3_reset_float(
    this: Id,
    _: Sel,
    values: *const [f32; 4],
    times: *const f64,
    count: usize,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let lanes = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(
            this,
            time,
            vec![f64::from(lanes[0]), f64::from(lanes[1]), f64::from(lanes[2])],
            PRECISION_FLOAT,
            false,
        );
    }
}

pub(super) extern "C" fn vector3_reset_double(
    this: Id,
    _: Sel,
    values: *const [f64; 4],
    times: *const f64,
    count: usize,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let lanes = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(this, time, vec![lanes[0], lanes[1], lanes[2]], PRECISION_DOUBLE, false);
    }
}

pub(super) extern "C" fn vector3_get_float(this: Id, _: Sel, output: *mut [f32; 4], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                let sample = &state.samples[index];
                unsafe { *output.add(index) = [sample[0] as f32, sample[1] as f32, sample[2] as f32, 0.0] };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn vector3_get_double(this: Id, _: Sel, output: *mut [f64; 4], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                let sample = &state.samples[index];
                unsafe { *output.add(index) = [sample[0], sample[1], sample[2], 0.0] };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn vector4_set_float(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float4(value);
    upsert_sample(
        this,
        time,
        lanes.into_iter().map(f64::from).collect(),
        PRECISION_FLOAT,
        false,
    );
}

pub(super) extern "C" fn vector4_set_double(this: Id, _: Sel, value: Double4, time: f64) {
    upsert_sample(this, time, from_double4(value).to_vec(), PRECISION_DOUBLE, false);
}

pub(super) extern "C" fn vector4_float_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let lanes = sample_track(this, time, &[0.0, 0.0, 0.0, 0.0]);
    to_float4([lanes[0] as f32, lanes[1] as f32, lanes[2] as f32, lanes[3] as f32])
}

pub(super) extern "C" fn vector4_double_at(this: Id, _: Sel, time: f64) -> Double4 {
    let lanes = sample_track(this, time, &[0.0, 0.0, 0.0, 0.0]);
    to_double4([lanes[0], lanes[1], lanes[2], lanes[3]])
}

pub(super) extern "C" fn vector4_reset_float(
    this: Id,
    _: Sel,
    values: *const [f32; 4],
    times: *const f64,
    count: usize,
) {
    reset_four_float(this, values, times, count, false);
}

pub(super) extern "C" fn vector4_reset_double(
    this: Id,
    _: Sel,
    values: *const [f64; 4],
    times: *const f64,
    count: usize,
) {
    reset_four_double(this, values, times, count, false);
}

pub(super) extern "C" fn vector4_get_float(this: Id, _: Sel, output: *mut [f32; 4], max_count: usize) -> usize {
    get_four_float(this, output, max_count)
}

pub(super) extern "C" fn vector4_get_double(this: Id, _: Sel, output: *mut [f64; 4], max_count: usize) -> usize {
    get_four_double(this, output, max_count)
}

pub(super) extern "C" fn quat_set_float(this: Id, _: Sel, value: float32x4_t, time: f64) {
    let lanes = from_float4(value);
    upsert_sample(
        this,
        time,
        lanes.into_iter().map(f64::from).collect(),
        PRECISION_FLOAT,
        true,
    );
}

pub(super) extern "C" fn quat_set_double(this: Id, _: Sel, value: Double4, time: f64) {
    upsert_sample(this, time, from_double4(value).to_vec(), PRECISION_DOUBLE, true);
}

pub(super) extern "C" fn quat_float_at(this: Id, _: Sel, time: f64) -> float32x4_t {
    let lanes = sample_track(this, time, &[0.0, 0.0, 0.0, 1.0]);
    to_float4([lanes[0] as f32, lanes[1] as f32, lanes[2] as f32, lanes[3] as f32])
}

pub(super) extern "C" fn quat_double_at(this: Id, _: Sel, time: f64) -> Double4 {
    let lanes = sample_track(this, time, &[0.0, 0.0, 0.0, 1.0]);
    to_double4([lanes[0], lanes[1], lanes[2], lanes[3]])
}

pub(super) extern "C" fn quat_reset_float(this: Id, _: Sel, values: *const [f32; 4], times: *const f64, count: usize) {
    reset_four_float(this, values, times, count, true);
}

pub(super) extern "C" fn quat_reset_double(this: Id, _: Sel, values: *const [f64; 4], times: *const f64, count: usize) {
    reset_four_double(this, values, times, count, true);
}

pub(super) extern "C" fn quat_get_float(this: Id, _: Sel, output: *mut [f32; 4], max_count: usize) -> usize {
    get_four_float(this, output, max_count)
}

pub(super) extern "C" fn quat_get_double(this: Id, _: Sel, output: *mut [f64; 4], max_count: usize) -> usize {
    get_four_double(this, output, max_count)
}

pub(super) fn reset_four_float(this: Id, values: *const [f32; 4], times: *const f64, count: usize, is_quat: bool) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let lanes = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(
            this,
            time,
            lanes.into_iter().map(f64::from).collect(),
            PRECISION_FLOAT,
            is_quat,
        );
    }
}

pub(super) fn reset_four_double(this: Id, values: *const [f64; 4], times: *const f64, count: usize, is_quat: bool) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let lanes = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(this, time, lanes.to_vec(), PRECISION_DOUBLE, is_quat);
    }
}

pub(super) fn get_four_float(this: Id, output: *mut [f32; 4], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                let sample = &state.samples[index];
                unsafe {
                    *output.add(index) = [sample[0] as f32, sample[1] as f32, sample[2] as f32, sample[3] as f32];
                }
            }
            count
        })
        .unwrap_or(0)
}

pub(super) fn get_four_double(this: Id, output: *mut [f64; 4], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                let sample = &state.samples[index];
                unsafe { *output.add(index) = [sample[0], sample[1], sample[2], sample[3]] };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn matrix_set_float(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
    time: f64,
) {
    let value = Float4x4 {
        columns: [first, second, third, fourth],
    };
    let columns = float4x4_to_double(from_float4x4(value));
    upsert_sample(this, time, flatten_double4x4(columns), PRECISION_FLOAT, false);
}

pub(super) extern "C" fn matrix_set_double(this: Id, _: Sel, value: Double4x4, time: f64) {
    upsert_sample(this, time, flatten_double4x4(value.columns), PRECISION_DOUBLE, false);
}

pub(super) extern "C" fn matrix_float_at(this: Id, _: Sel, time: f64) -> Float4x4 {
    let default = flatten_double4x4(IDENTITY_DOUBLE4X4);
    let columns = unflatten_double4x4(&sample_track(this, time, &default));
    to_float4x4(double4x4_to_float(columns))
}

pub(super) extern "C" fn matrix_double_at(this: Id, _: Sel, time: f64) -> Double4x4 {
    let default = flatten_double4x4(IDENTITY_DOUBLE4X4);
    Double4x4 {
        columns: unflatten_double4x4(&sample_track(this, time, &default)),
    }
}

pub(super) extern "C" fn matrix_reset_float(
    this: Id,
    _: Sel,
    values: *const [[f32; 4]; 4],
    times: *const f64,
    count: usize,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let matrix = float4x4_to_double(unsafe { *values.add(index) });
        let time = unsafe { *times.add(index) };
        upsert_sample(this, time, flatten_double4x4(matrix), PRECISION_FLOAT, false);
    }
}

pub(super) extern "C" fn matrix_reset_double(
    this: Id,
    _: Sel,
    values: *const [[f64; 4]; 4],
    times: *const f64,
    count: usize,
) {
    track_clear(this, 0);
    if values.is_null() || times.is_null() {
        return;
    }
    for index in 0..count {
        let matrix = unsafe { *values.add(index) };
        let time = unsafe { *times.add(index) };
        upsert_sample(this, time, flatten_double4x4(matrix), PRECISION_DOUBLE, false);
    }
}

pub(super) extern "C" fn matrix_get_float(this: Id, _: Sel, output: *mut [[f32; 4]; 4], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                let columns = unflatten_double4x4(&state.samples[index]);
                unsafe { *output.add(index) = double4x4_to_float(columns) };
            }
            count
        })
        .unwrap_or(0)
}

pub(super) extern "C" fn matrix_get_double(this: Id, _: Sel, output: *mut [[f64; 4]; 4], max_count: usize) -> usize {
    if output.is_null() {
        return 0;
    }
    TRACKS
        .read(this, |state| {
            let count = state.samples.len().min(max_count);
            for index in 0..count {
                unsafe { *output.add(index) = unflatten_double4x4(&state.samples[index]) };
            }
            count
        })
        .unwrap_or(0)
}

// ----- Array animated value handlers -----
