//! Offline Storm8/TeamLava game server for Farm Story and sibling games (Bakery, Restaurant, City).
//!
//! Used by `src/offline_servers/mod.rs` and registered as a `FamilyFactory` in `gamebridge_offline`
//! so any Storm8/TeamLava game recorded on the phone works automatically without hardcoded game
//! paths or CDN versions. Uses `farm`, `catalog`, `gamebridge_offline`, `crate::engine::log`, and
//! `serde_json`.
//!
//! Main parts, in order: method tables, `Storm8Factory` (`FamilyFactory` implementation), `Server`
//! schema validation and save/load, request dispatch (`answer`, `call`), and method handlers.

mod catalog;
mod farm;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::path::PathBuf;

use gamebridge_offline::config::HostAction;
use gamebridge_offline::crawler::extract_storm8_catalog_urls;
use gamebridge_offline::diagnostics::DiagnosticKind;
use gamebridge_offline::families::{DetectedFamily, FamilyDiagnostic, FamilyFactory, FamilyServer};
use gamebridge_offline::http::{decode_compressed_body, split_url};
use gamebridge_offline::vault::Vault;
use serde_json::{json, Map, Value};

use super::{percent_decode, Pack, Request, Response};
use catalog::{parse_number, Catalog};
use farm::Farm;

/// Default Storm8 board tile size in world units when the catalog does not specify one.
const DEFAULT_TILE_SIZE: i64 = 120;

/// Calls the game makes without any board change to keep; they succeed with the usual totals.
const QUIET_METHODS: &[&str] = &[
    "applyChanges",
    "setDeviceToken",
    "closeHotTip",
    "trackRefId",
    "setAccountName",
    "setUserName",
    "postComment",
    "deleteComment",
    "acceptGroupMember",
    "rejectGroupMember",
    "removeGroupMember",
    "acceptAllGroupInvites",
    "inviteWithAccountName",
    "sendGifts",
    "sendSuggestedGifts",
    "acceptGift",
    "ignoreGift",
    "requestPart",
    "sendPart",
    "ignorePartRequest",
    "facebookLogout",
    "forceUpdateData",
    "resetUser",
    "setAvatar",
];

/// Paid with real money or through a store: no offline answer, the game says it failed.
const STORE_METHODS: &[&str] = &[
    "getOffers",
    "getAarkiOffers",
    "confirmGetJar",
    "processAndroidMarketTransactions",
    "processAmazonMarketTransaction",
];

/// Plugin factory registering Storm8/TeamLava auto-detection and stand-in creation.
pub struct Storm8Factory;

/// Dynamic stand-in server for one Storm8/TeamLava game host.
pub struct Server {
    catalog: Catalog,
    /// The recorded login's `gameData` without the catalog parts below.
    login: Map<String, Value>,
    /// Sent only to a game that hasn't cached this `systemDataVersion` yet, like the real server.
    items: String,
    category_slots: Value,
    quests: Value,
    login_result: Value,
    system_data_version: String,
    tile_size: i64,
    /// Loaded at the first call, so a new player's timers start then.
    farm: Option<Farm>,
    state: PathBuf,
    clock: Box<dyn Fn() -> i64 + Send>,
    pending_diagnostics: Vec<FamilyDiagnostic>,
}

