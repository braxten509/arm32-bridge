//! One player's game: the answer to each call of a PlayMesh tank game, with the progress kept in one file.
//!
//! Used by `super::Server`: one call in, one JSON answer out. Uses `actions`, `tank`, `catalog`, `clock`, `values`
//! and `crate::config::write_atomic`. A key the game does not find makes it stop.
//!
//! Main parts, in order: `Player` with `answer`, the calls (`submit`, `train`, `buy_tank`, `collect_reward`),
//! `character` (the player and one tank), quests, and loading and saving.

use std::path::PathBuf;

use serde_json::{json, Map, Value};

use super::actions;
use super::catalog::Catalog;
use super::clock;
use super::tank;
use super::values::{number, text};
use crate::config::write_atomic;

/// An answer the game takes as "done", without a message on the screen.
const DONE: &str = "";
const PLAYER_ID: i64 = 1;
/// The calls about the player; any other gets an empty answer and changes nothing.
const CALLS: &[&str] = &[
    "init",
    "refresh",
    "view_tank",
    "submit_actions",
    "train",
    "buy_tank",
    "list_quests",
    "collect_reward",
    "profile_edit",
    "get_friends",
];

pub(super) struct Player {
    catalog: Catalog,
    save: Value,
    file: PathBuf,
}

impl Player {
    /// Goes on with the saved game in `file`, or starts a new one. A save that cannot be read is kept beside it.
    pub(super) fn open(catalog: Catalog, file: PathBuf) -> Result<Self, String> {
        let save = match std::fs::read(&file) {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(save) if is_whole(&save) => save,
                _ => {
                    let aside = file.with_extension(format!("broken-{}.json", clock::now()));
                    std::fs::rename(&file, &aside).map_err(|error| format!("{}: {error}", file.display()))?;
                    crate::log_line(&format!(
                        "[offline] playmesh: unreadable save kept as {}",
                        aside.display()
                    ));
                    new_player(&catalog)
                }
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => new_player(&catalog),
            Err(error) => return Err(format!("{}: {error}", file.display())),
        };
        Ok(Self { catalog, save, file })
    }

    /// Answers one call; `call` is the last part of the address, such as `init`.
    pub(super) fn answer(&mut self, call: &str, asked: &Value) -> Value {
        if !CALLS.contains(&call) {
            return json!({ "current_server_time": clock::write(clock::now()) });
        }
        let before = self.save.clone();
        let index = (number(&asked["tank_index"]).max(0) as usize).min(self.tanks() - 1);
        self.advance();
        let answer = match call {
            "init" => Ok(self.init(index)),
            "refresh" | "view_tank" => Ok(json!({ "character": self.character(index) })),
            // These change a tank, so it has to be the very one the game means.
            "submit_actions" => {
                actions::tank_number(&self.save, &asked["tank_index"]).and_then(|index| self.submit(index, asked))
            }
            "train" => {
                actions::tank_number(&self.save, &asked["tank_index"]).and_then(|index| self.train(index, asked))
            }
            "buy_tank" => self.buy_tank(asked),
            "list_quests" => Ok(json!({ "q": self.quests() })),
            "collect_reward" => self.collect_reward(asked),
            "profile_edit" => Ok(self.rename_player(asked)),
            // `get_friends`, the old online friends: nobody is there.
            _ => Ok(json!({ "grow_friends": [] })),
        };
        let answer = answer.and_then(|answer| self.store().map(|()| answer));
        let mut answer = answer.unwrap_or_else(|error| {
            self.save = before;
            json!({ "error": error })
        });
        answer["current_server_time"] = json!(clock::write(clock::now()));
        answer
    }

    fn tanks(&self) -> usize {
        self.save["tanks"].as_array().map_or(1, Vec::len)
    }

    fn advance(&mut self) {
        let now = clock::now();
        for tank in self.save["tanks"].as_array_mut().into_iter().flatten() {
            tank::advance(tank, &self.catalog, now);
        }
    }

    fn init(&self, index: usize) -> Value {
        let now = clock::now();
        json!({
            "last_midnight": clock::write(now - now.rem_euclid(clock::DAY)),
            "config": self.catalog.0["config"],
            "translations": self.catalog.0["translations"],
            "translation_version": 1,
            "game": self.catalog.0["game"],
            "character": self.character(index),
            "grow_friends": [],
        })
    }

