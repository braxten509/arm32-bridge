//! CommonCrypto symmetric block and stream ciphers (`CCCrypt` and streaming `Cryptor`).
//!
//! Used by `super::mod` (which re-exports `crypt`, `Cryptor`, and `cc_crypt`), `super::cipher_calls`,
//! and `crate::iphone_32bit::crypto`. Uses the `aes`, `des`, `cast5`, `blowfish`, and `cipher` crates,
//! and `super::{read_bytes, write_bytes}`.
//!
//! Main parts, in order: status/option/algorithm constants and logging counters, `BlockCipher`,
//! `Rc4`, and `Cryptor` types, public one-shot `crypt` and `cc_crypt`, and private padding/RC4
//! helpers.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use cipher::generic_array::GenericArray;
use cipher::{BlockDecrypt, BlockEncrypt, KeyInit};

use super::{read_bytes, write_bytes};

/// `CCCryptorStatus` status codes.
pub(super) const SUCCESS: i32 = 0;
pub(super) const PARAM_ERROR: i32 = -4300;
pub(super) const BUFFER_TOO_SMALL: i32 = -4301;
pub(super) const ALIGNMENT_ERROR: i32 = -4303;
pub(super) const DECODE_ERROR: i32 = -4304;
pub(super) const UNIMPLEMENTED: i32 = -4305;
pub(super) const KEY_SIZE_ERROR: i32 = -4310;

/// `CCOptions` bit flags.
pub(super) const PKCS7_PADDING: u32 = 1;
pub(super) const ECB_MODE: u32 = 2;

/// `CCAlgorithm` identifiers.
const ALGORITHM_AES: u32 = 0;
const ALGORITHM_RC4: u32 = 4;

/// `CCAlgorithm` names for diagnostic logging.
const ALGORITHM_NAMES: [&str; 7] = ["AES", "DES", "3DES", "CAST", "RC4", "RC2", "Blowfish"];

/// Number of initial `CCCrypt` calls whose input/output sizes are logged.
const LOGGED_CALL_LIMIT: usize = 8;

/// Distinct `(operation, algorithm, options, key_length)` tuples logged once per run.
static CRYPT_KINDS: Mutex<Vec<(u32, u32, u32, usize)>> = Mutex::new(Vec::new());

/// Total `CCCrypt` calls answered so far, used to cap verbose startup logging.
static CRYPT_CALLS: AtomicUsize = AtomicUsize::new(0);

macro_rules! each_cipher {
    ($cipher:expr, $inner:ident => $body:expr) => {
        match $cipher {
            BlockCipher::Aes128($inner) => $body,
            BlockCipher::Aes192($inner) => $body,
            BlockCipher::Aes256($inner) => $body,
            BlockCipher::Des($inner) => $body,
            BlockCipher::TripleDes($inner) => $body,
            BlockCipher::Cast($inner) => $body,
            BlockCipher::Blowfish($inner) => $body,
        }
    };
}

/// A keyed block cipher supported by CommonCrypto.
#[derive(Clone)]
enum BlockCipher {
    Aes128(aes::Aes128),
    Aes192(aes::Aes192),
    Aes256(aes::Aes256),
    Des(des::Des),
    TripleDes(des::TdesEde3),
    Cast(cast5::Cast5),
    Blowfish(Box<blowfish::Blowfish>),
}

impl BlockCipher {
    /// Builds the block cipher for a `CCAlgorithm` (RC4 is handled separately as a stream cipher).
    fn new(algorithm: u32, key: &[u8]) -> Result<BlockCipher, i32> {
        fn keyed<Cipher: KeyInit>(key: &[u8]) -> Result<Cipher, i32> {
            Cipher::new_from_slice(key).map_err(|_| PARAM_ERROR)
        }
        Ok(match (algorithm, key.len()) {
            (0, 16) => BlockCipher::Aes128(keyed(key)?),
            (0, 24) => BlockCipher::Aes192(keyed(key)?),
            (0, 32) => BlockCipher::Aes256(keyed(key)?),
            (1, 8) => BlockCipher::Des(keyed(key)?),
            (2, 24) => BlockCipher::TripleDes(keyed(key)?),
            (3, 5..=16) => BlockCipher::Cast(keyed(key)?),
            (6, 8..=56) => BlockCipher::Blowfish(Box::new(keyed(key)?)),
            (0..=3 | 6, _) => return Err(PARAM_ERROR),
            _ => return Err(UNIMPLEMENTED),
        })
    }

