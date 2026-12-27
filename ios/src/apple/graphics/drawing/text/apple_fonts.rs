//! The measures of the iPhone's own fonts, so that text drawn with another font still sits where it does there.
//!
//! Used by `super::{fonts, font_traits}`, `crate::apple::graphics::core_text` and `crate::apple::screens::controls`.
//! Uses `super::fonts::simple`.
//!
//! The phone has none of Apple's fonts. Their names, families and measures were read on a Mac with `UIFont`'s public
//! methods; `apple_fonts.tsv` keeps them as shares of the size: name, family, ascender, descender, leading, height
//! of capitals and of an x.
//!
//! Main parts, in order: `Measures`, the table, `measures_of`, `face_named`, `families` and `names_in`.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::fonts::simple;

const TABLE: &str = include_str!("apple_fonts.tsv");
const COLUMNS: usize = 7;
/// The row for the system's own font, whose names begin with a dot.
const SYSTEM: &str = "system";
/// Apple has this family's fonts without listing it among its families.
const UNLISTED_FAMILY: &str = "Courier";
/// `UIFont` tells of this family with more room above its letters than the font itself has.
const ROOMY_FAMILY: &str = "Helvetica";
const EXTRA_ROOM: f64 = 0.15;

/// The measures of a font as shares of its size; the descender counts down from the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Measures {
    pub(crate) ascender: f64,
    pub(crate) descender: f64,
    pub(crate) leading: f64,
    pub(crate) capital: f64,
    pub(crate) small: f64,
    /// The ascender as the font itself has it, for Core Text.
    pub(crate) own_ascender: f64,
}

struct Row {
    name: &'static str,
    family: &'static str,
    measures: Measures,
}

fn rows() -> &'static [Row] {
    static ROWS: OnceLock<Vec<Row>> = OnceLock::new();
    ROWS.get_or_init(|| TABLE.lines().filter_map(row).collect())
}

fn row(line: &'static str) -> Option<Row> {
    let parts: Vec<&str> = line.split('\t').collect();
    if parts.len() != COLUMNS {
        return None;
    }
    let share = |place: usize| parts[place].parse::<f64>().ok();
    let extra = if parts[1] == ROOMY_FAMILY { EXTRA_ROOM } else { 0.0 };
    Some(Row {
        name: parts[0],
        family: parts[1],
        measures: Measures {
            ascender: share(2)?,
            descender: share(3)?,
            leading: share(4)?,
            capital: share(5)?,
            small: share(6)?,
            own_ascender: share(2)? - extra,
        },
    })
}

/// By plain name; a family's name stands for its first plain font.
fn by_name() -> &'static HashMap<String, &'static Row> {
    static FOUND: OnceLock<HashMap<String, &'static Row>> = OnceLock::new();
    FOUND.get_or_init(|| {
        let mut found: HashMap<String, &'static Row> = HashMap::new();
        for row in rows() {
            found.insert(simple(row.name), row);
        }
        for row in rows() {
            let family = simple(row.family);
            let regular = [format!("{family}regular"), format!("{family}mt"), simple(row.name)];
            let first = regular.iter().find_map(|name| found.get(name)).copied();
            if let Some(first) = first {
                found.entry(family).or_insert(first);
            }
        }
        found
    })
}

/// What Apple's font of this name measures; `None` for names Apple has no font of.
pub(super) fn measures_of(name: &str) -> Option<Measures> {
    let plain = if name.starts_with('.') || name.is_empty() {
        SYSTEM.to_string()
    } else {
        simple(name)
    };
    by_name().get(&plain).map(|row| row.measures)
}

/// Apple's font that this name stands for, by its own name or as the plain font of a family; not the system's.
pub(super) fn face_named(name: &str) -> Option<&'static str> {
    if name.starts_with('.') {
        return None;
    }
    by_name().get(&simple(name)).map(|row| row.name)
}

/// The names of the iPhone's font families.
pub(crate) fn families() -> Vec<&'static str> {
    let mut found: Vec<&'static str> = rows()
        .iter()
        .map(|row| row.family)
        .filter(|family| !family.starts_with('.') && *family != UNLISTED_FAMILY)
        .collect();
    found.dedup();
    found
}

/// The names of a family's fonts.
pub(crate) fn names_in(family: &str) -> Vec<&'static str> {
    let wanted = simple(family);
    let own = rows().iter().filter(|row| simple(row.family) == wanted);
    own.map(|row| row.name).collect()
}

/// The family a font of this name belongs to.
pub(crate) fn family_of(name: &str) -> Option<&'static str> {
    let wanted = simple(name);
    let found = rows().iter().find(|row| simple(row.name) == wanted);
    found.map(|row| row.family)
}
