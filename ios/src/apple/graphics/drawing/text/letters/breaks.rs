//! Where lines of text may end, by the rules of all writings.
//!
//! Used by `text::layout`. Uses `core_data::unicode`: the host's ICU, which Apple's text goes by too.
//!
//! Main parts, in order: `Break`, `line_breaks`, and plain rules for a host without ICU.

use crate::apple::core_data::unicode;

/// What may happen just before a letter.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Break {
    Never,
    May,
    Must,
}

/// For each place in `units`, the end's included, whether a line may or must end just before it.
pub(crate) fn line_breaks(units: &[u16]) -> Vec<Break> {
    let mut breaks = vec![Break::Never; units.len() + 1];
    for (end, must) in unicode::line_ends(units).unwrap_or_else(|| after_spaces(units)) {
        breaks[end] = if must && end < units.len() {
            Break::Must
        } else {
            Break::May
        };
    }
    breaks
}

/// Lines may end after spaces and must after a line end.
fn after_spaces(units: &[u16]) -> Vec<(usize, bool)> {
    let of = |at: usize| {
        units
            .get(at)
            .and_then(|&unit| char::from_u32(unit.into()))
            .unwrap_or('x')
    };
    let ends = (1..=units.len()).filter_map(|end| {
        let (last, next) = (of(end - 1), of(end));
        let must = matches!(last, '\n' | '\r' | '\u{2028}' | '\u{2029}') && (last, next) != ('\r', '\n');
        let may = matches!(last, ' ' | '\t') && !next.is_whitespace();
        (must || may || end == units.len()).then_some((end, must))
    });
    ends.collect()
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::{line_breaks, Break};

    #[own_test]
    fn lines_end_after_words_signs_and_eastern_letters_but_not_before_their_marks() {
        let ends = |text: &str| {
            let units: Vec<u16> = text.encode_utf16().collect();
            let breaks = line_breaks(&units);
            let kept = |kind: Break| (0..units.len()).filter(|&at| breaks[at] == kind).collect::<Vec<_>>();
            (kept(Break::May), kept(Break::Must))
        };
        assert_eq!(ends("two words"), (vec![4], vec![]));
        assert_eq!(ends("a\r\nb"), (vec![], vec![3]));
        assert_eq!(ends("日本。語"), (vec![1, 3], vec![]));
        assert_eq!(ends("😀 ok"), (vec![3], vec![]));
        assert_eq!(ends("ภาษาไทย"), (vec![4], vec![]));
    }
}
