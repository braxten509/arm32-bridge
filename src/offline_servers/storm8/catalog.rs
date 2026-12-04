//! Static item, quest, mastery, and ensemble catalog for the offline Storm8 server.
//!
//! Used by `storm8.rs` and `farm.rs` to look up prices, maturity times, rewards, and player levels
//! from the recorded `login.json`. Uses `serde_json`.
//!
//! Main parts, in order: `parse_number`, item and reward types (`Item`, `Reward`, `Ensemble`), and
//! `Catalog` parsing plus level lookup.

use std::collections::HashMap;

use serde_json::Value;

/// A number the way Storm8 writes them: 12, 12.5 or "12"; anything else 0.
pub fn parse_number(value: &Value) -> i64 {
    match value {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|float_value| float_value as i64))
            .unwrap_or(0),
        Value::String(text) => text
            .trim()
            .parse::<i64>()
            .ok()
            .or_else(|| text.trim().parse::<f64>().ok().map(|float_value| float_value as i64))
            .unwrap_or(0),
        Value::Bool(flag) => *flag as i64,
        _ => 0,
    }
}

/// What the rules need of one catalog item (`model/ItemBase.java`).
#[derive(Debug, Default, Clone)]
pub struct Item {
    pub id: i64,
    pub name: String,
    pub cost: i64,
    pub favor_cost: i64,
    pub income: i64,
    pub experience: i64,
    pub harvest_experience: i64,
    pub maturity: i64,
    pub lifespan: i64,
    pub selling_price: i64,
    pub harvested_item_id: i64,
    pub category: i64,
    pub flags: i64,
    pub group: i64,
    pub subgroup: i64,
    pub reward_type: i64,
    pub reward_value: i64,
    pub reward_value2: i64,
    pub width: i64,
    pub min_level: i64,
    pub complete_fp: i64,
    pub restore_fp: i64,
    pub unlock_fp: i64,
    /// Constructable buildings: part item -> how many.
    pub parts: Vec<(i64, i64)>,
}

impl Item {
    fn read(value: &Value) -> Item {
        let field = |key: &str| parse_number(&value[key]);
        let parts = value["parts"].as_object().map_or_else(Vec::new, |parts| {
            parts
                .iter()
                .map(|(id, part)| (id.parse().unwrap_or(0), parse_number(&part["quantity"])))
                .collect()
        });
        Item {
            id: field("id"),
            name: value["name"].as_str().unwrap_or("").to_string(),
            cost: field("cost"),
            favor_cost: field("favorCost"),
            income: field("income"),
            experience: field("experience"),
            harvest_experience: field("harvestExperience"),
            maturity: field("maturity"),
            lifespan: field("lifespan"),
            selling_price: field("sellingPrice"),
            harvested_item_id: field("harvestedItemId"),
            category: field("category"),
            flags: field("flags"),
            group: field("group"),
            subgroup: field("subgroup"),
            reward_type: field("rewardType"),
            reward_value: field("rewardValue"),
            reward_value2: field("rewardValue2"),
            width: field("width"),
            min_level: field("minLevel"),
            complete_fp: field("completeFp"),
            restore_fp: field("restoreFp"),
            unlock_fp: field("unlockFp"),
            parts,
        }
    }

    /// The id storage counts it under (`ItemBase.getUnrotatedItemId`).
    pub fn unrotated(&self) -> i64 {
        if self.subgroup > 0 {
            self.subgroup
        } else if self.group > 0 {
            self.group
        } else {
            self.id
        }
    }

    pub fn storable(&self) -> bool {
        self.flags & 8 != 0
    }
}

/// A reward: a mastery rank, a quest, or a collection.
#[derive(Debug, Default, Clone)]
pub struct Reward {
    pub threshold: i64,
    pub cash: i64,
    pub experience: i64,
    pub favor: i64,
    pub item: i64,
    pub item_count: i64,
    pub recurring_percent: i64,
}

