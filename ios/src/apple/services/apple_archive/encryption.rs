//! Apple Encrypted Archive (`AEA*`) context management and C entry points.
//!
//! Used by `super::register` and `super::encryption_streams`. Uses `super::byte_streams`,
//! `super::compression_streams`, `super::encryption_crypto`, `super::encryption_streams`,
//! and `crate::apple::core_data::crypto`.
//!
//! Main parts, in order: `register`, `AEAContextFields` constants and `EncryptionContext`,
//! key derivation via HKDF-SHA256 and RFC 7914 scrypt, and the `AEA*` C entry points.

use super::byte_streams::{
    byte_stream_close, read_all_bytes, seek_bytes, wrap_stream, write_all_bytes, ByteStream, ByteStreamKind,
};
use super::compression_streams::is_known_compression_algorithm;
use super::encryption_crypto::{
    curve_agreement, ephemeral_curve_agreement, hkdf_sha256, parse_container, parse_curve_public, parse_curve_secret,
    public_from_curve_secret, random_bytes, scrypt_derive, sign_curve, KEY_LENGTH, SALT_LENGTH, SIGNATURE_LENGTH,
};
use super::encryption_streams::{
    decrypt_container, decrypt_context_attributes, DecryptionReader, EncryptionWriter, RootSeal, SEGMENTS_PER_CLUSTER,
};
use super::{COMPRESSION_LZFSE, STATUS_ERROR, STATUS_OK};
use crate::apple::core_data::crypto::Hash;
use crate::loader::symbols::Registry;

const FIELD_PROFILE: u32 = 0;
const FIELD_COMPRESSION_ALGORITHM: u32 = 3;
const FIELD_COMPRESSION_BLOCK_SIZE: u32 = 4;
const FIELD_SIGNATURE_ENCRYPTION_KEY: u32 = 12;
const FIELD_SIGNING_PUBLIC_KEY: u32 = 7;
const FIELD_SIGNING_PRIVATE_KEY: u32 = 8;
const FIELD_RECIPIENT_PUBLIC_KEY: u32 = 10;
const FIELD_RECIPIENT_PRIVATE_KEY: u32 = 11;
const FIELD_SYMMETRIC_KEY: u32 = 9;
const FIELD_PASSWORD: u32 = 19;
const FIELD_MAIN_KEY: u32 = 6;
const FIELD_AUTHENTICATION_DATA: u32 = 5;
const FIELD_RAW_SIZE: u32 = 13;
const FIELD_CONTAINER_SIZE: u32 = 14;
const FIELD_PADDING_SIZE: u32 = 1;
const FIELD_CHECKSUM_MODE: u32 = 2;
const FIELD_SEGMENTS_PER_CLUSTER: u32 = 17;
const FIELD_ARCHIVE_IDENTIFIER: u32 = 18;

const PROFILE_SIGNED_ONLY: u32 = 0;
const PROFILE_SYMMETRIC: u32 = 1;
const PROFILE_SYMMETRIC_SIGNED: u32 = 2;
const PROFILE_ECDHE: u32 = 3;
const PROFILE_ECDHE_SIGNED: u32 = 4;
const PROFILE_SCRYPT: u32 = 5;

const SIGNATURE_NONE: u32 = 0;
pub(super) const SIGNATURE_ECDSA_PRIME: u32 = 1;

pub(super) const ENCRYPTION_NONE: u32 = 0;
const ENCRYPTION_SYMMETRIC: u32 = 1;
const ENCRYPTION_ECDHE_PRIME: u32 = 2;
const ENCRYPTION_SCRYPT: u32 = 3;

const BLOB_FORM_CURVE: u32 = 1;
/// Asks for a new random key or password in place of the given bytes.
const BLOB_FORM_GENERATE: u32 = 2;
const DEFAULT_SCRYPT_COST_LOG2: u8 = 15;
const DEFAULT_SCRYPT_BLOCK_SIZE: usize = 8;
const DEFAULT_SCRYPT_PARALLELISM: usize = 1;

