//! Clean-room ISO BMFF HEIC (`public.heic`) still-image writer backed by `VideoEncoder` (HEVC).
//!
//! Used by `super::destination` when finalizing a `CGImageDestination` with `public.heic` or
//! `public.heif`. On Android this encodes a single HEVC intra frame via Android's `AMediaCodec`
//! (`video/hevc`) and wraps it in a standards-compliant HEIF `ftyp`/`meta`/`mdat` container.
//!
//! Uses `crate::apple::media::video_toolbox::{bitstream, encoder, pictures}`.
//!
//! Main parts, in order: container constants, `encode_heic`, and ISO BMFF HEIF box builders.

use crate::apple::media::video_toolbox::bitstream::build_hvcc;
use crate::apple::media::video_toolbox::encoder::{Settings, VideoEncoder};
use crate::apple::media::video_toolbox::pictures::Picture;

const PRIMARY_ITEM_ID: u16 = 1;
const DEFAULT_HEIC_FRAME_RATE: f32 = 1.0;

/// Encodes straight RGBA pixels into a single-item HEIC container, returning `None` if no HEVC
/// encoder is available on this host (such as PC test builds).
pub(super) fn encode_heic(width: usize, height: usize, rgba: &[u8], quality: f64) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || rgba.len() < width * height * 4 {
        return None;
    }
    let clamped_quality = quality.clamp(0.1, 1.0);
    let bit_rate = ((width * height) as f64 * 4.0 * clamped_quality).clamp(500_000.0, 25_000_000.0) as u32;
    let settings = Settings {
        width,
        height,
        bit_rate,
        frame_rate: DEFAULT_HEIC_FRAME_RATE,
        key_interval: 1,
        hevc: true,
    };
    let mut encoder = VideoEncoder::new(settings).ok()?;
    let picture = Picture {
        width,
        height,
        rgba: rgba[..width * height * 4].to_vec(),
    };
    let mut frames = encoder.encode(&picture, 0, true).ok()?;
    frames.extend(encoder.finish());
    let frame = frames.into_iter().find(|entry| !entry.data.is_empty())?;
    let parameter_sets = encoder.parameter_sets();
    if parameter_sets.is_empty() {
        return None;
    }
    let hvcc = build_hvcc(4, parameter_sets);
    Some(build_heic_container(width as u32, height as u32, &hvcc, &frame.data))
}

fn wrap_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let total = (body.len() + 8) as u32;
    let mut bytes = Vec::with_capacity(body.len() + 8);
    bytes.extend_from_slice(&total.to_be_bytes());
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(body);
    bytes
}

fn wrap_full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(body.len() + 4);
    payload.push(version);
    payload.extend_from_slice(&flags.to_be_bytes()[1..4]);
    payload.extend_from_slice(body);
    wrap_box(kind, &payload)
}

fn build_heic_container(width: u32, height: u32, hvcc: &[u8], image_data: &[u8]) -> Vec<u8> {
    let mut ftyp_body = Vec::new();
    ftyp_body.extend_from_slice(b"heic");
    ftyp_body.extend_from_slice(&0u32.to_be_bytes());
    ftyp_body.extend_from_slice(b"mif1");
    ftyp_body.extend_from_slice(b"heic");
    let ftyp = wrap_box(b"ftyp", &ftyp_body);

    let placeholder_meta = build_meta(width, height, hvcc, 0, image_data.len() as u32);
    let data_offset = (ftyp.len() + placeholder_meta.len() + 8) as u32;
    let meta = build_meta(width, height, hvcc, data_offset, image_data.len() as u32);
    let mdat = wrap_box(b"mdat", image_data);

    let mut file = Vec::with_capacity(ftyp.len() + meta.len() + mdat.len());
    file.extend_from_slice(&ftyp);
    file.extend_from_slice(&meta);
    file.extend_from_slice(&mdat);
    file
}

fn build_meta(width: u32, height: u32, hvcc: &[u8], data_offset: u32, data_length: u32) -> Vec<u8> {
    let mut hdlr_body = Vec::new();
    hdlr_body.extend_from_slice(&0u32.to_be_bytes());
    hdlr_body.extend_from_slice(b"pict");
    hdlr_body.extend_from_slice(&[0u8; 12]);
    hdlr_body.push(0);
    let hdlr = wrap_full_box(b"hdlr", 0, 0, &hdlr_body);

    let pitm = wrap_full_box(b"pitm", 0, 0, &PRIMARY_ITEM_ID.to_be_bytes());

    let mut infe_body = Vec::new();
    infe_body.extend_from_slice(&PRIMARY_ITEM_ID.to_be_bytes());
    infe_body.extend_from_slice(&0u16.to_be_bytes());
    infe_body.extend_from_slice(b"hvc1");
    infe_body.push(0);
    let infe = wrap_full_box(b"infe", 2, 0, &infe_body);
    let mut iinf_body = Vec::with_capacity(2 + infe.len());
    iinf_body.extend_from_slice(&1u16.to_be_bytes());
    iinf_body.extend_from_slice(&infe);
    let iinf = wrap_full_box(b"iinf", 0, 0, &iinf_body);

    let mut ispe_body = Vec::with_capacity(8);
    ispe_body.extend_from_slice(&width.to_be_bytes());
    ispe_body.extend_from_slice(&height.to_be_bytes());
    let ispe = wrap_full_box(b"ispe", 0, 0, &ispe_body);
    let hvcc_box = wrap_box(b"hvcC", hvcc);
    let pixi = wrap_full_box(b"pixi", 0, 0, &[3, 8, 8, 8]);
    let mut ipco_body = Vec::with_capacity(ispe.len() + hvcc_box.len() + pixi.len());
    ipco_body.extend_from_slice(&ispe);
    ipco_body.extend_from_slice(&hvcc_box);
    ipco_body.extend_from_slice(&pixi);
    let ipco = wrap_box(b"ipco", &ipco_body);

    let mut ipma_body = Vec::new();
    ipma_body.extend_from_slice(&1u32.to_be_bytes());
    ipma_body.extend_from_slice(&PRIMARY_ITEM_ID.to_be_bytes());
    ipma_body.push(3);
    ipma_body.push(1);
    ipma_body.push(0x80 | 2);
    ipma_body.push(3);
    let ipma = wrap_full_box(b"ipma", 0, 0, &ipma_body);

    let mut iprp_body = Vec::with_capacity(ipco.len() + ipma.len());
    iprp_body.extend_from_slice(&ipco);
    iprp_body.extend_from_slice(&ipma);
    let iprp = wrap_box(b"iprp", &iprp_body);

    let mut iloc_body = Vec::new();
    iloc_body.push(0x44);
    iloc_body.push(0x00);
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&PRIMARY_ITEM_ID.to_be_bytes());
    iloc_body.extend_from_slice(&0u16.to_be_bytes());
    iloc_body.extend_from_slice(&1u16.to_be_bytes());
    iloc_body.extend_from_slice(&data_offset.to_be_bytes());
    iloc_body.extend_from_slice(&data_length.to_be_bytes());
    let iloc = wrap_full_box(b"iloc", 0, 0, &iloc_body);

    let mut body = Vec::new();
    body.extend_from_slice(&hdlr);
    body.extend_from_slice(&pitm);
    body.extend_from_slice(&iinf);
    body.extend_from_slice(&iprp);
    body.extend_from_slice(&iloc);
    wrap_full_box(b"meta", 0, 0, &body)
}
