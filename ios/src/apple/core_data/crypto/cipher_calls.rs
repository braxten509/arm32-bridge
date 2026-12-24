//! The CommonCrypto cipher calls of 64-bit games: `CCCrypt` and the `CCCryptorRef` functions.
//!
//! Registered by `super::register`. Uses `super::cipher` (the ciphers that also serve 32-bit
//! games, and the status numbers), `super::{read_bytes, write_bytes}`, `crate::loader::linked_sdk`,
//! and `crate::loader::symbols`.
//!
//! What Apple checks before a cipher is made is checked here, so that an initial vector is read
//! only when the call is good and its mode uses one.
//!
//! A `CCCryptorRef` is only a number to the game; the cipher state stays in a table here, so a
//! stale or doubled release is answered with an error instead of touching freed memory.
//!
//! Main parts, in order: Apple's numbers and the table of live cryptors, `register`, the C
//! entry points (one-shot, create, update, output length, final, reset, release), and helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::cipher::{
    cc_crypt, CipherMode, Cryptor, BUFFER_TOO_SMALL, ECB_MODE, KEY_SIZE_ERROR, PARAM_ERROR, SUCCESS, UNIMPLEMENTED,
};
use super::{read_bytes, write_bytes};
use crate::loader::linked_sdk::built_with_sdk_at_least;
use crate::loader::symbols::Registry;

/// `CCOperation`: encrypt is 0, decrypt is 1.
const OPERATION_DECRYPT: u32 = 1;
/// `CCAlgorithm` numbers.
const ALGORITHM_AES: u32 = 0;
const ALGORITHM_DES: u32 = 1;
const ALGORITHM_TRIPLE_DES: u32 = 2;
const ALGORITHM_CAST: u32 = 3;
const ALGORITHM_RC4: u32 = 4;
/// Not available here: the project has no RC2 cipher.
const ALGORITHM_RC2: u32 = 5;
const ALGORITHM_BLOWFISH: u32 = 6;
/// `CCMode` numbers.
const MODE_ECB: u32 = 1;
const MODE_CBC: u32 = 2;
const MODE_CFB: u32 = 3;
const MODE_CTR: u32 = 4;
const MODE_GSM_CIPHER: u32 = 5;
const MODE_LRW: u32 = 6;
const MODE_OFB: u32 = 7;
const MODE_XTS: u32 = 8;
const MODE_RC4: u32 = 9;
const MODE_CFB8: u32 = 10;
/// `CCPadding` numbers.
const PADDING_NONE: u32 = 0;
const PADDING_PKCS7: u32 = 1;
/// `CCModeOptions` flags for CTR mode.
const MODE_OPTION_CTR_LITTLE_ENDIAN: u32 = 1;
const MODE_OPTION_CTR_BIG_ENDIAN: u32 = 2;
/// From this SDK on, `CCCryptorReset` refuses every mode but CBC.
const STRICT_RESET_SDK: u32 = 11;
const AES_BLOCK_BYTES: usize = 16;
const SMALL_BLOCK_BYTES: usize = 8;

struct Cryptors {
    live: HashMap<usize, Cryptor>,
    last_reference: usize,
}

static CRYPTORS: Mutex<Option<Cryptors>> = Mutex::new(None);

