//! Walks the chunks of a RIFF file, the container of `.sf2` and `.dls` sound banks.
//!
//! Every read is checked, so a cut or wrong file ends the walk. Used by `super::{soundfont, dls}`.
//!
//! Main parts, in order: `chunks`, then little-endian numbers.

/// The chunks that follow one another in `data`, each with its four-letter name and body.
pub(super) fn chunks(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let name: [u8; 4] = data.get(at..at + 4)?.try_into().ok()?;
        let length = word(data, at + 4)? as usize;
        let body = data.get(at + 8..(at + 8).checked_add(length)?)?;
        // A chunk of odd length is padded.
        at += 8 + length + (length & 1);
        Some((name, body))
    })
}

pub(super) fn short(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

pub(super) fn word(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at.checked_add(4)?)?.try_into().ok()?))
}
