//! Selector-to-type-encoding table for Apple framework selectors sent by 32-bit games.
//!
//! Used by `bridge`, `convert`, `functions`, `encoding` tests, and framework tests across
//! `crate::apple` to look up calling conventions for framework selectors. Uses `super::encoding`
//! and embeds `framework_selectors.tsv` at compile time.
//!
//! Main parts, in order: `Varargs`, `IdArrays`, `FrameworkSelector`, `FrameworkSelectors`
//! (loading, parsing, and class-aware lookup), and unit tests.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::encoding::Signature;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Varargs {
    #[default]
    None,
    Format,
    NilList,
    /// The last argument is a `va_list` of the format before it (`va-list`).
    VaList,
}

/// How counted pointer arguments behave for a framework selector.
///
/// Covers counted messages like `objects:count:` or CGFloat `pattern:count:`:
/// arguments either hold elements read before the call (`in-array`), filled by
/// the call (`out-array`), sized by an integer out-parameter (`counted-out`), or filled with all
/// the receiver holds (`all-out`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdArrays {
    #[default]
    None,
    In,
    Out,
    CountedOut,
    AllOut,
}

#[derive(Clone, Debug)]
pub struct FrameworkSelector {
    pub encoding: &'static str,
    pub signature: Signature,
    pub varargs: Varargs,
    pub real_float: bool,
    /// A scalar `f` result is a C `float` on the host too, not `CGFloat` (`float-result`).
    pub real_float_result: bool,
    pub arrays: IdArrays,
    /// The result points to host bytes, as many as the integer
    /// out-parameter says (`host-bytes`).
    pub host_bytes: bool,
    /// The integer result is an index that may be `NSNotFound` (`not-found`).
    pub not_found: bool,
    /// Optional index in `signature.args` holding the format string when it is not last (`format-at:N`).
    pub format_arg: Option<usize>,
    /// The class takes or gives four numbers at once in one register, which 32-bit games can't be
    /// served yet (`unsupported`): the call is left out instead of using the general row.
    pub unsupported: bool,
}

pub struct FrameworkSelectors {
    map: HashMap<&'static str, FrameworkSelector>,
    /// Rows for receivers of one class and its subclasses (`class:Name`),
    /// tried before the selector's general row.
    by_class: HashMap<&'static str, Vec<(&'static str, FrameworkSelector)>>,
}

