//! PKCS#12 MAC verification, PKCS#12 KDF, PBES1/PBES2 decryption, and RFC 2268 RC2-CBC.
//!
//! Used by `super::pkcs12` during `SecPKCS12Import` to authenticate PFX archives and decrypt
//! encrypted bags (AES-CBC, 3DES-CBC, DES-CBC, RC2-CBC, and RC4).
//!
//! Uses `crate::apple::core_data::crypto::{self, Hash}`, `crate::apple_system::secret_bytes`,
//! `super::der`, and status codes from `super`. Passwords, derived keys and what is decrypted are
//! kept in buffers that wipe themselves.
//!
//! Main parts, in order: PBE/cipher/hash OIDs and RC2 permutation table, public `verify_mac_data`
//! and `decrypt_pbe` functions, and private KDF, PBES2, RC2-CBC, and OID helpers.

use crate::apple::core_data::crypto::{self, Hash};
use crate::apple_system::secret_bytes::SecretBytes;

use super::der::{self, Reader};
use super::{AUTH_FAILED, DECODE_ERROR};

/// PKCS#12 PBE and PBES2 / PBKDF2 / cipher / hash OIDs.
const OID_PBE_SHA1_RC4_128: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x01];
const OID_PBE_SHA1_RC4_40: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x02];
const OID_PBE_SHA1_3DES_3KEY: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x03];
const OID_PBE_SHA1_3DES_2KEY: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x04];
const OID_PBE_SHA1_RC2_128: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x05];
const OID_PBE_SHA1_RC2_40: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x0c, 0x01, 0x06];
const OID_PBKDF2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0c];
const OID_PBES2: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x05, 0x0d];
const OID_HMAC_SHA1: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x07];
const OID_HMAC_SHA224: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x08];
const OID_HMAC_SHA256: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x09];
const OID_HMAC_SHA384: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x0a];
const OID_HMAC_SHA512: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x0b];
const OID_AES128_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x02];
const OID_AES192_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x16];
const OID_AES256_CBC: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x01, 0x2a];
const OID_DES_EDE3_CBC: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x03, 0x07];
const OID_DES_CBC: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x07];
const OID_HASH_SHA1: &[u8] = &[0x2b, 0x0e, 0x03, 0x02, 0x1a];
const OID_HASH_SHA256: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01];
const OID_HASH_SHA384: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x02];
const OID_HASH_SHA512: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x03];
const OID_HASH_SHA224: &[u8] = &[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x04];

/// CommonCrypto algorithm numbers and PKCS#7 padding option for `crypto::crypt`.
const CC_ALG_AES: u32 = 0;
const CC_ALG_DES: u32 = 1;
const CC_ALG_3DES: u32 = 2;
const CC_ALG_RC4: u32 = 4;
const CC_OPT_PKCS7: u32 = 1;

const KDF_ID_KEY: u8 = 1;
const KDF_ID_IV: u8 = 2;
const KDF_ID_MAC: u8 = 3;
const MAXIMUM_ITERATIONS: u32 = 10_000_000;

