//! The type encodings of described methods: how a game passes their values and gets them back.
//!
//! Used by the 32-bit bridge, by `core_data::invocation`, and through it by reading values by name.
//! Uses the tables of `super`.
//!
//! Main parts, in order: `encoding` for 32-bit games, and `wide_encoding` for 64-bit ones.

use super::{nearest, Answer, Kind, ANSWERS, PROPERTIES};
use crate::apple_objects::runtime::{lock, Class, Sel};

/// How a 32-bit game passes and gets the values of a described method (its type encoding), and whether a
/// number in it is a C `float`; None for methods no table here has.
pub fn encoding(class: Class, selector: Sel) -> Option<(String, bool)> {
    let known = PROPERTIES.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((_, kind)) = known.as_ref().and_then(|known| nearest(known, class, selector)) {
        let letter = match kind {
            Kind::Strong | Kind::Copied | Kind::Weak | Kind::Text(_) => "@",
            Kind::Flag(_) => "c",
            Kind::Whole(_) => "i",
            Kind::Real(_) | Kind::Single(_) => "f",
            Kind::Pair(_) => "{CGPoint=ff}",
        };
        let sets = lock().sel_name(selector).ends_with(':');
        let text = if sets {
            format!("v@:{letter}")
        } else {
            format!("{letter}@:")
        };
        return Some((text, matches!(kind, Kind::Single(_))));
    }
    drop(known);
    let known = ANSWERS.read().unwrap_or_else(|poisoned| poisoned.into_inner());
    let answer = known.as_ref().and_then(|known| nearest(known, class, selector))?;
    if lock().sel_name(selector).contains(':') {
        return None;
    }
    let letter = match answer {
        Answer::Nothing | Answer::Whole(_) => "i",
        Answer::Real(_) | Answer::Single(_) => "f",
        Answer::NoPlace => "{CGRect={CGPoint=ff}{CGSize=ff}}",
        Answer::Set(..) | Answer::Close(..) | Answer::Leave(..) => "v",
        _ => "@",
    };
    Some((format!("{letter}@:"), matches!(answer, Answer::Single(_))))
}

/// The same for a 64-bit game, whose numbers are as wide as ours.
pub fn wide_encoding(class: Class, selector: Sel) -> Option<String> {
    let (narrow, is_float) = encoding(class, selector)?;
    let wide = narrow.replace('i', "q").replace('c', "B");
    Some(if is_float { wide } else { wide.replace('f', "d") })
}
