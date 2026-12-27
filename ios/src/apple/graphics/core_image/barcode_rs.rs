//! Shared GF(2^w) Reed-Solomon encoders and Berlekamp-Massey / Chien / Forney error corrector.
//!
//! Used by `super::barcode_qr` and `super::barcode_qr_tables` for QR coding (`w=8`, primitive
//! `0x11D`, first root 0) and `super::barcode_aztec` / `super::barcode_aztec_decode` for Aztec
//! mode-message and payload coding (`w=4,6,8,10,12`, first root 1). Uses no other modules.
//!
//! Main parts, in order: Galois-field log/exp tables, Reed-Solomon encoders, syndrome evaluation,
//! Berlekamp-Massey locator search, Chien root finding, and Forney correction with verification.

/// Galois field tables for `GF(2^word_size)` with the given primitive polynomial.
struct GaloisField {
    order: usize,
    exp: Vec<u16>,
    log: Vec<usize>,
}

impl GaloisField {
    fn new(word_size: usize, primitive: u32) -> Self {
        let order = 1usize << word_size;
        let max_value = order - 1;
        let mut exp = vec![0u16; max_value * 2];
        let mut log = vec![0usize; order];
        let mut value = 1u32;
        for power in 0..max_value {
            exp[power] = value as u16;
            exp[power + max_value] = value as u16;
            log[value as usize] = power;
            value <<= 1;
            if value >= order as u32 {
                value ^= primitive;
            }
        }
        Self { order, exp, log }
    }

    fn multiply(&self, first: u16, second: u16) -> u16 {
        if first == 0 || second == 0 {
            return 0;
        }
        self.exp[self.log[first as usize] + self.log[second as usize]]
    }

    fn inverse(&self, value: u16) -> u16 {
        let max_value = self.order - 1;
        self.exp[max_value - self.log[value as usize]]
    }
}

/// Computes `ecc_count` Reed-Solomon parity symbols in `GF(2^word_size)` starting at `alpha^first_root`.
pub(super) fn rs_encode_words(
    data: &[u16],
    ecc_count: usize,
    word_size: usize,
    primitive: u32,
    first_root: usize,
) -> Vec<u16> {
    let field = GaloisField::new(word_size, primitive);
    let max_value = field.order - 1;
    let mut generator = vec![0u16; ecc_count + 1];
    generator[0] = 1;
    for degree in 0..ecc_count {
        let root = field.exp[(first_root + degree) % max_value];
        for index in (0..=degree).rev() {
            let scaled = field.multiply(generator[index], root);
            generator[index + 1] ^= scaled;
        }
    }
    let mut remainder = vec![0u16; ecc_count];
    for &word in data {
        let factor = word ^ remainder[0];
        remainder.rotate_left(1);
        remainder[ecc_count - 1] = 0;
        for index in 0..ecc_count {
            remainder[index] ^= field.multiply(generator[index + 1], factor);
        }
    }
    remainder
}

/// Computes `degree` GF(2^8) Reed-Solomon parity bytes for QR (`0x11D`, first root `alpha^0`).
pub(super) fn rs_encode_qr(data: &[u8], degree: usize) -> Vec<u8> {
    let words: Vec<u16> = data.iter().map(|&byte| u16::from(byte)).collect();
    rs_encode_words(&words, degree, 8, 0x11D, 0)
        .into_iter()
        .map(|word| word as u8)
        .collect()
}