/// RFC 2268 RC2 key-expansion permutation table.
#[rustfmt::skip]
const RC2_PITABLE: [u8; 256] = [
    0xd9, 0x78, 0xf9, 0xc4, 0x19, 0xdd, 0xb5, 0xed, 0x28, 0xe9, 0xfd, 0x79, 0x4a, 0xa0, 0xd8, 0x9d,
    0xc6, 0x7e, 0x37, 0x83, 0x2b, 0x76, 0x53, 0x8e, 0x62, 0x4c, 0x64, 0x88, 0x44, 0x8b, 0xfb, 0xa2,
    0x17, 0x9a, 0x59, 0xf5, 0x87, 0xb3, 0x4f, 0x13, 0x61, 0x45, 0x6d, 0x8d, 0x09, 0x81, 0x7d, 0x32,
    0xbd, 0x8f, 0x40, 0xeb, 0x86, 0xb7, 0x7b, 0x0b, 0xf0, 0x95, 0x21, 0x22, 0x5c, 0x6b, 0x4e, 0x82,
    0x54, 0xd6, 0x65, 0x93, 0xce, 0x60, 0xb2, 0x1c, 0x73, 0x56, 0xc0, 0x14, 0xa7, 0x8c, 0xf1, 0xdc,
    0x12, 0x75, 0xca, 0x1f, 0x3b, 0xbe, 0xe4, 0xd1, 0x42, 0x3d, 0xd4, 0x30, 0xa3, 0x3c, 0xb6, 0x26,
    0x6f, 0xbf, 0x0e, 0xda, 0x46, 0x69, 0x07, 0x57, 0x27, 0xf2, 0x1d, 0x9b, 0xbc, 0x94, 0x43, 0x03,
    0xf8, 0x11, 0xc7, 0xf6, 0x90, 0xef, 0x3e, 0xe7, 0x06, 0xc3, 0xd5, 0x2f, 0xc8, 0x66, 0x1e, 0xd7,
    0x08, 0xe8, 0xea, 0xde, 0x80, 0x52, 0xee, 0xf7, 0x84, 0xaa, 0x72, 0xac, 0x35, 0x4d, 0x6a, 0x2a,
    0x96, 0x1a, 0xd2, 0x71, 0x5a, 0x15, 0x49, 0x74, 0x4b, 0x9f, 0xd0, 0x5e, 0x04, 0x18, 0xa4, 0xec,
    0xc2, 0xe0, 0x41, 0x6e, 0x0f, 0x51, 0xcb, 0xcc, 0x24, 0x91, 0xaf, 0x50, 0xa1, 0xf4, 0x70, 0x39,
    0x99, 0x7c, 0x3a, 0x85, 0x23, 0xb8, 0xb4, 0x7a, 0xfc, 0x02, 0x36, 0x5b, 0x25, 0x55, 0x97, 0x31,
    0x2d, 0x5d, 0xfa, 0x98, 0xe3, 0x8a, 0x92, 0xae, 0x05, 0xdf, 0x29, 0x10, 0x67, 0x6c, 0xba, 0xc9,
    0xd3, 0x00, 0xe6, 0xcf, 0xe1, 0x9e, 0xa8, 0x2c, 0x63, 0x16, 0x01, 0x3f, 0x58, 0xe2, 0x89, 0xa9,
    0x0d, 0x38, 0x34, 0x1b, 0xab, 0x33, 0xff, 0xb0, 0xbb, 0x48, 0x0c, 0x5f, 0xb9, 0xb1, 0xcd, 0x2e,
    0xc5, 0xf3, 0xdb, 0x47, 0xe5, 0xa5, 0x9c, 0x77, 0x0a, 0xa6, 0x20, 0x68, 0xfe, 0x7f, 0xc1, 0xad,
];

/// Verifies a PKCS#12 `MacData` structure against `content` and `passphrase`.
pub(super) fn verify_mac_data(mac_body: &[u8], content: &[u8], passphrase: Option<&str>) -> Result<(), i32> {
    let mut reader = Reader::new(mac_body);
    let digest_info_body = reader.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let mut digest_info = Reader::new(digest_info_body);
    let algorithm_body = digest_info.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let hash_oid = Reader::new(algorithm_body)
        .expect_ber(der::OBJECT_ID)
        .ok_or(DECODE_ERROR)?;
    let hash = hash_from_oid(hash_oid).ok_or(DECODE_ERROR)?;
    let expected_digest = digest_info.expect_ber(der::OCTET_STRING).ok_or(DECODE_ERROR)?;
    let salt = reader.expect_ber(der::OCTET_STRING).ok_or(DECODE_ERROR)?;
    let iterations = if reader.peek_tag() == Some(der::INTEGER) {
        parse_iterations(reader.expect_ber(der::INTEGER).ok_or(DECODE_ERROR)?).ok_or(DECODE_ERROR)?
    } else {
        1
    };
    for password_bmp in pkcs12_password_variants(passphrase) {
        let mac_key = pkcs12_kdf(hash, KDF_ID_MAC, &password_bmp, salt, iterations, hash.length());
        let computed = hash.hmac(&mac_key, content);
        if constant_time_equal(&computed, expected_digest) {
            return Ok(());
        }
    }
    Err(AUTH_FAILED)
}