/// Registers all `AEA*` context and encrypted byte-stream C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AEAContextCreateWithProfile", context_create_with_profile as usize);
    registry.function(
        "AEAContextCreateWithEncryptedStream",
        context_create_with_encrypted_stream as usize,
    );
    registry.function("AEAContextDestroy", context_destroy as usize);
    registry.function("AEAContextGetFieldUInt", context_get_field_uint as usize);
    registry.function("AEAContextSetFieldUInt", context_set_field_uint as usize);
    registry.function("AEAContextGetFieldBlob", context_get_field_blob as usize);
    registry.function("AEAContextSetFieldBlob", context_set_field_blob as usize);
    registry.function("AEAContextGenerateFieldBlob", context_generate_field_blob as usize);
    registry.function("AEAContextDecryptAttributes", context_decrypt_attributes as usize);
    registry.function("AEAEncryptionOutputStreamOpen", encryption_output_stream_open as usize);
    registry.function(
        "AEAEncryptionOutputStreamOpenExisting",
        encryption_output_stream_open_existing as usize,
    );
    registry.function("AEADecryptionInputStreamOpen", decryption_input_stream_open as usize);
    registry.function(
        "AEADecryptionRandomAccessInputStreamOpen",
        decryption_random_access_input_stream_open as usize,
    );
    registry.function("AEAStreamSign", stream_sign as usize);
    registry.function(
        "AEAByteStreamCloseAndUpdateContext",
        byte_stream_close_and_update_context as usize,
    );
}

#[derive(Clone)]
pub(super) struct EncryptionContext {
    pub(super) profile: u32,
    pub(super) scrypt_strength: u8,
    pub(super) signature_mode: u32,
    pub(super) encryption_mode: u32,
    pub(super) padding_size: u64,
    pub(super) checksum_mode: u64,
    pub(super) compression_algorithm: u32,
    pub(super) compression_block_size: u64,
    pub(super) raw_size: u64,
    pub(super) container_size: u64,
    pub(super) authentication_data: Option<Vec<u8>>,
    pub(super) main_key: Option<Vec<u8>>,
    pub(super) signing_public_key: Option<Vec<u8>>,
    pub(super) signing_private_key: Option<Vec<u8>>,
    signature_encryption_key: Option<Vec<u8>>,
    symmetric_key: Option<Vec<u8>>,
    recipient_public_key: Option<Vec<u8>>,
    recipient_private_key: Option<Vec<u8>>,
    password: Option<Vec<u8>>,
    pub(super) archive_identifier: Option<Vec<u8>>,
    pub(super) salt: Vec<u8>,
    pub(super) ephemeral_public_key: Vec<u8>,
    pub(super) encrypted_root_header: Vec<u8>,
    pub(super) root_seal: RootSeal,
}

impl EncryptionContext {
    fn for_profile(profile: u32) -> Option<Self> {
        let (signature_mode, encryption_mode) = match profile {
            PROFILE_SIGNED_ONLY => (SIGNATURE_ECDSA_PRIME, ENCRYPTION_NONE),
            PROFILE_SYMMETRIC => (SIGNATURE_NONE, ENCRYPTION_SYMMETRIC),
            PROFILE_SYMMETRIC_SIGNED => (SIGNATURE_ECDSA_PRIME, ENCRYPTION_SYMMETRIC),
            PROFILE_ECDHE => (SIGNATURE_NONE, ENCRYPTION_ECDHE_PRIME),
            PROFILE_ECDHE_SIGNED => (SIGNATURE_ECDSA_PRIME, ENCRYPTION_ECDHE_PRIME),
            PROFILE_SCRYPT => (SIGNATURE_NONE, ENCRYPTION_SCRYPT),
            _ => return None,
        };
        Some(Self {
            profile,
            scrypt_strength: 0,
            signature_mode,
            encryption_mode,
            padding_size: 0,
            checksum_mode: 2,
            compression_algorithm: COMPRESSION_LZFSE,
            compression_block_size: 1 << 20,
            raw_size: 0,
            container_size: 0,
            authentication_data: None,
            main_key: None,
            signing_public_key: None,
            signing_private_key: None,
            signature_encryption_key: None,
            symmetric_key: None,
            recipient_public_key: None,
            recipient_private_key: None,
            password: None,
            archive_identifier: None,
            salt: Vec::new(),
            ephemeral_public_key: Vec::new(),
            encrypted_root_header: Vec::new(),
            root_seal: RootSeal::default(),
        })
    }

