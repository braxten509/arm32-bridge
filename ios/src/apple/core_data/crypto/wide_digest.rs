//! SHA-384 and SHA-512, the SHA-2 hashes that work on 64-bit words.
//!
//! Used by `super::digest`, `super::derivation`, and `super::streaming_hmac`. Uses nothing outside
//! the standard library.
//!
//! The two differ only in their starting values and in how much of the result
//! is kept.
//!
//! Main parts, in order: sizes and constants, the two public hashes, and the shared
//! padding and block compression.

/// Block size in bytes of both hashes (and of HMAC over them).
pub(super) const WIDE_BLOCK_BYTES: usize = 128;
/// The bytes at a last block's end that hold the message's length in bits.
const LENGTH_BYTES: usize = 16;

pub(super) const SHA384_START: [u64; 8] = [
    0xcbbb9d5dc1059ed8,
    0x629a292a367cd507,
    0x9159015a3070dd17,
    0x152fecd8f70e5939,
    0x67332667ffc00b31,
    0x8eb44a8768581511,
    0xdb0c2e0d64f98fa7,
    0x47b5481dbefa4fa4,
];
pub(super) const SHA512_START: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];
const ROUND_CONSTANTS: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];

/// Computes the 48-byte SHA-384 digest of `data`.
pub(super) fn sha384(data: &[u8]) -> Vec<u8> {
    hash_from(SHA384_START, data, 48)
}

/// Computes the 64-byte SHA-512 digest of `data`.
pub(super) fn sha512(data: &[u8]) -> Vec<u8> {
    hash_from(SHA512_START, data, 64)
}

fn hash_from(mut state: [u64; 8], data: &[u8], digest_bytes: usize) -> Vec<u8> {
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % WIDE_BLOCK_BYTES != WIDE_BLOCK_BYTES - LENGTH_BYTES {
        message.push(0);
    }
    message.extend_from_slice(&(data.len() as u128 * 8).to_be_bytes());
    for block in message.chunks_exact(WIDE_BLOCK_BYTES) {
        compress(&mut state, block);
    }
    let mut digest: Vec<u8> = state.iter().flat_map(|word| word.to_be_bytes()).collect();
    digest.truncate(digest_bytes);
    digest
}

pub(super) fn compress(state: &mut [u64; 8], block: &[u8]) {
    let mut schedule = [0u64; 80];
    for (slot, bytes) in schedule.iter_mut().zip(block.chunks_exact(8)) {
        let mut word = [0u8; 8];
        word.copy_from_slice(bytes);
        *slot = u64::from_be_bytes(word);
    }
    for i in 16..80 {
        let sigma_zero = schedule[i - 15].rotate_right(1) ^ schedule[i - 15].rotate_right(8) ^ (schedule[i - 15] >> 7);
        let sigma_one = schedule[i - 2].rotate_right(19) ^ schedule[i - 2].rotate_right(61) ^ (schedule[i - 2] >> 6);
        schedule[i] = schedule[i - 16]
            .wrapping_add(sigma_zero)
            .wrapping_add(schedule[i - 7])
            .wrapping_add(sigma_one);
    }
    let mut working = *state;
    for i in 0..80 {
        let upper_sigma_one = working[4].rotate_right(14) ^ working[4].rotate_right(18) ^ working[4].rotate_right(41);
        let choose = (working[4] & working[5]) ^ (!working[4] & working[6]);
        let sum_one = working[7]
            .wrapping_add(upper_sigma_one)
            .wrapping_add(choose)
            .wrapping_add(ROUND_CONSTANTS[i])
            .wrapping_add(schedule[i]);
        let upper_sigma_zero = working[0].rotate_right(28) ^ working[0].rotate_right(34) ^ working[0].rotate_right(39);
        let majority = (working[0] & working[1]) ^ (working[0] & working[2]) ^ (working[1] & working[2]);
        let sum_two = upper_sigma_zero.wrapping_add(majority);
        working = [
            sum_one.wrapping_add(sum_two),
            working[0],
            working[1],
            working[2],
            working[3].wrapping_add(sum_one),
            working[4],
            working[5],
            working[6],
        ];
    }
    for (slot, value) in state.iter_mut().zip(working) {
        *slot = slot.wrapping_add(value);
    }
}