impl FamilyFactory for Storm8Factory {
    fn family_id(&self) -> &'static str {
        "storm8"
    }

    fn fingerprint(&self, request: &Request, response: &Response) -> Option<DetectedFamily> {
        if response.status != 200 {
            return None;
        }
        let path_lower = request.normalized_path().to_ascii_lowercase();
        if !path_lower.ends_with("/api.php") && path_lower != "/api.php" {
            return None;
        }
        if request.query().get("method").map(String::as_str) != Some("login") {
            return None;
        }
        let decoded = decode_response_body(response)?;
        let parsed: Value = serde_json::from_slice(&decoded).ok()?;
        let game_data = parsed.get("gameData")?.as_object()?;
        if !game_data.get("userInfo").is_some_and(Value::is_object)
            || !parsed.get("callResult").is_some_and(Value::is_object)
        {
            return None;
        }

        let mut routes = BTreeMap::new();
        let api_host = request.host.trim().to_ascii_lowercase();
        if !api_host.is_empty() {
            routes.insert(api_host, HostAction::Family("storm8".into()));
        }
        for (url, _, _) in extract_storm8_catalog_urls(&parsed["gameData"]) {
            if let Some((_, cdn_host, _, _)) = split_url(&url) {
                let lower = cdn_host.to_ascii_lowercase();
                routes.entry(lower).or_insert_with(|| HostAction::Files(String::new()));
            }
        }
        if let Some(constants) = game_data.get("appConstants").and_then(Value::as_object) {
            for key in [
                "serverImagePathRoot",
                "itemImagePath",
                "itemThumbnailImagePath",
                "animationsImagePath",
                "questThumbnailImagePath",
                "characterImagePath",
                "achievementImagePath",
            ] {
                if let Some(url_text) = constants.get(key).and_then(Value::as_str) {
                    if let Some((_, cdn_host, _, _)) = split_url(url_text) {
                        let lower = cdn_host.to_ascii_lowercase();
                        routes.entry(lower).or_insert_with(|| HostAction::Files(String::new()));
                    }
                }
            }
        }
        Some(DetectedFamily {
            family_id: "storm8".into(),
            routes,
        })
    }

    fn create(
        &self,
        host: &str,
        vault: &Vault,
        pack: Option<&Pack>,
        pack_folder: Option<&str>,
        state_path: PathBuf,
    ) -> Result<Box<dyn FamilyServer>, String> {
        if let Some(entry) = vault.find_latest_by_host_and_path(host, "/api.php", Some("method=login")) {
            let raw = vault.read_blob(entry)?;
            let plain = decode_compressed_body(&entry.original_encoding, &raw).unwrap_or(raw);
            let server = Server::from_login_bytes(&plain, state_path)?;
            return Ok(Box::new(server));
        }
        if let Some(pack) = pack {
            let folder = pack_folder.unwrap_or("storm8");
            let server = Server::new(pack, folder, state_path)?;
            return Ok(Box::new(server));
        }
        Err(format!("no recorded Storm8 login response found for {host}"))
    }
}

impl FamilyServer for Server {
    fn answer(&mut self, request: &Request) -> Response {
        Server::answer(self, request)
    }

    fn drain_diagnostics(&mut self) -> Vec<FamilyDiagnostic> {
        std::mem::take(&mut self.pending_diagnostics)
    }
}

impl Server {
    /// Builds a Storm8 stand-in server from a legacy read-only pack's `<folder>/login.json`.
    pub fn new(pack: &Pack, folder: &str, state: PathBuf) -> Result<Server, String> {
        let name = format!("{}/login.json", folder.trim_end_matches('/'));
        let bytes = pack.file(&name).ok_or(format!("the pack has no {name}"))?;
        Server::from_login_bytes(bytes, state).map_err(|error| format!("{name}: {error}"))
    }