    fn main_key_info(&self) -> Vec<u8> {
        let mut info = Vec::with_capacity(11);
        info.extend_from_slice(b"AEA_AMK");
        info.extend_from_slice(&self.profile_word().to_le_bytes());
        info
    }

    /// Packs the 24-bit profile code and 8-bit scrypt strength into the prologue word.
    pub(super) fn profile_word(&self) -> u32 {
        (self.profile & 0x00FF_FFFF) | (u32::from(self.scrypt_strength) << 24)
    }

    /// The scrypt cost the strength asks for. `scrypt_derive` refuses one past its limits.
    fn scrypt_cost_log2(&self) -> u8 {
        DEFAULT_SCRYPT_COST_LOG2.saturating_add(self.scrypt_strength)
    }

    /// Derives a fresh archive main key for writing with a new random salt and ephemeral key.
    pub(super) fn derive_main_key_for_write(&mut self) -> Option<Vec<u8>> {
        self.salt = random_bytes(SALT_LENGTH)?;
        self.ephemeral_public_key.clear();
        let material = match self.encryption_mode {
            ENCRYPTION_NONE => Some(Vec::new()),
            ENCRYPTION_SYMMETRIC => self.symmetric_key.clone(),
            ENCRYPTION_ECDHE_PRIME => {
                let derived_public;
                let peer_public = match self.recipient_public_key.as_deref() {
                    Some(bytes) => Some(bytes),
                    None => match self.recipient_private_key.as_deref() {
                        Some(private_bytes) => {
                            derived_public = public_from_curve_secret(private_bytes)?;
                            Some(derived_public.as_slice())
                        }
                        None => None,
                    },
                };
                match peer_public {
                    Some(bytes) => {
                        let (ephemeral_public, shared) = ephemeral_curve_agreement(bytes)?;
                        self.ephemeral_public_key = ephemeral_public;
                        Some(shared)
                    }
                    None => None,
                }
            }
            ENCRYPTION_SCRYPT => match self.password.as_deref() {
                // A failed derivation must not fall back to a key from before.
                Some(password) => Some(scrypt_derive(
                    password,
                    &self.salt,
                    self.scrypt_cost_log2(),
                    DEFAULT_SCRYPT_BLOCK_SIZE,
                    DEFAULT_SCRYPT_PARALLELISM,
                    KEY_LENGTH,
                )?),
                None => None,
            },
            _ => return None,
        };
        if let Some(secret_material) = material {
            let main_key = hkdf_sha256(&self.salt, &secret_material, &self.main_key_info(), KEY_LENGTH);
            self.main_key = Some(main_key.clone());
            return Some(main_key);
        }
        self.main_key.clone()
    }

    /// Derives the archive main key for reading from configured keys, passwords, or ECDHE.
    pub(super) fn derive_main_key_for_read(&self) -> Option<Vec<u8>> {
        let material = match self.encryption_mode {
            ENCRYPTION_NONE => Some(Vec::new()),
            ENCRYPTION_SYMMETRIC => self.symmetric_key.clone(),
            ENCRYPTION_ECDHE_PRIME => self
                .recipient_private_key
                .as_deref()
                .and_then(|private_bytes| curve_agreement(private_bytes, &self.ephemeral_public_key)),
            ENCRYPTION_SCRYPT => self.password.as_deref().and_then(|password| {
                scrypt_derive(
                    password,
                    &self.salt,
                    self.scrypt_cost_log2(),
                    DEFAULT_SCRYPT_BLOCK_SIZE,
                    DEFAULT_SCRYPT_PARALLELISM,
                    KEY_LENGTH,
                )
            }),
            _ => return None,
        };
        if let Some(secret_material) = material {
            return Some(hkdf_sha256(
                &self.salt,
                &secret_material,
                &self.main_key_info(),
                KEY_LENGTH,
            ));
        }
        self.main_key.clone()
    }
}

unsafe extern "C" fn context_create_with_profile(profile: u32) -> *mut EncryptionContext {
    EncryptionContext::for_profile(profile).map_or(std::ptr::null_mut(), |context| Box::into_raw(Box::new(context)))
}

