//! The layout of an `AEA1` archive: its prologue, root header, keys, checksums and padding rule.
//!
//! An archive is: `AEA1`, the profile in 24 bits and the scrypt strength in 8, the length of the
//! authentication data, that data, the signature, the key section, the salt, the root header's HMAC,
//! the encrypted root header, the first cluster's HMAC, the clusters and the padding.
//!
//! Each cluster has room for all its segments, used or not: the encrypted segment headers, the next
//! cluster's HMAC, one HMAC per segment, and then the segments. The padding's HMAC stands where
//! the next cluster's would.
//!
//! Used by the other `super::encryption_*` files and `super::encryption`. Uses `super::encryption_crypto`
//! and `crate::apple::core_data::crypto::Hash`. Written from public format descriptions and from
//! archives Apple's library made.
//!
//! Main parts, in order: profiles and limits, `Prologue`, `RootHeader`, `DataKey` and the keys,
//! segment checksums, the signature slot, and `padded_length`.

use super::encryption_crypto::{
    aes_counter_xor, constant_time_equal, hkdf_sha256, murmur_checksum, salted_tag, KEY_BUNDLE_LENGTH, KEY_LENGTH,
    MAC_LENGTH, NONCE_LENGTH, SALT_LENGTH,
};
use crate::apple::core_data::crypto::Hash;
use zeroize::Zeroizing;

/// Signed and not encrypted.
pub(super) const PROFILE_SIGNED_ONLY: u32 = 0;
/// Encrypted with a shared key.
pub(super) const PROFILE_SYMMETRIC: u32 = 1;
/// Encrypted with a shared key and signed.
pub(super) const PROFILE_SYMMETRIC_SIGNED: u32 = 2;
/// Encrypted for one receiver's public key.
pub(super) const PROFILE_ECDHE: u32 = 3;
/// Encrypted for one receiver's public key and signed.
pub(super) const PROFILE_ECDHE_SIGNED: u32 = 4;
/// Encrypted with a password.
pub(super) const PROFILE_SCRYPT: u32 = 5;
/// Bytes before the authentication data.
pub(super) const FIXED_PROLOGUE_LENGTH: usize = 12;
/// Bytes of the root header.
pub(super) const ROOT_HEADER_LENGTH: usize = 48;
/// Bytes of one segment's header before its checksum: its length and its packed length.
pub(super) const SEGMENT_LENGTHS: usize = 8;
/// The sizes a segment may have.
pub(super) const LEAST_SEGMENT_SIZE: u64 = 1 << 14;
pub(super) const MOST_SEGMENT_SIZE: u64 = 1 << 28;
/// The numbers of segments a cluster may have.
pub(super) const LEAST_SEGMENTS_PER_CLUSTER: u64 = 32;
pub(super) const MOST_SEGMENTS_PER_CLUSTER: u64 = 1 << 18;
/// The checksum of each segment: none, eight bytes of MurmurHash, or SHA-256.
pub(super) const MOST_CHECKSUM_MODE: u64 = 2;
/// The most authentication data a file may claim before memory is set aside for it, and so the
/// most that is written.
pub(super) const MOST_AUTHENTICATION_BYTES: usize = 1 << 24;
/// Room for a signature before it is encrypted.
const SIGNATURE_ROOM: usize = 128;
/// The first bytes of every encrypted archive.
const CONTAINER_MAGIC: &[u8; 4] = b"AEA1";
/// The seed of the eight-byte checksum.
const MURMUR_SEED: u64 = 0xE223_6FDC_26A5_F6D2;

/// Everything before the first cluster.
pub(super) struct Prologue {
    pub(super) profile_word: u32,
    pub(super) authentication_data: Vec<u8>,
    pub(super) signature_slot: Vec<u8>,
    pub(super) key_section: Vec<u8>,
    pub(super) salt: Vec<u8>,
    pub(super) root_tag: Vec<u8>,
    pub(super) root_header: Vec<u8>,
    pub(super) first_cluster_tag: Vec<u8>,
}