    /// The player's actions since the last call. All of them count, or none.
    fn submit(&mut self, index: usize, asked: &Value) -> Result<Value, String> {
        let level = self.level().0;
        let mut results = json!({});
        let mut bred = false;
        for action in asked["actions"].as_array().into_iter().flatten() {
            actions::perform(&mut self.save, index, action, &self.catalog, &mut results)?;
            bred |= text(&action["action"]) == "mate";
        }
        let reached = self.level().0;
        let gift = (reached - level) * number(self.catalog.rule("pearls_per_level"));
        actions::earn(&mut self.save, "gold", gift);
        let mut player = self.level_keys();
        // The game already took off prices and added earnings; only what it cannot know is sent.
        if bred || results != json!({}) {
            player["coins"] = self.save["coins"].clone();
        }
        if gift > 0 {
            player["gold"] = self.save["gold"].clone();
        }
        Ok(json!({ "success": DONE, "character": player, "server_results": results, "q": self.quests() }))
    }

    /// The star game: it starts, may be made longer for a pearl, and ends won or not.
    fn train(&mut self, index: usize, asked: &Value) -> Result<Value, String> {
        let coord = text(&asked["coord"]).to_string();
        match text(&asked["train_type"]) {
            "start" => {
                let fish = actions::fish(&mut self.save, index, &coord)?;
                fish["last_train_time"] = asked["current_time"].clone();
                actions::step(&mut self.save, "tutorial_train", &self.catalog);
                Ok(json!({ "success": DONE }))
            }
            "extra" => {
                let price = number(self.catalog.constant("train_extra_cost"));
                actions::spend(&mut self.save, "gold", price)?;
                Ok(json!({ "success": DONE, "character": { "gold": self.save["gold"] } }))
            }
            _ => {
                if number(&asked["win"]) > 0 {
                    let fish = actions::fish(&mut self.save, index, &coord)?;
                    fish["skill"] = json!(number(&fish["skill"]) + 1);
                    actions::count(&mut self.save, "trained", 1);
                    let gained = number(&self.catalog.action("train")["experience_gain"]);
                    actions::earn(&mut self.save, "experience", gained);
                }
                // No "success" here: with it the game would skip the tank it is about to show again.
                Ok(json!({ "character": self.character(index) }))
            }
        }
    }

    fn buy_tank(&mut self, asked: &Value) -> Result<Value, String> {
        let index = self.tanks();
        let currency = text(&asked["currency"]);
        let name = format!("{currency}_tank_{index}");
        let item = self.catalog.item(&name).clone();
        if item.is_null() || number(&asked["tank_index"]) != index as i64 {
            return Err("This tank cannot be bought.".into());
        }
        if number(&item["level"]) > self.level().0 {
            return Err("Your level is too low for this.".into());
        }
        actions::spend(&mut self.save, currency, self.catalog.cost(&name, clock::now()))?;
        let tank = empty_tank(&asked["tank_name"], &item["size"]);
        self.save["tanks"]
            .as_array_mut()
            .ok_or("The saved game has no tanks.")?
            .push(tank);
        Ok(json!({ "character": self.character(index) }))
    }

    fn rename_player(&mut self, asked: &Value) -> Value {
        if text(&asked["alias"]).is_empty() {
            return json!({});
        }
        self.save["alias"] = asked["alias"].clone();
        self.save["edited_login"] = json!(1);
        actions::step(&mut self.save, "tutorial_edit_alias", &self.catalog);
        json!({ "success": DONE, "user": { "alias": self.save["alias"], "edited_login": 1 } })
    }

    fn level(&self) -> (i64, i64, i64) {
        self.catalog.level(number(&self.save["experience"]))
    }

    fn level_keys(&self) -> Value {
        let (level, begin, next) = self.level();
        json!({ "level": level, "prev_level_exp": begin, "next_level_exp": next })
    }

    /// Everything about the player, with tank `index` as the one on the screen.
    fn character(&self, index: usize) -> Value {
        let mut player = self.level_keys();
        let kept = [
            "coins",
            "gold",
            "playmesh_points",
            "experience",
            "inventory",
            "inventory_size",
            "tutorial_steps",
        ];
        for key in kept {
            player[key] = self.save[key].clone();
        }
        player["user_id"] = json!(PLAYER_ID);
        player["login"] = self.save["alias"].clone();
        // The game treats any value here, even 0, as a changed name or an accepted friend only when it is above 0.
        player["edited_login"] = self.save["edited_login"].clone();
        player["playmesh_friend"] = self.save["playmesh_friend"].clone();
        player["gifts"] = json!({});
        player["votes"] = json!(0);
        player["q"] = self.quests();
        let tanks = self.save["tanks"].as_array().into_iter().flatten();
        player["tanks"] = tanks.map(|tank| self.tank_line(tank)).collect();
        let tank = &self.save["tanks"][index];
        player["luck"] = json!(tank::luck(tank, &self.catalog));
        player["capacity"] = tank["capacity"].clone();
        player["tank"] = json!({
            "tank_index": index,
            "tank_name": tank["tank_name"],
            "algae": number(&tank["algae"]),
            "fishes": tank["fishes"],
            "decor": self.decor(tank),
            "ambiance": tank["ambiance"],
            "helpers": tank["helpers"],
        });
        player
    }

