//! Fixed-size unsigned numbers and constant-time arithmetic modulo an odd number.
//!
//! Used by `super::rsa` and `super::elliptic_curve` for every public and private key operation.
//! Uses only the standard library. A number is a vector of 64-bit limbs, lowest first, always as
//! long as its modulus.
//!
//! Nothing here branches or indexes memory by the value of a number or an exponent, only by their
//! lengths, so private keys do not leak through timing.
//!
//! Main parts, in order: `Modulus` (byte conversion, addition, Montgomery multiplication, powers,
//! inverses), then the free helpers on limb vectors.

use std::hint::black_box;

/// Bytes in one limb.
const LIMB_BYTES: usize = 8;
/// Bits in one limb.
const LIMB_BITS: usize = 64;
/// Bits of an exponent handled by one table lookup.
const WINDOW_BITS: usize = 4;
/// Entries in the table of powers.
const WINDOW_ENTRIES: usize = 1 << WINDOW_BITS;
/// Newton steps that turn a one-bit inverse into a 64-bit one.
const INVERSE_STEPS: usize = 6;

/// An odd modulus above one, with the constants Montgomery multiplication needs.
#[derive(Clone)]
pub struct Modulus {
    limbs: Vec<u64>,
    /// `-modulus^-1 mod 2^64`.
    inverse: u64,
    /// `R mod modulus`, the Montgomery form of one (`R = 2^(64 * limbs)`).
    radix: Vec<u64>,
    /// `R^2 mod modulus`, which moves a number into Montgomery form.
    radix_squared: Vec<u64>,
    bits: usize,
}

impl Modulus {
    /// Reads a big-endian modulus, or `None` when it is even or below three.
    pub fn new(big_endian: &[u8]) -> Option<Modulus> {
        let start = big_endian.iter().position(|&byte| byte != 0)?;
        let bytes = &big_endian[start..];
        let limbs = limbs_from(bytes, bytes.len().div_ceil(LIMB_BYTES));
        let bits = bytes.len() * 8 - bytes[0].leading_zeros() as usize;
        if limbs[0] & 1 == 0 || bits < 2 {
            return None;
        }
        let mut inverse = 1u64;
        for _ in 0..INVERSE_STEPS {
            inverse = inverse.wrapping_mul(2u64.wrapping_sub(limbs[0].wrapping_mul(inverse)));
        }
        let mut modulus = Modulus {
            inverse: inverse.wrapping_neg(),
            radix: Vec::new(),
            radix_squared: Vec::new(),
            bits,
            limbs,
        };
        let mut power = modulus.zero();
        power[0] = 1;
        for step in 0..2 * LIMB_BITS * modulus.limbs.len() {
            if step == LIMB_BITS * modulus.limbs.len() {
                modulus.radix = power.clone();
            }
            power = modulus.add(&power, &power);
        }
        modulus.radix_squared = power;
        Some(modulus)
    }

    pub fn bit_length(&self) -> usize {
        self.bits
    }

    pub fn byte_length(&self) -> usize {
        self.bits.div_ceil(8)
    }

    pub fn zero(&self) -> Vec<u64> {
        vec![0; self.limbs.len()]
    }

    /// The modulus itself as big-endian bytes.
    pub fn bytes(&self) -> Vec<u8> {
        bytes_from(&self.limbs, self.byte_length())
    }

    /// Reads a big-endian number that must be below the modulus.
    pub fn number(&self, big_endian: &[u8]) -> Option<Vec<u64>> {
        let start = big_endian
            .iter()
            .position(|&byte| byte != 0)
            .unwrap_or(big_endian.len());
        let bytes = &big_endian[start..];
        if bytes.len() > self.limbs.len() * LIMB_BYTES {
            return None;
        }
        let value = limbs_from(bytes, self.limbs.len());
        is_below(&value, &self.limbs).then_some(value)
    }

    /// Reduces a big-endian number of any length, one bit at a time.
    pub fn reduce(&self, big_endian: &[u8]) -> Vec<u64> {
        let mut result = self.zero();
        let mut bit_value = self.zero();
        for &byte in big_endian {
            for bit in (0..8).rev() {
                result = self.add(&result, &result);
                bit_value[0] = u64::from(byte >> bit & 1);
                result = self.add(&result, &bit_value);
            }
        }
        result
    }