impl Prologue {
    /// Reads the prologue at the start of `bytes`.
    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        let length = prologue_length(bytes)?;
        let mut rest = bytes.get(4..length)?;
        let mut take = |count: usize| {
            let (part, after) = rest.split_at_checked(count)?;
            rest = after;
            Some(part.to_vec())
        };
        let profile_word = u32::from_le_bytes(take(4)?.try_into().ok()?);
        let authentication_length = u32::from_le_bytes(take(4)?.try_into().ok()?) as usize;
        let profile = profile_word & 0x00FF_FFFF;
        Some(Self {
            profile_word,
            authentication_data: take(authentication_length)?,
            signature_slot: take(signature_slot_length(profile))?,
            key_section: take(key_section_length(profile))?,
            salt: take(SALT_LENGTH)?,
            root_tag: take(MAC_LENGTH)?,
            root_header: take(ROOT_HEADER_LENGTH)?,
            first_cluster_tag: take(MAC_LENGTH)?,
        })
    }

    pub(super) fn profile(&self) -> u32 {
        self.profile_word & 0x00FF_FFFF
    }

    pub(super) fn scrypt_strength(&self) -> u8 {
        (self.profile_word >> 24) as u8
    }

    /// Where the signature slot starts in the file.
    pub(super) fn signature_offset(&self) -> usize {
        FIXED_PROLOGUE_LENGTH + self.authentication_data.len()
    }

    /// The prologue as it stands in the file.
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut bytes = CONTAINER_MAGIC.to_vec();
        bytes.extend_from_slice(&self.profile_word.to_le_bytes());
        bytes.extend_from_slice(&(self.authentication_data.len() as u32).to_le_bytes());
        for part in [
            &self.authentication_data,
            &self.signature_slot,
            &self.key_section,
            &self.salt,
            &self.root_tag,
            &self.root_header,
            &self.first_cluster_tag,
        ] {
            bytes.extend_from_slice(part);
        }
        bytes
    }

    /// What a signature signs: the prologue with its signature slot blank.
    pub(super) fn signed_bytes(&self) -> Vec<u8> {
        let mut bytes = self.encode();
        let start = self.signature_offset();
        bytes[start..start + self.signature_slot.len()].fill(0);
        bytes
    }
}

/// What the encrypted root header says about the whole archive.
#[derive(Clone, Copy)]
pub(super) struct RootHeader {
    pub(super) raw_size: u64,
    pub(super) container_size: u64,
    pub(super) segment_size: u32,
    pub(super) segments_per_cluster: u32,
    pub(super) algorithm_letter: u8,
    pub(super) checksum_mode: u8,
}

impl RootHeader {
    pub(super) fn encode(&self) -> Vec<u8> {
        let mut bytes = vec![0; ROOT_HEADER_LENGTH];
        bytes[0..8].copy_from_slice(&self.raw_size.to_le_bytes());
        bytes[8..16].copy_from_slice(&self.container_size.to_le_bytes());
        bytes[16..20].copy_from_slice(&self.segment_size.to_le_bytes());
        bytes[20..24].copy_from_slice(&self.segments_per_cluster.to_le_bytes());
        bytes[24] = self.algorithm_letter;
        bytes[25] = self.checksum_mode;
        bytes
    }

    /// Reads a root header whose sizes are all within what the library writes.
    pub(super) fn decode(bytes: &[u8]) -> Option<Self> {
        let header = Self {
            raw_size: u64::from_le_bytes(bytes.get(0..8)?.try_into().ok()?),
            container_size: u64::from_le_bytes(bytes.get(8..16)?.try_into().ok()?),
            segment_size: u32::from_le_bytes(bytes.get(16..20)?.try_into().ok()?),
            segments_per_cluster: u32::from_le_bytes(bytes.get(20..24)?.try_into().ok()?),
            algorithm_letter: *bytes.get(24)?,
            checksum_mode: *bytes.get(25)?,
        };
        let sound = (LEAST_SEGMENT_SIZE..=MOST_SEGMENT_SIZE).contains(&u64::from(header.segment_size))
            && (LEAST_SEGMENTS_PER_CLUSTER..=MOST_SEGMENTS_PER_CLUSTER)
                .contains(&u64::from(header.segments_per_cluster))
            && u64::from(header.checksum_mode) <= MOST_CHECKSUM_MODE;
        sound.then_some(header)
    }
}

