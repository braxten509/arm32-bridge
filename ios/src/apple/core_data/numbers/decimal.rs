//! Apple's `NSDecimal`: its 20-byte layout and exact base-10 arithmetic.
//!
//! Used by `super::decimal_functions` (the C calls), `super::decimal_number` (`NSDecimalNumber`),
//! and `crate::apple::core_data::collections` (reading a decimal back as a number). Has no
//! Objective-C dependencies.
//!
//! A value is `mantissa × 10^exponent` with a mantissa below 2^128 and an exponent of -128 to 127.
//! Sums and products are worked out exactly in lists of decimal digits and then fitted back.
//!
//! Main parts, in order: limits and codes, the `NsDecimal` and `Digits` types, arithmetic and
//! comparison, text conversion, and the digit-list helpers.

use std::cmp::Ordering;

/// `NSRoundingMode`.
pub const ROUND_PLAIN: usize = 0;
pub const ROUND_DOWN: usize = 1;
pub const ROUND_UP: usize = 2;
pub const ROUND_BANKERS: usize = 3;

/// `NSCalculationError`.
pub const NO_ERROR: usize = 0;
pub const LOSS_OF_PRECISION: usize = 1;
pub const UNDERFLOW: usize = 2;
pub const OVERFLOW: usize = 3;
pub const DIVIDE_BY_ZERO: usize = 4;

const MINIMUM_EXPONENT: i32 = -128;
const MAXIMUM_EXPONENT: i32 = 127;
const WORDS: usize = 8;
const BITS_PER_WORD: usize = 16;
const LENGTH_SHIFT: u32 = 8;
const LENGTH_MASK: u32 = 0xF;
const NEGATIVE_BIT: u32 = 1 << 12;
const COMPACT_BIT: u32 = 1 << 13;
const BASE: u8 = 10;
/// Decimal places a division works out before cutting the quotient to a mantissa.
const QUOTIENT_PLACES: usize = 38;
/// Up to this many digits in a divisor Apple keeps to those zeros (measured on iOS 18.5).
const SHORT_DIVISOR_DIGITS: usize = 29;
/// Not one of Apple's modes: digits a mantissa has no room for are cut off, never rounded.
const CUT_OFF: usize = usize::MAX;
/// Digits of the largest mantissa, `u128::MAX`.
const MANTISSA_DIGITS: usize = 39;
/// Text exponents beyond this overflow or underflow whatever the digits are.
const TEXT_EXPONENT_LIMIT: i32 = 100_000;

/// The C struct: `_exponent:8, _length:4, _isNegative:1, _isCompact:1, _reserved:18, _mantissa[8]`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NsDecimal {
    bits: u32,
    mantissa: [u16; WORDS],
}

/// An unbounded decimal integer, least significant digit first, with no leading zeros.
type Digits = Vec<u8>;

impl NsDecimal {
    /// Not a number: no mantissa words, negative bit set.
    pub fn invalid() -> NsDecimal {
        NsDecimal {
            bits: NEGATIVE_BIT,
            mantissa: [0; WORDS],
        }
    }

    pub fn from_signed(value: i64) -> NsDecimal {
        Self::fitted(value < 0, value.unsigned_abs() as u128, 0)
    }

    pub fn from_unsigned(value: u64) -> NsDecimal {
        Self::fitted(false, value as u128, 0)
    }

    /// The shortest decimal that reads back as `value`; NaN and infinities are not numbers.
    pub fn from_f64(value: f64) -> NsDecimal {
        if !value.is_finite() {
            return Self::invalid();
        }
        Self::parse(&format!("{value:e}"), ".")
    }

    /// `mantissa × 10^exponent`, not a number when it cannot be held.
    pub fn fitted(negative: bool, mantissa: u128, exponent: i32) -> NsDecimal {
        fit(negative, digits_of(mantissa), exponent, ROUND_PLAIN, false).0
    }

    pub fn is_invalid(&self) -> bool {
        self.length() == 0 && self.bits & NEGATIVE_BIT != 0
    }

    pub fn is_negative(&self) -> bool {
        self.bits & NEGATIVE_BIT != 0 && self.length() != 0
    }