    /// Builds a Storm8 stand-in server directly from recorded login JSON bytes (vault or pack).
    ///
    /// Validates the schema cleanly so sibling games with optional or differing fields never panic,
    /// and preserves the game's own recorded `contentCdnVersion` instead of hardcoding any version.
    pub fn from_login_bytes(bytes: &[u8], state: PathBuf) -> Result<Server, String> {
        let mut recorded: Value = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
        let Some(game_data_object) = recorded.get("gameData").and_then(Value::as_object) else {
            return Err("login JSON has no gameData object".into());
        };
        if !game_data_object.get("userInfo").is_some_and(Value::is_object) {
            return Err("login JSON gameData has no userInfo object".into());
        }
        let catalog = Catalog::read(&recorded["gameData"]);
        let login_result = match recorded.get_mut("callResult").map(Value::take) {
            Some(Value::Object(result)) => Value::Object(result),
            _ => json!({"success": true}),
        };
        let Value::Object(mut login) = recorded["gameData"].take() else {
            return Err("login JSON has no gameData".into());
        };
        let items =
            serde_json::to_string(&login.remove("items").unwrap_or(json!({}))).map_err(|error| error.to_string())?;
        let category_slots = login.remove("categorySlots").unwrap_or(json!({}));
        let quests = login.remove("quests").unwrap_or(json!({}));
        let system_data_version = login
            .get("systemDataVersion")
            .and_then(Value::as_str)
            .unwrap_or("offline")
            .to_string();
        let tile_size = login
            .get("appConstants")
            .and_then(|constants| constants.get("cellSize").or_else(|| constants.get("tileSize")))
            .map(parse_number)
            .filter(|&size| size > 0)
            .unwrap_or(DEFAULT_TILE_SIZE);

        // Disable ads, news popups, and re-login/ad-refresh timers offline without overriding CDN versions.
        login.insert("ads".into(), json!({}));
        login.insert("availableGameApps".into(), json!([]));
        login.insert("news".into(), json!({}));
        if let Some(Value::Object(constants)) = login.get_mut("appConstants") {
            constants.insert("loginTimeout".into(), json!(0));
            constants.insert("adRefreshSeconds".into(), json!(0));
        }

        Ok(Server {
            catalog,
            login,
            items,
            category_slots,
            quests,
            login_result,
            system_data_version,
            tile_size,
            farm: None,
            state,
            clock: Box::new(unix_now),
            pending_diagnostics: Vec::new(),
        })
    }

    #[cfg(test)]
    pub(crate) fn set_clock(&mut self, clock: Box<dyn Fn() -> i64 + Send>) {
        self.clock = clock;
    }

    /// Answers one Storm8 API call, applying piggy-backed events and saving state transactionally.
    pub fn answer(&mut self, request: &Request) -> Response {
        let now = (self.clock)();
        let mut farm = match self.farm.take() {
            Some(farm) => farm,
            None => self.load(now),
        };
        let query = request.query();
        let method = query.get("method").cloned().unwrap_or_default();
        let payload_text = query
            .get("p")
            .cloned()
            .or_else(|| request.form().remove("p"))
            .unwrap_or_default();
        let payload: Value = serde_json::from_str(&payload_text).unwrap_or(json!({}));
        let before = (
            farm.version,
            farm.cash,
            farm.favor,
            farm.width,
            farm.stored.clone(),
            farm.user.clone(),
        );
        if let Some(events) = payload["piggyBackedInfo"]
            .as_str()
            .and_then(|info| serde_json::from_str::<Value>(&percent_decode(info)).ok())
        {
            farm.apply_events(&self.catalog, events["changeEvents"].as_str().unwrap_or(""));
            for unknown_code in farm.take_unknown_events() {
                self.pending_diagnostics.push(FamilyDiagnostic {
                    kind: DiagnosticKind::UnsupportedChangeEvent,
                    target: format!("storm8:event:{unknown_code}"),
                    detail: format!("Unsupported Storm8 change event '{unknown_code}' encountered during offline play"),
                    blocking: false,
                });
            }
        }
        let body = self.call(&mut farm, &method, &payload, now);
        if method == "login"
            || before
                != (
                    farm.version,
                    farm.cash,
                    farm.favor,
                    farm.width,
                    farm.stored.clone(),
                    farm.user.clone(),
                )
        {
            self.save(&farm, now);
        }
        self.farm = Some(farm);
        Response::json(body)
    }

    /// Loads the saved board state, or initializes from the recorded new player login.
    fn load(&mut self, now: i64) -> Farm {
        let saved = std::fs::read(&self.state)
            .ok()
            .map(|bytes| serde_json::from_slice::<Value>(&bytes));
        match saved {
            Some(Ok(saved)) if saved["userInfo"].is_object() => Farm::read(&saved),
            other => {
                if let Some(broken) = other {
                    let aside = self.state.with_extension(format!("broken-{now}.json"));
                    crate::engine::log::line(&format!(
                        "[offline] storm8: unreadable save ({}), kept as {}",
                        broken.err().map_or("no userInfo".into(), |error| error.to_string()),
                        aside.display()
                    ));
                    let _ = std::fs::rename(&self.state, aside);
                }
                Farm::new_player(&Value::Object(self.login.clone()), now)
            }
        }
    }

