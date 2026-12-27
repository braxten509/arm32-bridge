//! Apple Encrypted Archive (`AEA*`) encryption writer and decryption reader stream states.
//!
//! Used by `super::encryption` and `super::byte_streams`. Uses `super::byte_streams`,
//! `super::compression_streams`, `super::encryption_crypto`, and `crate::apple::core_data::crypto::Hash`.
//!
//! Main parts, in order: `EncryptionWriter`, `DecryptionReader`, `decrypt_container`, and
//! `decrypt_context_attributes`.

use super::byte_streams::{seek_bytes, write_all_bytes, ByteStream};
use super::compression_streams::{compress_payload, decompress_payload};
use super::encryption::{EncryptionContext, ENCRYPTION_NONE, SIGNATURE_ECDSA_PRIME};
use super::encryption_crypto::{
    aes_counter_xor, constant_time_equal, hkdf_sha256, parse_container, sign_curve, verify_curve, CONTAINER_MAGIC,
    KEY_LENGTH, SALT_LENGTH, SIGNATURE_LENGTH,
};
use super::{STATUS_ERROR, STATUS_OK};
use crate::apple::core_data::crypto::Hash;

const NONCE_LENGTH: usize = 16;

pub(super) struct EncryptionWriter {
    pub(super) target: *mut ByteStream,
    pub(super) context: EncryptionContext,
    pub(super) plaintext: Vec<u8>,
}

impl EncryptionWriter {
    /// Buffers plaintext bytes until the encryption stream closes.
    pub(super) fn write(&mut self, bytes: &[u8]) -> isize {
        self.plaintext.extend_from_slice(bytes);
        bytes.len() as isize
    }

    /// Compresses, encrypts, authenticates, optionally signs, and writes the full container.
    pub(super) fn finish(&mut self, update_context: Option<&mut EncryptionContext>) -> i32 {
        let Some(main_key) = self.context.derive_main_key_for_write() else {
            return STATUS_ERROR;
        };
        if self.context.salt.len() != SALT_LENGTH {
            return STATUS_ERROR;
        }
        let Some(packed) = compress_payload(self.context.compression_algorithm, &self.plaintext) else {
            return STATUS_ERROR;
        };
        let encryption_key = derive_stream_key(&main_key, &self.context.salt, b"AEA_CEK", KEY_LENGTH);
        let mac_key = derive_stream_key(&main_key, &self.context.salt, b"AEA_MAC", KEY_LENGTH);
        let nonce = derive_stream_key(&main_key, &self.context.salt, b"AEA_IV", NONCE_LENGTH);

        let mut payload = packed;
        if self.context.encryption_mode != ENCRYPTION_NONE {
            aes_counter_xor(&encryption_key, &nonce, &mut payload);
        }

        let mut encrypted_attributes = Vec::with_capacity(20);
        encrypted_attributes.extend_from_slice(&(self.plaintext.len() as u64).to_le_bytes());
        encrypted_attributes.extend_from_slice(&self.context.compression_algorithm.to_le_bytes());
        encrypted_attributes.extend_from_slice(&self.context.compression_block_size.to_le_bytes());
        if self.context.encryption_mode != ENCRYPTION_NONE {
            let attribute_key = derive_stream_key(&main_key, &self.context.salt, b"AEA_AEK", KEY_LENGTH);
            let attribute_nonce = derive_stream_key(&main_key, &self.context.salt, b"AEA_AIV", NONCE_LENGTH);
            aes_counter_xor(&attribute_key, &attribute_nonce, &mut encrypted_attributes);
        }

        let auth_data = self.context.authentication_data.clone().unwrap_or_default();
        let mut header_body = Vec::new();
        header_body.extend_from_slice(&CONTAINER_MAGIC);
        header_body.extend_from_slice(&self.context.profile.to_le_bytes());
        header_body.extend_from_slice(&(auth_data.len() as u32).to_le_bytes());
        header_body.extend_from_slice(&auth_data);
        header_body.extend_from_slice(&(self.context.salt.len() as u32).to_le_bytes());
        header_body.extend_from_slice(&self.context.salt);
        header_body.extend_from_slice(&(self.context.ephemeral_public_key.len() as u32).to_le_bytes());
        header_body.extend_from_slice(&self.context.ephemeral_public_key);
        header_body.extend_from_slice(&(encrypted_attributes.len() as u32).to_le_bytes());
        header_body.extend_from_slice(&encrypted_attributes);
        header_body.extend_from_slice(&(payload.len() as u64).to_le_bytes());

        let mut mac_input = header_body.clone();
        mac_input.extend_from_slice(&payload);
        let tag = Hash::Sha256.hmac(&mac_key, &mac_input);
        let digest = Hash::Sha256.digest(&mac_input);

        let mut signature_bytes = [0u8; SIGNATURE_LENGTH];
        if self.context.signature_mode == SIGNATURE_ECDSA_PRIME {
            if let Some(private_key) = self.context.signing_private_key.as_ref() {
                let Some(signed) = sign_curve(private_key, &digest) else {
                    return STATUS_ERROR;
                };
                signature_bytes.copy_from_slice(&signed);
            }
        }

        let mut container = header_body;
        container.extend_from_slice(&signature_bytes);
        container.extend_from_slice(&tag);
        container.extend_from_slice(&payload);

        let _ = unsafe { seek_bytes(self.target, 0, libc::SEEK_SET) };
        if unsafe { write_all_bytes(self.target, &container) }.is_err() {
            return STATUS_ERROR;
        }
        self.context.raw_size = self.plaintext.len() as u64;
        self.context.container_size = container.len() as u64;
        self.context.archive_identifier = Some(digest);
        self.context.encrypted_attributes = encrypted_attributes;
        if let Some(destination) = update_context {
            destination.raw_size = self.context.raw_size;
            destination.container_size = self.context.container_size;
            destination.main_key = self.context.main_key.clone();
            destination.archive_identifier = self.context.archive_identifier.clone();
            destination.salt = self.context.salt.clone();
            destination.ephemeral_public_key = self.context.ephemeral_public_key.clone();
            destination.encrypted_attributes = self.context.encrypted_attributes.clone();
        }
        STATUS_OK
    }
}

