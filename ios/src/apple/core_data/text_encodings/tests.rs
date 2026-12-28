//! Checks for the text encodings.
//!
//! Used by `cargo test`.
//! Uses the parent module.
//! Main parts, in order: `text_survives_every_alphabet_that_holds_it`.

use super::*;

#[own_test]
fn text_survives_every_alphabet_that_holds_it() {
    let samples = [
        "plain words 123",
        "日本語 カタカナ",
        "中文",
        "한국어",
        "Привет",
        "Ελλάδα",
        "é€",
    ];
    for encoding in all() {
        for sample in samples {
            let units: Vec<u16> = sample.encode_utf16().collect();
            if let Some(bytes) = write(&units, encoding, false) {
                assert_eq!(read(&bytes, encoding), Some(units), "{encoding:#x} {sample}");
            }
        }
    }
}