/// Decrypts PBES1 (PKCS#12 PBE) or PBES2 encrypted bag data using `passphrase`.
pub(super) fn decrypt_pbe(
    algorithm_body: &[u8],
    ciphertext: &[u8],
    passphrase: Option<&str>,
) -> Result<SecretBytes, i32> {
    let mut reader = Reader::new(algorithm_body);
    let oid = reader.expect_ber(der::OBJECT_ID).ok_or(DECODE_ERROR)?;
    if oid == OID_PBES2 {
        let parameters_body = reader.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
        return decrypt_pbes2(parameters_body, ciphertext, passphrase.unwrap_or(""));
    }
    let parameters_body = reader.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let mut parameters = Reader::new(parameters_body);
    let salt = parameters.expect_ber(der::OCTET_STRING).ok_or(DECODE_ERROR)?;
    let iterations = parse_iterations(parameters.expect_ber(der::INTEGER).ok_or(DECODE_ERROR)?).ok_or(DECODE_ERROR)?;

    for password_bmp in pkcs12_password_variants(passphrase) {
        if let Ok(plain) = decrypt_pkcs12_pbe_once(oid, &password_bmp, salt, iterations, ciphertext) {
            return Ok(plain);
        }
    }
    Err(AUTH_FAILED)
}

fn decrypt_pkcs12_pbe_once(
    oid: &[u8],
    password_bmp: &[u8],
    salt: &[u8],
    iterations: u32,
    ciphertext: &[u8],
) -> Result<SecretBytes, i32> {
    let decrypted = |algorithm, options, key: &[u8], iv: Option<&[u8]>| {
        crypto::crypt(true, algorithm, options, key, iv, ciphertext)
            .map(SecretBytes::from_vector)
            .map_err(|_| AUTH_FAILED)
    };
    match oid {
        OID_PBE_SHA1_3DES_3KEY => {
            let key = pkcs12_kdf(Hash::Sha1, KDF_ID_KEY, password_bmp, salt, iterations, 24);
            let iv = pkcs12_kdf(Hash::Sha1, KDF_ID_IV, password_bmp, salt, iterations, 8);
            decrypted(CC_ALG_3DES, CC_OPT_PKCS7, &key, Some(&iv))
        }
        OID_PBE_SHA1_3DES_2KEY => {
            let key_part = pkcs12_kdf(Hash::Sha1, KDF_ID_KEY, password_bmp, salt, iterations, 16);
            let key = SecretBytes::concat(&[&key_part[..16], &key_part[..8]]);
            let iv = pkcs12_kdf(Hash::Sha1, KDF_ID_IV, password_bmp, salt, iterations, 8);
            decrypted(CC_ALG_3DES, CC_OPT_PKCS7, &key, Some(&iv))
        }
        OID_PBE_SHA1_RC2_128 => {
            let key = pkcs12_kdf(Hash::Sha1, KDF_ID_KEY, password_bmp, salt, iterations, 16);
            let iv = pkcs12_kdf(Hash::Sha1, KDF_ID_IV, password_bmp, salt, iterations, 8);
            rc2_cbc_decrypt(&key, 128, &iv, ciphertext).ok_or(AUTH_FAILED)
        }
        OID_PBE_SHA1_RC2_40 => {
            let key = pkcs12_kdf(Hash::Sha1, KDF_ID_KEY, password_bmp, salt, iterations, 5);
            let iv = pkcs12_kdf(Hash::Sha1, KDF_ID_IV, password_bmp, salt, iterations, 8);
            rc2_cbc_decrypt(&key, 40, &iv, ciphertext).ok_or(AUTH_FAILED)
        }
        OID_PBE_SHA1_RC4_128 => {
            let key = pkcs12_kdf(Hash::Sha1, KDF_ID_KEY, password_bmp, salt, iterations, 16);
            decrypted(CC_ALG_RC4, 0, &key, None)
        }
        OID_PBE_SHA1_RC4_40 => {
            let key = pkcs12_kdf(Hash::Sha1, KDF_ID_KEY, password_bmp, salt, iterations, 5);
            decrypted(CC_ALG_RC4, 0, &key, None)
        }
        _ => Err(DECODE_ERROR),
    }
}