pub(super) struct DecryptionReader {
    pub(super) plaintext: Vec<u8>,
    pub(super) offset: usize,
    pub(super) random_access: bool,
}

impl DecryptionReader {
    /// Reads sequential decrypted bytes into `output`.
    pub(super) fn read(&mut self, output: &mut [u8]) -> isize {
        let available = self.plaintext.len().saturating_sub(self.offset);
        let take = available.min(output.len());
        output[..take].copy_from_slice(&self.plaintext[self.offset..self.offset + take]);
        self.offset += take;
        take as isize
    }

    /// Reads decrypted bytes at `offset` on a random-access decryption stream.
    pub(super) fn read_at(&mut self, output: &mut [u8], offset: i64) -> isize {
        if !self.random_access || offset < 0 {
            return -1;
        }
        let start = (offset as usize).min(self.plaintext.len());
        let take = (self.plaintext.len() - start).min(output.len());
        output[..take].copy_from_slice(&self.plaintext[start..start + take]);
        take as isize
    }

    /// Repositions the read cursor on a random-access decryption stream.
    pub(super) fn seek(&mut self, offset: i64, origin: i32) -> i64 {
        if !self.random_access {
            return -1;
        }
        let base = match origin {
            libc::SEEK_SET => 0i64,
            libc::SEEK_CUR => self.offset as i64,
            libc::SEEK_END => self.plaintext.len() as i64,
            _ => return -1,
        };
        let Some(next) = base.checked_add(offset) else {
            return -1;
        };
        if next < 0 {
            return -1;
        }
        self.offset = next as usize;
        next
    }
}

/// Verifies MAC and optional signature, decrypts attributes, and unpacks container plaintext.
pub(super) fn decrypt_container(bytes: &[u8], context: &mut EncryptionContext) -> Option<Vec<u8>> {
    let parsed = parse_container(bytes)?;
    context.salt = parsed.salt.clone();
    context.ephemeral_public_key = parsed.ephemeral_public_key.clone();
    context.encrypted_attributes = parsed.encrypted_attributes.clone();
    context.container_size = parsed.total_size as u64;
    if !parsed.authentication_data.is_empty() {
        context.authentication_data = Some(parsed.authentication_data.clone());
    }
    let main_key = context.derive_main_key_for_read()?;
    let mac_key = derive_stream_key(&main_key, &context.salt, b"AEA_MAC", KEY_LENGTH);
    let mut mac_input = bytes[..parsed.header_end].to_vec();
    mac_input.extend_from_slice(&parsed.payload);
    let expected_tag = Hash::Sha256.hmac(&mac_key, &mac_input);
    if !constant_time_equal(&expected_tag, &parsed.tag) {
        return None;
    }
    let digest = Hash::Sha256.digest(&mac_input);
    if context.signature_mode == SIGNATURE_ECDSA_PRIME {
        if let Some(public_key) = context.signing_public_key.as_ref() {
            if !verify_curve(public_key, &digest, &parsed.signature) {
                return None;
            }
        }
    }
    decrypt_context_attributes(context, &main_key)?;
    let encryption_key = derive_stream_key(&main_key, &context.salt, b"AEA_CEK", KEY_LENGTH);
    let nonce = derive_stream_key(&main_key, &context.salt, b"AEA_IV", NONCE_LENGTH);
    let mut packed = parsed.payload;
    if context.encryption_mode != ENCRYPTION_NONE {
        aes_counter_xor(&encryption_key, &nonce, &mut packed);
    }
    let plaintext = decompress_payload(context.compression_algorithm, &packed)?;
    context.raw_size = plaintext.len() as u64;
    context.archive_identifier = Some(digest);
    Some(plaintext)
}

/// Decrypts the container's encrypted attributes block into `context`.
pub(super) fn decrypt_context_attributes(context: &mut EncryptionContext, main_key: &[u8]) -> Option<()> {
    if context.encrypted_attributes.len() < 20 {
        return None;
    }
    let mut decrypted = context.encrypted_attributes.clone();
    if context.encryption_mode != ENCRYPTION_NONE {
        let key = derive_stream_key(main_key, &context.salt, b"AEA_AEK", KEY_LENGTH);
        let nonce = derive_stream_key(main_key, &context.salt, b"AEA_AIV", NONCE_LENGTH);
        aes_counter_xor(&key, &nonce, &mut decrypted);
    }
    context.raw_size = u64::from_le_bytes(decrypted[..8].try_into().ok()?);
    context.compression_algorithm = u32::from_le_bytes(decrypted[8..12].try_into().ok()?);
    context.compression_block_size = u64::from_le_bytes(decrypted[12..20].try_into().ok()?);
    Some(())
}

fn derive_stream_key(main_key: &[u8], salt: &[u8], info: &[u8], length: usize) -> Vec<u8> {
    hkdf_sha256(salt, main_key, info, length)
}
