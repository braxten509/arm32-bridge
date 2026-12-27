//! Writing an `AEA1` archive: packing, encrypting and guarding the plain bytes.
//!
//! Used by `super::encryption_streams` and `super::encryption` (signing afterwards). Uses
//! `super::{compression_payloads, encryption_crypto, encryption_layout}`.
//!
//! Main parts, in order: `SealRequest`, `Sealed`, `seal`, `sign_prologue`, and one cluster.

use super::compression_payloads::{algorithm_code_byte, compress_segment};
use super::encryption_crypto::{random_bytes, sign_curve, MAC_LENGTH};
use super::encryption_layout::{
    checksum_length, cluster_header_key, cluster_secret, padded_length, padding_tag, profile_is_signed, root_key,
    seal_signature, segment_checksum, segment_key, signature_secret, signature_slot_length, DataKey, Prologue,
    RootHeader, PROFILE_SIGNED_ONLY, ROOT_HEADER_LENGTH, SEGMENT_LENGTHS,
};
use crate::apple::core_data::crypto::Hash;
use zeroize::Zeroizing;

/// Everything besides the plain bytes that goes into one archive.
pub(super) struct SealRequest {
    pub(super) profile_word: u32,
    pub(super) authentication_data: Vec<u8>,
    pub(super) key_section: Vec<u8>,
    pub(super) salt: Vec<u8>,
    pub(super) main_key: Zeroizing<Vec<u8>>,
    /// Without it a signed profile is written still to be signed.
    pub(super) signing_private_key: Option<Zeroizing<Vec<u8>>>,
    pub(super) algorithm: u32,
    pub(super) checksum_mode: u8,
    pub(super) segment_size: u32,
    pub(super) segments_per_cluster: u32,
    pub(super) padding_size: u64,
}

/// A written archive: its prologue, what follows it, and its root header.
pub(super) struct Sealed {
    pub(super) prologue: Prologue,
    pub(super) body: Vec<u8>,
    pub(super) root: RootHeader,
}

/// One cluster before its place in the chain of HMACs is known.
struct Cluster {
    header_key: DataKey,
    headers: Vec<u8>,
    segment_tags: Vec<u8>,
    segments: Vec<u8>,
}

/// Makes the archive of `plaintext`.
pub(super) fn seal(plaintext: &[u8], request: &SealRequest) -> Option<Sealed> {
    let profile = request.profile_word & 0x00FF_FFFF;
    let segment_size = request.segment_size as usize;
    let cluster_bytes = segment_size.saturating_mul(request.segments_per_cluster as usize);
    if segment_size == 0 || cluster_bytes == 0 {
        return None;
    }
    let mut clusters = Vec::new();
    for (number, plain) in plaintext.chunks(cluster_bytes).enumerate() {
        clusters.push(seal_cluster(plain, u32::try_from(number).ok()?, request)?);
    }

    let mut prologue = Prologue {
        profile_word: request.profile_word,
        authentication_data: request.authentication_data.clone(),
        signature_slot: vec![0; signature_slot_length(profile)],
        key_section: request.key_section.clone(),
        salt: request.salt.clone(),
        root_tag: vec![0; MAC_LENGTH],
        root_header: vec![0; ROOT_HEADER_LENGTH],
        first_cluster_tag: vec![0; MAC_LENGTH],
    };
    let cluster_lengths = clusters
        .iter()
        .map(|cluster| cluster.headers.len() + MAC_LENGTH + cluster.segment_tags.len() + cluster.segments.len());
    let unpadded = prologue.encode().len() + cluster_lengths.sum::<usize>();
    let container_size = padded_length(unpadded as u64, request.padding_size)?;
    let padding = random_bytes(usize::try_from(container_size - unpadded as u64).ok()?)?;

    // Each cluster's HMAC covers the next one's, so the chain is made from the end.
    let mut next_tag = if padding.is_empty() {
        random_bytes(MAC_LENGTH)?
    } else {
        padding_tag(&request.main_key, &padding)
    };
    let mut pieces = Vec::with_capacity(clusters.len());
    for cluster in clusters.into_iter().rev() {
        let covered = [next_tag.as_slice(), &cluster.segment_tags].concat();
        let tag = cluster.header_key.tag(&cluster.headers, &covered);
        pieces.push([cluster.headers, next_tag, cluster.segment_tags, cluster.segments].concat());
        next_tag = tag;
    }
    pieces.reverse();
    pieces.push(padding);

    let root = RootHeader {
        raw_size: plaintext.len() as u64,
        container_size,
        segment_size: request.segment_size,
        segments_per_cluster: request.segments_per_cluster,
        algorithm_letter: algorithm_code_byte(request.algorithm)?,
        checksum_mode: request.checksum_mode,
    };
    let key = root_key(&request.main_key);
    let mut header = root.encode();
    key.apply(profile != PROFILE_SIGNED_ONLY, &mut header);
    prologue.first_cluster_tag = next_tag;
    let covered = [prologue.first_cluster_tag.as_slice(), &prologue.authentication_data].concat();
    prologue.root_tag = key.tag(&header, &covered);
    prologue.root_header = header;
    if profile_is_signed(profile) {
        let secret = signature_secret(&request.main_key);
        let private_key = request.signing_private_key.as_ref().map(|key| key.as_slice());
        sign_prologue(&mut prologue, private_key, &secret)?;
    }
    Some(Sealed {
        prologue,
        body: pieces.concat(),
        root,
    })
}

