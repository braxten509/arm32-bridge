//! The things a player does, repeated on the saved game exactly as the game did them on the screen.
//!
//! Used by `player` for `submit_actions`. Uses `catalog`, `tank`, `clock` and `values`.
//! An action that cannot be right (no money, no such fish) is refused, and the game then loads the saved game anew.
//!
//! Main parts, in order: `perform` (the list of actions), buying, fish, decorations and the bag, tanks, and `pay`.

use serde_json::{json, Value};

use super::catalog::Catalog;
use super::clock;
use super::tank;
use super::values::{free_key, number, real, text, time};

type Done = Result<(), String>;

/// Performs `action` on tank `index` of `save`; `results` collects what only the server decides.
pub(super) fn perform(save: &mut Value, index: usize, action: &Value, catalog: &Catalog, results: &mut Value) -> Done {
    let kind = text(&action["action"]);
    let now = clock::now();
    let coord = text(&action["coord"]).to_string();
    let slot = text(&action["inv_coord"]).to_string();
    let item = text(&action["item_type"]).to_string();
    match kind {
        "buy_fish" | "buy_decor" | "buy_ambiance" => {
            let name = [&action["fish_type"], &action["decor_type"], &action["item_type"]]
                .into_iter()
                .map(text)
                .find(|name| !name.is_empty())
                .unwrap_or("")
                .to_string();
            pay(save, action, &name, catalog, now)?;
            count(save, if kind == "buy_fish" { "fish_bought" } else { "decorated" }, 1);
            place(save, index, kind, &name, action)?;
        }
        "feed" => {
            let at = time(&action["state_created_at"]).unwrap_or(now).min(now);
            tank::feed(fish(save, index, &coord)?, catalog, at);
            count(save, "fed", 1);
        }
        "grow_fish" => {
            let name = text(&fish(save, index, &coord)?["item_type"]).to_string();
            spend(
                save,
                text(&action["currency"]),
                number(&catalog.item(&name)["grow_cost"]),
            )?;
            fish(save, index, &coord)?["growth"] = json!(tank::ADULT);
        }
        "revive_fish" => {
            spend(save, "gold", number(catalog.constant("revive_cost")))?;
            let fish = fish(save, index, &coord)?;
            fish["state"] = json!("hungry");
            fish["state_created_at"] = action["state_created_at"].clone();
        }
        "rename_fish" => fish(save, index, &coord)?["name"] = first_of(action, &["name", "fish_name"]),
        "sell_fish" => {
            let sold = take(save, index, "fishes", &coord)?;
            let worth = fish_worth(&sold, catalog);
            earn(save, "coins", worth);
            count(save, "earned", worth);
            let grown = number(&sold["growth"]) < 0;
            count(save, "sold", i64::from(grown));
            return gain(save, if grown { "sell_adult_fish" } else { kind }, &item, catalog);
        }
        "flush_fish" => drop(take(save, index, "fishes", &coord)?),
        "mate" => mate(save, index, action, catalog, results)?,
        "clean" => {
            let left = (real(&save["tanks"][index]["algae"]) - real(&action["algae_amount"])).max(0.0);
            save["tanks"][index]["algae"] = json!(left);
            count(save, "cleaned", 1);
        }
        "collect_treasure" => collect(save, index, &coord, action, catalog, results)?,
        "move_decor" => {
            let to = text(&action["new_coord"]).to_string();
            let decor = &mut save["tanks"][index]["decor"];
            let (moved, other) = (decor[&coord].take(), decor[&to].take());
            put(decor, &to, moved);
            put(decor, &coord, other);
        }
        "sell_decor" => {
            let sold = take(save, index, "decor", &coord)?;
            earn(
                save,
                "coins",
                number(&catalog.item(text(&sold["item_type"]))["sell_for"]),
            );
        }
        "sell_ambiance" => {
            let sold = take(save, index, "ambiance", &coord)?;
            earn(save, "coins", number(&catalog.item(text(&sold))["sell_for"]));
        }
        "sell_inventory_item" => {
            let sold = take_from(&mut save["inventory"], &slot)?;
            earn(save, "coins", number(&catalog.item(text(&sold))["sell_for"]));
        }
        "bag_item" => {
            must_be_free(&save["inventory"], &slot)?;
            let place = if is_ambiance(&coord) { "ambiance" } else { "decor" };
            let item = take(save, index, place, &coord)?;
            let name = if item.is_string() {
                item
            } else {
                item["item_type"].clone()
            };
            put(&mut save["inventory"], &slot, name);
        }
        "unbag_item" => {
            let name = take_from(&mut save["inventory"], &slot)?;
            if is_ambiance(&coord) {
                let before = save["tanks"][index]["ambiance"][&coord].take();
                put(&mut save["inventory"], &slot, before);
                put(&mut save["tanks"][index]["ambiance"], &coord, name);
            } else {
                if text(&catalog.item(text(&name))["class_name"]) == "TankTreasure" {
                    step(save, "tutorial_unbag_treasure", catalog);
                }
                put_decor(save, index, &coord, text(&name), action)?;
            }
        }
        "transfer_fish" | "transfer_decor" => transfer(save, index, action, kind == "transfer_fish", catalog)?,
        "upgrade_tank" => {
            pay(save, action, &item, catalog, now)?;
            let which = tank_number(save, &action["tank_index"])?;
            save["tanks"][which]["capacity"] = catalog.item(&item)["size"].clone();
        }
        "buy_bag" => {
            pay(save, action, &item, catalog, now)?;
            save["inventory_size"] = catalog.item(&item)["size"].clone();
        }
        "buy_helper" => {
            let name = text(&action["helper_type"]).to_string();
            pay(save, action, &name, catalog, now)?;
            let sort = text(&catalog.item(&name)["type"]).to_string();
            let helper = &mut save["tanks"][index]["helpers"][&sort];
            let hours = number(&helper["duration_hours"]) + number(&catalog.item(&name)["duration_hours"]);
            let since = [&helper["state_created_at"], &action["state_created_at"]]
                .into_iter()
                .find(|at| !at.is_null());
            *helper = json!({ "duration_hours": hours, "state_created_at": since });
        }
        "rename_tank" => {
            let which = tank_number(save, &action["tank_index"])?;
            save["tanks"][which]["tank_name"] = action["tank_name"].clone();
        }
        "buy_coins" => {
            let gold = number(&action["gold"]);
            let offer = &catalog.0["game"]["premium_shop"]["coins_for_gold"][gold.to_string()];
            if number(offer) == 0 {
                return Err("There is no such chest of coins.".into());
            }
            spend(save, "gold", gold)?;
            earn(save, "coins", number(offer));
        }
        "add_playmesh_friend" => save["playmesh_friend"] = json!(1),
        _ => {}
    }
    let done = match kind {
        "buy_fish" => "tutorial_buy_fish",
        "feed" => "tutorial_feed",
        "grow_fish" => "tutorial_grow_fish",
        "buy_decor" => "tutorial_buy_decoration",
        "rename_tank" => "tutorial_rename_tank",
        "add_playmesh_friend" => "tutorial_request",
        "upgrade_tank" => "tutorial_upgrade_tank",
        _ => "",
    };
    step(save, done, catalog);
    gain(save, kind, &item, catalog)
}

