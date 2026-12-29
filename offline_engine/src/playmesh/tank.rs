//! What time does in a tank: fish get hungry and grow, algae spreads, helpers run out.
//!
//! Used by `actions` and `player` before they read or change a tank. Uses `catalog`, `clock` and `values`.
//! The fish rules are the ones the game itself uses, so both sides always agree.
//!
//! Main parts, in order: `advance` (a whole tank), `advance_fish`, helpers, algae, and the tank's sums (`luck`).

use serde_json::{json, Map, Value};

use super::catalog::Catalog;
use super::clock;
use super::values::{number, real, text, time};

/// Growth the game writes for a grown fish.
pub(super) const ADULT: i64 = -1;
const FULL_ALGAE: f64 = 100.0;

/// Brings everything in `tank` up to `now`.
pub(super) fn advance(tank: &mut Value, catalog: &Catalog, now: i64) {
    let feeder_until = helper_end(tank, "feeder");
    if let Some(fishes) = tank["fishes"].as_object_mut() {
        for fish in fishes.values_mut() {
            advance_fish(fish, catalog, feeder_until, now);
        }
    }
    let since = number(&tank["algae_at"]);
    let from = helper_end(tank, "cleaner").map_or(since, |until| since.max(until.min(now)));
    let kept = if from > since { 0.0 } else { real(&tank["algae"]) };
    let grown = (now - from).max(0) as f64 / clock::DAY as f64 * real(catalog.rule("algae_per_day"));
    tank["algae"] = json!((kept + grown).min(FULL_ALGAE));
    // Also when the clock was set back: a clock that once ran ahead must not hold the tank still until then.
    tank["algae_at"] = json!(now);
    if let Some(helpers) = tank["helpers"].as_object_mut() {
        helpers.retain(|_, helper| end_of(helper).is_some_and(|end| end > now));
    }
}

/// Lets one fish live from its last change until `now`.
fn advance_fish(fish: &mut Value, catalog: &Catalog, feeder_until: Option<i64>, now: i64) {
    if text(&fish["state"]) == "dead" {
        return;
    }
    let adult = catalog.adult_seconds(text(&fish["item_type"]));
    let hungry_after = adult / real(catalog.constant("adult_to_hunger_factor")).max(1.0);
    let mut since = time(&fish["state_created_at"]).unwrap_or(now);
    if let Some(until) = feeder_until {
        let fed = until.min(now);
        if fed >= since {
            let gone = if text(&fish["state"]) == "hungry" {
                0
            } else {
                fed - since
            };
            grow(fish, gone as f64, adult);
            fish["state"] = json!("full");
            since = fed;
        }
    }
    let gone = (now - since).max(0) as f64;
    let half = hungry_after * 0.5;
    let (state, lived) = match text(&fish["state"]) {
        "full" if gone >= hungry_after => ("hungry", hungry_after),
        "full" if gone >= half => ("feedable", half),
        "feedable" if gone >= half => ("hungry", half),
        _ => {
            fish["state_created_at"] = json!(clock::write(since));
            return;
        }
    };
    grow(fish, lived, adult);
    fish["state"] = json!(state);
    fish["state_created_at"] = json!(clock::write(since + lived as i64));
}

/// A meal: what the fish grew since its last change is kept, and it is full from `at`.
pub(super) fn feed(fish: &mut Value, catalog: &Catalog, at: i64) {
    if matches!(text(&fish["state"]), "full" | "feedable") {
        let gone = at - time(&fish["state_created_at"]).unwrap_or(at);
        grow(
            fish,
            gone.max(0) as f64,
            catalog.adult_seconds(text(&fish["item_type"])),
        );
    }
    fish["state"] = json!("full");
    fish["state_created_at"] = json!(clock::write(at));
}

fn grow(fish: &mut Value, seconds: f64, adult: f64) {
    let growth = real(&fish["growth"]);
    if growth >= 0.0 {
        let grown = growth + seconds;
        fish["growth"] = if grown >= adult {
            json!(ADULT)
        } else {
            json!(grown as i64)
        };
    }
}

fn helper_end(tank: &Value, kind: &str) -> Option<i64> {
    end_of(&tank["helpers"][kind])
}

fn end_of(helper: &Value) -> Option<i64> {
    Some(time(&helper["state_created_at"])? + number(&helper["duration_hours"]) * clock::HOUR)
}

/// Adds the luck of every fish (with its training) and of every item in the tank.
pub(super) fn luck(tank: &Value, catalog: &Catalog) -> i64 {
    let all = |key: &str| {
        tank[key]
            .as_object()
            .into_iter()
            .flat_map(Map::values)
            .collect::<Vec<_>>()
    };
    let of = |item: &Value| number(&catalog.item(text(item))["luck"]);
    all("fishes")
        .iter()
        .map(|fish| of(&fish["item_type"]) + number(&fish["skill"]))
        .sum::<i64>()
        + all("decor").iter().map(|item| of(&item["item_type"])).sum::<i64>()
        + all("ambiance").iter().map(|item| of(item)).sum::<i64>()
}