    /// `first + second mod modulus`; both must be reduced.
    pub fn add(&self, first: &[u64], second: &[u64]) -> Vec<u64> {
        let mut sum = self.zero();
        let carry = add_limbs(&mut sum, first, second);
        let mut lowered = self.zero();
        let borrow = subtract_limbs(&mut lowered, &sum, &self.limbs);
        select(mask_of(carry | (borrow ^ 1)), &lowered, &sum)
    }

    /// `first - second mod modulus`; both must be reduced.
    pub fn subtract(&self, first: &[u64], second: &[u64]) -> Vec<u64> {
        let mut difference = self.zero();
        let borrow = subtract_limbs(&mut difference, first, second);
        let mut raised = self.zero();
        add_limbs(&mut raised, &difference, &self.limbs);
        select(mask_of(borrow), &raised, &difference)
    }

    /// `first * second / R mod modulus` (coarsely integrated operand scanning).
    pub fn montgomery_multiply(&self, first: &[u64], second: &[u64]) -> Vec<u64> {
        let count = self.limbs.len();
        let mut total = vec![0u64; count + 2];
        for &factor in second.iter().take(count) {
            let mut carry = 0u64;
            for i in 0..count {
                let sum = u128::from(total[i]) + u128::from(first[i]) * u128::from(factor) + u128::from(carry);
                total[i] = sum as u64;
                carry = (sum >> LIMB_BITS) as u64;
            }
            let sum = u128::from(total[count]) + u128::from(carry);
            total[count] = sum as u64;
            total[count + 1] = (sum >> LIMB_BITS) as u64;
            let step = total[0].wrapping_mul(self.inverse);
            let sum = u128::from(total[0]) + u128::from(step) * u128::from(self.limbs[0]);
            let mut carry = (sum >> LIMB_BITS) as u64;
            for i in 1..count {
                let sum = u128::from(total[i]) + u128::from(step) * u128::from(self.limbs[i]) + u128::from(carry);
                total[i - 1] = sum as u64;
                carry = (sum >> LIMB_BITS) as u64;
            }
            let sum = u128::from(total[count]) + u128::from(carry);
            total[count - 1] = sum as u64;
            total[count] = total[count + 1].wrapping_add((sum >> LIMB_BITS) as u64);
        }
        let mut lowered = self.zero();
        let borrow = subtract_limbs(&mut lowered, &total[..count], &self.limbs);
        select(mask_of(total[count] | (borrow ^ 1)), &lowered, &total[..count])
    }

    pub fn to_montgomery(&self, value: &[u64]) -> Vec<u64> {
        self.montgomery_multiply(value, &self.radix_squared)
    }

    pub fn leave_montgomery(&self, value: &[u64]) -> Vec<u64> {
        let mut one = self.zero();
        one[0] = 1;
        self.montgomery_multiply(value, &one)
    }

    /// `first * second mod modulus` for numbers in ordinary form.
    pub fn multiply(&self, first: &[u64], second: &[u64]) -> Vec<u64> {
        self.montgomery_multiply(&self.to_montgomery(first), second)
    }

    /// `base ^ exponent mod modulus`, with a fixed window and a table lookup that reads every entry.
    pub fn power(&self, base: &[u64], exponent: &[u8]) -> Vec<u64> {
        let base = self.to_montgomery(base);
        let mut table = vec![self.radix.clone()];
        for i in 1..WINDOW_ENTRIES {
            table.push(self.montgomery_multiply(&table[i - 1], &base));
        }
        let mut result = self.radix.clone();
        for &byte in exponent {
            for digit in [byte >> WINDOW_BITS, byte & (WINDOW_ENTRIES as u8 - 1)] {
                for _ in 0..WINDOW_BITS {
                    result = self.montgomery_multiply(&result, &result);
                }
                let mut chosen = self.zero();
                for (i, entry) in table.iter().enumerate() {
                    let mask = mask_of(u64::from(i == usize::from(digit)));
                    for (target, &limb) in chosen.iter_mut().zip(entry) {
                        *target |= limb & mask;
                    }
                }
                result = self.montgomery_multiply(&result, &chosen);
            }
        }
        self.leave_montgomery(&result)
    }

