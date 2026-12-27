//! vDSP's DFTs (split, real and interleaved) and DCTs, for lengths of 1, 3, 5 or 15 times a power of two.
//!
//! Used by `super::register`. Uses `super::fourier` and `super::samples`.
//!
//! A setup is made for one length and direction. Scaling is as for the FFTs.
//!
//! Main parts, in order: the setups, running a split DFT, running an interleaved one, the three
//! cosine transforms, and `register`.

use std::f64::consts::PI;

use super::fourier::Plan;
use super::samples::{gather, scatter, Complex, Real};
use crate::loader::symbols::Registry;

const INVERSE: i32 = -1;
/// The odd factors a length may have.
const ODD_FACTORS: [usize; 4] = [1, 3, 5, 15];
/// The cosine transforms need at least this length.
const SHORTEST_COSINE: usize = 16;
/// `vDSP_DFT_Interleaved_ComplextoComplex`; the other value packs real numbers.
const COMPLEX_TO_COMPLEX: i32 = 0;

/// `vDSP_DFT_Setup` and `vDSP_DCT_Setup`: one type, so one destroy call frees either.
struct Dft<T> {
    length: usize,
    direction: i32,
    real: bool,
    /// The cosine transform's type (2 to 4), or 0 for a Fourier transform.
    cosine: i32,
    plan: Plan<T>,
}

fn supported(length: usize) -> bool {
    length > 0 && ODD_FACTORS.contains(&(length >> length.trailing_zeros()))
}

fn make<T: Real>(length: usize, direction: i32, real: bool) -> *mut Dft<T> {
    if !supported(length) || (real && !length.is_multiple_of(2)) {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(Dft {
        length,
        direction,
        real,
        cosine: 0,
        plan: Plan::new(length),
    }))
}

extern "C" fn create_complex<T: Real>(_previous: usize, length: usize, direction: i32) -> *mut Dft<T> {
    make(length, direction, false)
}

extern "C" fn create_real<T: Real>(_previous: usize, length: usize, direction: i32) -> *mut Dft<T> {
    make(length, direction, true)
}

/// The older setup, whose direction is named when it runs.
extern "C" fn create_either<T: Real>(_previous: usize, length: usize) -> *mut Dft<T> {
    make(length, 0, false)
}

extern "C" fn create_interleaved<T: Real>(_previous: usize, length: usize, direction: i32, kind: i32) -> *mut Dft<T> {
    make(length, direction, kind != COMPLEX_TO_COMPLEX)
}

extern "C" fn destroy<T: Real>(setup: *mut Dft<T>) {
    if !setup.is_null() {
        unsafe { drop(Box::from_raw(setup)) };
    }
}

impl<T: Real> Dft<T> {
    /// How many complex pairs the arrays hold.
    fn pairs(&self) -> usize {
        if self.real {
            self.length / 2
        } else {
            self.length
        }
    }

    fn run(&self, real: &mut [T], imaginary: &mut [T], direction: i32) {
        let inverse = direction == INVERSE;
        match self.real {
            false => self.plan.complex(real, imaginary, inverse),
            true if inverse => self.plan.real_inverse(real, imaginary),
            true => self.plan.real_forward(real, imaginary),
        }
    }
}

/// Reads both inputs, transforms them and writes both outputs.
unsafe fn run_split<T: Real>(
    setup: &Dft<T>,
    input: (*const T, *const T, isize),
    output: (*mut T, *mut T, isize),
    direction: i32,
) {
    let count = setup.pairs();
    let mut real = gather(input.0, input.2, count);
    let mut imaginary = gather(input.1, input.2, count);
    setup.run(&mut real, &mut imaginary, direction);
    scatter(&real, output.0, output.2);
    scatter(&imaginary, output.1, output.2);
}

extern "C" fn execute<T: Real>(
    setup: *const Dft<T>,
    input_real: *const T,
    input_imaginary: *const T,
    output_real: *mut T,
    output_imaginary: *mut T,
) {
    let Some(setup) = (unsafe { setup.as_ref() }) else {
        return;
    };
    unsafe {
        let (input, output) = ((input_real, input_imaginary, 1), (output_real, output_imaginary, 1));
        run_split(setup, input, output, setup.direction);
    }
}

/// The older call with strides and the direction.
extern "C" fn execute_strided<T: Real>(
    setup: *const Dft<T>,
    input_real: *const T,
    input_imaginary: *const T,
    input_stride: isize,
    output_real: *mut T,
    output_imaginary: *mut T,
    output_stride: isize,
    direction: i32,
) {
    let Some(setup) = (unsafe { setup.as_ref() }) else {
        return;
    };
    unsafe {
        let input = (input_real, input_imaginary, input_stride);
        let output = (output_real, output_imaginary, output_stride);
        run_split(setup, input, output, direction);
    }
}

extern "C" fn execute_interleaved<T: Real>(setup: *const Dft<T>, input: *const Complex<T>, output: *mut Complex<T>) {
    let Some(setup) = (unsafe { setup.as_ref() }) else {
        return;
    };
    unsafe {
        let count = setup.pairs();
        let pairs = gather(input, 1, count);
        let mut real: Vec<T> = pairs.iter().map(|pair| pair.real).collect();
        let mut imaginary: Vec<T> = pairs.iter().map(|pair| pair.imaginary).collect();
        setup.run(&mut real, &mut imaginary, setup.direction);
        let pairs: Vec<Complex<T>> = real
            .into_iter()
            .zip(imaginary)
            .map(|(real, imaginary)| Complex { real, imaginary })
            .collect();
        scatter(&pairs, output, 1);
    }
}

