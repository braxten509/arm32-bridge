//! Metal's functions of floating point numbers, with Metal's answers where SPIR-V's own differ.
//!
//! Used by `calls`. Uses `operators`, `memory` and `translator`. A minimum or maximum takes the
//! number when one side is not a number, halves round away from zero, and `pow` and `atan2` answer
//! where the SPIR-V functions say nothing. Fast math's `atan2` of two zeros is no number.
//!
//! Main parts, in order: `float_math`, the functions that store a second answer, then each function
//! whose answer is built here.

use super::opcodes::{glsl, op};
use super::translator::Translator;
use super::types::{lanes_of, Number};
use super::Kind;

/// The largest `f32` below one, which `fract` never goes past.
const BELOW_ONE: f32 = 0.999_999_9;
/// The same for a `half`.
const HALF_BELOW_ONE: f32 = 0.999_511_7;

impl Translator<'_> {
    /// A math function of floats. `false` when `head` names none of them.
    pub(super) fn float_math(
        &mut self,
        result: Option<usize>,
        head: &str,
        arguments: &[usize],
    ) -> Result<bool, String> {
        if matches!(head, "sincos" | "modf" | "frexp" | "fract_two") {
            self.math_of_two_answers(result, head, arguments)?;
            return Ok(true);
        }
        let Some(&first) = arguments.first() else {
            return Ok(false);
        };
        let type_index = self.air_type(first)?;
        let (number, lanes) = lanes_of(self.module, type_index).ok_or_else(|| format!("'{head}' of an aggregate"))?;
        let values = arguments
            .iter()
            .map(|&argument| self.value(argument))
            .collect::<Result<Vec<_>, _>>()?;
        // Vectors longer than SPIR-V has are answered lane by lane.
        let made = if lanes <= 4 {
            self.float_function(head, number, &values)?
        } else {
            let mut answers = Vec::with_capacity(lanes as usize);
            let scalar = self.number_type(number);
            for lane in 0..lanes {
                let parts: Vec<u32> = values.iter().map(|&value| self.extract(scalar, value, lane)).collect();
                match self.float_function(head, number, &parts)? {
                    Some(answer) => answers.push(answer),
                    None => return Ok(false),
                }
            }
            let element = self.builder.type_of(answers[0]);
            let type_id = self.builder.type_array(element, lanes);
            Some(self.construct(type_id, &answers))
        };
        let Some(value) = made else {
            return Ok(false);
        };
        if let Some(result) = result {
            self.define(result, value);
        }
        Ok(true)
    }

    fn float_function(&mut self, head: &str, number: Number, values: &[u32]) -> Result<Option<u32>, String> {
        let value = |index: usize| -> Result<u32, String> {
            values
                .get(index)
                .copied()
                .ok_or_else(|| format!("'{head}' has too few arguments"))
        };
        let first = value(0)?;
        let type_id = self.builder.type_of(first);
        let scalar = self.builder.scalar_of(type_id);
        let one_argument = match head {
            "sin" => Some(glsl::SIN),
            "cos" => Some(glsl::COS),
            "tan" => Some(glsl::TAN),
            "asin" => Some(glsl::ASIN),
            "acos" => Some(glsl::ACOS),
            "atan" => Some(glsl::ATAN),
            "sinh" => Some(glsl::SINH),
            "cosh" => Some(glsl::COSH),
            "tanh" => Some(glsl::TANH),
            "asinh" => Some(glsl::ASINH),
            "acosh" => Some(glsl::ACOSH),
            "atanh" => Some(glsl::ATANH),
            "exp" => Some(glsl::EXP),
            "exp2" => Some(glsl::EXP2),
            "log" => Some(glsl::LOG),
            "log2" => Some(glsl::LOG2),
            "sqrt" => Some(glsl::SQRT),
            "rsqrt" => Some(glsl::INVERSE_SQRT),
            "floor" => Some(glsl::FLOOR),
            "ceil" => Some(glsl::CEIL),
            "trunc" => Some(glsl::TRUNC),
            "rint" => Some(glsl::ROUND_EVEN),
            "fabs" | "abs" => Some(glsl::FLOAT_ABS),
            "normalize" => Some(glsl::NORMALIZE),
            _ => None,
        };
        if let Some(function) = one_argument {
            let made = self.builder.glsl(function, type_id, &[first]);
            return Ok(Some(self.rounded(made, number)));
        }
        let made = match head {
            "fmin" | "min" | "minnum" => self.builder.glsl(glsl::NUMBER_MIN, type_id, &[first, value(1)?]),
            "fmax" | "max" | "maxnum" => self.builder.glsl(glsl::NUMBER_MAX, type_id, &[first, value(1)?]),
            "fmin3" | "min3" => {
                let pair = self.builder.glsl(glsl::NUMBER_MIN, type_id, &[first, value(1)?]);
                self.builder.glsl(glsl::NUMBER_MIN, type_id, &[pair, value(2)?])
            }
            "fmax3" | "max3" => {
                let pair = self.builder.glsl(glsl::NUMBER_MAX, type_id, &[first, value(1)?]);
                self.builder.glsl(glsl::NUMBER_MAX, type_id, &[pair, value(2)?])
            }
            "fmedian3" | "median3" => {
                let low = self.builder.glsl(glsl::NUMBER_MIN, type_id, &[first, value(1)?]);
                let high = self.builder.glsl(glsl::NUMBER_MAX, type_id, &[first, value(1)?]);
                let under = self.builder.glsl(glsl::NUMBER_MIN, type_id, &[high, value(2)?]);
                self.builder.glsl(glsl::NUMBER_MAX, type_id, &[low, under])
            }
            "clamp" => {
                let bounds = [first, value(1)?, value(2)?];
                self.builder.glsl(glsl::NUMBER_CLAMP, type_id, &bounds)
            }
            "saturate" => {
                let (zero, one) = (self.every_float(type_id, 0.0), self.every_float(type_id, 1.0));
                self.builder.glsl(glsl::NUMBER_CLAMP, type_id, &[first, zero, one])
            }
            "fma" | "fmuladd" => {
                let parts = [first, value(1)?, value(2)?];
                self.builder.glsl(glsl::FMA, type_id, &parts)
            }
            "mix" => {
                let parts = [first, value(1)?, value(2)?];
                self.builder.glsl(glsl::FLOAT_MIX, type_id, &parts)
            }
            "smoothstep" => {
                let parts = [first, value(1)?, value(2)?];
                self.builder.glsl(glsl::SMOOTH_STEP, type_id, &parts)
            }
            "step" => self.builder.glsl(glsl::STEP, type_id, &[first, value(1)?]),
            "sign" => {
                let sign = self.builder.glsl(glsl::FLOAT_SIGN, type_id, &[first]);
                let nan = self.is_nan(first);
                let zero = self.every_float(type_id, 0.0);
                self.builder.value(op::SELECT, type_id, &[nan, zero, sign])
            }
            "round" => self.round_away(first),
            "fract" => self.fraction(first, number),
            "exp10" => {
                let scale = self.every_float(type_id, f64::from(std::f32::consts::LOG2_10));
                let scaled = self.builder.value(op::FLOAT_MUL, type_id, &[first, scale]);
                self.builder.glsl(glsl::EXP2, type_id, &[scaled])
            }
            "log10" => {
                let logarithm = self.builder.glsl(glsl::LOG2, type_id, &[first]);
                let scale = self.every_float(type_id, f64::from(std::f32::consts::LOG10_2));
                self.builder.value(op::FLOAT_MUL, type_id, &[logarithm, scale])
            }
            "sinpi" => self.sine_of_turns(first, false),
            "cospi" => self.sine_of_turns(first, true),
            "tanpi" => {
                let sine = self.sine_of_turns(first, false);
                let cosine = self.sine_of_turns(first, true);
                self.builder.value(op::FLOAT_DIV, type_id, &[sine, cosine])
            }
            "pow" => self.power(first, value(1)?, false),
            "powr" => self.power(first, value(1)?, true),
            "atan2" => self.angle(first, value(1)?),
            "fast_atan2" => self.fast_angle(first, value(1)?),
            "fmod" => self.builder.value(op::FLOAT_REM, type_id, &[first, value(1)?]),
            "fdim" => {
                let second = value(1)?;
                let difference = self.builder.value(op::FLOAT_SUB, type_id, &[first, second]);
                let zero = self.every_float(type_id, 0.0);
                let truth = self.truth_type(first);
                let under = self
                    .builder
                    .value(op::FLOAT_ORDERED_LESS_THAN_EQUAL, truth, &[first, second]);
                self.builder.value(op::SELECT, type_id, &[under, zero, difference])
            }
            "ldexp" => {
                let exponent = value(1)?;
                self.builder.glsl(glsl::LDEXP, type_id, &[first, exponent])
            }
            "ilogb" => return Ok(Some(self.exponent_of(first))),
            "copysign" => {
                let second = value(1)?;
                self.by_bits(&[first, second], number, |translator, bits, sign| {
                    let word = translator.builder.type_u32();
                    let top = translator.builder.constant_u32(sign);
                    let below = translator.builder.constant_u32(sign - 1);
                    let magnitude = translator.builder.value(op::BITWISE_AND, word, &[bits[0], below]);
                    let signed = translator.builder.value(op::BITWISE_AND, word, &[bits[1], top]);
                    translator.builder.value(op::BITWISE_OR, word, &[magnitude, signed])
                })
            }
            "nextafter" => {
                let second = value(1)?;
                self.next_after(first, second, number)
            }
            "isnan" => return Ok(Some(self.is_nan(first))),
            "isinf" => {
                let truth = self.truth_type(first);
                return Ok(Some(self.builder.value(op::IS_INF, truth, &[first])));
            }
            "isfinite" | "isnormal" => return Ok(Some(self.ordinary(first, number, head == "isnormal"))),
            "isordered" | "isunordered" => {
                let second = value(1)?;
                let truth = self.truth_type(first);
                let one = self.is_nan(first);
                let other = self.is_nan(second);
                let unordered = self.builder.value(op::LOGICAL_OR, truth, &[one, other]);
                return Ok(Some(match head {
                    "isunordered" => unordered,
                    _ => self.builder.value(op::LOGICAL_NOT, truth, &[unordered]),
                }));
            }
            "signbit" => return Ok(Some(self.sign_bit(first, number))),
            "dot" => {
                let second = value(1)?;
                if self.builder.lanes_of(type_id) == 1 {
                    self.builder.value(op::FLOAT_MUL, type_id, &[first, second])
                } else {
                    self.builder.value(op::DOT, scalar, &[first, second])
                }
            }
            "length" => self.builder.glsl(glsl::LENGTH, scalar, &[first]),
            "distance" => self.builder.glsl(glsl::DISTANCE, scalar, &[first, value(1)?]),
            "cross" => self.builder.glsl(glsl::CROSS, type_id, &[first, value(1)?]),
            "reflect" => self.builder.glsl(glsl::REFLECT, type_id, &[first, value(1)?]),
            "refract" => {
                let parts = [first, value(1)?, value(2)?];
                self.builder.glsl(glsl::REFRACT, type_id, &parts)
            }
            "faceforward" => {
                let parts = [first, value(1)?, value(2)?];
                self.builder.glsl(glsl::FACE_FORWARD, type_id, &parts)
            }
            "dfdx" => self.derivative(first, op::DPDX),
            "dfdy" => self.derivative(first, op::DPDY),
            "fwidth" => self.derivative(first, op::FWIDTH),
            _ => return Ok(None),
        };
        Ok(Some(self.rounded(made, number)))
    }

    /// `sincos`, `modf`, `frexp` and `fract` with a pointer: one answer returned, one stored.
    fn math_of_two_answers(&mut self, result: Option<usize>, head: &str, arguments: &[usize]) -> Result<(), String> {
        let [first, pointer] = arguments else {
            return Err(format!("'{head}' needs a value and a place"));
        };
        let type_index = self.air_type(*first)?;
        let (number, lanes) = lanes_of(self.module, type_index).ok_or_else(|| format!("'{head}' of an aggregate"))?;
        let value = self.value(*first)?;
        let type_id = self.builder.type_of(value);
        let (answer, kept, kept_number) = match head {
            "sincos" => {
                let sine = self.builder.glsl(glsl::SIN, type_id, &[value]);
                let cosine = self.builder.glsl(glsl::COS, type_id, &[value]);
                (sine, self.rounded(cosine, number), number)
            }
            "modf" => {
                let whole = self.builder.glsl(glsl::TRUNC, type_id, &[value]);
                let part = self.builder.value(op::FLOAT_SUB, type_id, &[value, whole]);
                (part, whole, number)
            }
            "fract_two" => {
                let whole = self.builder.glsl(glsl::FLOOR, type_id, &[value]);
                (self.fraction(value, number), whole, number)
            }
            _ => {
                let word = self.builder.type_int(32, true);
                let exponents = self.builder.like(type_id, word);
                let pair = self.builder.type_struct(&[type_id, exponents]);
                let both = self.builder.glsl(glsl::FREXP_STRUCT, pair, &[value]);
                let mantissa = self.extract(type_id, both, 0);
                let exponent = self.extract(exponents, both, 1);
                let unsigned = self.builder.type_u32();
                let unsigned = self.builder.like(type_id, unsigned);
                (mantissa, self.bitcast(unsigned, exponent), Number::Whole(32))
            }
        };
        let scalar = self.builder.scalar_of(self.builder.type_of(kept));
        let parts: Vec<u32> = (0..lanes)
            .map(|lane| match lanes {
                1 => kept,
                _ => self.extract(scalar, kept, lane),
            })
            .collect();
        self.access(*pointer, None, &mut |translator, place| {
            for (lane, &part) in parts.iter().enumerate() {
                let at = translator.advanced(place, lane as u64 * kept_number.bytes());
                translator.store_number(at, kept_number, part, false)?;
            }
            Ok(None)
        })?;
        if let Some(result) = result {
            let answer = self.rounded(answer, number);
            self.define(result, answer);
        }
        Ok(())
    }

    fn is_nan(&mut self, value: u32) -> u32 {
        let truth = self.truth_type(value);
        self.builder.value(op::IS_NAN, truth, &[value])
    }

    /// Halves away from zero.
    fn round_away(&mut self, value: u32) -> u32 {
        let type_id = self.builder.type_of(value);
        let whole = self.builder.glsl(glsl::TRUNC, type_id, &[value]);
        let rest = self.builder.value(op::FLOAT_SUB, type_id, &[value, whole]);
        let distance = self.builder.glsl(glsl::FLOAT_ABS, type_id, &[rest]);
        let half = self.every_float(type_id, 0.5);
        let truth = self.truth_type(value);
        let up = self
            .builder
            .value(op::FLOAT_ORDERED_GREATER_THAN_EQUAL, truth, &[distance, half]);
        let sign = self.builder.glsl(glsl::FLOAT_SIGN, type_id, &[value]);
        let further = self.builder.value(op::FLOAT_ADD, type_id, &[whole, sign]);
        self.builder.value(op::SELECT, type_id, &[up, further, whole])
    }

    fn fraction(&mut self, value: u32, number: Number) -> u32 {
        let type_id = self.builder.type_of(value);
        let whole = self.builder.glsl(glsl::FLOOR, type_id, &[value]);
        let rest = self.builder.value(op::FLOAT_SUB, type_id, &[value, whole]);
        let limit = match number {
            Number::Half => HALF_BELOW_ONE,
            _ => BELOW_ONE,
        };
        let limit = self.every_float(type_id, f64::from(limit));
        let held = self.builder.glsl(glsl::NUMBER_MIN, type_id, &[rest, limit]);
        let nan = self.is_nan(value);
        self.builder.value(op::SELECT, type_id, &[nan, value, held])
    }

    /// `sin(pi * x)` or `cos(pi * x)`, exact where the answer is zero.
    fn sine_of_turns(&mut self, value: u32, cosine: bool) -> u32 {
        let type_id = self.builder.type_of(value);
        // Taken into one turn, from -1 to 1.
        let two = self.every_float(type_id, 2.0);
        let half = self.builder.value(op::FLOAT_DIV, type_id, &[value, two]);
        let turns = self.builder.glsl(glsl::ROUND_EVEN, type_id, &[half]);
        let whole = self.builder.value(op::FLOAT_MUL, type_id, &[turns, two]);
        let angle = self.builder.value(op::FLOAT_SUB, type_id, &[value, whole]);
        let distance = self.builder.glsl(glsl::FLOAT_ABS, type_id, &[angle]);
        let middle = self.every_float(type_id, 0.5);
        let folded = if cosine {
            self.builder.value(op::FLOAT_SUB, type_id, &[middle, distance])
        } else {
            // Past a quarter turn the sine comes back down.
            let one = self.every_float(type_id, 1.0);
            let back = self.builder.value(op::FLOAT_SUB, type_id, &[one, distance]);
            let lower = self.builder.glsl(glsl::NUMBER_MIN, type_id, &[distance, back]);
            let sign = self.builder.glsl(glsl::FLOAT_SIGN, type_id, &[angle]);
            self.builder.value(op::FLOAT_MUL, type_id, &[lower, sign])
        };
        let pi = self.every_float(type_id, f64::from(std::f32::consts::PI));
        let radians = self.builder.value(op::FLOAT_MUL, type_id, &[folded, pi]);
        self.builder.glsl(glsl::SIN, type_id, &[radians])
    }

    /// `pow`, and `powr`, whose base is never below zero.
    fn power(&mut self, base: u32, exponent: u32, never_negative: bool) -> u32 {
        let type_id = self.builder.type_of(base);
        let truth = self.truth_type(base);
        let size = self.builder.glsl(glsl::FLOAT_ABS, type_id, &[base]);
        let mut answer = self.builder.glsl(glsl::POW, type_id, &[size, exponent]);
        let zero = self.every_float(type_id, 0.0);
        let one = self.every_float(type_id, 1.0);
        let nothing = self.builder.value(op::FLOAT_ORDERED_EQUAL, truth, &[base, zero]);
        let falling = self
            .builder
            .value(op::FLOAT_ORDERED_LESS_THAN, truth, &[exponent, zero]);
        let endless = self.every_float(type_id, f64::INFINITY);
        let rising = self.builder.value(op::SELECT, type_id, &[falling, endless, zero]);
        answer = self.builder.value(op::SELECT, type_id, &[nothing, rising, answer]);
        if !never_negative {
            // A negative base takes its sign through an odd whole exponent only.
            let below = self.builder.value(op::FLOAT_ORDERED_LESS_THAN, truth, &[base, zero]);
            let whole = self.builder.glsl(glsl::TRUNC, type_id, &[exponent]);
            let is_whole = self.builder.value(op::FLOAT_ORDERED_EQUAL, truth, &[whole, exponent]);
            let two = self.every_float(type_id, 2.0);
            let rest = self.builder.value(op::FLOAT_REM, type_id, &[whole, two]);
            let odd = self.builder.value(op::FLOAT_ORDERED_NOT_EQUAL, truth, &[rest, zero]);
            let turned = self.builder.value(op::LOGICAL_AND, truth, &[below, odd]);
            let negated = self.builder.value(op::FLOAT_NEGATE, type_id, &[answer]);
            answer = self.builder.value(op::SELECT, type_id, &[turned, negated, answer]);
            let fractional = self.builder.value(op::LOGICAL_NOT, truth, &[is_whole]);
            let undefined = self.builder.value(op::LOGICAL_AND, truth, &[below, fractional]);
            let none = self.every_float(type_id, f64::NAN);
            answer = self.builder.value(op::SELECT, type_id, &[undefined, none, answer]);
        }
        // Anything to the power of zero is one.
        let flat = self.builder.value(op::FLOAT_ORDERED_EQUAL, truth, &[exponent, zero]);
        self.builder.value(op::SELECT, type_id, &[flat, one, answer])
    }

    /// Whether both of `atan2`'s numbers are zeros.
    fn two_zeros(&mut self, y: u32, x: u32) -> u32 {
        let type_id = self.builder.type_of(y);
        let truth = self.truth_type(y);
        let zero = self.every_float(type_id, 0.0);
        let first = self.builder.value(op::FLOAT_ORDERED_EQUAL, truth, &[y, zero]);
        let second = self.builder.value(op::FLOAT_ORDERED_EQUAL, truth, &[x, zero]);
        self.builder.value(op::LOGICAL_AND, truth, &[first, second])
    }

    /// `atan2(y, x)` as fast math has it, which is no number for two zeros.
    fn fast_angle(&mut self, y: u32, x: u32) -> u32 {
        let type_id = self.builder.type_of(y);
        let answer = self.builder.glsl(glsl::ATAN2, type_id, &[y, x]);
        let both = self.two_zeros(y, x);
        let none = self.every_float(type_id, f64::NAN);
        self.builder.value(op::SELECT, type_id, &[both, none, answer])
    }

    /// `atan2(y, x)`, with the answers for two zeros.
    fn angle(&mut self, y: u32, x: u32) -> u32 {
        let type_id = self.builder.type_of(y);
        let answer = self.builder.glsl(glsl::ATAN2, type_id, &[y, x]);
        let both = self.two_zeros(y, x);
        let number = match self.builder.width_of(type_id) {
            16 => Number::Half,
            _ => Number::Float,
        };
        let leftward = self.sign_bit(x, number);
        let pi = self.every_float(type_id, f64::from(std::f32::consts::PI));
        let signed = self.by_bits(&[pi, y], number, |translator, bits, sign| {
            let word = translator.builder.type_u32();
            let top = translator.builder.constant_u32(sign);
            let taken = translator.builder.value(op::BITWISE_AND, word, &[bits[1], top]);
            translator.builder.value(op::BITWISE_OR, word, &[bits[0], taken])
        });
        let at_zero = self.builder.value(op::SELECT, type_id, &[leftward, signed, y]);
        self.builder.value(op::SELECT, type_id, &[both, at_zero, answer])
    }

    /// Runs `work` on the bits of each lane; it is given the bit that holds the sign.
    fn by_bits(&mut self, values: &[u32], number: Number, work: impl Fn(&mut Self, &[u32], u32) -> u32) -> u32 {
        let type_id = self.builder.type_of(values[0]);
        let scalar = self.builder.scalar_of(type_id);
        let lanes = self.builder.lanes_of(type_id);
        let sign = 1u32 << (number.bits().clamp(16, 32) - 1);
        let answers: Vec<u32> = (0..lanes)
            .map(|lane| {
                let bits: Vec<u32> = values
                    .iter()
                    .map(|&value| {
                        let one = match lanes {
                            1 => value,
                            _ => self.extract(scalar, value, lane),
                        };
                        self.lane_bits(one, number)
                    })
                    .collect();
                let made = work(self, &bits, sign);
                self.lane_from_bits(made, number)
            })
            .collect();
        match lanes {
            1 => answers[0],
            _ => self.construct(type_id, &answers),
        }
    }

    fn sign_bit(&mut self, value: u32, number: Number) -> u32 {
        let type_id = self.builder.type_of(value);
        let scalar = self.builder.scalar_of(type_id);
        let lanes = self.builder.lanes_of(type_id);
        let boolean = self.builder.type_bool();
        let sign = 1u32 << (number.bits().clamp(16, 32) - 1);
        let answers: Vec<u32> = (0..lanes)
            .map(|lane| {
                let one = match lanes {
                    1 => value,
                    _ => self.extract(scalar, value, lane),
                };
                let bits = self.lane_bits(one, number);
                let top = self.builder.constant_u32(sign);
                self.builder
                    .value(op::UNSIGNED_GREATER_THAN_EQUAL, boolean, &[bits, top])
            })
            .collect();
        let truth = self.truth_type(value);
        match lanes {
            1 => answers[0],
            _ => self.construct(truth, &answers),
        }
    }

    /// The next number after `from` on the way to `toward`.
    fn next_after(&mut self, from: u32, toward: u32, number: Number) -> u32 {
        self.by_bits(&[from, toward], number, |translator, bits, sign| {
            let word = translator.builder.type_u32();
            let boolean = translator.builder.type_bool();
            let one = translator.builder.constant_u32(1);
            let zero = translator.builder.constant_u32(0);
            let below = translator.builder.constant_u32(sign - 1);
            let top = translator.builder.constant_u32(sign);
            // Numbers with a sign bit, turned so that whole numbers order as the floats do.
            let ordered = |translator: &mut Self, raw: u32| {
                let signed = translator.builder.type_int(32, true);
                let size = translator.builder.value(op::BITWISE_AND, word, &[raw, below]);
                let negated = translator.builder.value(op::INTEGER_SUB, word, &[zero, size]);
                let under = translator
                    .builder
                    .value(op::UNSIGNED_GREATER_THAN_EQUAL, boolean, &[raw, top]);
                let chosen = translator.builder.value(op::SELECT, word, &[under, negated, size]);
                translator.bitcast(signed, chosen)
            };
            let here = ordered(translator, bits[0]);
            let there = ordered(translator, bits[1]);
            let rising = translator.builder.value(op::SIGNED_LESS_THAN, boolean, &[here, there]);
            let size = translator.builder.value(op::BITWISE_AND, word, &[bits[0], below]);
            let at_zero = translator.builder.value(op::INTEGER_EQUAL, boolean, &[size, zero]);
            let positive = translator
                .builder
                .value(op::UNSIGNED_LESS_THAN, boolean, &[bits[0], top]);
            let away = translator
                .builder
                .value(op::LOGICAL_EQUAL, boolean, &[rising, positive]);
            let up = translator.builder.value(op::INTEGER_ADD, word, &[bits[0], one]);
            let down = translator.builder.value(op::INTEGER_SUB, word, &[bits[0], one]);
            let moved = translator.builder.value(op::SELECT, word, &[away, up, down]);
            // From zero the first step takes the sign of the way it goes.
            let sign_of_way = translator.builder.value(op::SELECT, word, &[rising, zero, top]);
            let least = translator.builder.value(op::BITWISE_OR, word, &[sign_of_way, one]);
            let stepped = translator.builder.value(op::SELECT, word, &[at_zero, least, moved]);
            let same = translator.builder.value(op::INTEGER_EQUAL, boolean, &[here, there]);
            translator.builder.value(op::SELECT, word, &[same, bits[1], stepped])
        })
    }

    /// `isfinite`, or `isnormal`, which also leaves out zero and the smallest numbers.
    fn ordinary(&mut self, value: u32, number: Number, normal: bool) -> u32 {
        let type_id = self.builder.type_of(value);
        let truth = self.truth_type(value);
        let size = self.builder.glsl(glsl::FLOAT_ABS, type_id, &[value]);
        let endless = self.every_float(type_id, f64::INFINITY);
        let finite = self.builder.value(op::FLOAT_ORDERED_LESS_THAN, truth, &[size, endless]);
        if !normal {
            return finite;
        }
        let smallest = match number {
            Number::Half => 2.0f64.powi(-14),
            _ => f64::from(f32::MIN_POSITIVE),
        };
        let smallest = self.every_float(type_id, smallest);
        let large = self
            .builder
            .value(op::FLOAT_ORDERED_GREATER_THAN_EQUAL, truth, &[size, smallest]);
        self.builder.value(op::LOGICAL_AND, truth, &[finite, large])
    }

    fn exponent_of(&mut self, value: u32) -> u32 {
        let type_id = self.builder.type_of(value);
        let word = self.builder.type_int(32, true);
        let exponents = self.builder.like(type_id, word);
        let pair = self.builder.type_struct(&[type_id, exponents]);
        let both = self.builder.glsl(glsl::FREXP_STRUCT, pair, &[value]);
        let exponent = self.extract(exponents, both, 1);
        let lanes = self.builder.lanes_of(type_id);
        let one = self.builder.constant_i32(1);
        let ones = match lanes {
            1 => one,
            _ => self.builder.constant_composite(exponents, &vec![one; lanes as usize]),
        };
        let lowered = self.builder.value(op::INTEGER_SUB, exponents, &[exponent, ones]);
        let unsigned = self.builder.type_u32();
        let unsigned = self.builder.like(type_id, unsigned);
        self.bitcast(unsigned, lowered)
    }

    /// A derivative across the screen, which only a fragment shader has.
    pub(super) fn derivative(&mut self, value: u32, code: u16) -> u32 {
        let type_id = self.builder.type_of(value);
        if self.kind != Kind::Fragment {
            return self.every_float(type_id, 0.0);
        }
        // SPIR-V takes derivatives of 32-bit floats.
        let wide = self.as_f32(value);
        let wide_type = self.builder.type_of(wide);
        let made = self.builder.value(code, wide_type, &[wide]);
        if wide_type == type_id {
            return made;
        }
        self.builder.value(op::FLOAT_CONVERT, type_id, &[made])
    }
}