/// Marks a tutorial step as done.
pub(super) fn step(save: &mut Value, name: &str, catalog: &Catalog) {
    let place = number(catalog.rule("tutorial_order").get(name).unwrap_or(&Value::Null));
    if place > 0 {
        if let Some(done) = save["tutorial_steps"].get_mut(place as usize - 1) {
            *done = json!(1);
        }
    }
}

/// Experience, as the game gives it: by the action, or by the bought item.
fn gain(save: &mut Value, kind: &str, item: &str, catalog: &Catalog) -> Done {
    let by_action = catalog.action(kind);
    let table = if by_action.is_null() && kind.starts_with("buy") {
        catalog.item(item)
    } else {
        by_action
    };
    earn(save, "experience", number(&table["experience_gain"]));
    Ok(())
}

fn place(save: &mut Value, index: usize, kind: &str, name: &str, action: &Value) -> Done {
    let coord = text(&action["coord"]);
    let slot = text(&action["inv_coord"]);
    match kind {
        "buy_fish" => {
            let tank = &mut save["tanks"][index];
            let full = tank["fishes"].as_object().map_or(0, |all| all.len()) as i64 >= number(&tank["capacity"]);
            if full || !tank["fishes"][coord].is_null() {
                return Err("There is no room for this fish.".into());
            }
            tank["fishes"][coord] = known(json!({
                "coord": coord,
                "item_type": name,
                "name": first_of(action, &["name", "fish_name"]),
                "gender": first_of(action, &["gender", "fish_gender"]),
                "state": first_of(action, &["state"]),
                "state_created_at": action["state_created_at"],
                "growth": 0,
                "skill": 0,
            }));
        }
        "buy_ambiance" => {
            let sort = text(&action["ambiance_type"]);
            let before = save["tanks"][index]["ambiance"][sort].take();
            if !slot.is_empty() {
                put(&mut save["inventory"], slot, before);
            }
            put(&mut save["tanks"][index]["ambiance"], sort, json!(name));
        }
        _ if coord.is_empty() => {
            must_be_free(&save["inventory"], slot)?;
            put(&mut save["inventory"], slot, json!(name));
        }
        _ => put_decor(save, index, coord, name, action)?,
    }
    Ok(())
}