unsafe extern "C" fn context_create_with_encrypted_stream(source: *mut ByteStream) -> *mut EncryptionContext {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    let _ = seek_bytes(source, 0, libc::SEEK_SET);
    let Ok(bytes) = read_all_bytes(source) else {
        return std::ptr::null_mut();
    };
    let _ = seek_bytes(source, 0, libc::SEEK_SET);
    let Some(parsed) = parse_container(&bytes) else {
        return std::ptr::null_mut();
    };
    let Some(mut context) = EncryptionContext::for_profile(parsed.profile) else {
        return std::ptr::null_mut();
    };
    context.root_seal = RootSeal::of(&bytes, &parsed);
    context.scrypt_strength = parsed.scrypt_strength;
    context.container_size = parsed.total_size as u64;
    if !parsed.authentication_data.is_empty() {
        context.authentication_data = Some(parsed.authentication_data);
    }
    context.salt = parsed.salt;
    context.ephemeral_public_key = parsed.ephemeral_public_key;
    context.encrypted_root_header = parsed.root_header.to_vec();
    context.archive_identifier = Some(Hash::Sha256.digest(&bytes[..parsed.clusters_offset]));
    Box::into_raw(Box::new(context))
}

unsafe extern "C" fn context_destroy(context: *mut EncryptionContext) {
    if !context.is_null() {
        drop(Box::from_raw(context));
    }
}

unsafe extern "C" fn context_get_field_uint(context: *const EncryptionContext, field: u32) -> u64 {
    if context.is_null() {
        return 0;
    }
    let state = &*context;
    match field {
        FIELD_PROFILE => u64::from(state.profile),
        FIELD_COMPRESSION_ALGORITHM => u64::from(state.compression_algorithm),
        FIELD_COMPRESSION_BLOCK_SIZE => state.compression_block_size,
        FIELD_RAW_SIZE => state.raw_size,
        FIELD_CONTAINER_SIZE => state.container_size,
        FIELD_PADDING_SIZE => state.padding_size,
        FIELD_CHECKSUM_MODE => state.checksum_mode,
        FIELD_SEGMENTS_PER_CLUSTER => u64::from(SEGMENTS_PER_CLUSTER),
        _ => 0,
    }
}

unsafe extern "C" fn context_set_field_uint(context: *mut EncryptionContext, field: u32, value: u64) -> i32 {
    if context.is_null() {
        return STATUS_ERROR;
    }
    let state = &mut *context;
    match field {
        FIELD_COMPRESSION_ALGORITHM => {
            let algorithm = value as u32;
            if !is_known_compression_algorithm(algorithm) {
                return STATUS_ERROR;
            }
            state.compression_algorithm = algorithm;
        }
        FIELD_COMPRESSION_BLOCK_SIZE => {
            if value == 0 {
                return STATUS_ERROR;
            }
            state.compression_block_size = value.max(4096);
        }
        FIELD_PADDING_SIZE => state.padding_size = value,
        FIELD_CHECKSUM_MODE => {
            if value > 2 {
                return STATUS_ERROR;
            }
            state.checksum_mode = value;
        }
        _ => return STATUS_ERROR,
    }
    STATUS_OK
}