    /// The inverse of a nonzero number when the modulus is prime (Fermat).
    pub fn prime_inverse(&self, value: &[u64]) -> Vec<u64> {
        let mut two = self.zero();
        two[0] = 2;
        let mut exponent = self.zero();
        subtract_limbs(&mut exponent, &self.limbs, &two);
        self.power(value, &bytes_from(&exponent, self.byte_length()))
    }
}

/// Reads big-endian bytes into `count` limbs; the bytes must fit.
pub fn limbs_from(big_endian: &[u8], count: usize) -> Vec<u64> {
    let mut limbs = vec![0u64; count];
    for (i, &byte) in big_endian.iter().rev().enumerate().take(count * LIMB_BYTES) {
        limbs[i / LIMB_BYTES] |= u64::from(byte) << (8 * (i % LIMB_BYTES));
    }
    limbs
}

/// Writes limbs as `length` big-endian bytes.
pub fn bytes_from(limbs: &[u64], length: usize) -> Vec<u8> {
    (0..length)
        .rev()
        .map(|i| {
            limbs
                .get(i / LIMB_BYTES)
                .map_or(0, |limb| (limb >> (8 * (i % LIMB_BYTES))) as u8)
        })
        .collect()
}

pub fn is_zero(value: &[u64]) -> bool {
    black_box(value.iter().fold(0, |all, &limb| all | limb)) == 0
}

pub fn is_equal(first: &[u64], second: &[u64]) -> bool {
    let length = first.len().max(second.len());
    let difference = (0..length).fold(0, |all, i| {
        all | (first.get(i).copied().unwrap_or(0) ^ second.get(i).copied().unwrap_or(0))
    });
    black_box(difference) == 0
}

/// The full product plus `addend`, long enough to hold both factors.
pub fn multiply_add(first: &[u64], second: &[u64], addend: &[u64]) -> Vec<u64> {
    let mut result = vec![0u64; first.len() + second.len()];
    result[..addend.len()].copy_from_slice(addend);
    for (i, &left) in first.iter().enumerate() {
        let mut carry = 0u64;
        for j in 0..result.len() - i {
            let right = second.get(j).copied().unwrap_or(0);
            let sum = u128::from(result[i + j]) + u128::from(left) * u128::from(right) + u128::from(carry);
            result[i + j] = sum as u64;
            carry = (sum >> LIMB_BITS) as u64;
        }
    }
    result
}

/// All ones when `bit` is 1, all zeros when it is 0.
pub fn mask_of(bit: u64) -> u64 {
    black_box(bit & 1).wrapping_neg()
}

/// `chosen` when the mask is all ones, `other` when it is zero.
pub fn select(mask: u64, chosen: &[u64], other: &[u64]) -> Vec<u64> {
    chosen
        .iter()
        .zip(other)
        .map(|(&first, &second)| (first & mask) | (second & !mask))
        .collect()
}

fn is_below(first: &[u64], second: &[u64]) -> bool {
    let mut difference = vec![0; first.len()];
    subtract_limbs(&mut difference, first, second) == 1
}

/// Adds into `target` and returns the carry.
fn add_limbs(target: &mut [u64], first: &[u64], second: &[u64]) -> u64 {
    let mut carry = 0;
    for (i, limb) in target.iter_mut().enumerate() {
        let sum = u128::from(first[i]) + u128::from(second[i]) + u128::from(carry);
        *limb = sum as u64;
        carry = (sum >> LIMB_BITS) as u64;
    }
    carry
}

/// Subtracts into `target` and returns the borrow.
fn subtract_limbs(target: &mut [u64], first: &[u64], second: &[u64]) -> u64 {
    let mut borrow = 0;
    for (i, limb) in target.iter_mut().enumerate() {
        let (difference, first_borrow) = first[i].overflowing_sub(second[i]);
        let (difference, second_borrow) = difference.overflowing_sub(borrow);
        *limb = difference;
        borrow = u64::from(first_borrow | second_borrow);
    }
    borrow
}