/// A key that guards one part of an archive: for its HMAC, and for AES-CTR where the profile encrypts.
pub(super) struct DataKey {
    bundle: Zeroizing<Vec<u8>>,
}

impl DataKey {
    fn derive(parent: &[u8], label: &[u8]) -> Self {
        Self {
            bundle: hkdf_sha256(&[], parent, label, KEY_BUNDLE_LENGTH),
        }
    }

    /// Encrypts or decrypts `data` in place; a profile without encryption leaves it.
    pub(super) fn apply(&self, encrypted: bool, data: &mut [u8]) {
        if encrypted {
            let cipher_key = &self.bundle[MAC_LENGTH..MAC_LENGTH + KEY_LENGTH];
            aes_counter_xor(cipher_key, &self.bundle[KEY_BUNDLE_LENGTH - NONCE_LENGTH..], data);
        }
    }

    pub(super) fn tag(&self, data: &[u8], salt: &[u8]) -> Vec<u8> {
        salted_tag(&self.bundle[..MAC_LENGTH], data, salt)
    }

    /// Whether `expected` is the HMAC of `data`, compared in constant time.
    pub(super) fn matches(&self, data: &[u8], salt: &[u8], expected: &[u8]) -> bool {
        constant_time_equal(&self.tag(data, salt), expected)
    }
}

pub(super) fn root_key(main_key: &[u8]) -> DataKey {
    DataKey::derive(main_key, b"AEA_RHEK")
}

/// The key that one cluster's header and segment keys come from.
pub(super) fn cluster_secret(main_key: &[u8], cluster: u32) -> Zeroizing<Vec<u8>> {
    hkdf_sha256(&[], main_key, &numbered(b"AEA_CK", cluster), KEY_LENGTH)
}

pub(super) fn cluster_header_key(secret: &[u8]) -> DataKey {
    DataKey::derive(secret, b"AEA_CHEK")
}

/// The key of one segment, numbered within its cluster.
pub(super) fn segment_key(secret: &[u8], segment: u32) -> DataKey {
    DataKey::derive(secret, &numbered(b"AEA_SK", segment))
}

/// The HMAC of the padding, which unlike the others covers the bytes alone.
pub(super) fn padding_tag(main_key: &[u8], padding: &[u8]) -> Vec<u8> {
    let key = hkdf_sha256(&[], main_key, b"AEA_PAK", KEY_LENGTH);
    Hash::Sha256.hmac(&key, padding)
}

/// The key that the signature's encryption key comes from.
pub(super) fn signature_secret(main_key: &[u8]) -> Zeroizing<Vec<u8>> {
    hkdf_sha256(&[], main_key, b"AEA_SEK", KEY_LENGTH)
}

/// Bytes of each segment's checksum.
pub(super) fn checksum_length(mode: u8) -> Option<usize> {
    match mode {
        0 => Some(0),
        1 => Some(8),
        2 => Some(32),
        _ => None,
    }
}

pub(super) fn segment_checksum(mode: u8, raw: &[u8]) -> Option<Vec<u8>> {
    match mode {
        0 => Some(Vec::new()),
        1 => Some(murmur_checksum(raw, MURMUR_SEED).to_vec()),
        2 => Some(Hash::Sha256.digest(raw)),
        _ => None,
    }
}