impl Reward {
    fn read(value: &Value) -> Reward {
        let field = |key: &str| parse_number(&value[key]);
        Reward {
            threshold: field("masteryThreshold"),
            cash: field("rewardCash"),
            experience: field("rewardExperience"),
            favor: field("rewardFavorPoints") + field("rewardFP") + field("rewardFp"),
            item: field("rewardItemId"),
            item_count: field("rewardItemQuantity").max(1),
            recurring_percent: field("rewardRecurringPercent"),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Ensemble {
    pub items: Vec<(i64, i64)>,
    pub reward: Reward,
    pub masteries: Vec<Reward>,
}

/// The game's rules data, read from the recorded login.
#[derive(Debug, Default)]
pub struct Catalog {
    pub items: HashMap<i64, Item>,
    pub(crate) mastery: HashMap<i64, Vec<Reward>>,
    levels: Vec<i64>,
    pub(crate) quests: HashMap<i64, Reward>,
    pub(crate) ensembles: HashMap<i64, Ensemble>,
    pub(crate) mastery_min_level: i64,
    pub(crate) plant_points: i64,
    pub(crate) harvest_points: i64,
    pub(crate) water_cash: i64,
    pub(crate) water_experience: i64,
    pub(crate) fertilize_all_item: i64,
    pub(crate) gather_all_item: i64,
    /// `buyCash`: coins per bundle of gems (`appResources.dialogInsufficientCash`).
    pub cash_per_bundle: i64,
    pub favors_per_bundle: i64,
}

impl Catalog {
    pub fn read(data: &Value) -> Catalog {
        let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
        let items = data["items"].as_object().map_or_else(HashMap::new, |items| {
            items.values().map(Item::read).map(|item| (item.id, item)).collect()
        });
        let mastery = data["itemMastery"].as_object().map_or_else(HashMap::new, |all| {
            all.iter()
                .map(|(id, ranks)| (id.parse().unwrap_or(0), list(ranks).iter().map(Reward::read).collect()))
                .collect()
        });
        let quests = data["quests"].as_object().map_or_else(HashMap::new, |all| {
            all.iter()
                .map(|(id, quest)| (id.parse().unwrap_or(0), Reward::read(quest)))
                .collect()
        });
        let ensembles = list(&data["ensembles"])
            .iter()
            .map(|ensemble| {
                let quantities = list(&ensemble["quantities"]);
                let items = list(&ensemble["items"])
                    .iter()
                    .enumerate()
                    .map(|(i, id)| (parse_number(id), quantities.get(i).map_or(1, parse_number)))
                    .collect();
                let mut reward = Reward::read(ensemble);
                reward.item_count = 1;
                (
                    parse_number(&ensemble["id"]),
                    Ensemble {
                        items,
                        reward,
                        masteries: list(&ensemble["masteries"]).iter().map(Reward::read).collect(),
                    },
                )
            })
            .collect();
        let constants = &data["appConstants"];
        let constant = |key: &str| parse_number(&constants[key]);
        let bundle = &data["appResources"]["dialogInsufficientCash"]["dialogMessageDictionary"];
        Catalog {
            items,
            mastery,
            levels: list(&data["levelSchedule"]).iter().map(parse_number).collect(),
            quests,
            ensembles,
            mastery_min_level: constant("minimumLevelForItemMastery"),
            plant_points: constant("masteryPointsForPlantingItem"),
            harvest_points: constant("masteryPointsForHarvestingItem"),
            water_cash: constant("waterHarvestCashBonus"),
            water_experience: constant("waterHarvestExperienceBonus"),
            fertilize_all_item: constant("fertilizeAllItemId"),
            gather_all_item: constant("gatherAllAnimalsTreesItemId"),
            cash_per_bundle: parse_number(&bundle["cashPerFavorsBundle"]),
            favors_per_bundle: parse_number(&bundle["favorsPerBundle"]),
        }
    }

    pub fn item(&self, id: i64) -> Option<&Item> {
        self.items.get(&id)
    }

    /// The player's level for an XP total (`UserInfo.getLevel`).
    pub fn level(&self, experience: i64) -> i64 {
        self.levels
            .iter()
            .position(|&needed| experience < needed)
            .map_or(self.levels.len() as i64 + 1, |at| at as i64 + 1)
    }
}