    fn block_size(&self) -> usize {
        match self {
            BlockCipher::Aes128(_) | BlockCipher::Aes192(_) | BlockCipher::Aes256(_) => 16,
            _ => 8,
        }
    }

    fn encrypt(&self, block: &mut [u8]) {
        each_cipher!(self, cipher => cipher.encrypt_block(GenericArray::from_mut_slice(block)))
    }

    fn decrypt(&self, block: &mut [u8]) {
        each_cipher!(self, cipher => cipher.decrypt_block(GenericArray::from_mut_slice(block)))
    }
}

/// Stateful RC4 key-stream generator that XORs data symmetrically across pieces.
#[derive(Clone)]
struct Rc4 {
    state: Vec<u8>,
    i: u8,
    j: u8,
}

impl Rc4 {
    fn new(key: &[u8]) -> Result<Rc4, i32> {
        if key.is_empty() || key.len() > 512 {
            return Err(PARAM_ERROR);
        }
        let mut state: Vec<u8> = (0..=255).collect();
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
            state.swap(i, j as usize);
        }
        Ok(Rc4 { state, i: 0, j: 0 })
    }

    fn apply(&mut self, data: &[u8]) -> Vec<u8> {
        data.iter()
            .map(|byte| {
                self.i = self.i.wrapping_add(1);
                self.j = self.j.wrapping_add(self.state[self.i as usize]);
                self.state.swap(self.i as usize, self.j as usize);
                byte ^ self.state[self.state[self.i as usize].wrapping_add(self.state[self.j as usize]) as usize]
            })
            .collect()
    }
}

/// Streaming `CCCryptor` (`CCCryptorCreate` / `Update` / `Final`) using the same modes as `crypt`.
#[derive(Clone)]
pub struct Cryptor {
    decrypt: bool,
    padded: bool,
    /// CBC when true (ECB when false); `previous` holds the last cipher block or initial vector.
    chained: bool,
    cipher: Result<BlockCipher, Rc4>,
    previous: Vec<u8>,
    /// Input buffered until a complete block (or final padding block) is ready.
    pending: Vec<u8>,
}

impl Cryptor {
    /// Creates a streaming cryptor; `initial_vector` seeds CBC chaining (zeros when `None`).
    pub fn new(
        decrypt: bool,
        algorithm: u32,
        options: u32,
        key: &[u8],
        initial_vector: Option<&[u8]>,
    ) -> Result<Cryptor, i32> {
        let cipher = if algorithm == ALGORITHM_RC4 {
            Err(Rc4::new(key)?)
        } else {
            Ok(BlockCipher::new(algorithm, key)?)
        };
        let size = cipher.as_ref().map_or(1, BlockCipher::block_size);
        let mut previous = vec![0u8; size];
        if let (Some(vector), true) = (initial_vector, cipher.is_ok()) {
            previous.copy_from_slice(&vector[..size]);
        }
        Ok(Cryptor {
            decrypt,
            padded: options & PKCS7_PADDING != 0 && cipher.is_ok(),
            chained: options & ECB_MODE == 0,
            cipher,
            previous,
            pending: Vec::new(),
        })
    }

    /// Returns the cipher block size in bytes (1 for RC4).
    pub fn block_size(&self) -> usize {
        self.cipher.as_ref().map_or(1, BlockCipher::block_size)
    }

    /// Resets CBC chaining to `initial_vector` and clears pending input (`CCCryptorReset`).
    ///
    /// Stream ciphers (RC4) cannot be reset and return `UNIMPLEMENTED`, matching Apple.
    pub fn reset(&mut self, initial_vector: Option<&[u8]>) -> Result<(), i32> {
        if self.cipher.is_err() {
            return Err(UNIMPLEMENTED);
        }
        let size = self.block_size();
        self.previous = initial_vector.map_or_else(|| vec![0; size], |vector| vector[..size].to_vec());
        self.pending.clear();
        Ok(())
    }

    /// Whether this is a CBC cryptor, the only kind with an initial vector.
    pub(super) fn chains(&self) -> bool {
        self.chained && self.cipher.is_ok()
    }

