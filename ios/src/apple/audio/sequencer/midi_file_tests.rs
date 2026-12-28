//! Checks how `midi_file` reads a track that misstates its length or stops early.
//!
//! Run by the own tests. Uses `super::midi_file::parse_midi_bytes` and `super::music_events`.
//!
//! Main parts, in order: the song, reading it, and the test.

use super::midi_file::parse_midi_bytes;
use super::music_events::EventPayload;

/// One track that says it has no bytes: a note, its release a beat later, and the end mark.
const SONG: &[u8] = &[
    b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xE0, // the song's head
    b'M', b'T', b'r', b'k', 0, 0, 0, 0, // the track's head
    0x00, 0x90, 60, 100, 0x83, 0x60, 0x80, 60, 0, 0x00, 0xFF, 0x2F, 0x00,
];

/// The lengths in beats of the notes that were read, and the error.
fn read(song: &[u8]) -> (Vec<f64>, Option<i32>) {
    let file = parse_midi_bytes(song, 0).ok().unwrap();
    let lengths = file.tracks.iter().flatten().filter_map(|(_, event)| match event {
        EventPayload::MidiNote { duration, .. } => Some(*duration),
        _ => None,
    });
    (lengths.collect(), file.error)
}

#[own_test]
fn track_is_read_up_to_the_end_mark() {
    assert_eq!(read(SONG), (vec![1.0], None));
    // Cut inside the release: the note stays, with no length.
    assert_eq!(read(&SONG[..SONG.len() - 6]), (vec![0.0], Some(-10871)));
}
