//! Offline server for PlayMesh's tank game Fishies, whose own server (`grow.playmesh.com`) is gone.
//!
//! Registered by `crate::families` as `playmesh`. Uses `player` for the answers, `crate::http` and `crate::vault`.
//! Prices, rules and texts are not in this code: they come from the game's offline data, stored there as the answer
//! of `CATALOG_PATH` beside the pictures only the server had. So they can be put on a phone with "import offline
//! data", like a recording.
//!
//! Main parts, in order: `PlaymeshFactory` (`FamilyFactory`), and `Server` (`FamilyServer`).

mod actions;
mod catalog;
mod clock;
mod player;
mod tank;
mod values;

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::Value;

use crate::families::{DetectedFamily, FamilyFactory, FamilyServer};
use crate::http::{Request, Response};
use crate::pack::Pack;
use crate::vault::Vault;
use catalog::Catalog;
use player::Player;

const API_HOST: &str = "grow.playmesh.com";
const CATALOG_PATH: &str = "/api_fish/catalog";
const PICTURE_FOLDER: &str = "/images/";
/// Where the calls are: the game's own, the "more games" page and the old friends list.
const CALL_FOLDERS: &[&str] = &["/api_fish/", "/app_center/", "/friends/"];

pub struct PlaymeshFactory;

impl FamilyFactory for PlaymeshFactory {
    fn family_id(&self) -> &'static str {
        "playmesh"
    }

    /// Never: the real server is gone, so there is nothing left to record.
    fn fingerprint(&self, _request: &Request, _response: &Response) -> Option<DetectedFamily> {
        None
    }

    fn create(
        &self,
        _host: &str,
        vault: &Vault,
        _pack: Option<&Pack>,
        _pack_folder: Option<&str>,
        state_path: PathBuf,
    ) -> Result<Box<dyn FamilyServer>, String> {
        let entry = vault
            .find_latest_by_host_and_path(API_HOST, CATALOG_PATH, None)
            .ok_or("the offline data has no catalog for this game")?;
        let catalog = Catalog::read(&vault.read_blob(entry)?)?;
        let mut pictures = BTreeMap::new();
        for entry in vault.entries() {
            if entry.host == API_HOST && entry.normalized_path.starts_with(PICTURE_FOLDER) {
                pictures.insert(entry.normalized_path.clone(), vault.read_blob(entry)?);
            }
        }
        Ok(Box::new(Server {
            player: Player::open(catalog, state_path)?,
            pictures,
        }))
    }
}

struct Server {
    player: Player,
    /// Pictures the game does not have itself, by their path, when the offline data brings them.
    pictures: BTreeMap<String, Vec<u8>>,
}

impl FamilyServer for Server {
    /// Answers a call or a picture; anything else is not found.
    fn answer(&mut self, request: &Request) -> Response {
        let path = request.path();
        if !CALL_FOLDERS.iter().any(|folder| path.starts_with(folder)) {
            return match self.pictures.get(&request.normalized_path()) {
                Some(picture) => Response::ok("image/png", picture.clone()),
                None => Response::not_found(),
            };
        }
        let asked: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
        let call = path.rsplit('/').next().unwrap_or("");
        Response::json(self.player.answer(call, &asked).to_string())
    }
}
