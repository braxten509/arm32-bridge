//! Small readers for loose JSON: the game sends numbers sometimes as numbers and sometimes as text.
//!
//! Used by every other module. Uses `clock.rs` for dates.
//! Main parts, in order: `number`, `real`, `text`, `time` and `free_key` (the first unused place).

use serde_json::Value;

use super::clock;

pub(super) fn real(value: &Value) -> f64 {
    value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok())
        .unwrap_or(0.0)
}

pub(super) fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or_else(|| real(value) as i64)
}

pub(super) fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("")
}

pub(super) fn time(value: &Value) -> Option<i64> {
    clock::read(value.as_str()?)
}

/// The first of `places` that `taken` does not hold.
pub(super) fn free_key(taken: &Value, places: impl Iterator<Item = String>) -> Option<String> {
    places.into_iter().find(|place| taken[place.as_str()].is_null())
}