pub(super) fn profile_is_signed(profile: u32) -> bool {
    matches!(
        profile,
        PROFILE_SIGNED_ONLY | PROFILE_SYMMETRIC_SIGNED | PROFILE_ECDHE_SIGNED
    )
}

/// Bytes of the signature slot: the signature's room, and its HMAC where it is encrypted.
pub(super) fn signature_slot_length(profile: u32) -> usize {
    match profile {
        PROFILE_SIGNED_ONLY => SIGNATURE_ROOM,
        PROFILE_SYMMETRIC_SIGNED | PROFILE_ECDHE_SIGNED => SIGNATURE_ROOM + MAC_LENGTH,
        _ => 0,
    }
}

/// The signature slot holding `signature`.
pub(super) fn seal_signature(profile: u32, secret: &[u8], signature: &[u8]) -> Option<Vec<u8>> {
    let mut slot = vec![0; SIGNATURE_ROOM];
    slot.get_mut(..signature.len())?.copy_from_slice(signature);
    if profile != PROFILE_SIGNED_ONLY {
        let key = DataKey::derive(secret, b"AEA_SEK2");
        key.apply(true, &mut slot);
        let tag = key.tag(&slot, &[]);
        slot.extend_from_slice(&tag);
    }
    Some(slot)
}

/// The signature a slot holds, checked and decrypted where the profile encrypts.
pub(super) fn open_signature(profile: u32, secret: &[u8], slot: &[u8]) -> Option<Vec<u8>> {
    if profile == PROFILE_SIGNED_ONLY {
        return Some(slot.to_vec());
    }
    let (sealed, tag) = slot.split_at_checked(SIGNATURE_ROOM)?;
    let key = DataKey::derive(secret, b"AEA_SEK2");
    if !key.matches(sealed, &[], tag) {
        return None;
    }
    let mut signature = sealed.to_vec();
    key.apply(true, &mut signature);
    Some(signature)
}

/// How long an archive of `length` bytes is once padded.
///
/// A padding size of 0 adds nothing, 1 is Padmé, which keeps only the top bits of the length, and
/// any other rounds up to a multiple of it.
pub(super) fn padded_length(length: u64, padding_size: u64) -> Option<u64> {
    match padding_size {
        0 => Some(length),
        1 if length < 2 => Some(length),
        1 => {
            let exponent = length.ilog2();
            let kept_bits = exponent.checked_ilog2().map_or(0, |bits| bits + 1);
            length.checked_next_multiple_of(1 << (exponent - kept_bits))
        }
        _ => length.checked_next_multiple_of(padding_size),
    }
}

/// Bytes of the key section: the key of an archive that is not encrypted, or the sender's public key.
fn key_section_length(profile: u32) -> usize {
    match profile {
        PROFILE_SIGNED_ONLY => KEY_LENGTH,
        PROFILE_ECDHE | PROFILE_ECDHE_SIGNED => super::encryption_crypto::PUBLIC_KEY_LENGTH,
        _ => 0,
    }
}

/// Bytes of the whole prologue of the archive that starts with `start`, at least twelve bytes.
pub(super) fn prologue_length(start: &[u8]) -> Option<usize> {
    if start.get(..4)? != CONTAINER_MAGIC {
        return None;
    }
    let profile = u32::from_le_bytes(start.get(4..8)?.try_into().ok()?) & 0x00FF_FFFF;
    let authentication_length = u32::from_le_bytes(start.get(8..12)?.try_into().ok()?) as usize;
    if profile > PROFILE_SCRYPT || authentication_length > MOST_AUTHENTICATION_BYTES {
        return None;
    }
    let fixed = FIXED_PROLOGUE_LENGTH + SALT_LENGTH + MAC_LENGTH + ROOT_HEADER_LENGTH + MAC_LENGTH;
    Some(fixed + authentication_length + signature_slot_length(profile) + key_section_length(profile))
}

/// A key label followed by a number.
fn numbered(label: &[u8], number: u32) -> Vec<u8> {
    [label, &number.to_le_bytes()].concat()
}