    fn save(&self, farm: &Farm, now: i64) {
        let board = self.login.get("board").cloned().unwrap_or(Value::Null);
        let text = match serde_json::to_vec(&farm.saved(&self.catalog, &board, now)) {
            Ok(text) => text,
            Err(error) => return crate::engine::log::line(&format!("[offline] storm8: can't save: {error}")),
        };
        if let Err(error) = gamebridge_offline::config::write_atomic(&self.state, &text) {
            crate::engine::log::line(&format!("[offline] storm8: {error}"));
        }
    }

    fn call(&mut self, farm: &mut Farm, method: &str, payload: &Value, now: i64) -> String {
        match method {
            "login" => return self.login(farm, payload, now),
            "getAds" => json!({"callResult": {"success": true, "clearLocalData": false}}),
            // Offline there are no neighbours to visit; the game says the farm didn't load.
            "getBoardForProfileId" => json!({"callResult": {"success": false}}),
            "buyItem" => self.buy_item(farm, parse_number(&payload["itemId"]), parse_number(&payload["count"]).max(1), now),
            "buyCash" => self.buy_cash(farm, parse_number(&payload["fp"]), now),
            "buyCrate" => json!({"callResult": {"success": true, "dialogMessageDictionary": dialog(false, "Crates can't be opened offline.")}}),
            "getStoredItems" => json!({"gameData": {"storedItems": farm.stored_items()}, "callResult": {"success": true}}),
            "getNews2" => json!({"gameData": {"news": {}}, "callResult": {"success": true}}),
            "getGroupData" => {
                let recorded = |key: &str| self.login.get(key).cloned().unwrap_or(json!([]));
                json!({"gameData": {"groupMembers": recorded("groupMembers"), "groupInvites": [], "groupMarker": recorded("groupMarker")}, "callResult": {"success": true}})
            }
            "getKarmaList" => json!({"gameData": {"karmaList": []}, "callResult": {"success": true}}),
            "getComments" => json!({"callResult": {"success": true, "comments": []}}),
            "getInstalledAppleBinaryList" => json!({"callResult": {"success": true, "ids": []}}),
            "setUserAvatar" => {
                if let Some(avatar) = payload["avatar"].as_str() {
                    farm.user.insert("avatar".into(), json!(avatar));
                }
                self.totals(farm)
            }
            _ if STORE_METHODS.contains(&method) => json!({"callResult": {"success": false}}),
            _ if QUIET_METHODS.contains(&method) => self.totals(farm),
            _ => {
                crate::engine::log::line(&format!("[offline] storm8: unknown method {method}"));
                self.pending_diagnostics.push(FamilyDiagnostic {
                    kind: DiagnosticKind::UnsupportedApiMethod,
                    target: format!("storm8:method:{method}"),
                    detail: format!("Unsupported Storm8 API method '{method}' called during offline play"),
                    blocking: false,
                });
                json!({"callResult": {"success": true}})
            }
        }
        .to_string()
    }

    /// The `applyChanges` answer: the game takes over these coins, gems, and neighbour count.
    fn totals(&self, farm: &Farm) -> Value {
        let mut data = Map::new();
        for key in ["session", "contentCdnVersion", "cdnVersion"] {
            if let Some(value) = self.login.get(key) {
                data.insert(key.into(), value.clone());
            }
        }
        data.insert("mandatoryNotices".into(), json!([]));
        data.insert("optionalNotices".into(), json!([]));
        let group_size = farm.user.get("groupSize").map_or(1, parse_number);
        json!({"gameData": data, "callResult": {"success": true, "waterMask": "", "favorAmount": farm.favor, "cash": farm.cash, "groupSize": group_size, "clearLocalData": false}})
    }