pub(super) fn register(registry: &mut Registry) {
    registry.function("CCCrypt", one_shot as usize);
    registry.function("CCCryptorGetOutputLength", cryptor_output_length as usize);
    registry.function("CCCryptorCreate", cryptor_create as usize);
    registry.function("CCCryptorCreateWithMode", cryptor_create_with_mode as usize);
    registry.function("CCCryptorUpdate", cryptor_update as usize);
    registry.function("CCCryptorFinal", cryptor_final as usize);
    registry.function("CCCryptorReset", cryptor_reset as usize);
    registry.function("CCCryptorRelease", cryptor_release as usize);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn one_shot(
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
    if let Err(status) = check_request(operation, algorithm, key, key_length) {
        return status;
    }
    let initial_vector = if uses_initial_vector(algorithm, options) {
        initial_vector
    } else {
        std::ptr::null()
    };
    cc_crypt(
        operation,
        algorithm,
        options,
        key,
        key_length,
        initial_vector,
        data_in,
        data_in_length,
        data_out,
        data_out_available,
        data_out_moved,
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn cryptor_create(
    operation: u32,
    algorithm: u32,
    options: u32,
    key: *const u8,
    key_length: usize,
    initial_vector: *const u8,
    out: *mut usize,
) -> i32 {
    if out.is_null() {
        return PARAM_ERROR;
    }
    unsafe { out.write_unaligned(0) };
    if let Err(status) = check_request(operation, algorithm, key, key_length) {
        return status;
    }
    let key = unsafe { read_bytes(key, key_length) };
    let block_bytes = if algorithm == ALGORITHM_AES {
        AES_BLOCK_BYTES
    } else {
        SMALL_BLOCK_BYTES
    };
    let initial_vector = (!initial_vector.is_null() && uses_initial_vector(algorithm, options))
        .then(|| unsafe { read_bytes(initial_vector, block_bytes) });
    match Cryptor::new(operation == OPERATION_DECRYPT, algorithm, options, key, initial_vector) {
        Ok(cryptor) => store_cryptor(cryptor, out),
        Err(status) => status,
    }
}

/// `CCCryptorCreateWithMode`, whose last four arguments arrive on the stack.
///
/// Apple arm64 packs stack arguments by their own size, so the two 32-bit ones (`numRounds` then
/// `options`) share one 8-byte slot. The host's ABI gives each its own slot, so they are declared
/// here as that one shared word, which keeps `out` where the game put it.
#[allow(clippy::too_many_arguments)]
extern "C" fn cryptor_create_with_mode(
    operation: u32,
    mode: u32,
    algorithm: u32,
    padding: u32,
    initial_vector: *const u8,
    key: *const u8,
    key_length: usize,
    _tweak: *const u8,
    _tweak_length: usize,
    rounds_and_options: u64,
    out: *mut usize,
) -> i32 {
    let options = (rounds_and_options >> u32::BITS) as u32;
    if out.is_null() {
        return PARAM_ERROR;
    }
    unsafe { out.write_unaligned(0) };
    if let Err(status) = check_request(operation, algorithm, key, key_length) {
        return status;
    }
    let (cipher_mode, padded) = match resolve_mode(mode, algorithm, padding, options) {
        Ok(resolved) => resolved,
        Err(status) => return status,
    };
    let key = unsafe { read_bytes(key, key_length) };
    let block_bytes = if algorithm == ALGORITHM_AES {
        AES_BLOCK_BYTES
    } else {
        SMALL_BLOCK_BYTES
    };
    let initial_vector = (!initial_vector.is_null() && cipher_mode.uses_initial_vector())
        .then(|| unsafe { read_bytes(initial_vector, block_bytes) });
    match Cryptor::with_mode(
        operation == OPERATION_DECRYPT,
        cipher_mode,
        algorithm,
        padded,
        key,
        initial_vector,
    ) {
        Ok(cryptor) => store_cryptor(cryptor, out),
        Err(status) => status,
    }
}

extern "C" fn cryptor_update(
    reference: usize,
    input: *const u8,
    input_length: usize,
    out: *mut u8,
    available: usize,
    moved: *mut usize,
) -> i32 {
    report_moved(moved, 0);
    with_cryptor(reference, |cryptor| {
        if input_length == 0 {
            return SUCCESS;
        }
        if input.is_null() {
            return PARAM_ERROR;
        }
        let needed = cryptor.output_length(input_length, false);
        if needed > available || (out.is_null() && needed != 0) {
            report_moved(moved, needed);
            return BUFFER_TOO_SMALL;
        }
        // The input is taken in before anything is written: the game may work in place.
        let output = cryptor.update(unsafe { read_bytes(input, input_length) });
        unsafe { write_bytes(out, &output) };
        report_moved(moved, output.len());
        SUCCESS
    })
}

/// An unknown cryptor gives the parameter error's number as the length, as Apple does.
extern "C" fn cryptor_output_length(reference: usize, input_length: usize, last: bool) -> usize {
    with_table(|table| {
        table.live.get(&reference).map_or(PARAM_ERROR as usize, |cryptor| {
            cryptor.output_length(input_length, last)
        })
    })
}

/// Finishes the message. As Apple's, `moved` stays 0 when the output has no room, and a NULL
/// output takes nothing but still finishes. A refused call leaves the cryptor usable for a retry.
extern "C" fn cryptor_final(reference: usize, out: *mut u8, available: usize, moved: *mut usize) -> i32 {
    report_moved(moved, 0);
    with_cryptor(reference, |cryptor| {
        let mut finished = cryptor.clone();
        match finished.finish() {
            Ok(output) if output.len() > available => BUFFER_TOO_SMALL,
            Ok(output) => {
                if !out.is_null() {
                    unsafe { write_bytes(out, &output) };
                    report_moved(moved, output.len());
                }
                *cryptor = finished;
                SUCCESS
            }
            Err(status) => status,
        }
    })
}

/// Starts over with a new initial vector (all zeros when the game gives none).
///
/// Games built with a newer SDK may only reset CBC. Older games get success: a mode with an
/// initial vector takes the new one, and a block cipher without one drops what was waiting.
extern "C" fn cryptor_reset(reference: usize, initial_vector: *const u8) -> i32 {
    with_cryptor(reference, |cryptor| {
        let block_bytes = cryptor.block_size();
        if !cryptor.is_cbc() && built_with_sdk_at_least(STRICT_RESET_SDK) {
            return UNIMPLEMENTED;
        }
        if !cryptor.chains() {
            // A stream cipher refuses the shared reset and keeps its place, as Apple's old one does.
            let _ = cryptor.reset(None);
            return SUCCESS;
        }
        let initial_vector = (!initial_vector.is_null()).then(|| unsafe { read_bytes(initial_vector, block_bytes) });
        cryptor.reset(initial_vector).err().unwrap_or(SUCCESS)
    })
}

extern "C" fn cryptor_release(reference: usize) -> i32 {
    match with_table(|table| table.live.remove(&reference)) {
        Some(_) => SUCCESS,
        None => PARAM_ERROR,
    }
}

/// Apple's checks on a new cipher, in Apple's order.
fn check_request(operation: u32, algorithm: u32, key: *const u8, key_length: usize) -> Result<(), i32> {
    if key.is_null() || operation > OPERATION_DECRYPT || algorithm > ALGORITHM_BLOWFISH {
        return Err(PARAM_ERROR);
    }
    let fits = match algorithm {
        ALGORITHM_AES => matches!(key_length, 16 | 24 | 32),
        ALGORITHM_DES => key_length == 8,
        ALGORITHM_TRIPLE_DES => key_length == 24,
        ALGORITHM_CAST => (5..=16).contains(&key_length),
        ALGORITHM_RC4 => (1..=512).contains(&key_length),
        ALGORITHM_BLOWFISH => (8..=56).contains(&key_length),
        ALGORITHM_RC2 => return Err(UNIMPLEMENTED),
        _ => false,
    };
    if fits {
        Ok(())
    } else {
        Err(KEY_SIZE_ERROR)
    }
}

/// ECB mode and the RC4 stream cipher have no initial vector.
fn uses_initial_vector(algorithm: u32, options: u32) -> bool {
    algorithm != ALGORITHM_RC4 && options & ECB_MODE == 0
}

fn resolve_mode(mode: u32, algorithm: u32, padding: u32, options: u32) -> Result<(CipherMode, bool), i32> {
    let padded = match padding {
        PADDING_NONE => false,
        PADDING_PKCS7 => true,
        _ => return Err(PARAM_ERROR),
    };
    match mode {
        MODE_ECB => {
            if algorithm == ALGORITHM_RC4 {
                return Err(PARAM_ERROR);
            }
            Ok((CipherMode::Ecb, padded))
        }
        MODE_CBC => {
            if algorithm == ALGORITHM_RC4 {
                return Err(PARAM_ERROR);
            }
            Ok((CipherMode::Cbc, padded))
        }
        MODE_CFB => {
            if algorithm == ALGORITHM_RC4 {
                return Err(PARAM_ERROR);
            }
            Ok((CipherMode::Cfb, false))
        }
        MODE_CTR => {
            if algorithm == ALGORITHM_RC4 {
                return Err(PARAM_ERROR);
            }
            let big_endian = match options {
                0 | MODE_OPTION_CTR_BIG_ENDIAN => true,
                MODE_OPTION_CTR_LITTLE_ENDIAN => false,
                _ => return Err(PARAM_ERROR),
            };
            Ok((CipherMode::Ctr { big_endian }, false))
        }
        MODE_OFB => {
            if algorithm == ALGORITHM_RC4 {
                return Err(PARAM_ERROR);
            }
            Ok((CipherMode::Ofb, false))
        }
        MODE_RC4 => {
            if algorithm != ALGORITHM_RC4 {
                return Err(PARAM_ERROR);
            }
            Ok((CipherMode::Rc4, false))
        }
        MODE_CFB8 => {
            if algorithm == ALGORITHM_RC4 {
                return Err(PARAM_ERROR);
            }
            Ok((CipherMode::Cfb8, false))
        }
        MODE_GSM_CIPHER | MODE_LRW | MODE_XTS => Err(UNIMPLEMENTED),
        _ => Err(PARAM_ERROR),
    }
}

fn store_cryptor(cryptor: Cryptor, out: *mut usize) -> i32 {
    let reference = with_table(|table| {
        table.last_reference += 1;
        table.live.insert(table.last_reference, cryptor);
        table.last_reference
    });
    unsafe { out.write_unaligned(reference) };
    SUCCESS
}

fn with_table<Answer>(work: impl FnOnce(&mut Cryptors) -> Answer) -> Answer {
    let mut guard = CRYPTORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(guard.get_or_insert_with(|| Cryptors {
        live: HashMap::new(),
        last_reference: 0,
    }))
}

fn with_cryptor(reference: usize, work: impl FnOnce(&mut Cryptor) -> i32) -> i32 {
    with_table(|table| table.live.get_mut(&reference).map_or(PARAM_ERROR, work))
}

fn report_moved(moved: *mut usize, count: usize) {
    if !moved.is_null() {
        unsafe { moved.write_unaligned(count) };
    }
}
