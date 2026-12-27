//! Apple Encrypted Archive (`AEA*`) cluster encryption writer and decryption reader stream states.
//!
//! Used by `super::encryption` and `super::byte_streams`. Uses `super::byte_streams`,
//! `super::compression_streams`, `super::encryption_crypto`, and `crate::apple::core_data::crypto::Hash`.
//!
//! Main parts, in order: root/cluster header codecs, the root header seal and its check,
//! `EncryptionWriter`, `DecryptionReader`, `decrypt_container`, and `decrypt_context_attributes`.

use super::byte_streams::{seek_bytes, write_all_bytes, ByteStream};
use super::compression_streams::{compress_payload, decompress_payload};
use super::encryption::{EncryptionContext, ENCRYPTION_NONE, SIGNATURE_ECDSA_PRIME};
use super::encryption_crypto::{
    aes_counter_xor, constant_time_equal, hkdf_sha256, parse_container, profile_has_ephemeral_key,
    profile_has_signature, sign_curve, split_key_bundle, verify_curve, ParsedContainer, CONTAINER_MAGIC,
    KEY_BUNDLE_LENGTH, KEY_LENGTH, MAC_LENGTH, ROOT_HEADER_LENGTH, SALT_LENGTH, SIGNATURE_LENGTH,
    SIGNATURE_SLOT_LENGTH,
};
use super::{
    COMPRESSION_LZ4, COMPRESSION_LZBITMAP, COMPRESSION_LZFSE, COMPRESSION_LZMA, COMPRESSION_NONE, COMPRESSION_ZLIB,
    STATUS_ERROR, STATUS_OK,
};
use crate::apple::core_data::crypto::Hash;

pub(super) const SEGMENTS_PER_CLUSTER: u32 = 256;
const SEGMENT_HEADER_LENGTH: usize = 8;

fn algorithm_code_byte(algorithm: u32) -> Option<u8> {
    match algorithm {
        COMPRESSION_NONE => Some(b'-'),
        COMPRESSION_LZ4 => Some(b'4'),
        COMPRESSION_ZLIB => Some(b'z'),
        COMPRESSION_LZMA => Some(b'x'),
        COMPRESSION_LZBITMAP => Some(b'b'),
        COMPRESSION_LZFSE => Some(b'e'),
        _ => None,
    }
}

fn algorithm_from_code_byte(code: u8) -> Option<u32> {
    match code {
        b'-' => Some(COMPRESSION_NONE),
        b'4' => Some(COMPRESSION_LZ4),
        b'z' => Some(COMPRESSION_ZLIB),
        b'x' => Some(COMPRESSION_LZMA),
        b'b' => Some(COMPRESSION_LZBITMAP),
        b'e' => Some(COMPRESSION_LZFSE),
        _ => None,
    }
}

fn checksum_byte_length(checksum_mode: u64) -> Option<usize> {
    match checksum_mode {
        0 => Some(0),
        1 => Some(8),
        2 => Some(32),
        _ => None,
    }
}

fn compute_segment_checksum(checksum_mode: u64, raw: &[u8]) -> Option<Vec<u8>> {
    match checksum_mode {
        0 => Some(Vec::new()),
        1 => {
            let digest = Hash::Sha256.digest(raw);
            Some(digest[..8].to_vec())
        }
        2 => Some(Hash::Sha256.digest(raw)),
        _ => None,
    }
}

fn derive_root_header_keys(main_key: &[u8]) -> ([u8; MAC_LENGTH], [u8; KEY_LENGTH], [u8; 16]) {
    let bundle = hkdf_sha256(&[], main_key, b"AEA_RHEK", KEY_BUNDLE_LENGTH);
    split_key_bundle(&bundle)
}

fn derive_cluster_key(main_key: &[u8], cluster_index: u32) -> Vec<u8> {
    let mut info = Vec::with_capacity(10);
    info.extend_from_slice(b"AEA_CK");
    info.extend_from_slice(&cluster_index.to_le_bytes());
    hkdf_sha256(&[], main_key, &info, KEY_LENGTH)
}

fn derive_cluster_header_keys(cluster_key: &[u8]) -> ([u8; MAC_LENGTH], [u8; KEY_LENGTH], [u8; 16]) {
    let bundle = hkdf_sha256(&[], cluster_key, b"AEA_CHEK", KEY_BUNDLE_LENGTH);
    split_key_bundle(&bundle)
}