    /// Returns the maximum bytes written for `length` additional input bytes.
    pub fn output_length(&self, length: usize, last: bool) -> usize {
        let total = self.pending.len().saturating_add(length);
        match (last, self.decrypt, self.padded) {
            (false, _, _) => self.ready(total),
            (true, false, true) => (total / self.block_size() * self.block_size()).saturating_add(self.block_size()),
            (true, _, _) => total,
        }
    }

    /// Processes available whole blocks, holding back the final block when decrypting with padding.
    pub fn update(&mut self, input: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(input);
        let ready = self.ready(self.pending.len());
        let mut data: Vec<u8> = self.pending.drain(..ready).collect();
        self.transform(&mut data);
        data
    }

    /// Finalizes pending bytes, adding PKCS#7 padding on encrypt or verifying/stripping on decrypt.
    pub fn finish(&mut self) -> Result<Vec<u8>, i32> {
        let size = self.block_size();
        let mut data = std::mem::take(&mut self.pending);
        if !self.decrypt && self.padded {
            let pad = size - data.len() % size;
            data.resize(data.len() + pad, pad as u8);
        }
        if !data.len().is_multiple_of(size) {
            return Err(ALIGNMENT_ERROR);
        }
        if self.decrypt && self.padded && data.len() != size {
            return Err(DECODE_ERROR);
        }
        self.transform(&mut data);
        if self.decrypt && self.padded {
            let pad = *data.last().ok_or(DECODE_ERROR)? as usize;
            if pad == 0 || pad > size || !data[data.len() - pad..].iter().all(|&byte| byte as usize == pad) {
                return Err(DECODE_ERROR);
            }
            data.truncate(data.len() - pad);
        }
        Ok(data)
    }

    /// Counts how many buffered bytes `update` can emit immediately.
    fn ready(&self, pending: usize) -> usize {
        let size = self.block_size();
        let whole = pending / size * size;
        // When decrypting with padding, keep the last full block until `finish` checks padding.
        if self.decrypt && self.padded && whole == pending && whole > 0 {
            whole - size
        } else {
            whole
        }
    }

    /// Runs the configured block or stream cipher in place over whole blocks (or any length for RC4).
    fn transform(&mut self, data: &mut [u8]) {
        let cipher = match &mut self.cipher {
            Err(stream) => {
                let out = stream.apply(data);
                data.copy_from_slice(&out);
                return;
            }
            Ok(cipher) => cipher,
        };
        for block in data.chunks_mut(cipher.block_size()) {
            if self.decrypt {
                let encrypted = block.to_vec();
                cipher.decrypt(block);
                if self.chained {
                    block
                        .iter_mut()
                        .zip(&self.previous)
                        .for_each(|(byte, mask)| *byte ^= mask);
                    self.previous = encrypted;
                }
            } else {
                if self.chained {
                    block
                        .iter_mut()
                        .zip(&self.previous)
                        .for_each(|(byte, mask)| *byte ^= mask);
                }
                cipher.encrypt(block);
                if self.chained {
                    self.previous.copy_from_slice(block);
                }
            }
        }
    }
}

/// Runs a one-shot `CCCrypt` operation, returning the output bytes or a `CCCryptorStatus` error.
pub fn crypt(
    decrypt: bool,
    algorithm: u32,
    options: u32,
    key: &[u8],
    initial_vector: Option<&[u8]>,
    input: &[u8],
) -> Result<Vec<u8>, i32> {
    if algorithm == ALGORITHM_RC4 {
        return rc4(key, input);
    }
    let cipher = BlockCipher::new(algorithm, key)?;
    let size = cipher.block_size();
    let padded = options & PKCS7_PADDING != 0;
    let mut data = input.to_vec();
    if !decrypt && padded {
        let pad = size - data.len() % size;
        data.resize(data.len() + pad, pad as u8);
    }
    if !data.len().is_multiple_of(size) {
        return Err(ALIGNMENT_ERROR);
    }
    // CBC starts from the IV (zeros when omitted); ECB uses no chaining.
    let chained = options & ECB_MODE == 0;
    let mut previous = vec![0u8; size];
    if let Some(vector) = initial_vector {
        previous.copy_from_slice(&vector[..size]);
    }
    for block in data.chunks_mut(size) {
        if decrypt {
            let encrypted = block.to_vec();
            cipher.decrypt(block);
            if chained {
                block.iter_mut().zip(&previous).for_each(|(byte, mask)| *byte ^= mask);
                previous = encrypted;
            }
        } else {
            if chained {
                block.iter_mut().zip(&previous).for_each(|(byte, mask)| *byte ^= mask);
            }
            cipher.encrypt(block);
            if chained {
                previous.copy_from_slice(block);
            }
        }
    }
    if decrypt && padded {
        let pad = *data.last().ok_or(DECODE_ERROR)? as usize;
        if pad == 0 || pad > size || !data[data.len() - pad..].iter().all(|&byte| byte as usize == pad) {
            return Err(DECODE_ERROR);
        }
        data.truncate(data.len() - pad);
    }
    Ok(data)
}

