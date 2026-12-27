//! Reading an `AEA1` archive: every part is checked against its HMAC before it is used.
//!
//! Opening checks the root header, then walks the chain of cluster headers, no further than the size
//! the root header gives. Damage to the padding behind the last one is told only once all the data
//! has been asked for, as Apple's does. Segments are
//! unpacked one at a time as they are read, so memory holds one segment beyond the file.
//!
//! Used by `super::encryption_streams` and `super::encryption`. Uses
//! `super::{compression_payloads, encryption_crypto, encryption_layout}`.
//!
//! Main parts, in order: `open_root`, `root_is_right`, `OpenedArchive`, and the walk over the clusters.

use super::compression_payloads::{algorithm_from_code_byte, decompress_segment};
use super::encryption_crypto::{constant_time_equal, verify_curve, MAC_LENGTH};
use super::encryption_layout::{
    checksum_length, cluster_header_key, cluster_secret, open_signature, padding_tag, profile_is_signed, root_key,
    segment_checksum, segment_key, signature_secret, Prologue, RootHeader, PROFILE_SIGNED_ONLY, SEGMENT_LENGTHS,
};
use crate::apple::core_data::crypto::Hash;
use zeroize::Zeroizing;

/// Where one segment is and what guards it.
struct Segment {
    cluster: usize,
    number: u32,
    start: usize,
    packed_length: usize,
    raw_length: usize,
    tag: Vec<u8>,
    checksum: Vec<u8>,
}

/// An archive whose root and cluster headers have all been checked.
pub(super) struct OpenedArchive {
    bytes: Vec<u8>,
    root: RootHeader,
    encrypted: bool,
    cluster_secrets: Vec<Zeroizing<Vec<u8>>>,
    segments: Vec<Segment>,
    /// The segment last unpacked.
    cached: Option<(usize, Vec<u8>)>,
    /// Whether what follows the last segment is all there and carries the right HMAC.
    sound_ending: bool,
}

impl OpenedArchive {
    /// Checks the cluster headers of `bytes`, whose root header `open_root` read, and notes whether
    /// the padding is right.
    pub(super) fn open(bytes: Vec<u8>, prologue: &Prologue, root: RootHeader, main_key: &[u8]) -> Option<Self> {
        let mut archive = Self {
            bytes,
            root,
            encrypted: prologue.profile() != PROFILE_SIGNED_ONLY,
            cluster_secrets: Vec::new(),
            segments: Vec::new(),
            cached: None,
            sound_ending: false,
        };
        archive.walk(prologue, main_key)?;
        Some(archive)
    }

    /// Bytes of the plain data.
    pub(super) fn length(&self) -> u64 {
        self.root.raw_size
    }

    /// Whether there is nothing to read and the ending is damaged, which no read would ever tell.
    pub(super) fn is_broken_and_empty(&self) -> bool {
        self.root.raw_size == 0 && !self.sound_ending
    }

    /// Copies plain bytes from `offset` on; `None` when the first segment needed is damaged, or
    /// when `offset` is at the end of an archive whose ending is. The flag tells that damage cut
    /// the copy short, or that the copy reached the end of an archive whose ending is damaged.
    pub(super) fn read_at(&mut self, offset: u64, output: &mut [u8]) -> Option<(usize, bool)> {
        if offset >= self.root.raw_size && !output.is_empty() && !self.sound_ending {
            return None;
        }
        let segment_size = u64::from(self.root.segment_size);
        let mut copied = 0;
        let mut damaged = false;
        while copied < output.len() {
            let position = offset.saturating_add(copied as u64);
            if position >= self.root.raw_size {
                break;
            }
            let number = usize::try_from(position / segment_size).ok()?;
            if self.cached.as_ref().is_none_or(|(cached, _)| *cached != number) {
                match self.unpack(number) {
                    Some(plain) => self.cached = Some((number, plain)),
                    None if copied > 0 => {
                        damaged = true;
                        break;
                    }
                    None => return None,
                }
            }
            let (_, plain) = self.cached.as_ref()?;
            let inside = plain.get((position % segment_size) as usize..)?;
            let count = inside.len().min(output.len() - copied);
            output[copied..copied + count].copy_from_slice(&inside[..count]);
            copied += count;
        }
        damaged |= copied > 0 && offset.saturating_add(copied as u64) >= self.root.raw_size && !self.sound_ending;
        Some((copied, damaged))
    }

    /// All the plain data, or nothing when any of it is damaged.
    pub(super) fn whole_plaintext(&mut self) -> Option<Vec<u8>> {
        if !self.sound_ending {
            return None;
        }
        let mut plaintext = Vec::new();
        for number in 0..self.segments.len() {
            let plain = self.unpack(number)?;
            plaintext.try_reserve(plain.len()).ok()?;
            plaintext.extend_from_slice(&plain);
        }
        Some(plaintext)
    }

