//! CommonCrypto streaming ciphers, digests, and Security key verification for 32-bit games.
//!
//! Used by `super::register_all` and `super::runtime_libraries_tests`. Uses
//! `crate::apple::core_data::crypto` for the underlying ciphers and `super::apple` for typed
//! host-function wrappers.
//!
//! Main parts, in order: error constants and the live cryptor table, `register` (digests,
//! `SecKey*`, one-shot `CCCrypt`, and streaming `CCCryptor*`), and private cryptor/output helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::apple::{host_functions, Obj, Ptr, Word, I32, U32};
use super::function;
use crate::apple::core_data::crypto::{self, Cryptor};

const PARAM_ERROR: i32 = -4300;
const BUFFER_TOO_SMALL: i32 = -4301;
const ALGORITHM_AES: u32 = 0;
const ALGORITHM_RC4: u32 = 4;
const AES_BLOCK_SIZE: usize = 16;
const SMALL_BLOCK_SIZE: usize = 8;

/// Maps each guest `CCCryptorRef` allocation address to its host-side cipher state.
static CRYPTORS: Mutex<Option<HashMap<u32, Cryptor>>> = Mutex::new(None);

/// Registers CommonCrypto digests, `CCCrypt`, streaming `CCCryptor*`, and `SecKey*` functions.
pub fn register() {
    let digests = host_functions! {
        "CC_MD5_Init" => fn(context: Ptr) -> I32;
        "CC_MD5_Update" => fn(context: Ptr, data: Ptr, length: U32) -> I32;
        "CC_MD5_Final" => fn(digest: Ptr, context: Ptr) -> I32;
        "CC_SHA1_Init" => fn(context: Ptr) -> I32;
        "CC_SHA1_Update" => fn(context: Ptr, data: Ptr, length: U32) -> I32;
        "CC_SHA1_Final" => fn(digest: Ptr, context: Ptr) -> I32;
        "CC_SHA256_Init" => fn(context: Ptr) -> I32;
        "CC_SHA256_Update" => fn(context: Ptr, data: Ptr, length: U32) -> I32;
        "CC_SHA256_Final" => fn(digest: Ptr, context: Ptr) -> I32;
        // SecKeyRawVerify(key, padding, data, length, signature, length): keys
        // come from public keys stored in the keychain (apple::core_data::security_key).
        "SecKeyRawVerify" => fn(key: Obj, padding: U32, data: Ptr, length: Word, signature: Ptr, signature_length: Word) -> I32;
        "SecKeyGetBlockSize" => fn(key: Obj) -> Word;
    };
    for (name, handler) in digests {
        function(name, handler);
    }
    // CCCrypt(operation, algorithm, options, key, key length, iv, in, in length,
    // out, room, &moved): runs the 64-bit cipher over guest memory; size_t is 4 bytes here.
    function(
        "CCCrypt",
        handler!(|uc, args| {
            let (operation, algorithm, options, key, key_length, init_vector) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let (input, input_length, out, room, moved) = (args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let host = |address: u32| {
                if address == 0 {
                    std::ptr::null_mut()
                } else {
                    mem().host(address)
                }
            };
            let mut host_moved = 0usize;
            let status = crypto::cc_crypt(
                operation,
                algorithm,
                options,
                host(key),
                key_length as usize,
                host(init_vector),
                host(input),
                input_length as usize,
                host(out),
                room as usize,
                &mut host_moved,
            );
            if moved != 0 {
                mem().write_u32(moved, host_moved as u32);
            }
            Ret::U32(status as u32)
        })
        .unwrap(),
    );
    // CCCryptorCreate(operation, algorithm, options, key, key length, iv, &cryptor)
    function(
        "CCCryptorCreate",
        handler!(|uc, args| {
            let (operation, algorithm, options, key, key_length, init_vector, out) = (
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            if operation > 1 || out == 0 || (key == 0 && key_length != 0) {
                return Ret::U32(PARAM_ERROR as u32);
            }
            let key = mem().bytes(key, key_length as usize).to_vec();
            let block_size = if algorithm == ALGORITHM_AES {
                AES_BLOCK_SIZE
            } else {
                SMALL_BLOCK_SIZE
            };
            let init_vector =
                (init_vector != 0 && algorithm != ALGORITHM_RC4).then(|| mem().bytes(init_vector, block_size).to_vec());
            match Cryptor::new(operation == 1, algorithm, options, &key, init_vector.as_deref()) {
                Ok(cryptor) => {
                    let reference = super::alloc(4);
                    CRYPTORS
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .get_or_insert_with(HashMap::new)
                        .insert(reference, cryptor);
                    mem().write_u32(out, reference);
                    Ret::U32(0)
                }
                Err(status) => {
                    mem().write_u32(out, 0);
                    Ret::U32(status as u32)
                }
            }
        })
        .unwrap(),
    );
    // CCCryptorUpdate(cryptor, data in, length, data out, room, &moved)
    function(
        "CCCryptorUpdate",
        handler!(|uc, args| {
            let (reference, input, length, out, available, moved) =
                (args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            let input = mem().bytes(input, length as usize).to_vec();
            let status = with_cryptor(reference, |cryptor| {
                let room = cryptor.output_length(input.len(), false) as u32;
                if room > available {
                    if moved != 0 {
                        mem().write_u32(moved, room);
                    }
                    return BUFFER_TOO_SMALL;
                }
                hand_out(&cryptor.update(&input), out, available, moved)
            });
            Ret::U32(status.unwrap_or(PARAM_ERROR) as u32)
        })
        .unwrap(),
    );
    // CCCryptorFinal(cryptor, data out, room, &moved)
    function(
        "CCCryptorFinal",
        handler!(|uc, args| {
            let (reference, out, available, moved) = (args.u32(), args.u32(), args.u32(), args.u32());
            // As Apple's: check room against unpadded output and leave state intact on retry.
            let status = with_cryptor(reference, |cryptor| {
                let mut finished = cryptor.clone();
                match finished.finish() {
                    Ok(output) => {
                        let status = hand_out(&output, out, available, moved);
                        if status == 0 {
                            *cryptor = finished;
                        }
                        status
                    }
                    Err(status) => status,
                }
            });
            Ret::U32(status.unwrap_or(PARAM_ERROR) as u32)
        })
        .unwrap(),
    );
    // CCCryptorReset(cryptor, iv): a NULL iv resets to all zeros.
    function(
        "CCCryptorReset",
        handler!(|uc, args| {
            let (reference, init_vector) = (args.u32(), args.u32());
            let status = with_cryptor(reference, |cryptor| {
                let init_vector = (init_vector != 0).then(|| mem().bytes(init_vector, cryptor.block_size()).to_vec());
                cryptor.reset(init_vector.as_deref()).err().unwrap_or(0)
            });
            Ret::U32(status.unwrap_or(PARAM_ERROR) as u32)
        })
        .unwrap(),
    );
    function(
        "CCCryptorRelease",
        handler!(|uc, args| {
            let reference = args.u32();
            let removed = CRYPTORS
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .as_mut()
                .and_then(|all| all.remove(&reference));
            if removed.is_some() {
                super::free(reference);
            }
            Ret::U32(if removed.is_some() { 0 } else { PARAM_ERROR as u32 })
        })
        .unwrap(),
    );
}

fn with_cryptor<ResultValue>(reference: u32, work: impl FnOnce(&mut Cryptor) -> ResultValue) -> Option<ResultValue> {
    CRYPTORS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()?
        .get_mut(&reference)
        .map(work)
}

/// Writes `output` if it fits `available`, always storing the needed length in `*moved`.
fn hand_out(output: &[u8], out: u32, available: u32, moved: u32) -> i32 {
    if moved != 0 {
        mem().write_u32(moved, output.len() as u32);
    }
    if output.len() as u32 > available || (out == 0 && !output.is_empty()) {
        return BUFFER_TOO_SMALL;
    }
    mem().write_bytes(out, output);
    0
}
