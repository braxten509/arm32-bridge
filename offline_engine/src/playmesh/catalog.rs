//! The shop, the rules and the texts of a tank game. They come with the player's own data; none stand in the code.
//!
//! Used by `tank`, `actions` and `player`. Uses `clock` and `values`.
//! Main parts, in order: `Catalog` with its lookups (`item`, `rule`, `constant`), growing time, prices, and levels.

use serde_json::Value;

use super::clock::{DAY, HOUR};
use super::values::{number, real, text, time};

pub(super) struct Catalog(pub(super) Value);

impl Catalog {
    /// Reads the file, and refuses one without the parts every answer needs.
    pub(super) fn read(bytes: &[u8]) -> Result<Self, String> {
        let catalog: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        for part in ["game", "rules", "start", "levels", "quests"] {
            if catalog[part].is_null() {
                return Err(format!("the catalog has no {part}"));
            }
        }
        Ok(Self(catalog))
    }

    /// One thing the shop knows; `Null` for an unknown name.
    pub(super) fn item(&self, name: &str) -> &Value {
        &self.0["game"]["shop"][name]
    }

    /// A rule only the server knows.
    pub(super) fn rule(&self, name: &str) -> &Value {
        &self.0["rules"][name]
    }

    /// A setting the game itself reads too.
    pub(super) fn constant(&self, name: &str) -> &Value {
        &self.0["game"]["game_constants"][name]
    }

    /// Experience for an action, as in the game's own table.
    pub(super) fn action(&self, name: &str) -> &Value {
        &self.0["game"]["actions"][name]
    }

    /// How long a fish needs to grow up, in seconds.
    pub(super) fn adult_seconds(&self, name: &str) -> f64 {
        let item = self.item(name);
        let unit = match text(&item["adult_label"]) {
            label if label.starts_with("minute") => 60,
            label if label.starts_with("day") => DAY,
            _ => HOUR,
        };
        real(&item["adult_num"]) * unit as f64
    }

    /// What an item costs right now.
    pub(super) fn cost(&self, name: &str, now: i64) -> i64 {
        let item = self.item(name);
        let sale = time(&item["sale_end"]).is_some_and(|end| end > now);
        number(&item[if sale { "sale_cost" } else { "cost" }])
    }

    /// `(level, experience it began at, experience the next one needs)`.
    pub(super) fn level(&self, experience: i64) -> (i64, i64, i64) {
        let steps: Vec<i64> = self.0["levels"].as_array().into_iter().flatten().map(number).collect();
        let level = steps.iter().take_while(|&&step| step <= experience).count().max(1);
        let begin = steps.get(level - 1).copied().unwrap_or(0);
        (level as i64, begin, steps.get(level).copied().unwrap_or(i64::MAX / 2))
    }
}