/// Fills the signature slot; without a key to sign with it is left all zeros.
pub(super) fn sign_prologue(prologue: &mut Prologue, private_key: Option<&[u8]>, secret: &[u8]) -> Option<()> {
    if let Some(private_key) = private_key {
        let signature = sign_curve(private_key, &Hash::Sha256.digest(&prologue.signed_bytes()))?;
        prologue.signature_slot = seal_signature(prologue.profile(), secret, &signature)?;
    }
    Some(())
}

/// Packs and encrypts the segments of one cluster. Unused slots keep a zero header and a random HMAC.
fn seal_cluster(plain: &[u8], number: u32, request: &SealRequest) -> Option<Cluster> {
    let encrypted = request.profile_word & 0x00FF_FFFF != PROFILE_SIGNED_ONLY;
    let slots = request.segments_per_cluster as usize;
    let entry_length = SEGMENT_LENGTHS + checksum_length(request.checksum_mode)?;
    let secret = cluster_secret(&request.main_key, number);
    let mut headers = vec![0; slots.checked_mul(entry_length)?];
    let mut segment_tags = random_bytes(slots.checked_mul(MAC_LENGTH)?)?;
    let mut segments = Vec::new();
    let places = headers
        .chunks_exact_mut(entry_length)
        .zip(segment_tags.chunks_exact_mut(MAC_LENGTH));
    for (index, (raw, (entry, tag))) in plain.chunks(request.segment_size as usize).zip(places).enumerate() {
        let mut packed = compress_segment(request.algorithm, raw)?;
        if packed.len() >= raw.len() {
            packed = raw.to_vec();
        }
        entry[0..4].copy_from_slice(&(raw.len() as u32).to_le_bytes());
        entry[4..SEGMENT_LENGTHS].copy_from_slice(&(packed.len() as u32).to_le_bytes());
        entry[SEGMENT_LENGTHS..].copy_from_slice(&segment_checksum(request.checksum_mode, raw)?);
        let key = segment_key(&secret, index as u32);
        key.apply(encrypted, &mut packed);
        tag.copy_from_slice(&key.tag(&packed, &[]));
        segments.extend_from_slice(&packed);
    }
    let header_key = cluster_header_key(&secret);
    header_key.apply(encrypted, &mut headers);
    Some(Cluster {
        header_key,
        headers,
        segment_tags,
        segments,
    })
}
