//! Unit tests for MP4/MOV track parsing and malformed box resilience.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `super::tracks` and
//! `crate::apple::audio::audio_file` to verify parsed track geometry, frame rates, and bounds checks.
//!
//! Main parts, in order: MP4 box builder helper and the track-listing unit test.

use super::tracks::{boxes, mp4_tracks};
use super::VIDEO;
use crate::apple::audio::audio_file;

/// Verifies MP4 tracks report dimensions, duration, codec, frame rate, and resist malformed sizes.
#[own_test]
fn mp4_tracks_are_listed_with_size_length_and_rate() {
    // A 640x360 picture track, 2 s at 30 frames a second (timescale 600).
    let mut tkhd = vec![0u8; 84];
    tkhd[12..16].copy_from_slice(&7u32.to_be_bytes());
    tkhd[76..80].copy_from_slice(&(640u32 << 16).to_be_bytes());
    tkhd[80..84].copy_from_slice(&(360u32 << 16).to_be_bytes());
    let mut mdhd = vec![0u8; 24];
    mdhd[12..16].copy_from_slice(&600u32.to_be_bytes());
    mdhd[16..20].copy_from_slice(&1200u32.to_be_bytes());
    let mut hdlr = vec![0u8; 24];
    hdlr[8..12].copy_from_slice(b"vide");
    let mut stsd = vec![0u8; 16];
    stsd[12..16].copy_from_slice(b"avc1");
    let mut stts = vec![0u8; 16];
    stts[4..8].copy_from_slice(&1u32.to_be_bytes());
    stts[8..12].copy_from_slice(&60u32.to_be_bytes());
    let stbl = [sized_box(b"stsd", &stsd), sized_box(b"stts", &stts)].concat();
    let minf = sized_box(b"stbl", &stbl);
    let mdia = [
        sized_box(b"mdhd", &mdhd),
        sized_box(b"hdlr", &hdlr),
        sized_box(b"minf", &minf),
    ]
    .concat();
    let trak = [sized_box(b"tkhd", &tkhd), sized_box(b"mdia", &mdia)].concat();
    let moov = sized_box(b"trak", &trak);
    let tracks = mp4_tracks(&moov);
    assert_eq!(tracks.len(), 1);
    let track = &tracks[0];
    assert_eq!(
        (
            track.id,
            track.media,
            track.width,
            track.height,
            track.timescale,
            track.duration,
            track.samples
        ),
        (7, VIDEO, 640.0, 360.0, 600, 1200, 60)
    );
    assert_eq!(track.codec, u32::from_be_bytes(*b"avc1"));
    assert!((track.samples as f64 / track.seconds() - 30.0).abs() < 1e-9);

    // Broken files: a sample-time table claiming 4 billion entries reads only what it holds;
    // a 64-bit box size past the end ends the list.
    let lying = moov.windows(4).position(|window| window == b"stts").unwrap() + 8;
    let mut broken = moov.clone();
    broken[lying..lying + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(mp4_tracks(&broken)[0].samples, 60);
    let mut huge = 1u32.to_be_bytes().to_vec();
    huge.extend_from_slice(b"trak");
    huge.extend_from_slice(&u64::MAX.to_be_bytes());
    assert!(boxes(&huge).is_empty());
    // A movie whose sound can't be found is an error, not a crash.
    let mut movie = sized_box(b"ftyp", b"M4V \0\0\0\0M4V mp42");
    movie.extend_from_slice(&sized_box(b"moov", &broken));
    assert!(audio_file::parse(&movie).is_err());
}

fn sized_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut box_bytes = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
    box_bytes.extend_from_slice(kind);
    box_bytes.extend_from_slice(payload);
    box_bytes
}