fn decrypt_pbes2(parameters_body: &[u8], ciphertext: &[u8], passphrase: &str) -> Result<SecretBytes, i32> {
    let mut reader = Reader::new(parameters_body);
    let kdf_body = reader.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
    let cipher_body = reader.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;

    let mut kdf = Reader::new(kdf_body);
    if kdf.expect_ber(der::OBJECT_ID) != Some(OID_PBKDF2) {
        return Err(DECODE_ERROR);
    }
    let mut kdf_parameters = Reader::new(kdf.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?);
    let salt = kdf_parameters.expect_ber(der::OCTET_STRING).ok_or(DECODE_ERROR)?;
    let iterations =
        parse_iterations(kdf_parameters.expect_ber(der::INTEGER).ok_or(DECODE_ERROR)?).ok_or(DECODE_ERROR)?;
    let explicit_key_length = if kdf_parameters.peek_tag() == Some(der::INTEGER) {
        Some(
            parse_iterations(kdf_parameters.expect_ber(der::INTEGER).ok_or(DECODE_ERROR)?).ok_or(DECODE_ERROR)?
                as usize,
        )
    } else {
        None
    };
    let prf_hash = if kdf_parameters.peek_tag() == Some(der::SEQUENCE) {
        let prf_body = kdf_parameters.expect_ber(der::SEQUENCE).ok_or(DECODE_ERROR)?;
        let prf_oid = Reader::new(prf_body).expect_ber(der::OBJECT_ID).ok_or(DECODE_ERROR)?;
        hmac_hash_from_oid(prf_oid).ok_or(DECODE_ERROR)?
    } else {
        Hash::Sha1
    };

    let mut cipher_reader = Reader::new(cipher_body);
    let cipher_oid = cipher_reader.expect_ber(der::OBJECT_ID).ok_or(DECODE_ERROR)?;
    let (algorithm, default_key_length, iv_length) = match cipher_oid {
        OID_AES128_CBC => (CC_ALG_AES, 16, 16),
        OID_AES192_CBC => (CC_ALG_AES, 24, 16),
        OID_AES256_CBC => (CC_ALG_AES, 32, 16),
        OID_DES_EDE3_CBC => (CC_ALG_3DES, 24, 8),
        OID_DES_CBC => (CC_ALG_DES, 8, 8),
        _ => return Err(DECODE_ERROR),
    };
    let iv = cipher_reader.expect_ber(der::OCTET_STRING).ok_or(DECODE_ERROR)?;
    if iv.len() != iv_length {
        return Err(DECODE_ERROR);
    }
    let key_length = explicit_key_length.unwrap_or(default_key_length);
    if key_length != default_key_length {
        return Err(DECODE_ERROR);
    }
    let mut key = SecretBytes::zeroed(key_length);
    crypto::pbkdf2(prf_hash, passphrase.as_bytes(), salt, iterations, &mut key);
    crypto::crypt(true, algorithm, CC_OPT_PKCS7, &key, Some(iv), ciphertext)
        .map(SecretBytes::from_vector)
        .map_err(|_| AUTH_FAILED)
}