    fn tank_line(&self, tank: &Value) -> Value {
        json!({
            "tank_name": tank["tank_name"],
            "tank_capacity": tank["capacity"],
            "tank_population": tank["fishes"].as_object().map_or(0, Map::len),
            "luck": tank::luck(tank, &self.catalog),
            "votes": 0,
        })
    }

    fn decor(&self, tank: &Value) -> Value {
        let mut all = Map::new();
        for (coord, item) in tank["decor"].as_object().into_iter().flatten() {
            let mut item = item.clone();
            item["coord"] = json!(coord);
            item["class_name"] = self.catalog.item(text(&item["item_type"]))["class_name"].clone();
            all.insert(coord.clone(), item);
        }
        Value::Object(all)
    }

    /// The open quests as the game lists them: `n` name, `d` text, `r` reward, `c` its coin, `s` which key tells the state.
    fn quests(&self) -> Value {
        let mut open = Vec::new();
        for quest in self.catalog.0["quests"].as_array().into_iter().flatten() {
            let Some(step) = self.quest_step(quest) else { continue };
            let (need, has) = (number(&step["need"]), self.progress(quest));
            open.push(json!({
                "i": quest["id"],
                "n": quest["name"],
                "d": text(&quest["text"]).replace("%d", &need.to_string()),
                "r": step["reward"],
                "c": step["currency"],
                "s": if has >= need { "c" } else { "p" },
                "p": format!("{} / {need}", has.min(need)),
            }));
        }
        json!(open)
    }

    /// The step a quest is at: each is harder than the last. None once all are done.
    fn quest_step<'a>(&self, quest: &'a Value) -> Option<&'a Value> {
        quest["steps"].get(number(&self.save["quests"][text(&quest["id"])]) as usize)
    }

    fn progress(&self, quest: &Value) -> i64 {
        match text(&quest["counts"]) {
            "level" => self.level().0,
            what => number(&self.save["counts"][what]),
        }
    }

    fn collect_reward(&mut self, asked: &Value) -> Result<Value, String> {
        let quests = self.catalog.0["quests"].as_array().cloned().unwrap_or_default();
        let quest = quests
            .iter()
            .find(|quest| quest["id"] == asked["i"])
            .ok_or("There is no such quest.")?;
        let step = self.quest_step(quest).ok_or("This quest is over.")?;
        if self.progress(quest) < number(&step["need"]) {
            return Err("This quest is not done yet.".into());
        }
        let name = text(&quest["id"]);
        self.save["quests"][name] = json!(number(&self.save["quests"][name]) + 1);
        let currency = text(&step["currency"]);
        actions::earn(&mut self.save, currency, number(&step["reward"]));
        let mut player = json!({});
        player[currency] = self.save[currency].clone();
        Ok(json!({ "success": DONE, "character": player, "q": self.quests() }))
    }

    fn store(&self) -> Result<(), String> {
        let written = serde_json::to_vec_pretty(&self.save).map_err(|error| error.to_string())?;
        write_atomic(&self.file, &written).map_err(|error| format!("The game could not be saved: {error}"))
    }
}

/// Whether every part of a saved game that is written to has the right shape.
fn is_whole(save: &Value) -> bool {
    let holds_objects = |value: &Value| value.as_object().is_some_and(|all| all.values().all(Value::is_object));
    let is_tank = |tank: &Value| {
        ["fishes", "decor", "helpers"]
            .iter()
            .all(|part| holds_objects(&tank[*part]))
            && tank["ambiance"].is_object()
    };
    ["inventory", "counts", "quests"]
        .iter()
        .all(|part| save[*part].is_object())
        && save["tanks"]
            .as_array()
            .is_some_and(|tanks| !tanks.is_empty() && tanks.iter().all(is_tank))
}

fn new_player(catalog: &Catalog) -> Value {
    let start = &catalog.0["start"];
    let steps = catalog.rule("tutorial_order").as_object().map_or(0, Map::len);
    json!({
        "alias": start["alias"],
        "coins": start["coins"],
        "gold": start["gold"],
        "playmesh_points": 0,
        "experience": 0,
        "edited_login": 0,
        "playmesh_friend": 0,
        "tutorial_steps": vec![0; steps],
        "inventory": start["inventory"],
        "inventory_size": start["inventory_size"],
        "tanks": [empty_tank(&start["tank_name"], &start["tank_size"])],
        "counts": {},
        "quests": {},
    })
}

fn empty_tank(name: &Value, size: &Value) -> Value {
    json!({
        "tank_name": name, "capacity": size, "algae": 0, "algae_at": clock::now(),
        "fishes": {}, "decor": {}, "ambiance": {}, "helpers": {},
    })
}
