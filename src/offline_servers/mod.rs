//! Offline stand-in servers and game-family registrations for the 32-bit Android and iPhone bridge.
//!
//! Used by `jni.rs` (`Offline.native*`) and `ios/src/` (`register_families`). Re-exports shared HTTP
//! and pack types from `gamebridge_offline` and registers isolated game-family stand-ins (`storm8`)
//! without mixing game-specific rules into shared engine code.
//!
//! Main parts, in order: module declarations and re-exports, `register_families()`, legacy `Offline`
//! pack wrapper (kept for existing callers and tests), and unit tests.

#[cfg(all(target_os = "android", feature = "translator"))]
mod jni;
pub mod storm8;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Once};

use gamebridge_offline::config::HostAction;
pub use gamebridge_offline::{
    encode_pack, form_decode, percent_decode, Pack, Request, Response, PACK_FILE, PACK_MAGIC,
};

/// Registers all built-in game-family stand-in factories with the shared `gamebridge_offline` engine.
pub fn register_families() {
    static REGISTERED: Once = Once::new();
    REGISTERED.call_once(|| {
        gamebridge_offline::register_family(Arc::new(storm8::Storm8Factory));
    });
}

/// Legacy pack-only offline router kept for backwards compatibility and unit tests.
pub struct Offline {
    pack: Pack,
    hosts: HashMap<String, HostAction>,
    state_folder: PathBuf,
    storm8: std::sync::Mutex<HashMap<String, storm8::Server>>,
}

impl Offline {
    /// Parses `pack.txt` from `pack` and stores `state_folder` for dynamic game-family saves.
    pub fn new(pack: Pack, state_folder: PathBuf) -> Result<Self, String> {
        let hosts = pack.parse_routes()?.into_iter().collect();
        Ok(Self {
            pack,
            hosts,
            state_folder,
            storm8: Default::default(),
        })
    }

    /// Returns the number of configured host routes.
    pub fn hosts(&self) -> usize {
        self.hosts.len()
    }

    /// Returns the number of files in the underlying read-only pack.
    pub fn files(&self) -> usize {
        self.pack.len()
    }

    /// Answers `request` from the pack or Storm8 stand-in, returning `None` for unconfigured hosts.
    pub fn answer(&self, request: &Request) -> Option<Response> {
        let key = request.host.to_ascii_lowercase();
        match self.hosts.get(&key)? {
            HostAction::Files(folder) => Some(
                self.pack
                    .lookup_file_response(folder, request.path())
                    .unwrap_or_else(Response::not_found),
            ),
            HostAction::Family(family) if family == "storm8" => {
                let folder = self.pack.family_folder(&key).unwrap_or_else(|| "storm8".into());
                let mut servers = self.storm8.lock().unwrap_or_else(|poison| poison.into_inner());
                if !servers.contains_key(&key) {
                    let state = self.state_folder.join(format!("{key}.json"));
                    servers.insert(
                        key.clone(),
                        storm8::Server::new(&self.pack, &folder, state)
                            .map_err(|error| crate::engine::log::line(&format!("[offline] {key}: {error}")))
                            .ok()?,
                    );
                }
                Some(servers.get_mut(&key).unwrap().answer(request))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Encodes files into the legacy `GBOFFLN1` layout for Storm8 fixture tests.
    pub fn pack_of(files: &[(&str, &[u8])]) -> Vec<u8> {
        encode_pack(files)
    }

    fn request(host: &str, uri: &str) -> Request {
        Request {
            scheme: "http".into(),
            host: host.into(),
            port: -1,
            method: "GET".into(),
            uri: uri.into(),
            ..Default::default()
        }
    }

    #[test]
    fn files_come_from_the_pack_by_path() {
        let pack = pack_of(&[
            ("pack.txt", b"cdn.example.com files cdn/cdn.example.com\n"),
            ("cdn/cdn.example.com/img/a.png", b"PNG"),
        ]);
        let offline = Offline::new(Pack::parse(pack).unwrap(), std::env::temp_dir()).unwrap();
        let found = offline
            .answer(&request("CDN.example.com", "/img/a.png?v=1020"))
            .unwrap();
        assert_eq!(
            (found.status, found.content_type(), found.body.as_slice()),
            (200, "image/png", &b"PNG"[..])
        );
        let whole_url = offline
            .answer(&request("cdn.example.com", "http://cdn.example.com/img/a.png"))
            .unwrap();
        assert_eq!(whole_url.status, 200, "a whole URL as the request target");
        let doubled = offline
            .answer(&request("cdn.example.com", "/img//a.png?v=1020"))
            .unwrap();
        assert_eq!(doubled.status, 200, "a doubled slash (Farm Story's texture links)");
        assert_eq!(
            offline
                .answer(&request("cdn.example.com", "/img/b.png"))
                .unwrap()
                .status,
            404
        );
        assert!(
            offline.answer(&request("other.example.com", "/img/a.png")).is_none(),
            "unknown host: no network"
        );
    }

    #[test]
    fn broken_packs_are_refused() {
        assert!(Pack::parse(b"GBOFFLN1\x01\0\0\0".to_vec()).is_err(), "cut short");
        let mut outside = pack_of(&[("a", b"xyz")]);
        let size_at = 12 + 4 + 1 + 8;
        outside[size_at..size_at + 8].copy_from_slice(&1000u64.to_le_bytes());
        assert!(Pack::parse(outside).is_err(), "a file past the end");
        assert!(Offline::new(
            Pack::parse(pack_of(&[("pack.txt", b"h nonsense")])).unwrap(),
            std::env::temp_dir()
        )
        .is_err());
    }

    #[test]
    fn forms_and_answers() {
        let form = form_decode("p=%7B%22a%22%3A1%7D&x=a+b&empty=");
        assert_eq!(
            (form["p"].as_str(), form["x"].as_str(), form["empty"].as_str()),
            ("{\"a\":1}", "a b", "")
        );
        assert_eq!(percent_decode("100%"), "100%", "a lone percent stays");
        let mut get = request("h", "/api.php?cv=1&method=login");
        assert_eq!((get.path(), get.query()["method"].as_str()), ("/api.php", "login"));
        get.headers.push(("Accept-Encoding".into(), "gzip".into()));
        assert_eq!(get.header("accept-encoding"), Some("gzip"));
        let bytes = Response::json("{}".into()).to_bytes();
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(text.contains("Content-Type: application/json\r\n"));
        assert!(text.ends_with("Content-Length: 2\r\n\r\n{}"));
    }
}