/// C entry point for CommonCrypto `CCCrypt`.
#[allow(clippy::too_many_arguments)]
pub(crate) extern "C" fn cc_crypt(
    operation: u32,
    algorithm: u32,
    options: u32,
    key: *const u8,
    key_length: usize,
    initial_vector: *const u8,
    data_in: *const u8,
    data_in_length: usize,
    data_out: *mut u8,
    data_out_available: usize,
    data_out_moved: *mut usize,
) -> i32 {
    let name = ALGORITHM_NAMES.get(algorithm as usize).copied().unwrap_or("unknown");
    let kind = (operation, algorithm, options, key_length);
    {
        let mut seen = CRYPT_KINDS.lock().unwrap();
        if !seen.contains(&kind) {
            seen.push(kind);
            let action = if operation == 1 { "decrypt" } else { "encrypt" };
            let mode = if options & ECB_MODE != 0 { "ECB" } else { "CBC" };
            let padding = if options & PKCS7_PADDING != 0 {
                ", PKCS7 padding"
            } else {
                ""
            };
            crate::log!(
                "CommonCrypto: CCCrypt {action} {name} ({}-byte key), {mode}{padding}",
                key_length
            );
        }
    }
    let moved = |value: usize| {
        if !data_out_moved.is_null() {
            unsafe { *data_out_moved = value };
        }
    };
    moved(0);
    if operation > 1 || (key.is_null() && key_length != 0) || (data_in.is_null() && data_in_length != 0) {
        return PARAM_ERROR;
    }
    let block_size = match algorithm {
        ALGORITHM_AES => 16,
        ALGORITHM_RC4 => 1,
        _ => 8,
    };
    let needed = room_needed(operation == 1, options, block_size, data_in_length);
    if needed > data_out_available || (data_out.is_null() && needed != 0) {
        moved(needed);
        return BUFFER_TOO_SMALL;
    }
    let (key, input) = unsafe { (read_bytes(key, key_length), read_bytes(data_in, data_in_length)) };
    let vector = (!initial_vector.is_null() && algorithm != ALGORITHM_RC4)
        .then(|| unsafe { std::slice::from_raw_parts(initial_vector, block_size) });
    let result = crypt(operation == 1, algorithm, options, key, vector, input);
    if CRYPT_CALLS.fetch_add(1, Ordering::Relaxed) < LOGGED_CALL_LIMIT {
        match &result {
            Ok(output) => crate::log!(
                "CommonCrypto: CCCrypt {data_in_length} bytes in, {} out (room {data_out_available})",
                output.len()
            ),
            Err(status) => crate::log!("CommonCrypto: CCCrypt {data_in_length} bytes in: status {status}"),
        }
    }
    match result {
        Ok(output) => {
            unsafe { write_bytes(data_out, &output) };
            moved(output.len());
            SUCCESS
        }
        Err(status) => {
            if status == UNIMPLEMENTED {
                crate::log!("CommonCrypto: CCCrypt with {name} isn't here (answered 'unimplemented')");
            }
            status
        }
    }
}

/// Returns the output buffer size `CCCrypt` requires before executing (`CCCryptorGetOutputLength`).
pub(super) fn room_needed(decrypt: bool, options: u32, block_size: usize, length: usize) -> usize {
    if !decrypt && options & PKCS7_PADDING != 0 {
        length + block_size - length % block_size
    } else {
        length
    }
}

fn rc4(key: &[u8], data: &[u8]) -> Result<Vec<u8>, i32> {
    Ok(Rc4::new(key)?.apply(data))
}