fn derive_segment_keys(cluster_key: &[u8], segment_index: u32) -> ([u8; MAC_LENGTH], [u8; KEY_LENGTH], [u8; 16]) {
    let mut info = Vec::with_capacity(10);
    info.extend_from_slice(b"AEA_SK");
    info.extend_from_slice(&segment_index.to_le_bytes());
    let bundle = hkdf_sha256(&[], cluster_key, &info, KEY_BUNDLE_LENGTH);
    split_key_bundle(&bundle)
}

/// What a container carries to prove its root header: the bytes before the header, the code and the signature.
#[derive(Clone, Default)]
pub(super) struct RootSeal {
    prefix: Vec<u8>,
    code: Vec<u8>,
    signature: Vec<u8>,
}

impl RootSeal {
    /// Keeps the seal of a parsed container, with the signature slot blanked as the code saw it.
    pub(super) fn of(bytes: &[u8], parsed: &ParsedContainer) -> Self {
        let mut prefix = bytes[..parsed.root_authenticated_prefix_end].to_vec();
        if let Some(slot_offset) = parsed.signature_offset {
            prefix[slot_offset..slot_offset + SIGNATURE_SLOT_LENGTH].fill(0);
        }
        Self {
            prefix,
            code: parsed.root_header_mac.to_vec(),
            signature: parsed.signature.to_vec(),
        }
    }
}