/// RFC 7292 Appendix B.2 PKCS#12 key/IV/MAC derivation.
fn pkcs12_kdf(
    hash: Hash,
    id_byte: u8,
    password_bmp: &[u8],
    salt: &[u8],
    iterations: u32,
    output_length: usize,
) -> SecretBytes {
    let block_bytes = hash.block_bytes();
    let diversifier = vec![id_byte; block_bytes];
    let padded_password = SecretBytes::from_vector(repeat_padded(password_bmp, block_bytes));
    let mut combined = SecretBytes::concat(&[&repeat_padded(salt, block_bytes), &padded_password]);

    let mut derived = SecretBytes::zeroed(output_length);
    for part in derived.chunks_mut(hash.length()) {
        let start = SecretBytes::concat(&[&diversifier, &combined]);
        let mut digest = SecretBytes::from_vector(hash.digest(&start));
        for _ in 1..iterations {
            digest = SecretBytes::from_vector(hash.digest(&digest));
        }
        part.copy_from_slice(&digest[..part.len()]);
        let adjustment = SecretBytes::from_vector(repeat_exact(&digest, block_bytes));
        for chunk in combined.chunks_mut(block_bytes) {
            add_one_and_block(chunk, &adjustment);
        }
    }
    derived
}

fn repeat_padded(bytes: &[u8], block_bytes: usize) -> Vec<u8> {
    if bytes.is_empty() {
        return Vec::new();
    }
    let target = bytes.len().div_ceil(block_bytes) * block_bytes;
    repeat_exact(bytes, target)
}

fn repeat_exact(bytes: &[u8], target: usize) -> Vec<u8> {
    (0..target).map(|index| bytes[index % bytes.len()]).collect()
}

fn add_one_and_block(target: &mut [u8], addend: &[u8]) {
    let mut carry = 1u16;
    for (slot, &other) in target.iter_mut().rev().zip(addend.iter().rev()) {
        let sum = u16::from(*slot) + u16::from(other) + carry;
        *slot = sum as u8;
        carry = sum >> 8;
    }
}

fn pkcs12_password_variants(passphrase: Option<&str>) -> Vec<SecretBytes> {
    let fixed = |bytes: &[u8]| SecretBytes::copy_of(bytes);
    match passphrase {
        None => vec![fixed(&[]), fixed(&[0, 0])],
        Some("") => vec![fixed(&[0, 0]), fixed(&[])],
        Some(text) => {
            let mut bytes = Vec::with_capacity((text.len() + 1) * 2);
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            bytes.extend_from_slice(&[0, 0]);
            vec![SecretBytes::from_vector(bytes)]
        }
    }
}

/// Decrypts RC2-CBC with PKCS#7 padding (RFC 2268).
fn rc2_cbc_decrypt(key: &[u8], effective_bits: usize, iv: &[u8], ciphertext: &[u8]) -> Option<SecretBytes> {
    if key.is_empty()
        || key.len() > 128
        || iv.len() != 8
        || ciphertext.is_empty()
        || !ciphertext.len().is_multiple_of(8)
    {
        return None;
    }
    let round_keys = rc2_expand_key(key, effective_bits);
    let mut output = SecretBytes::zeroed(ciphertext.len());
    let mut previous = [0u8; 8];
    previous.copy_from_slice(iv);
    for (chunk, plain) in ciphertext.chunks_exact(8).zip(output.chunks_exact_mut(8)) {
        let mut block = rc2_decrypt_block(chunk, &round_keys);
        for (byte, mask) in block.iter_mut().zip(&previous) {
            *byte ^= *mask;
        }
        plain.copy_from_slice(&block);
        previous.copy_from_slice(chunk);
    }
    let pad = *output.last()? as usize;
    if pad == 0
        || pad > 8
        || !output[output.len() - pad..]
            .iter()
            .all(|&byte| usize::from(byte) == pad)
    {
        return None;
    }
    let length = output.len() - pad;
    output.truncate(length);
    Some(output)
}

fn rc2_expand_key(key: &[u8], effective_bits: usize) -> [u16; 64] {
    let mut table = [0u8; 128];
    let length = key.len();
    table[..length].copy_from_slice(key);
    for i in length..128 {
        let sum = table[i - 1].wrapping_add(table[i - length]);
        table[i] = RC2_PITABLE[usize::from(sum)];
    }
    let effective_bytes = effective_bits.div_ceil(8);
    let mask = 0xffu8 >> (8 * effective_bytes - effective_bits);
    table[128 - effective_bytes] = RC2_PITABLE[usize::from(table[128 - effective_bytes] & mask)];
    for i in (0..128 - effective_bytes).rev() {
        table[i] = RC2_PITABLE[usize::from(table[i + 1] ^ table[i + effective_bytes])];
    }
    let mut expanded = [0u16; 64];
    for (i, slot) in expanded.iter_mut().enumerate() {
        *slot = u16::from_le_bytes([table[2 * i], table[2 * i + 1]]);
    }
    expanded
}