/// Corrects `received` in place using `ecc_count` Reed-Solomon parity symbols.
///
/// Returns `true` when `received` has zero syndromes after correction, or `false` when the block
/// has too many errors or an out-of-range error position.
pub(super) fn rs_correct(
    received: &mut [u16],
    ecc_count: usize,
    word_size: usize,
    primitive: u32,
    first_root: usize,
) -> bool {
    if ecc_count == 0 || received.len() <= ecc_count || received.len() >= (1usize << word_size) {
        return false;
    }
    let field = GaloisField::new(word_size, primitive);
    let max_value = field.order - 1;
    if received.iter().any(|&word| (word as usize) >= field.order) {
        return false;
    }

    let syndromes = compute_syndromes(received, ecc_count, first_root, &field);
    if syndromes.iter().all(|&value| value == 0) {
        return true;
    }

    let locator = berlekamp_massey(&syndromes, &field);
    let error_count = locator.len().saturating_sub(1);
    if error_count == 0 || error_count * 2 > ecc_count {
        return false;
    }

    // Chien search for error positions within the received block.
    let mut positions = Vec::with_capacity(error_count);
    for power in 0..received.len() {
        let x_loc = field.exp[power % max_value];
        let x_inv = field.exp[(max_value - (power % max_value)) % max_value];
        if evaluate_poly(&locator, x_inv, &field) == 0 {
            positions.push((received.len() - 1 - power, x_loc, x_inv));
        }
    }
    if positions.len() != error_count {
        return false;
    }

    // Compute error evaluator polynomial omega(x) = (S(x) * locator(x)) mod x^ecc_count.
    let mut omega = vec![0u16; ecc_count];
    for left_index in 0..ecc_count {
        if syndromes[left_index] == 0 {
            continue;
        }
        for (right_index, &coeff) in locator.iter().enumerate() {
            if left_index + right_index < ecc_count && coeff != 0 {
                omega[left_index + right_index] ^= field.multiply(syndromes[left_index], coeff);
            }
        }
    }

    // Formal derivative locator'(x) in characteristic 2 keeps odd-index terms shifted by 1.
    let mut derivative = vec![0u16; locator.len().saturating_sub(1)];
    for index in (1..locator.len()).step_by(2) {
        derivative[index - 1] = locator[index];
    }

    for (position, x_loc, x_inv) in positions {
        let denominator = evaluate_poly(&derivative, x_inv, &field);
        if denominator == 0 {
            return false;
        }
        let numerator = evaluate_poly(&omega, x_inv, &field);
        let base_magnitude = field.multiply(numerator, field.inverse(denominator));
        let magnitude = if first_root == 0 {
            field.multiply(x_loc, base_magnitude)
        } else {
            base_magnitude
        };
        received[position] ^= magnitude;
    }

    compute_syndromes(received, ecc_count, first_root, &field)
        .into_iter()
        .all(|value| value == 0)
}

fn compute_syndromes(received: &[u16], ecc_count: usize, first_root: usize, field: &GaloisField) -> Vec<u16> {
    let max_value = field.order - 1;
    let mut syndromes = Vec::with_capacity(ecc_count);
    for index in 0..ecc_count {
        let root = field.exp[(first_root + index) % max_value];
        let mut total = 0u16;
        for &word in received {
            total = field.multiply(total, root) ^ word;
        }
        syndromes.push(total);
    }
    syndromes
}

fn berlekamp_massey(syndromes: &[u16], field: &GaloisField) -> Vec<u16> {
    let mut locator = vec![1u16];
    let mut old_locator = vec![1u16];
    let mut shift = 1usize;
    let mut old_degree = 0usize;

    for step in 0..syndromes.len() {
        let mut discrepancy = syndromes[step];
        for index in 1..locator.len() {
            discrepancy ^= field.multiply(locator[index], syndromes[step - index]);
        }
        if discrepancy == 0 {
            shift += 1;
            continue;
        }
        let previous = locator.clone();
        let needed = old_locator.len() + shift;
        if locator.len() < needed {
            locator.resize(needed, 0);
        }
        for (index, &coeff) in old_locator.iter().enumerate() {
            if coeff != 0 {
                locator[index + shift] ^= field.multiply(discrepancy, coeff);
            }
        }
        if 2 * old_degree <= step {
            old_degree = step + 1 - old_degree;
            let scale = field.inverse(discrepancy);
            old_locator = previous.into_iter().map(|coeff| field.multiply(coeff, scale)).collect();
            shift = 1;
        } else {
            shift += 1;
        }
    }
    while locator.len() > 1 && locator.last() == Some(&0) {
        locator.pop();
    }
    locator
}

fn evaluate_poly(coefficients: &[u16], point: u16, field: &GaloisField) -> u16 {
    let mut result = 0u16;
    let mut power = 1u16;
    for &coeff in coefficients {
        if coeff != 0 {
            result ^= field.multiply(coeff, power);
        }
        power = field.multiply(power, point);
    }
    result
}