fn put_decor(save: &mut Value, index: usize, coord: &str, name: &str, action: &Value) -> Done {
    must_be_free(&save["tanks"][index]["decor"], coord)?;
    save["tanks"][index]["decor"][coord] = known(json!({
        "item_type": name,
        "state": first_of(action, &["state"]),
        "state_created_at": action["state_created_at"],
    }));
    Ok(())
}

/// Refuses a place that holds something already, so nothing of the player's is ever lost.
fn must_be_free(places: &Value, key: &str) -> Done {
    if key.is_empty() || !places[key].is_null() {
        return Err("This place is taken.".into());
    }
    Ok(())
}

/// Two fish of a kind may have a baby; the game leaves chance and price to the server.
fn mate(save: &mut Value, index: usize, action: &Value, catalog: &Catalog, results: &mut Value) -> Done {
    let (coord, other) = (text(&action["coord"]), text(&action["mate_coord"]));
    let at = first_of(action, &["action_time"]);
    let mut kind = String::new();
    for place in [coord, other] {
        let fish = fish(save, index, place)?;
        fish["last_mate_time"] = at.clone();
        kind = text(&fish["item_type"]).to_string();
    }
    let price = (real(&catalog.item(&kind)["sell_for"]) * real(catalog.constant("mate_cost_factor"))).ceil();
    spend(save, "coins", price as i64)?;
    let luck = tank::luck(&save["tanks"][index], catalog);
    let chance = number(catalog.rule("mate_chance")) + luck / number(catalog.rule("mate_luck_step")).max(1);
    let roll = chance_roll();
    let room = number(&save["tanks"][index]["capacity"]);
    let place = free_key(
        &save["tanks"][index]["fishes"],
        (0..room).map(|place| place.to_string()),
    );
    results[format!("{coord}&{other}")] = match place {
        Some(place) if roll < chance => {
            let gender = if roll % 2 == 0 { "male" } else { "female" };
            let baby = json!({
                "coord": place, "item_type": kind, "name": catalog.0["translations"]["items"][&kind],
                "gender": gender, "state": "hungry", "state_created_at": clock::write(clock::now()),
                "growth": 0, "skill": 0,
            });
            save["tanks"][index]["fishes"][&place] = baby.clone();
            count(save, "born", 1);
            baby
        }
        _ => json!({}),
    };
    Ok(())
}

/// A number from 0 to 99 that nobody can foresee.
fn chance_roll() -> i64 {
    use std::hash::{BuildHasher, Hasher};
    (std::collections::hash_map::RandomState::new().build_hasher().finish() % 100) as i64
}

/// Empties a treasure chest. The game adds the plain amount itself; the luck bonus comes from here.
fn collect(
    save: &mut Value,
    index: usize,
    coord: &str,
    action: &Value,
    catalog: &Catalog,
    results: &mut Value,
) -> Done {
    let decor = &mut save["tanks"][index]["decor"][coord];
    let item = catalog.item(text(&decor["item_type"]));
    if text(&item["class_name"]) != "TankTreasure" {
        return Err("There is no treasure chest here.".into());
    }
    let at = time(&action["state_created_at"]).unwrap_or(0);
    let filled = at - time(&decor["state_created_at"]).unwrap_or(0) + number(catalog.rule("clock_slack_seconds"));
    let wait = (number(&item["time_num"]) * unit(&item["time_label"])).max(1);
    if filled < wait {
        return Err("This chest is not full yet.".into());
    }
    if !action["state"].is_null() {
        decor["state"] = action["state"].clone();
    }
    decor["state_created_at"] = action["state_created_at"].clone();
    // The game's own sum: more for each wait, up to the most.
    let most = number(&item["max_num"]) * unit(&item["max_label"]) / wait;
    let waits = (filled as f64 / wait as f64).min(most as f64);
    let plain = number(&item["reward_base"]) + (waits * real(&item["reward_per_time"])).ceil() as i64;
    let luck = tank::luck(&save["tanks"][index], catalog).min(number(catalog.rule("chest_best_luck")));
    // A curve through what a player noted for the sister game: 9 extra per wait at luck 701, no more than 11 from 1200 on.
    let bonus = ((luck as f64).sqrt() / 3.0 * waits).round() as i64;
    earn(save, "coins", plain + bonus);
    count(save, "earned", plain + bonus);
    if bonus > 0 {
        results[coord] = json!(bonus);
    }
    Ok(())
}

fn unit(label: &Value) -> i64 {
    match text(label) {
        label if label.starts_with("minute") => 60,
        label if label.starts_with("day") => clock::DAY,
        _ => clock::HOUR,
    }
}