fn rc2_decrypt_block(block: &[u8], keys: &[u16; 64]) -> [u8; 8] {
    let mut words = [
        u16::from_le_bytes([block[0], block[1]]),
        u16::from_le_bytes([block[2], block[3]]),
        u16::from_le_bytes([block[4], block[5]]),
        u16::from_le_bytes([block[6], block[7]]),
    ];
    let mut key_index = 63usize;
    for _ in 0..5 {
        rc2_reverse_mix(&mut words, keys, &mut key_index);
    }
    rc2_reverse_mash(&mut words, keys);
    for _ in 0..6 {
        rc2_reverse_mix(&mut words, keys, &mut key_index);
    }
    rc2_reverse_mash(&mut words, keys);
    for _ in 0..5 {
        rc2_reverse_mix(&mut words, keys, &mut key_index);
    }
    let mut out = [0u8; 8];
    for (i, word) in words.iter().enumerate() {
        out[2 * i..2 * i + 2].copy_from_slice(&word.to_le_bytes());
    }
    out
}

fn rc2_reverse_mix(words: &mut [u16; 4], keys: &[u16; 64], key_index: &mut usize) {
    for (slot, shift) in [(3, 5u32), (2, 3), (1, 2), (0, 1)] {
        let first = words[(slot + 3) & 3];
        let second = words[(slot + 2) & 3];
        let third = words[(slot + 1) & 3];
        words[slot] = words[slot]
            .rotate_right(shift)
            .wrapping_sub(keys[*key_index])
            .wrapping_sub(first & second)
            .wrapping_sub((!first) & third);
        *key_index = key_index.wrapping_sub(1);
    }
}

fn rc2_reverse_mash(words: &mut [u16; 4], keys: &[u16; 64]) {
    for slot in [3, 2, 1, 0] {
        let index = usize::from(words[(slot + 3) & 3] & 63);
        words[slot] = words[slot].wrapping_sub(keys[index]);
    }
}

fn hash_from_oid(oid: &[u8]) -> Option<Hash> {
    match oid {
        OID_HASH_SHA1 => Some(Hash::Sha1),
        OID_HASH_SHA224 => Some(Hash::Sha224),
        OID_HASH_SHA256 => Some(Hash::Sha256),
        OID_HASH_SHA384 => Some(Hash::Sha384),
        OID_HASH_SHA512 => Some(Hash::Sha512),
        _ => None,
    }
}

fn hmac_hash_from_oid(oid: &[u8]) -> Option<Hash> {
    match oid {
        OID_HMAC_SHA1 => Some(Hash::Sha1),
        OID_HMAC_SHA224 => Some(Hash::Sha224),
        OID_HMAC_SHA256 => Some(Hash::Sha256),
        OID_HMAC_SHA384 => Some(Hash::Sha384),
        OID_HMAC_SHA512 => Some(Hash::Sha512),
        _ => None,
    }
}

fn parse_iterations(bytes: &[u8]) -> Option<u32> {
    if bytes.first().is_none_or(|&byte| byte & 0x80 != 0) {
        return None;
    }
    let digits = der::unsigned(bytes);
    if digits.len() > 4 {
        return None;
    }
    let value = digits.iter().fold(0u32, |total, &byte| (total << 8) | u32::from(byte));
    (1..=MAXIMUM_ITERATIONS).contains(&value).then_some(value)
}

fn constant_time_equal(first: &[u8], second: &[u8]) -> bool {
    if first.len() != second.len() {
        return false;
    }
    let difference = first
        .iter()
        .zip(second)
        .fold(0u8, |all, (&left, &right)| all | (left ^ right));
    std::hint::black_box(difference) == 0
}