    /// Checks, decrypts and unpacks one segment.
    fn unpack(&self, number: usize) -> Option<Vec<u8>> {
        let segment = self.segments.get(number)?;
        let sealed = self.bytes.get(segment.start..segment.start + segment.packed_length)?;
        let key = segment_key(self.cluster_secrets.get(segment.cluster)?, segment.number);
        if !key.matches(sealed, &[], &segment.tag) {
            return None;
        }
        let mut packed = sealed.to_vec();
        key.apply(self.encrypted, &mut packed);
        let algorithm = algorithm_from_code_byte(self.root.algorithm_letter)?;
        let plain = decompress_segment(algorithm, &packed, segment.raw_length)?;
        let checksum = segment_checksum(self.root.checksum_mode, &plain)?;
        constant_time_equal(&checksum, &segment.checksum).then_some(plain)
    }

    /// Notes where every segment is, checking each cluster header's HMAC, and then the padding's.
    fn walk(&mut self, prologue: &Prologue, main_key: &[u8]) -> Option<()> {
        // Nothing past the size the root header gives is part of the archive.
        let end = usize::try_from(self.root.container_size).ok()?;
        let inside = self.bytes.get(..end.min(self.bytes.len()))?;
        let entry_length = SEGMENT_LENGTHS + checksum_length(self.root.checksum_mode)?;
        let slots = self.root.segments_per_cluster as usize;
        let mut at = prologue.encode().len();
        let mut expected = prologue.first_cluster_tag.clone();
        let mut left = self.root.raw_size;
        while left > 0 {
            let number = u32::try_from(self.cluster_secrets.len()).ok()?;
            let headers = take(inside, &mut at, slots.checked_mul(entry_length)?)?;
            let next_tag = take(inside, &mut at, MAC_LENGTH)?;
            let segment_tags = take(inside, &mut at, slots.checked_mul(MAC_LENGTH)?)?;
            let secret = cluster_secret(main_key, number);
            let key = cluster_header_key(&secret);
            if !key.matches(headers, &[next_tag, segment_tags].concat(), &expected) {
                return None;
            }
            let mut plain = headers.to_vec();
            key.apply(self.encrypted, &mut plain);
            let entries = plain
                .chunks_exact(entry_length)
                .zip(segment_tags.chunks_exact(MAC_LENGTH));
            for (index, (entry, tag)) in entries.enumerate() {
                if left == 0 {
                    break;
                }
                let raw_length = u32::from_le_bytes(entry.get(0..4)?.try_into().ok()?);
                let packed_length = u32::from_le_bytes(entry.get(4..SEGMENT_LENGTHS)?.try_into().ok()?);
                // Every segment but the last is full, which lets a reader find one by its offset.
                if u64::from(raw_length) != left.min(u64::from(self.root.segment_size))
                    || packed_length == 0
                    || packed_length > raw_length
                {
                    return None;
                }
                let start = at;
                take(inside, &mut at, packed_length as usize)?;
                self.segments.push(Segment {
                    cluster: number as usize,
                    number: index as u32,
                    start,
                    packed_length: packed_length as usize,
                    raw_length: raw_length as usize,
                    tag: tag.to_vec(),
                    checksum: entry[SEGMENT_LENGTHS..].to_vec(),
                });
                left -= u64::from(raw_length);
            }
            expected = next_tag.to_vec();
            self.cluster_secrets.push(secret);
        }
        self.sound_ending = self.bytes.get(at..end).is_some_and(|padding| {
            padding.is_empty() || constant_time_equal(&padding_tag(main_key, padding), &expected)
        });
        Some(())
    }
}

/// Reads the root header, after checking its HMAC and, on a signed profile, the signature.
pub(super) fn open_root(prologue: &Prologue, main_key: &[u8], signing_public_key: Option<&[u8]>) -> Option<RootHeader> {
    if !root_is_right(prologue, main_key) {
        return None;
    }
    let profile = prologue.profile();
    if profile_is_signed(profile) {
        let secret = signature_secret(main_key);
        let signature = open_signature(profile, &secret, &prologue.signature_slot)?;
        let digest = Hash::Sha256.digest(&prologue.signed_bytes());
        if !verify_curve(signing_public_key?, &digest, &signature) {
            return None;
        }
    }
    let mut header = prologue.root_header.clone();
    root_key(main_key).apply(profile != PROFILE_SIGNED_ONLY, &mut header);
    let root = RootHeader::decode(&header)?;
    algorithm_from_code_byte(root.algorithm_letter)?;
    Some(root)
}

/// Whether the root header, the first cluster's HMAC and the authentication data carry the right HMAC.
pub(super) fn root_is_right(prologue: &Prologue, main_key: &[u8]) -> bool {
    let covered = [prologue.first_cluster_tag.as_slice(), &prologue.authentication_data].concat();
    root_key(main_key).matches(&prologue.root_header, &covered, &prologue.root_tag)
}

/// The next `count` bytes, if the file has them.
fn take<'bytes>(bytes: &'bytes [u8], at: &mut usize, count: usize) -> Option<&'bytes [u8]> {
    let end = at.checked_add(count)?;
    let part = bytes.get(*at..end)?;
    *at = end;
    Some(part)
}