    /// `NSComparisonResult` order; not-a-number sorts below every number.
    pub fn compare(&self, other: &NsDecimal) -> Ordering {
        match (self.is_invalid(), other.is_invalid()) {
            (true, true) => return Ordering::Equal,
            (true, false) => return Ordering::Less,
            (false, true) => return Ordering::Greater,
            (false, false) => {}
        }
        let sign = |value: &NsDecimal| match value.mantissa() {
            0 => 0,
            _ if value.is_negative() => -1,
            _ => 1,
        };
        let (mine, theirs) = (sign(self), sign(other));
        if mine != theirs || mine == 0 {
            return mine.cmp(&theirs);
        }
        let common = self.exponent().min(other.exponent());
        let magnitude = compare_digits(
            &shifted(self.digits(), (self.exponent() - common) as usize),
            &shifted(other.digits(), (other.exponent() - common) as usize),
        );
        if mine < 0 {
            magnitude.reverse()
        } else {
            magnitude
        }
    }

    /// Adds; like the other three operations, it cuts off digits that don't fit, as Apple does.
    pub fn add(&self, other: &NsDecimal) -> (NsDecimal, usize) {
        let (total, error, lost) = self.sum(other, other.is_negative());
        (total, if lost { error.max(LOSS_OF_PRECISION) } else { error })
    }

    /// Subtracts. Unlike `add` it stays silent about digits cut off to line the two up, as Apple does.
    pub fn subtract(&self, other: &NsDecimal) -> (NsDecimal, usize) {
        let (total, error, _) = self.sum(other, !other.is_negative());
        (total, error)
    }

    pub fn multiply(&self, other: &NsDecimal) -> (NsDecimal, usize) {
        if self.is_invalid() || other.is_invalid() {
            return (Self::invalid(), OVERFLOW);
        }
        let product = multiplied(&self.digits(), &other.digits());
        let negative = self.is_negative() != other.is_negative();
        fit(negative, product, self.exponent() + other.exponent(), CUT_OFF, false)
    }

    pub fn divide(&self, other: &NsDecimal) -> (NsDecimal, usize) {
        if self.is_invalid() || other.is_invalid() {
            return (Self::invalid(), OVERFLOW);
        }
        let (dividend, divisor) = (self.digits(), other.digits());
        if divisor.is_empty() {
            return (Self::invalid(), DIVIDE_BY_ZERO);
        }
        if dividend.is_empty() {
            return (Self::packed(false, 0, 0), NO_ERROR);
        }
        // Apple adds the same number of zeros to almost every dividend; only a longer divisor, which
        // would eat them all up, gets enough for a whole mantissa of digits.
        let shift = if divisor.len() <= SHORT_DIVISOR_DIGITS {
            QUOTIENT_PLACES
        } else {
            QUOTIENT_PLACES + divisor.len()
        };
        let (quotient, _) = divided(&shifted(dividend, shift), &divisor);
        let exponent = self.exponent() - other.exponent() - shift as i32;
        // Apple fills every digit before dropping zeros, so a tiny answer runs out of room early.
        if exponent + quotient.len() as i32 - (QUOTIENT_PLACES as i32) < MINIMUM_EXPONENT {
            return (Self::invalid(), UNDERFLOW);
        }
        let negative = self.is_negative() != other.is_negative();
        // Apple does not call an endless answer such as 1/3 a loss of precision.
        match fit(negative, quotient, exponent, CUT_OFF, false) {
            (value, LOSS_OF_PRECISION) => (value, NO_ERROR),
            other => other,
        }
    }

    /// `self` to the `power`, by repeated squaring.
    pub fn power(&self, power: u64) -> (NsDecimal, usize) {
        if self.is_invalid() {
            return (Self::invalid(), OVERFLOW);
        }
        let (mut result, mut base, mut left) = (Self::from_unsigned(1), *self, power);
        let mut worst = NO_ERROR;
        while left > 0 {
            if left & 1 != 0 {
                let (product, error) = result.multiply(&base);
                result = product;
                worst = worst.max(error);
            }
            left >>= 1;
            if left > 0 {
                let (square, error) = base.multiply(&base);
                base = square;
                worst = worst.max(error);
            }
            if worst == OVERFLOW {
                return (Self::invalid(), OVERFLOW);
            }
        }
        (result, worst)
    }