unsafe extern "C" fn context_get_field_blob(
    context: *const EncryptionContext,
    field: u32,
    _form: u32,
    capacity: usize,
    buffer: *mut u8,
    size_out: *mut usize,
) -> i32 {
    if context.is_null() || size_out.is_null() {
        return STATUS_ERROR;
    }
    let state = &*context;
    let slot = match field {
        FIELD_SIGNATURE_ENCRYPTION_KEY => state.signature_encryption_key.as_deref(),
        FIELD_SIGNING_PUBLIC_KEY => state.signing_public_key.as_deref(),
        FIELD_SIGNING_PRIVATE_KEY => state.signing_private_key.as_deref(),
        FIELD_RECIPIENT_PUBLIC_KEY => state.recipient_public_key.as_deref(),
        FIELD_RECIPIENT_PRIVATE_KEY => state.recipient_private_key.as_deref(),
        FIELD_SYMMETRIC_KEY => state.symmetric_key.as_deref(),
        FIELD_PASSWORD => state.password.as_deref(),
        FIELD_MAIN_KEY => state.main_key.as_deref(),
        FIELD_AUTHENTICATION_DATA => state.authentication_data.as_deref(),
        FIELD_ARCHIVE_IDENTIFIER => state.archive_identifier.as_deref(),
        _ => return STATUS_ERROR,
    };
    let Some(bytes) = slot else {
        *size_out = 0;
        return STATUS_OK;
    };
    *size_out = bytes.len();
    if !buffer.is_null() && capacity > 0 {
        if capacity < bytes.len() {
            return STATUS_ERROR;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
    }
    STATUS_OK
}

unsafe extern "C" fn context_set_field_blob(
    context: *mut EncryptionContext,
    field: u32,
    form: u32,
    buffer: *const u8,
    size: usize,
) -> i32 {
    if form == BLOB_FORM_GENERATE {
        return context_generate_field_blob(context, field);
    }
    if context.is_null() || (buffer.is_null() && size > 0) {
        return STATUS_ERROR;
    }
    let value = if size == 0 {
        None
    } else {
        Some(std::slice::from_raw_parts(buffer, size).to_vec())
    };
    let state = &mut *context;
    if form == BLOB_FORM_CURVE {
        if let Some(bytes) = value.as_ref() {
            match field {
                FIELD_SIGNING_PUBLIC_KEY | FIELD_RECIPIENT_PUBLIC_KEY if parse_curve_public(bytes).is_none() => {
                    return STATUS_ERROR;
                }
                FIELD_SIGNING_PRIVATE_KEY | FIELD_RECIPIENT_PRIVATE_KEY if parse_curve_secret(bytes).is_none() => {
                    return STATUS_ERROR;
                }
                _ => {}
            }
        }
    }
    match field {
        FIELD_SIGNATURE_ENCRYPTION_KEY => state.signature_encryption_key = value,
        FIELD_SIGNING_PUBLIC_KEY => state.signing_public_key = value,
        FIELD_SIGNING_PRIVATE_KEY => state.signing_private_key = value,
        FIELD_RECIPIENT_PUBLIC_KEY => state.recipient_public_key = value,
        FIELD_RECIPIENT_PRIVATE_KEY => state.recipient_private_key = value,
        FIELD_SYMMETRIC_KEY => state.symmetric_key = value,
        FIELD_PASSWORD => state.password = value,
        FIELD_MAIN_KEY => state.main_key = value,
        FIELD_AUTHENTICATION_DATA => state.authentication_data = value,
        _ => return STATUS_ERROR,
    }
    STATUS_OK
}

unsafe extern "C" fn context_generate_field_blob(context: *mut EncryptionContext, field: u32) -> i32 {
    if context.is_null() {
        return STATUS_ERROR;
    }
    let state = &mut *context;
    match field {
        FIELD_SYMMETRIC_KEY => {
            let Some(bytes) = random_bytes(KEY_LENGTH) else {
                return STATUS_ERROR;
            };
            state.symmetric_key = Some(bytes);
        }
        FIELD_MAIN_KEY => {
            let Some(bytes) = random_bytes(KEY_LENGTH) else {
                return STATUS_ERROR;
            };
            state.main_key = Some(bytes);
        }
        FIELD_SIGNATURE_ENCRYPTION_KEY => {
            let Some(bytes) = random_bytes(KEY_LENGTH) else {
                return STATUS_ERROR;
            };
            state.signature_encryption_key = Some(bytes);
        }
        FIELD_PASSWORD => {
            const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
            let Some(raw) = random_bytes(24) else {
                return STATUS_ERROR;
            };
            let password: Vec<u8> = raw
                .into_iter()
                .map(|byte| ALPHABET[usize::from(byte) % ALPHABET.len()])
                .collect();
            state.password = Some(password);
        }
        _ => return STATUS_ERROR,
    }
    STATUS_OK
}

unsafe extern "C" fn context_decrypt_attributes(context: *mut EncryptionContext) -> i32 {
    if context.is_null() {
        return STATUS_ERROR;
    }
    let state = &mut *context;
    let Some(main_key) = state.derive_main_key_for_read() else {
        return STATUS_ERROR;
    };
    if decrypt_context_attributes(state, &main_key).is_some() {
        STATUS_OK
    } else {
        STATUS_ERROR
    }
}

unsafe extern "C" fn encryption_output_stream_open(
    target: *mut ByteStream,
    context: *const EncryptionContext,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    if target.is_null() || context.is_null() {
        return std::ptr::null_mut();
    }
    let mut writer_context = (*context).clone();
    writer_context.salt.clear();
    writer_context.ephemeral_public_key.clear();
    writer_context.encrypted_root_header.clear();
    wrap_stream(ByteStreamKind::EncryptionOutput(Box::new(EncryptionWriter {
        target,
        context: writer_context,
        plaintext: Vec::new(),
    })))
}

unsafe extern "C" fn encryption_output_stream_open_existing(
    target: *mut ByteStream,
    context: *mut EncryptionContext,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    if target.is_null() || context.is_null() {
        return std::ptr::null_mut();
    }
    let _ = seek_bytes(target, 0, libc::SEEK_SET);
    let Ok(bytes) = read_all_bytes(target) else {
        return std::ptr::null_mut();
    };
    let Some(existing_plaintext) = decrypt_container(&bytes, &mut *context) else {
        return std::ptr::null_mut();
    };
    let mut writer_context = (*context).clone();
    writer_context.salt.clear();
    writer_context.ephemeral_public_key.clear();
    writer_context.encrypted_root_header.clear();
    wrap_stream(ByteStreamKind::EncryptionOutput(Box::new(EncryptionWriter {
        target,
        context: writer_context,
        plaintext: existing_plaintext,
    })))
}

unsafe extern "C" fn decryption_input_stream_open(
    source: *mut ByteStream,
    context: *mut EncryptionContext,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    open_decryption_stream(source, context, false)
}

unsafe extern "C" fn decryption_random_access_input_stream_open(
    source: *mut ByteStream,
    context: *mut EncryptionContext,
    _limit: usize,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    open_decryption_stream(source, context, true)
}

unsafe fn open_decryption_stream(
    source: *mut ByteStream,
    context: *mut EncryptionContext,
    random_access: bool,
) -> *mut ByteStream {
    if source.is_null() || context.is_null() {
        return std::ptr::null_mut();
    }
    let _ = seek_bytes(source, 0, libc::SEEK_SET);
    let Ok(bytes) = read_all_bytes(source) else {
        return std::ptr::null_mut();
    };
    let Some(plaintext) = decrypt_container(&bytes, &mut *context) else {
        return std::ptr::null_mut();
    };
    wrap_stream(ByteStreamKind::DecryptionInput(Box::new(DecryptionReader {
        plaintext,
        offset: 0,
        random_access,
    })))
}

unsafe extern "C" fn stream_sign(stream: *mut ByteStream, context: *const EncryptionContext) -> i32 {
    if stream.is_null() || context.is_null() {
        return STATUS_ERROR;
    }
    let Some(private_key) = (*context).signing_private_key.as_ref() else {
        return STATUS_ERROR;
    };
    let _ = seek_bytes(stream, 0, libc::SEEK_SET);
    let Ok(bytes) = read_all_bytes(stream) else {
        return STATUS_ERROR;
    };
    let Some(parsed) = parse_container(&bytes) else {
        return STATUS_ERROR;
    };
    let Some(signature_offset) = parsed.signature_offset else {
        return STATUS_ERROR;
    };
    let digest = Hash::Sha256.digest(&parsed.root_header_mac);
    let Some(signature) = sign_curve(private_key, &digest) else {
        return STATUS_ERROR;
    };
    let mut updated = bytes;
    updated[signature_offset..signature_offset + SIGNATURE_LENGTH].copy_from_slice(&signature);
    let _ = seek_bytes(stream, 0, libc::SEEK_SET);
    if write_all_bytes(stream, &updated).is_err() {
        return STATUS_ERROR;
    }
    STATUS_OK
}

unsafe extern "C" fn byte_stream_close_and_update_context(
    stream: *mut ByteStream,
    context: *mut EncryptionContext,
) -> i32 {
    if stream.is_null() {
        return STATUS_OK;
    }
    let mut boxed = Box::from_raw(stream);
    if let ByteStreamKind::EncryptionOutput(writer) = &mut boxed.kind {
        let update = if context.is_null() { None } else { Some(&mut *context) };
        return writer.finish(update);
    }
    byte_stream_close(Box::into_raw(boxed))
}