extern "C" fn create_cosine(_previous: usize, length: usize, kind: i32) -> *mut Dft<f32> {
    if !supported(length) || length < SHORTEST_COSINE || !(2..=4).contains(&kind) {
        return std::ptr::null_mut();
    }
    let plan = Plan::new(if kind == 4 { length / 2 } else { length });
    Box::into_raw(Box::new(Dft {
        length,
        direction: 0,
        real: false,
        cosine: kind,
        plan,
    }))
}

/// `(cos, sin)` of an angle.
fn angle(radians: f64) -> Complex<f32> {
    let (sine, cosine) = radians.sin_cos();
    Complex {
        real: cosine as f32,
        imaginary: sine as f32,
    }
}

impl Dft<f32> {
    /// `out[k] = sum in[j] cos(k (j + 1/2) pi / n)`, through one complex transform (Makhoul's order).
    fn second_kind(&self, input: &[f32]) -> Vec<f32> {
        let count = self.length;
        let mut real = vec![0.0f32; count];
        let mut imaginary = vec![0.0f32; count];
        for step in 0..count / 2 {
            real[step] = input[2 * step];
            real[count - 1 - step] = input[2 * step + 1];
        }
        self.plan.complex(&mut real, &mut imaginary, false);
        (0..count)
            .map(|bin| {
                let turn = angle(-PI * bin as f64 / (2.0 * count as f64));
                real[bin] * turn.real - imaginary[bin] * turn.imaginary
            })
            .collect()
    }

    /// `out[k] = in[0] / 2 + sum in[j] cos((k + 1/2) j pi / n)`: the second kind run backward.
    fn third_kind(&self, input: &[f32]) -> Vec<f32> {
        let count = self.length;
        let mut real = vec![0.0f32; count];
        let mut imaginary = vec![0.0f32; count];
        for bin in 0..count {
            let mirrored = if bin == 0 { 0.0 } else { input[count - bin] };
            let value = angle(PI * bin as f64 / (2.0 * count as f64))
                * Complex {
                    real: input[bin],
                    imaginary: -mirrored,
                };
            (real[bin], imaginary[bin]) = (value.real, value.imaginary);
        }
        self.plan.complex(&mut real, &mut imaginary, true);
        let mut output = vec![0.0f32; count];
        for step in 0..count / 2 {
            output[2 * step] = real[step] / 2.0;
            output[2 * step + 1] = real[count - 1 - step] / 2.0;
        }
        output
    }

    /// `out[k] = sum in[j] cos((k + 1/2)(j + 1/2) pi / n)`, through a transform of half the length.
    fn fourth_kind(&self, input: &[f32]) -> Vec<f32> {
        let count = self.length;
        let half = count / 2;
        let mut real = vec![0.0f32; half];
        let mut imaginary = vec![0.0f32; half];
        for step in 0..half {
            let value = Complex {
                real: input[2 * step],
                imaginary: input[count - 1 - 2 * step],
            } * angle(-PI * (4 * step + 1) as f64 / (4.0 * count as f64));
            (real[step], imaginary[step]) = (value.real, value.imaginary);
        }
        self.plan.complex(&mut real, &mut imaginary, false);
        let mut output = vec![0.0f32; count];
        for bin in 0..half {
            let value = Complex {
                real: real[bin],
                imaginary: imaginary[bin],
            } * angle(-PI * bin as f64 / count as f64);
            output[2 * bin] = value.real;
            output[count - 1 - 2 * bin] = -value.imaginary;
        }
        output
    }
}

extern "C" fn execute_cosine(setup: *const Dft<f32>, input: *const f32, output: *mut f32) {
    let Some(setup) = (unsafe { setup.as_ref() }) else {
        return;
    };
    unsafe {
        let input = gather(input, 1, setup.length);
        let result = match setup.cosine {
            2 => setup.second_kind(&input),
            3 => setup.third_kind(&input),
            _ => setup.fourth_kind(&input),
        };
        scatter(&result, output, 1);
    }
}

/// Registers the DFT and DCT functions.
pub(super) fn register(registry: &mut Registry) {
    macro_rules! precision {
        ($kind:ty, $ending:literal) => {
            registry.function(
                concat!("vDSP_DFT_zop_CreateSetup", $ending),
                create_complex::<$kind> as usize,
            );
            registry.function(
                concat!("vDSP_DFT_zrop_CreateSetup", $ending),
                create_real::<$kind> as usize,
            );
            registry.function(
                concat!("vDSP_DFT_CreateSetup", $ending),
                create_either::<$kind> as usize,
            );
            registry.function(concat!("vDSP_DFT_Execute", $ending), execute::<$kind> as usize);
            registry.function(
                concat!("vDSP_DFT_zop", $ending),
                execute_strided::<$kind> as usize,
            );
            registry.function(
                concat!("vDSP_DFT_DestroySetup", $ending),
                destroy::<$kind> as usize,
            );
            registry.function(
                concat!("vDSP_DFT_Interleaved_CreateSetup", $ending),
                create_interleaved::<$kind> as usize,
            );
            registry.function(
                concat!("vDSP_DFT_Interleaved_Execute", $ending),
                execute_interleaved::<$kind> as usize,
            );
            registry.function(
                concat!("vDSP_DFT_Interleaved_DestroySetup", $ending),
                destroy::<$kind> as usize,
            );
        };
    }
    precision!(f32, "");
    precision!(f64, "D");
    registry.function("vDSP_DCT_CreateSetup", create_cosine as usize);
    registry.function("vDSP_DCT_Execute", execute_cosine as usize);
}