    /// `self × 10^power`.
    pub fn times_power_of_ten(&self, power: i32, mode: usize) -> (NsDecimal, usize) {
        if self.is_invalid() {
            return (Self::invalid(), OVERFLOW);
        }
        let exponent = self.exponent().saturating_add(power);
        fit(self.is_negative(), self.digits(), exponent, mode, false)
    }

    /// Keeps at most `scale` digits after the decimal point; says whether anything was lost.
    pub fn rounded(&self, scale: i32, mode: usize) -> (NsDecimal, bool) {
        let drop = -scale - self.exponent();
        if self.is_invalid() || drop <= 0 {
            return (*self, false);
        }
        let (mut kept, lost) = dropped(&self.digits(), drop as usize, self.is_negative(), mode, false);
        if kept.is_empty() {
            return (Self::packed(false, 0, 0), lost);
        }
        let zeros = kept.iter().take_while(|&&digit| digit == 0).count();
        kept.drain(..zeros);
        let (value, _) = fit(self.is_negative(), kept, zeros as i32 - scale, mode, false);
        (value, lost)
    }

    /// Strips trailing zeros from the mantissa (`NSDecimalCompact`).
    pub fn compacted(&self) -> NsDecimal {
        if self.is_invalid() {
            return *self;
        }
        fit(self.is_negative(), self.digits(), self.exponent(), ROUND_PLAIN, false).0
    }

    /// Plain notation with `separator` for the decimal point, `NaN` for not-a-number.
    pub fn text(&self, separator: &str) -> String {
        if self.is_invalid() {
            return "NaN".into();
        }
        let mut digits: String = self.mantissa().to_string();
        let exponent = self.exponent();
        if self.mantissa() == 0 {
            return digits;
        }
        if exponent >= 0 {
            digits.push_str(&"0".repeat(exponent as usize));
        } else {
            let places = (-exponent) as usize;
            if digits.len() <= places {
                digits.insert_str(0, &"0".repeat(places - digits.len() + 1));
            }
            digits.insert_str(digits.len() - places, separator);
        }
        if self.is_negative() {
            digits.insert(0, '-');
        }
        digits
    }

    pub fn to_f64(self) -> f64 {
        if self.is_invalid() {
            return f64::NAN;
        }
        // Apple scales one decimal place at a time, and its answers show the rounding of each.
        let mut value = self.mantissa() as f64;
        let exponent = self.exponent();
        for _ in 0..exponent.unsigned_abs() {
            value = if exponent < 0 {
                value / BASE as f64
            } else {
                value * BASE as f64
            };
        }
        if self.is_negative() {
            -value
        } else {
            value
        }
    }

    /// The value as an `i64`, only when that is exact.
    pub fn whole(&self) -> Option<i64> {
        i64::try_from(self.whole_wide()?).ok()
    }

    pub(crate) fn whole_wide(&self) -> Option<i128> {
        if self.is_invalid() || self.exponent() < 0 {
            return None;
        }
        let scale = 10i128.checked_pow(self.exponent() as u32)?;
        let magnitude = i128::try_from(self.mantissa()).ok()?.checked_mul(scale)?;
        Some(if self.is_negative() { -magnitude } else { magnitude })
    }

    /// The length, flags and words used by the keyed decimal archive.
    pub(super) fn archive_parts(self) -> (i32, usize, bool, bool, [u16; WORDS]) {
        (
            self.exponent(),
            self.length(),
            self.bits & NEGATIVE_BIT != 0,
            self.bits & COMPACT_BIT != 0,
            self.mantissa,
        )
    }

    pub(super) fn from_archive(
        exponent: i8,
        length: usize,
        negative: bool,
        compact: bool,
        mantissa: [u16; WORDS],
    ) -> Self {
        let bits = exponent as u8 as u32
            | (length as u32) << LENGTH_SHIFT
            | if negative { NEGATIVE_BIT } else { 0 }
            | if compact { COMPACT_BIT } else { 0 };
        Self { bits, mantissa }
    }