impl FrameworkSelectors {
    /// The table in `framework_selectors.tsv`. A bad row is a build mistake,
    /// so it panics naming the row.
    pub fn builtin() -> &'static FrameworkSelectors {
        static TABLE: OnceLock<FrameworkSelectors> = OnceLock::new();
        TABLE.get_or_init(|| FrameworkSelectors::parse(include_str!("framework_selectors.tsv")).unwrap())
    }

    pub fn parse(text: &'static str) -> Result<FrameworkSelectors, String> {
        let mut map = HashMap::new();
        let mut by_class: HashMap<&'static str, Vec<(&'static str, FrameworkSelector)>> = HashMap::new();
        for (number, line) in text.lines().enumerate() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut columns = line.split('\t');
            let (Some(selector), Some(encoding)) = (columns.next(), columns.next()) else {
                return Err(format!("line {}: needs a selector and an encoding", number + 1));
            };
            let notes: Vec<&str> = columns.next().map(|note| note.split(',').collect()).unwrap_or_default();
            let signature =
                Signature::parse_method(encoding).map_err(|error| format!("line {}: {error}", number + 1))?;
            let colons = selector.matches(':').count();
            if signature.args.len() != colons + 2 {
                return Err(format!(
                    "line {}: {selector} takes {colons} arguments, encoding has {}",
                    number + 1,
                    signature.args.len() - 2
                ));
            }
            let varargs = if notes.contains(&"format") {
                Varargs::Format
            } else if notes.contains(&"nil-list") {
                Varargs::NilList
            } else if notes.contains(&"va-list") {
                Varargs::VaList
            } else {
                Varargs::None
            };
            let arrays = if notes.contains(&"in-array") {
                IdArrays::In
            } else if notes.contains(&"out-array") {
                IdArrays::Out
            } else if notes.contains(&"counted-out") {
                IdArrays::CountedOut
            } else if notes.contains(&"all-out") {
                IdArrays::AllOut
            } else {
                IdArrays::None
            };
            let (real_float, host_bytes) = (notes.contains(&"float"), notes.contains(&"host-bytes"));
            let real_float_result = notes.contains(&"float-result");
            let not_found = notes.contains(&"not-found");
            let format_arg = notes
                .iter()
                .find_map(|note| note.strip_prefix("format-at:"))
                .map(|value| {
                    value
                        .parse::<usize>()
                        .map_err(|error| format!("line {}: bad format-at value {value}: {error}", number + 1))
                })
                .transpose()?;
            if let Some(index) = format_arg {
                if index >= signature.args.len() {
                    return Err(format!(
                        "line {}: format-at:{index} is out of range for {selector}",
                        number + 1
                    ));
                }
            }
            let entry = FrameworkSelector {
                encoding,
                signature,
                varargs,
                real_float,
                real_float_result,
                arrays,
                host_bytes,
                not_found,
                format_arg,
                unsupported: notes.contains(&"unsupported"),
            };
            if let Some(class) = notes.iter().find_map(|note| note.strip_prefix("class:")) {
                let rows = by_class.entry(selector).or_default();
                if rows.iter().any(|(existing, _)| *existing == class) {
                    return Err(format!("line {}: {selector} is listed twice for {class}", number + 1));
                }
                rows.push((class, entry));
            } else if map.insert(selector, entry).is_some() {
                return Err(format!("line {}: {selector} is listed twice", number + 1));
            }
        }
        Ok(FrameworkSelectors { map, by_class })
    }

    /// The row for a message to a receiver: its class's own row (`is_kind`
    /// tells whether the receiver is of a named class), else the general one.
    /// That row may be marked `unsupported`.
    pub fn get_for(&self, selector: &str, is_kind: impl Fn(&str) -> bool) -> Option<&FrameworkSelector> {
        self.by_class
            .get(selector)
            .and_then(|rows| rows.iter().find(|(class, _)| is_kind(class)).map(|(_, entry)| entry))
            .or_else(|| self.get(selector))
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn get(&self, selector: &str) -> Option<&FrameworkSelector> {
        self.map.get(selector)
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// A selector whose types differ by class (CALayer's `setTransform:` takes
    /// a `CATransform3D`, UIView's a `CGAffineTransform`) gets the row of the
    /// receiver's class, else the general one; a class listed twice is a mistake.
    #[own_test]
    fn rows_for_one_class_win_for_its_receivers() {
        let table = FrameworkSelectors::parse(
            "setTransform:\tv@:{CGAffineTransform=ffffff}\nsetTransform:\tv@:{CATransform3D=ffffffffffffffff}\tclass:CALayer\n",
        )
        .unwrap();
        let layer = |name: &str| name == "CALayer";
        assert_eq!(
            table.get_for("setTransform:", layer).unwrap().encoding,
            "v@:{CATransform3D=ffffffffffffffff}"
        );
        assert_eq!(
            table.get_for("setTransform:", |_| false).unwrap().encoding,
            "v@:{CGAffineTransform=ffffff}"
        );
        assert!(table.get_for("frame", layer).is_none());
        assert!(FrameworkSelectors::parse("a:\tv@:@\tclass:X\na:\tv@:i\tclass:X\n").is_err());
    }

    /// Checks 32-bit selector table encodings for `UIImageView` animations and `CAShapeLayer` dash phase.
    #[own_test]
    fn image_view_animation_and_dash_phase_selectors_have_32_bit_rows() {
        let table = FrameworkSelectors::builtin();
        let image_view = |class: &str| class == "UIImageView";
        for (selector, encoding) in [
            ("animationImages", "@@:"),
            ("setAnimationImages:", "v@:@"),
            ("highlightedAnimationImages", "@@:"),
            ("setHighlightedAnimationImages:", "v@:@"),
            ("animationDuration", "d@:"),
            ("setAnimationDuration:", "v@:d"),
            ("animationRepeatCount", "i@:"),
            ("setAnimationRepeatCount:", "v@:i"),
            ("startAnimating", "v@:"),
            ("stopAnimating", "v@:"),
            ("isAnimating", "c@:"),
            ("lineDashPhase", "f@:"),
            ("setLineDashPhase:", "v@:f"),
        ] {
            let row = table.get_for(selector, image_view).map(|row| row.encoding);
            assert_eq!(row, Some(encoding), "{selector}");
        }
        let view_class = table.get_for("setAnimationRepeatCount:", |_| false).unwrap();
        assert!(
            view_class.real_float && view_class.encoding == "v@:f",
            "UIView's class method keeps its C float"
        );
    }
}