/// Whether the context root header carries the right code under `main_key`, and the right signature when the
/// context has a key to check it with.
fn root_header_is_authentic(context: &EncryptionContext, main_key: &[u8]) -> bool {
    let seal = &context.root_seal;
    let (code_key, _, _) = derive_root_header_keys(main_key);
    let mut covered = seal.prefix.clone();
    covered.extend_from_slice(&context.encrypted_root_header);
    if !constant_time_equal(&Hash::Sha256.hmac(&code_key, &covered), &seal.code) {
        return false;
    }
    if context.signature_mode == SIGNATURE_ECDSA_PRIME {
        if let Some(public_key) = context.signing_public_key.as_ref() {
            return verify_curve(public_key, &Hash::Sha256.digest(&seal.code), &seal.signature);
        }
    }
    true
}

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

    /// Compresses, encrypts, authenticates, optionally signs, and writes the `AEA1` container.
    pub(super) fn finish(&mut self, update_context: Option<&mut EncryptionContext>) -> i32 {
        let Some(algorithm_byte) = algorithm_code_byte(self.context.compression_algorithm) else {
            return STATUS_ERROR;
        };
        let Some(checksum_size) = checksum_byte_length(self.context.checksum_mode) else {
            return STATUS_ERROR;
        };
        let Some(main_key) = self.context.derive_main_key_for_write() else {
            return STATUS_ERROR;
        };
        if self.context.salt.len() != SALT_LENGTH {
            return STATUS_ERROR;
        }
        let segment_size = (self.context.compression_block_size as usize).clamp(4096, 1 << 24);
        let encrypted_mode = self.context.encryption_mode != ENCRYPTION_NONE;

        let mut clusters_bytes = Vec::new();
        let segments: Vec<&[u8]> = if self.plaintext.is_empty() {
            Vec::new()
        } else {
            self.plaintext.chunks(segment_size).collect()
        };
        let mut cluster_index = 0u32;
        let mut offset_segment = 0usize;
        while offset_segment < segments.len() {
            let end_segment = (offset_segment + SEGMENTS_PER_CLUSTER as usize).min(segments.len());
            let cluster_segments = &segments[offset_segment..end_segment];
            let cluster_key = derive_cluster_key(&main_key, cluster_index);
            let (cluster_mac_key, cluster_aes_key, cluster_nonce) = derive_cluster_header_keys(&cluster_key);

            let mut header_plain = Vec::with_capacity(cluster_segments.len() * (SEGMENT_HEADER_LENGTH + checksum_size));
            let mut segment_macs = Vec::with_capacity(cluster_segments.len() * MAC_LENGTH);
            let mut segment_bodies = Vec::new();

            for (local_index, raw_segment) in cluster_segments.iter().enumerate() {
                let packed = if self.context.compression_algorithm == COMPRESSION_NONE {
                    raw_segment.to_vec()
                } else {
                    let Some(candidate) = compress_payload(self.context.compression_algorithm, raw_segment) else {
                        return STATUS_ERROR;
                    };
                    if candidate.len() < raw_segment.len() {
                        candidate
                    } else {
                        raw_segment.to_vec()
                    }
                };
                let mut payload = packed;
                let (segment_mac_key, segment_aes_key, segment_nonce) =
                    derive_segment_keys(&cluster_key, local_index as u32);
                if encrypted_mode {
                    aes_counter_xor(&segment_aes_key, &segment_nonce, &mut payload);
                }
                let segment_mac = Hash::Sha256.hmac(&segment_mac_key, &payload);
                let Some(checksum) = compute_segment_checksum(self.context.checksum_mode, raw_segment) else {
                    return STATUS_ERROR;
                };
                header_plain.extend_from_slice(&(raw_segment.len() as u32).to_le_bytes());
                header_plain.extend_from_slice(&(payload.len() as u32).to_le_bytes());
                header_plain.extend_from_slice(&checksum);
                segment_macs.extend_from_slice(&segment_mac);
                segment_bodies.extend_from_slice(&payload);
            }

            let mut cluster_header = header_plain;
            if encrypted_mode {
                aes_counter_xor(&cluster_aes_key, &cluster_nonce, &mut cluster_header);
            }
            let mut cluster_mac_input = Vec::with_capacity(4 + cluster_header.len() + segment_macs.len());
            cluster_mac_input.extend_from_slice(&(cluster_segments.len() as u32).to_le_bytes());
            cluster_mac_input.extend_from_slice(&cluster_header);
            cluster_mac_input.extend_from_slice(&segment_macs);
            let cluster_mac = Hash::Sha256.hmac(&cluster_mac_key, &cluster_mac_input);

            clusters_bytes.extend_from_slice(&(cluster_segments.len() as u32).to_le_bytes());
            clusters_bytes.extend_from_slice(&cluster_header);
            clusters_bytes.extend_from_slice(&cluster_mac);
            clusters_bytes.extend_from_slice(&segment_macs);
            clusters_bytes.extend_from_slice(&segment_bodies);

            offset_segment = end_segment;
            cluster_index = cluster_index.wrapping_add(1);
        }

        let auth_data = self.context.authentication_data.clone().unwrap_or_default();
        let mut prefix = Vec::new();
        prefix.extend_from_slice(&CONTAINER_MAGIC);
        prefix.extend_from_slice(&self.context.profile_word().to_le_bytes());
        prefix.extend_from_slice(&(auth_data.len() as u32).to_le_bytes());
        prefix.extend_from_slice(&auth_data);

        let signature_offset = if profile_has_signature(self.context.profile) {
            let offset = prefix.len();
            prefix.extend_from_slice(&[0u8; SIGNATURE_SLOT_LENGTH]);
            Some(offset)
        } else {
            None
        };
        if profile_has_ephemeral_key(self.context.profile) {
            prefix.extend_from_slice(&self.context.ephemeral_public_key);
        }
        prefix.extend_from_slice(&self.context.salt);

        let container_size = prefix.len() + ROOT_HEADER_LENGTH + MAC_LENGTH + clusters_bytes.len();
        let mut root_header = [0u8; ROOT_HEADER_LENGTH];
        root_header[0..8].copy_from_slice(&(self.plaintext.len() as u64).to_le_bytes());
        root_header[8..16].copy_from_slice(&(container_size as u64).to_le_bytes());
        root_header[16..20].copy_from_slice(&(segment_size as u32).to_le_bytes());
        root_header[20..24].copy_from_slice(&SEGMENTS_PER_CLUSTER.to_le_bytes());
        root_header[24] = algorithm_byte;
        root_header[25] = self.context.checksum_mode as u8;
        root_header[28..32].copy_from_slice(&cluster_index.to_le_bytes());

        let (root_mac_key, root_aes_key, root_nonce) = derive_root_header_keys(&main_key);
        if encrypted_mode {
            aes_counter_xor(&root_aes_key, &root_nonce, &mut root_header);
        }
        let mut root_mac_input = Vec::with_capacity(prefix.len() + ROOT_HEADER_LENGTH);
        root_mac_input.extend_from_slice(&prefix);
        root_mac_input.extend_from_slice(&root_header);
        let root_header_mac = Hash::Sha256.hmac(&root_mac_key, &root_mac_input);
        let mut seal = RootSeal {
            prefix: prefix.clone(),
            code: root_header_mac.to_vec(),
            signature: vec![0u8; SIGNATURE_LENGTH],
        };

        if let Some(slot_offset) = signature_offset {
            if self.context.signature_mode == SIGNATURE_ECDSA_PRIME {
                if let Some(private_key) = self.context.signing_private_key.as_ref() {
                    let digest = Hash::Sha256.digest(&root_header_mac);
                    let Some(signature) = sign_curve(private_key, &digest) else {
                        return STATUS_ERROR;
                    };
                    prefix[slot_offset..slot_offset + SIGNATURE_LENGTH].copy_from_slice(&signature);
                    seal.signature.copy_from_slice(&signature);
                }
            }
        }

        let mut container = Vec::with_capacity(container_size);
        container.extend_from_slice(&prefix);
        container.extend_from_slice(&root_header);
        container.extend_from_slice(&root_header_mac);
        container.extend_from_slice(&clusters_bytes);

        let _ = unsafe { seek_bytes(self.target, 0, libc::SEEK_SET) };
        if unsafe { write_all_bytes(self.target, &container) }.is_err() {
            return STATUS_ERROR;
        }
        let identifier = Hash::Sha256.digest(&container[..prefix.len() + ROOT_HEADER_LENGTH + MAC_LENGTH]);
        self.context.raw_size = self.plaintext.len() as u64;
        self.context.container_size = container.len() as u64;
        self.context.archive_identifier = Some(identifier);
        self.context.encrypted_root_header = root_header.to_vec();
        self.context.root_seal = seal;
        if let Some(destination) = update_context {
            destination.raw_size = self.context.raw_size;
            destination.container_size = self.context.container_size;
            destination.main_key = self.context.main_key.clone();
            destination.archive_identifier = self.context.archive_identifier.clone();
            destination.salt = self.context.salt.clone();
            destination.ephemeral_public_key = self.context.ephemeral_public_key.clone();
            destination.encrypted_root_header = self.context.encrypted_root_header.clone();
            destination.root_seal = self.context.root_seal.clone();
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

/// Verifies root/cluster/segment HMACs and optional signature, decrypts, and unpacks container plaintext.
pub(super) fn decrypt_container(bytes: &[u8], context: &mut EncryptionContext) -> Option<Vec<u8>> {
    let parsed = parse_container(bytes)?;
    context.scrypt_strength = parsed.scrypt_strength;
    context.salt = parsed.salt.clone();
    context.ephemeral_public_key = parsed.ephemeral_public_key.clone();
    context.encrypted_root_header = parsed.root_header.to_vec();
    context.container_size = parsed.total_size as u64;
    if !parsed.authentication_data.is_empty() {
        context.authentication_data = Some(parsed.authentication_data.clone());
    }
    context.root_seal = RootSeal::of(bytes, &parsed);
    let main_key = context.derive_main_key_for_read()?;
    if !root_header_is_authentic(context, &main_key) {
        return None;
    }

    let cluster_count = decrypt_root_header_into_context(context, &main_key)?;
    let checksum_size = checksum_byte_length(context.checksum_mode)?;
    let encrypted_mode = context.encryption_mode != ENCRYPTION_NONE;

    let mut cursor = parsed.clusters_offset;
    let mut plaintext = Vec::with_capacity(context.raw_size as usize);
    for cluster_index in 0..cluster_count {
        let segment_count = u32::from_le_bytes(bytes.get(cursor..cursor + 4)?.try_into().ok()?) as usize;
        cursor += 4;
        let entry_size = SEGMENT_HEADER_LENGTH + checksum_size;
        let header_length = segment_count.checked_mul(entry_size)?;
        let header_slice = bytes.get(cursor..cursor.checked_add(header_length)?)?;
        cursor += header_length;
        let cluster_mac = bytes.get(cursor..cursor.checked_add(MAC_LENGTH)?)?;
        cursor += MAC_LENGTH;
        let macs_length = segment_count.checked_mul(MAC_LENGTH)?;
        let segment_macs = bytes.get(cursor..cursor.checked_add(macs_length)?)?;
        cursor += macs_length;

        let cluster_key = derive_cluster_key(&main_key, cluster_index);
        let (cluster_mac_key, cluster_aes_key, cluster_nonce) = derive_cluster_header_keys(&cluster_key);
        let mut cluster_mac_input = Vec::with_capacity(4 + header_slice.len() + segment_macs.len());
        cluster_mac_input.extend_from_slice(&(segment_count as u32).to_le_bytes());
        cluster_mac_input.extend_from_slice(header_slice);
        cluster_mac_input.extend_from_slice(segment_macs);
        let expected_cluster_mac = Hash::Sha256.hmac(&cluster_mac_key, &cluster_mac_input);
        if !constant_time_equal(&expected_cluster_mac, cluster_mac) {
            return None;
        }

        let mut cluster_header = header_slice.to_vec();
        if encrypted_mode {
            aes_counter_xor(&cluster_aes_key, &cluster_nonce, &mut cluster_header);
        }

        for local_index in 0..segment_count {
            let entry_start = local_index * entry_size;
            let raw_length = u32::from_le_bytes(cluster_header[entry_start..entry_start + 4].try_into().ok()?) as usize;
            let packed_length =
                u32::from_le_bytes(cluster_header[entry_start + 4..entry_start + 8].try_into().ok()?) as usize;
            let expected_checksum = &cluster_header[entry_start + 8..entry_start + entry_size];

            let ciphertext = bytes.get(cursor..cursor.checked_add(packed_length)?)?;
            cursor += packed_length;
            let (segment_mac_key, segment_aes_key, segment_nonce) =
                derive_segment_keys(&cluster_key, local_index as u32);
            let expected_segment_mac = Hash::Sha256.hmac(&segment_mac_key, ciphertext);
            let stored_segment_mac = &segment_macs[local_index * MAC_LENGTH..(local_index + 1) * MAC_LENGTH];
            if !constant_time_equal(&expected_segment_mac, stored_segment_mac) {
                return None;
            }

            let mut packed = ciphertext.to_vec();
            if encrypted_mode {
                aes_counter_xor(&segment_aes_key, &segment_nonce, &mut packed);
            }
            let raw_segment = if packed.len() == raw_length {
                packed
            } else {
                let unpacked = decompress_payload(context.compression_algorithm, &packed)?;
                if unpacked.len() != raw_length {
                    return None;
                }
                unpacked
            };
            let actual_checksum = compute_segment_checksum(context.checksum_mode, &raw_segment)?;
            if !constant_time_equal(&actual_checksum, expected_checksum) {
                return None;
            }
            plaintext.extend_from_slice(&raw_segment);
        }
    }

    if plaintext.len() as u64 != context.raw_size {
        return None;
    }
    context.archive_identifier = Some(Hash::Sha256.digest(&bytes[..parsed.clusters_offset]));
    Some(plaintext)
}

/// Checks the root header seal, then decrypts its attributes into `context`. A context that fails is left as it was.
pub(super) fn decrypt_context_attributes(context: &mut EncryptionContext, main_key: &[u8]) -> Option<()> {
    if !root_header_is_authentic(context, main_key) {
        return None;
    }
    decrypt_root_header_into_context(context, main_key).map(|_| ())
}

fn decrypt_root_header_into_context(context: &mut EncryptionContext, main_key: &[u8]) -> Option<u32> {
    if context.encrypted_root_header.len() < ROOT_HEADER_LENGTH {
        return None;
    }
    let mut decrypted = [0u8; ROOT_HEADER_LENGTH];
    decrypted.copy_from_slice(&context.encrypted_root_header[..ROOT_HEADER_LENGTH]);
    if context.encryption_mode != ENCRYPTION_NONE {
        let (_, root_aes_key, root_nonce) = derive_root_header_keys(main_key);
        aes_counter_xor(&root_aes_key, &root_nonce, &mut decrypted);
    }
    let raw_size = u64::from_le_bytes(decrypted[0..8].try_into().ok()?);
    let container_size = u64::from_le_bytes(decrypted[8..16].try_into().ok()?);
    let segment_size = u32::from_le_bytes(decrypted[16..20].try_into().ok()?);
    let algorithm = algorithm_from_code_byte(decrypted[24])?;
    let checksum_mode = u64::from(decrypted[25]);
    if checksum_mode > 2 {
        return None;
    }
    let cluster_count = u32::from_le_bytes(decrypted[28..32].try_into().ok()?);
    context.raw_size = raw_size;
    context.container_size = container_size;
    context.compression_algorithm = algorithm;
    context.compression_block_size = u64::from(segment_size);
    context.checksum_mode = checksum_mode;
    Some(cluster_count)
}