    /// Reads the number at the start of `text` (after spaces); not-a-number when none starts it.
    pub fn parse(text: &str, separator: &str) -> NsDecimal {
        let normalized = crate::apple::core_data::language_data::numbers::normalize_digits(text);
        let bytes = normalized.trim_start().as_bytes();
        let negative = bytes.first() == Some(&b'-');
        let mut at = usize::from(matches!(bytes.first(), Some(b'-' | b'+')));
        let mut digits = Digits::new();
        let (mut exponent, mut seen, mut point) = (0i32, false, false);
        while let Some(&byte) = bytes.get(at) {
            if byte.is_ascii_digit() {
                seen = true;
                if !(digits.is_empty() && byte == b'0') {
                    digits.push(byte - b'0');
                }
                exponent = exponent.saturating_sub(i32::from(point));
                at += 1;
            } else if !point && !separator.is_empty() && bytes[at..].starts_with(separator.as_bytes()) {
                point = true;
                at += separator.len();
            } else {
                break;
            }
        }
        if !seen {
            return Self::invalid();
        }
        if matches!(bytes.get(at), Some(b'e' | b'E')) {
            let mut next = at + 1;
            let minus = bytes.get(next) == Some(&b'-');
            if matches!(bytes.get(next), Some(b'-' | b'+')) {
                next += 1;
            }
            let mut value = 0i32;
            while let Some(digit) = bytes.get(next).filter(|byte| byte.is_ascii_digit()) {
                value = (value * 10 + i32::from(digit - b'0')).min(TEXT_EXPONENT_LIMIT);
                next += 1;
            }
            exponent = exponent.saturating_add(if minus { -value } else { value });
        }
        digits.reverse();
        fit(negative, digits, exponent, ROUND_PLAIN, false).0
    }

    /// Packs a value that already fits; zero is always positive with exponent 0.
    fn packed(negative: bool, exponent: i32, mantissa: u128) -> NsDecimal {
        if mantissa == 0 {
            return NsDecimal {
                bits: COMPACT_BIT,
                mantissa: [0; WORDS],
            };
        }
        let mut words = [0u16; WORDS];
        for (index, word) in words.iter_mut().enumerate() {
            *word = (mantissa >> (index * BITS_PER_WORD)) as u16;
        }
        let length = words.iter().rposition(|&word| word != 0).map_or(0, |at| at + 1);
        let mut bits = (exponent as u8) as u32 | (length as u32) << LENGTH_SHIFT | COMPACT_BIT;
        if negative {
            bits |= NEGATIVE_BIT;
        }
        NsDecimal { bits, mantissa: words }
    }

    fn length(&self) -> usize {
        ((self.bits >> LENGTH_SHIFT) & LENGTH_MASK).min(WORDS as u32) as usize
    }

    fn exponent(&self) -> i32 {
        self.bits as u8 as i8 as i32
    }

    fn mantissa(&self) -> u128 {
        self.mantissa[..self.length()]
            .iter()
            .rev()
            .fold(0, |total, &word| total << BITS_PER_WORD | word as u128)
    }

    fn digits(&self) -> Digits {
        digits_of(self.mantissa())
    }

    /// Both values with the same exponent, and the error of rounding one that has no room for more digits.
    pub(super) fn lined_up(&self, other: &NsDecimal, mode: usize) -> (NsDecimal, NsDecimal, usize) {
        if self.is_invalid() || other.is_invalid() || self.exponent() == other.exponent() {
            return (*self, *other, NO_ERROR);
        }
        if self.exponent() < other.exponent() {
            let (second, first, error) = other.lined_up(self, mode);
            return (first, second, error);
        }
        let (mut mantissa, mut common) = (self.mantissa(), self.exponent());
        while common > other.exponent() {
            let Some(longer) = mantissa.checked_mul(BASE as u128) else {
                break;
            };
            mantissa = longer;
            common -= 1;
        }
        let below = (common - other.exponent()) as usize;
        let (kept, lost) = dropped(&other.digits(), below, other.is_negative(), mode, false);
        let mut pair = [
            Self::packed(self.is_negative(), common, mantissa),
            Self::packed(other.is_negative(), common, value_of(&kept).unwrap_or(0)),
        ];
        for value in &mut pair {
            value.bits &= !COMPACT_BIT;
        }
        (pair[0], pair[1], if lost { LOSS_OF_PRECISION } else { NO_ERROR })
    }