fn transfer(save: &mut Value, index: usize, action: &Value, is_fish: bool, catalog: &Catalog) -> Done {
    let to = tank_number(save, &action["new_tank_index"])?;
    let place = if is_fish { "fishes" } else { "decor" };
    let mut moved = take(save, index, place, text(&action["coord"]))?;
    let target = &save["tanks"][to];
    let coord = if is_fish {
        free_key(
            &target[place],
            (0..number(&target["capacity"])).map(|place| place.to_string()),
        )
    } else {
        let (rows, columns) = (number(catalog.rule("decor_rows")), number(catalog.rule("decor_cols")));
        free_key(
            &target[place],
            (0..rows * columns).map(|place| format!("{},{}", place / columns, place % columns)),
        )
    };
    let coord = coord.ok_or("The other tank is full.")?;
    if is_fish {
        moved["coord"] = json!(coord);
    }
    save["tanks"][to][place][&coord] = moved;
    Ok(())
}

/// What the game pays for a fish: grown ones by their training, young ones only a part.
fn fish_worth(fish: &Value, catalog: &Catalog) -> i64 {
    let item = catalog.item(text(&fish["item_type"]));
    if number(&fish["growth"]) < 0 {
        return number(&item["sell_for"]) + number(&item["sell_for_bonus"]) * number(&fish["skill"]);
    }
    (real(&item["sell_for"]) * real(catalog.constant("baby_sell_for_factor"))).ceil() as i64
}

fn pay(save: &mut Value, action: &Value, name: &str, catalog: &Catalog, now: i64) -> Done {
    let item = catalog.item(name);
    if item.is_null() {
        return Err("The shop does not have this.".into());
    }
    if number(&item["level"]) > catalog.level(number(&save["experience"])).0 {
        return Err("Your level is too low for this.".into());
    }
    if item["currency"] != action["currency"] {
        return Err("This has another price.".into());
    }
    spend(save, text(&item["currency"]), catalog.cost(name, now))
}

/// Takes money away; `coins`, `gold` (pearls) and `playmesh_points` are kept under their own names.
pub(super) fn spend(save: &mut Value, currency: &str, amount: i64) -> Done {
    if !matches!(currency, "coins" | "gold" | "playmesh_points") || number(&save[currency]) < amount {
        return Err("You do not have enough for this.".into());
    }
    save[currency] = json!(number(&save[currency]) - amount);
    if currency == "coins" {
        count(save, "spent", amount);
    }
    Ok(())
}

pub(super) fn earn(save: &mut Value, currency: &str, amount: i64) {
    save[currency] = json!(number(&save[currency]) + amount);
}

/// Adds to what the quests look at.
pub(super) fn count(save: &mut Value, what: &str, amount: i64) {
    save["counts"][what] = json!(number(&save["counts"][what]) + amount);
}

pub(super) fn fish<'a>(save: &'a mut Value, index: usize, coord: &str) -> Result<&'a mut Value, String> {
    save["tanks"][index]["fishes"]
        .get_mut(coord)
        .ok_or_else(|| "This fish is not in the tank.".into())
}

/// Which tank the game means; none asked for is the first.
pub(super) fn tank_number(save: &Value, asked: &Value) -> Result<usize, String> {
    usize::try_from(number(asked))
        .ok()
        .filter(|&index| save["tanks"].get(index).is_some())
        .ok_or_else(|| "There is no such tank.".into())
}

fn take(save: &mut Value, index: usize, place: &str, coord: &str) -> Result<Value, String> {
    take_from(&mut save["tanks"][index][place], coord)
}

fn take_from(place: &mut Value, key: &str) -> Result<Value, String> {
    place
        .as_object_mut()
        .and_then(|all| all.shift_remove(key))
        .ok_or_else(|| "This is not there any more.".into())
}

/// Puts `item` at `key`, or empties the place when there is nothing to put.
fn put(place: &mut Value, key: &str, item: Value) {
    if item.is_null() {
        place.as_object_mut().and_then(|all| all.shift_remove(key));
    } else {
        place[key] = item;
    }
}

fn is_ambiance(coord: &str) -> bool {
    matches!(coord, "background" | "gravel")
}

/// Leaves out what the game did not send: it would take a null for a value, and stop.
fn known(mut item: Value) -> Value {
    if let Some(parts) = item.as_object_mut() {
        parts.retain(|_, value| !value.is_null());
    }
    item
}

fn first_of(action: &Value, names: &[&str]) -> Value {
    names
        .iter()
        .map(|name| &action[*name])
        .find(|value| !value.is_null())
        .cloned()
        .unwrap_or(Value::Null)
}