    fn login(&self, farm: &Farm, payload: &Value, now: i64) -> String {
        let mut data = self.login.clone();
        data.insert("userInfo".into(), farm.user_info(&self.catalog, now));
        let board = farm.board(data.get("board").unwrap_or(&Value::Null));
        data.insert("board".into(), board);
        data.insert("storedItems".into(), farm.stored_items());
        data.insert("userItemMastery".into(), farm.item_mastery());
        data.insert("userEnsembleMastery".into(), farm.ensemble_mastery_value());
        let cached = payload["systemDataVersion"].as_str() == Some(self.system_data_version.as_str());
        if !cached {
            data.insert("categorySlots".into(), self.category_slots.clone());
            data.insert("quests".into(), self.quests.clone());
        }
        let mut text = Value::Object(data).to_string();
        if !cached {
            text.pop();
            text.push_str(",\"items\":");
            text.push_str(&self.items);
            text.push('}');
        }
        format!("{{\"gameData\":{text},\"callResult\":{}}}", self.login_result)
    }

    fn bought(&self, farm: &Farm, text: &str, board: bool, now: i64) -> Value {
        let mut data = Map::new();
        data.insert("userInfo".into(), farm.user_info(&self.catalog, now));
        data.insert("storedItems".into(), farm.stored_items());
        if board {
            data.insert(
                "board".into(),
                farm.board(self.login.get("board").unwrap_or(&Value::Null)),
            );
        }
        json!({"gameData": data, "callResult": {"success": true, "dialogMessageDictionary": dialog(true, text)}})
    }

    fn refused(text: &str) -> Value {
        json!({"callResult": {"success": true, "dialogMessageDictionary": dialog(false, text)}})
    }

    fn buy_item(&self, farm: &mut Farm, id: i64, count: i64, now: i64) -> Value {
        let Some(item) = self.catalog.item(id).cloned() else {
            return Server::refused("This isn't available offline.");
        };
        let (cost, favor_cost) = (item.cost * count, item.favor_cost * count);
        if farm.cash < cost {
            return Server::refused("You don't have enough coins.");
        }
        if farm.favor < favor_cost {
            return Server::refused("You don't have enough Gems.");
        }
        match item.reward_type {
            1 => {
                if item.reward_value <= farm.width && item.reward_value2 <= farm.height {
                    return Server::refused("Your space is already this big.");
                }
                if self.catalog.level(farm.experience) < item.min_level {
                    return Server::refused(&format!("You need level {} for this.", item.min_level));
                }
                farm.cash -= cost;
                farm.favor -= favor_cost;
                farm.width = farm.width.max(item.reward_value);
                farm.height = farm.height.max(item.reward_value2);
                let columns = (farm.width / self.tile_size).max(1);
                let rows = (farm.height / self.tile_size).max(1);
                self.bought(farm, &format!("Your space is now {columns}x{rows}!"), true, now)
            }
            2 => {
                farm.cash += item.reward_value * count - cost;
                farm.favor -= favor_cost;
                self.bought(
                    farm,
                    &format!("You got {} coins!", item.reward_value * count),
                    false,
                    now,
                )
            }
            _ if item.width == 0 && item.storable() => {
                farm.cash -= cost;
                farm.favor -= favor_cost;
                farm.store(&self.catalog, id, count, now);
                self.bought(farm, &format!("{} is in your storage.", item.name), false, now)
            }
            _ => Server::refused("This isn't available offline."),
        }
    }

    fn buy_cash(&self, farm: &mut Farm, gems: i64, now: i64) -> Value {
        if gems <= 0 || self.catalog.favors_per_bundle <= 0 {
            return Server::refused("This isn't available offline.");
        }
        if farm.favor < gems {
            return Server::refused("You don't have enough Gems.");
        }
        let coins = gems / self.catalog.favors_per_bundle * self.catalog.cash_per_bundle;
        farm.favor -= gems;
        farm.cash += coins;
        self.bought(farm, &format!("You got {coins} coins!"), false, now)
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

fn dialog(success: bool, text: &str) -> Value {
    let (header, title) = if success {
        ("header_congrats.png", "SUCCESS!")
    } else {
        ("header_failure.png", "OH DARN!")
    };
    json!({"dialogType": "MessageDialogView", "headerImage": header, "title": title, "description": text})
}

fn decode_response_body(response: &Response) -> Option<Vec<u8>> {
    let raw = response.materialized_body();
    let encoding = response.header("Content-Encoding").unwrap_or("");
    if encoding.is_empty() {
        Some(raw)
    } else {
        decode_compressed_body(encoding, &raw).or(Some(raw))
    }
}