    /// The sum, its error, and whether lining the two up cut off any digits.
    fn sum(&self, other: &NsDecimal, other_negative: bool) -> (NsDecimal, usize, bool) {
        if self.is_invalid() || other.is_invalid() {
            return (Self::invalid(), OVERFLOW, false);
        }
        // The value with the larger exponent takes on digits while its mantissa has room; whatever
        // the other one has below that is cut off.
        let (larger, smaller) = if self.exponent() >= other.exponent() {
            (self, other)
        } else {
            (other, self)
        };
        let (mut mantissa, mut common) = (larger.mantissa(), larger.exponent());
        while mantissa != 0 && common > smaller.exponent() {
            let Some(longer) = mantissa.checked_mul(BASE as u128) else {
                break;
            };
            mantissa = longer;
            common -= 1;
        }
        if mantissa == 0 {
            common = smaller.exponent();
        }
        let at_common = |value: &NsDecimal| -> (Digits, bool) {
            let digits = value.digits();
            match value.exponent() - common {
                above @ 0.. => (shifted(digits, above as usize), false),
                below => dropped(&digits, below.unsigned_abs() as usize, false, CUT_OFF, false),
            }
        };
        let ((mine, mine_lost), (theirs, theirs_lost)) = (at_common(self), at_common(other));
        let negative = self.is_negative();
        let (negative, total) = if negative == other_negative {
            (negative, added(&mine, &theirs))
        } else if compare_digits(&mine, &theirs) == Ordering::Less {
            (other_negative, subtracted(&theirs, &mine))
        } else {
            (negative, subtracted(&mine, &theirs))
        };
        let (value, error) = fit(negative, total, common, CUT_OFF, false);
        (value, error, mine_lost || theirs_lost)
    }
}

/// Rounds `digits × 10^exponent` into an `NsDecimal`; `inexact` says digits were already cut off.
fn fit(negative: bool, digits: Digits, exponent: i32, mode: usize, inexact: bool) -> (NsDecimal, usize) {
    if digits.is_empty() {
        let error = if inexact { LOSS_OF_PRECISION } else { NO_ERROR };
        return (NsDecimal::packed(false, 0, 0), error);
    }
    let mut drop = digits
        .len()
        .saturating_sub(MANTISSA_DIGITS)
        .max(MINIMUM_EXPONENT.saturating_sub(exponent).max(0) as usize);
    let (mut mantissa, lost) = loop {
        let (kept, lost) = dropped(&digits, drop, negative, mode, inexact);
        match value_of(&kept) {
            Some(value) => break (value, lost),
            None => drop += 1,
        }
    };
    let mut exponent = exponent.saturating_add(drop.min(TEXT_EXPONENT_LIMIT as usize) as i32);
    if mantissa == 0 {
        return (NsDecimal::packed(false, 0, 0), UNDERFLOW);
    }
    while mantissa.is_multiple_of(BASE as u128) && exponent < MAXIMUM_EXPONENT {
        mantissa /= BASE as u128;
        exponent += 1;
    }
    while exponent > MAXIMUM_EXPONENT {
        let Some(larger) = mantissa.checked_mul(BASE as u128) else {
            return (NsDecimal::invalid(), OVERFLOW);
        };
        mantissa = larger;
        exponent -= 1;
    }
    let error = if lost { LOSS_OF_PRECISION } else { NO_ERROR };
    (NsDecimal::packed(negative, exponent, mantissa), error)
}

/// Removes the lowest `count` digits, rounding by `mode`; also says whether the value changed.
fn dropped(digits: &[u8], count: usize, negative: bool, mode: usize, inexact: bool) -> (Digits, bool) {
    let mut kept: Digits = digits.get(count..).map_or_else(Vec::new, <[u8]>::to_vec);
    // The first digit cut off, and whether anything non-zero lies below it.
    let (first, below) = match count {
        0 => (0, inexact),
        _ => (
            digits.get(count - 1).copied().unwrap_or(0),
            inexact || digits.iter().take(count - 1).any(|&digit| digit != 0),
        ),
    };
    let lost = first != 0 || below;
    let half = BASE / 2;
    let up = lost
        && match mode {
            CUT_OFF => false,
            ROUND_DOWN => negative,
            ROUND_UP => !negative,
            ROUND_BANKERS => {
                first > half || (first == half && (below || kept.first().is_some_and(|digit| digit % 2 == 1)))
            }
            // `ROUND_PLAIN`: halves go away from zero.
            _ => first >= half,
        };
    if up {
        kept = added(&kept, &[1]);
    }
    (kept, lost)
}

fn digits_of(mut value: u128) -> Digits {
    let mut digits = Digits::new();
    while value > 0 {
        digits.push((value % BASE as u128) as u8);
        value /= BASE as u128;
    }
    digits
}

fn value_of(digits: &[u8]) -> Option<u128> {
    digits.iter().rev().try_fold(0u128, |total, &digit| {
        total.checked_mul(BASE as u128)?.checked_add(digit as u128)
    })
}

fn shifted(digits: Digits, places: usize) -> Digits {
    if digits.is_empty() {
        return digits;
    }
    let mut result = vec![0; places];
    result.extend(digits);
    result
}

fn compare_digits(first: &[u8], second: &[u8]) -> Ordering {
    first
        .len()
        .cmp(&second.len())
        .then_with(|| first.iter().rev().cmp(second.iter().rev()))
}

fn added(first: &[u8], second: &[u8]) -> Digits {
    let mut result = Digits::new();
    let mut carry = 0;
    for index in 0..first.len().max(second.len()) {
        let total = first.get(index).unwrap_or(&0) + second.get(index).unwrap_or(&0) + carry;
        result.push(total % BASE);
        carry = total / BASE;
    }
    if carry > 0 {
        result.push(carry);
    }
    result
}

/// `larger - smaller`.
fn subtracted(larger: &[u8], smaller: &[u8]) -> Digits {
    let mut result = Digits::new();
    let mut borrow = 0;
    for (index, &digit) in larger.iter().enumerate() {
        let taken = smaller.get(index).unwrap_or(&0) + borrow;
        borrow = u8::from(digit < taken);
        result.push(digit + borrow * BASE - taken);
    }
    while result.last() == Some(&0) {
        result.pop();
    }
    result
}

fn multiplied(first: &[u8], second: &[u8]) -> Digits {
    if first.is_empty() || second.is_empty() {
        return Digits::new();
    }
    let mut totals = vec![0u32; first.len() + second.len()];
    for (low, &left) in first.iter().enumerate() {
        for (high, &right) in second.iter().enumerate() {
            totals[low + high] += left as u32 * right as u32;
        }
    }
    let mut carry = 0;
    let mut result: Digits = totals
        .into_iter()
        .map(|total| {
            let sum = total + carry;
            carry = sum / BASE as u32;
            (sum % BASE as u32) as u8
        })
        .collect();
    while result.last() == Some(&0) {
        result.pop();
    }
    result
}

/// Long division: the whole quotient, and whether a remainder was left.
fn divided(dividend: &[u8], divisor: &[u8]) -> (Digits, bool) {
    let mut quotient = vec![0; dividend.len()];
    let mut remainder = Digits::new();
    for (index, &digit) in dividend.iter().enumerate().rev() {
        if !remainder.is_empty() || digit != 0 {
            remainder.insert(0, digit);
        }
        while compare_digits(&remainder, divisor) != Ordering::Less {
            remainder = subtracted(&remainder, divisor);
            quotient[index] += 1;
        }
    }
    while quotient.last() == Some(&0) {
        quotient.pop();
    }
    (quotient, !remainder.is_empty())
}
