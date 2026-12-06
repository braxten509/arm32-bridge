//! Targeted tests for vault storage, HTTP matching fidelity, crawlers, privacy, and socket replay.
//!
//! Covers Phase 1 test group #2 from the Automatic Offline Play Plan: catches corrupted partial
//! index writes, broken Range/gzip/redirect/conditional/query matching, lost vault saves across
//! reload, privacy/ad leakage, broken catalog crawling, and broken socketpair HTTP replay.
//! Survives reordering HTTP headers and query keys.
//!
//! Main parts, in order: temporary workspace helper, vault integrity and deduplication tests,
//! HTTP matching fidelity tests, crawler and APK deduplication tests, and socket replay tests.

use std::io::{Read, Write};
use std::os::unix::io::FromRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde_json::json;

use crate::config::{HostAction, OfflineMode};
use crate::crawler::{parse_catalog_urls, CrawlQueue, CrawlStatus};
use crate::engine::{EngineOptions, OfflineEngine, VAULT_SUBFOLDER};
use crate::http::{encode_gzip, Request, Response};
use crate::pack::{encode_pack, PACK_FILE};
use crate::privacy::{is_ad_or_tracker_host, skip_capture_reason};
use crate::socket_http::serve_http_stream;
use crate::vault::{Vault, INDEX_FILE_NAME};

static TEST_SEQUENCE: AtomicU64 = AtomicU64::new(1);

fn temp_folder(label: &str) -> PathBuf {
    let sequence = TEST_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let folder = std::env::temp_dir().join(format!("gb-offline-engine-{label}-{}-{sequence}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

fn get_request(host: &str, uri: &str) -> Request {
    Request {
        scheme: "https".into(),
        host: host.into(),
        port: 443,
        method: "GET".into(),
        uri: uri.into(),
        headers: Vec::new(),
        body: Vec::new(),
    }
}

#[test]
fn vault_deduplicates_blobs_rejects_corrupted_index_and_survives_reload() {
    let root = temp_folder("vault-reload");
    let options = EngineOptions {
        files_folder: root.clone(),
        library_folder: None,
        apk_path: None,
        build_id: "100".into(),
    };
    let engine = OfflineEngine::open(options.clone()).unwrap();
    engine.set_mode(OfflineMode::Record).unwrap();

    let payload = b"shared-sprite-texture-bytes".to_vec();
    let response = Response::from_parts(
        200,
        vec![
            ("Content-Type".into(), "image/png".into()),
            ("ETag".into(), "\"v1-etag\"".into()),
        ],
        payload.clone(),
    );
    engine
        .record_exchange(
            &get_request("cdn.example.com", "/assets/hero.png?v=1&lang=en"),
            &response,
        )
        .unwrap();
    engine
        .record_exchange(&get_request("cdn.example.com", "/assets/copy.png?v=2"), &response)
        .unwrap();

    // Two entries sharing identical bytes must store only one deduplicated blob size.
    let status = engine.status_json();
    assert_eq!(status["vault_entries"], 2);
    assert_eq!(status["vault_bytes"], payload.len() as u64);

    engine.set_mode(OfflineMode::Offline).unwrap();
    drop(engine);

    // Reload cleanly from disk and verify reordered query keys + doubled slashes still hit.
    let reloaded = OfflineEngine::open(options).unwrap();
    assert_eq!(reloaded.mode(), OfflineMode::Offline);
    let hit = reloaded
        .answer(&get_request("CDN.EXAMPLE.COM", "/assets//hero.png?lang=en&v=1"))
        .expect("reloaded vault should answer with reordered query and doubled slash");
    assert_eq!(hit.status, 200);
    assert_eq!(hit.body, payload);

    // Truncating index.bin must fail loudly instead of serving corrupted state.
    let index_path = root.join(VAULT_SUBFOLDER).join(INDEX_FILE_NAME);
    let mut raw = std::fs::read(&index_path).unwrap();
    raw.truncate(raw.len() - 5);
    std::fs::write(&index_path, raw).unwrap();
    assert!(Vault::open(root.join(VAULT_SUBFOLDER)).is_err());

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn matching_supports_gzip_range_etag_redirects_and_volatile_query_fallback() {
    let root = temp_folder("http-fidelity");
    let engine = OfflineEngine::open(EngineOptions {
        files_folder: root.clone(),
        library_folder: None,
        apk_path: None,
        build_id: "42".into(),
    })
    .unwrap();
    engine.set_mode(OfflineMode::Record).unwrap();

    // Record a gzip-compressed binary file with ETag and Last-Modified.
    let plain = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ".to_vec();
    let gzipped = encode_gzip(&plain).unwrap();
    let compressed_response = Response::from_parts(
        200,
        vec![
            ("Content-Type".into(), "application/octet-stream".into()),
            ("Content-Encoding".into(), "gzip".into()),
            ("ETag".into(), "\"abc123\"".into()),
            ("Last-Modified".into(), "Mon, 01 Jan 2024 00:00:00 GMT".into()),
        ],
        gzipped.clone(),
    );
    engine
        .record_exchange(
            &get_request("assets.game.com", "/data/pack.bin?region=us&ts=11111"),
            &compressed_response,
        )
        .unwrap();

    // Record a 302 redirect response.
    let redirect = Response::from_parts(
        302,
        vec![("Location".into(), "https://assets.game.com/data/pack.bin".into())],
        Vec::new(),
    );
    engine
        .record_exchange(&get_request("assets.game.com", "/latest"), &redirect)
        .unwrap();

    engine.set_mode(OfflineMode::Offline).unwrap();

    // Client NOT advertising gzip receives decoded bytes without Content-Encoding, even with a new volatile `ts`.
    let decoded = engine
        .answer(&get_request("assets.game.com", "/data/pack.bin?ts=99999&region=us"))
        .unwrap();
    assert_eq!(decoded.status, 200);
    assert_eq!(decoded.body, plain);
    assert!(decoded.header("Content-Encoding").is_none());

    // Client advertising gzip preserves gzipped bytes and header.
    let mut accepts_gzip = get_request("assets.game.com", "/data/pack.bin?region=us&ts=555");
    accepts_gzip
        .headers
        .push(("Accept-Encoding".into(), "gzip, deflate".into()));
    let kept_gzip = engine.answer(&accepts_gzip).unwrap();
    assert_eq!(kept_gzip.body, gzipped);
    assert_eq!(kept_gzip.header("Content-Encoding"), Some("gzip"));

    // Byte Range request returns 206 Partial Content with Content-Range.
    let mut range_request = get_request("assets.game.com", "/data/pack.bin?region=us");
    range_request.headers.push(("Range".into(), "bytes=10-15".into()));
    let partial = engine.answer(&range_request).unwrap();
    assert_eq!(partial.status, 206);
    assert_eq!(partial.body, b"ABCDEF");
    assert_eq!(partial.header("Content-Range"), Some("bytes 10-15/36"));

    // Conditional ETag returns 304 Not Modified.
    let mut conditional = get_request("assets.game.com", "/data/pack.bin?region=us");
    conditional.headers.push(("If-None-Match".into(), "\"abc123\"".into()));
    let not_modified = engine.answer(&conditional).unwrap();
    assert_eq!(not_modified.status, 304);
    assert!(not_modified.body.is_empty());

    // Redirect stays 302 with Location preserved.
    let moved = engine.answer(&get_request("assets.game.com", "/latest")).unwrap();
    assert_eq!(moved.status, 302);
    assert_eq!(moved.header("Location"), Some("https://assets.game.com/data/pack.bin"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn privacy_filter_skips_secrets_billing_and_ads_and_pack_fallback_works() {
    assert!(is_ad_or_tracker_host("logs.crashlytics.com"));
    assert!(is_ad_or_tracker_host("graph.facebook.com"));
    assert!(!is_ad_or_tracker_host("cdn-content-https-s8.akamaized.net"));

    let mut password_login = get_request("auth.game.com", "/v1/signin");
    password_login.method = "POST".into();
    password_login.body = b"user=alex&password=secret".to_vec();
    assert!(skip_capture_reason(&password_login).is_some());

    let billing = get_request("buy.itunes.apple.com", "/verifyReceipt");
    assert!(skip_capture_reason(&billing).is_some());

    // Storm8 login has no user password and must be allowed through.
    let storm8_login = get_request("fs.teamlava.com", "/api.php?method=login&cv=1.9");
    assert!(skip_capture_reason(&storm8_login).is_none());

    // Legacy read-only pack fallback works automatically when config.json does not exist yet.
    let root = temp_folder("pack-fallback");
    let libraries = root.join("lib");
    std::fs::create_dir_all(&libraries).unwrap();
    let pack = encode_pack(&[
        ("pack.txt", b"cdn.oldgame.com files cdn/cdn.oldgame.com\n"),
        ("cdn/cdn.oldgame.com/art/tree.png", b"LEGACY-PNG"),
    ]);
    std::fs::write(libraries.join(PACK_FILE), pack).unwrap();

    let engine = OfflineEngine::open(EngineOptions {
        files_folder: root.join("files"),
        library_folder: Some(libraries),
        apk_path: None,
        build_id: "1".into(),
    })
    .unwrap();
    assert_eq!(engine.mode(), OfflineMode::Offline);
    let legacy = engine
        .answer(&get_request("cdn.oldgame.com", "/art//tree.png?v=9"))
        .unwrap();
    assert_eq!(legacy.status, 200);
    assert_eq!(legacy.body, b"LEGACY-PNG");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn catalog_crawler_parses_all_families_resumes_and_export_import_roundtrips() {
    // 1. Storm8 dynamic catalog extraction (non-Farm-Story paths).
    let storm8_body = json!({
        "gameData": {
            "appConstants": {
                "serverImagePathRoot": "https://cdn.bakery.example.com/bs",
                "itemImagePath": "items/%s",
                "itemThumbnailImagePath": "thumbs",
                "filesToDownload": ["bundle/core.zip"]
            },
            "items": {
                "10": {"image": "cake.s8i", "thumbnail": "cake_thumb.png"}
            }
        }
    })
    .to_string();
    let storm8_urls = parse_catalog_urls("https://bs.teamlava.com/api.php?method=login", storm8_body.as_bytes());
    assert!(storm8_urls
        .iter()
        .any(|(url, _, _)| url == "https://cdn.bakery.example.com/bs/items/cake.s8i"));
    assert!(storm8_urls
        .iter()
        .any(|(url, _, _)| url == "https://cdn.bakery.example.com/bs/thumbs/cake_thumb.png"));
    assert!(storm8_urls
        .iter()
        .any(|(url, _, optional)| url == "https://cdn.bakery.example.com/bs/bundle/core.zip" && !optional));

    // 2. Unity Addressables + Cocos2d-x manifests.
    let unity_body = json!({
        "m_InternalIds": ["https://cdn.unity.example.com/levels/level1.bundle", "sub/level2.bundle"]
    })
    .to_string();
    let unity_urls = parse_catalog_urls("https://cdn.unity.example.com/catalog.json", unity_body.as_bytes());
    assert_eq!(unity_urls.len(), 2);

    let cocos_body = json!({
        "packageUrl": "https://cdn.cocos.example.com/patch/",
        "assets": { "res/ui.png": {"md5": "abc"} }
    })
    .to_string();
    let cocos_urls = parse_catalog_urls("https://cdn.cocos.example.com/project.manifest", cocos_body.as_bytes());
    assert_eq!(cocos_urls[0].0, "https://cdn.cocos.example.com/patch/res/ui.png");

    // 3. Resumable queue + export/import roundtrip.
    let root = temp_folder("export-import");
    let vault_folder = root.join("files").join(VAULT_SUBFOLDER);
    let mut queue = CrawlQueue::default();
    queue.enqueue(storm8_urls);
    queue.report_outcome(
        "https://cdn.bakery.example.com/bs/thumbs/cake_thumb.png",
        CrawlStatus::ServerGone,
        404,
        "404".into(),
    );
    queue.save(&vault_folder).unwrap();

    let reloaded_queue = CrawlQueue::load(&vault_folder);
    assert_eq!(reloaded_queue.summary().server_gone, 1);
    assert_eq!(reloaded_queue.summary().pending, 2);

    let engine = OfflineEngine::open(EngineOptions {
        files_folder: root.join("files"),
        library_folder: None,
        apk_path: None,
        build_id: "7".into(),
    })
    .unwrap();
    engine.set_mode(OfflineMode::Record).unwrap();
    engine
        .set_host_route("cdn.bakery.example.com", HostAction::Files(String::new()))
        .unwrap();
    engine
        .record_exchange(
            &get_request("cdn.bakery.example.com", "/bs/items/cake.s8i"),
            &Response::ok("application/octet-stream", b"CAKE-ART".to_vec()),
        )
        .unwrap();
    engine.set_mode(OfflineMode::Offline).unwrap();

    let archive_path = root.join("vault-backup.bin");
    engine.export_vault(&archive_path).unwrap();

    let restored_files = root.join("restored-files");
    Vault::import_bundle(&archive_path, &restored_files.join(VAULT_SUBFOLDER)).unwrap();
    let restored = OfflineEngine::open(EngineOptions {
        files_folder: restored_files,
        library_folder: None,
        apk_path: None,
        build_id: "7".into(),
    })
    .unwrap();
    assert_eq!(restored.mode(), OfflineMode::Offline);
    let served = restored
        .answer(&get_request("cdn.bakery.example.com", "/bs/items/cake.s8i"))
        .unwrap();
    assert_eq!(served.body, b"CAKE-ART");

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn socketpair_http_responder_serves_keepalive_requests_without_real_network() {
    let mut pair = [-1; 2];
    assert_eq!(
        unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
                0,
                pair.as_mut_ptr(),
            )
        },
        0
    );
    let server_descriptor = pair[1];
    let handle = std::thread::spawn(move || {
        serve_http_stream(
            server_descriptor,
            "native.game.com".into(),
            80,
            Arc::new(|request| {
                if request.normalized_path() == "/hello.txt" {
                    Some(Response::ok("text/plain", b"offline-socket-ok".to_vec()))
                } else {
                    Some(Response::not_found())
                }
            }),
        );
    });

    let mut client = unsafe { UnixStream::from_raw_fd(pair[0]) };
    client
        .write_all(b"GET /hello.txt HTTP/1.1\r\nHost: native.game.com\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut reply = Vec::new();
    client.read_to_end(&mut reply).unwrap();
    handle.join().unwrap();

    let parsed = Response::parse_http1_bytes(&reply).expect("valid HTTP/1.1 response");
    assert_eq!(parsed.status, 200);
    assert_eq!(parsed.body, b"offline-socket-ok");
}

#[test]
fn review_hardening_guards_partial_recording_conditionals_and_import_integrity() {
    let root = temp_folder("review-hardening");
    let engine = OfflineEngine::open(EngineOptions {
        files_folder: root.clone(),
        library_folder: None,
        apk_path: None,
        build_id: "12".into(),
    })
    .unwrap();
    engine.set_mode(OfflineMode::Record).unwrap();

    let plain = b"FULL-ASSET-BODY-0123456789".to_vec();
    let gzipped = encode_gzip(&plain).unwrap();
    let full = Response::from_parts(
        200,
        vec![
            ("Content-Type".into(), "application/octet-stream".into()),
            ("Content-Encoding".into(), "gzip".into()),
            ("ETag".into(), "\"etag-v1\"".into()),
            ("Last-Modified".into(), "Tue, 02 Jan 2024 00:00:00 GMT".into()),
        ],
        gzipped,
    );
    let target = get_request("cdn.hardening.test", "/file.bin");
    engine.record_exchange(&target, &full).unwrap();

    // 206 Partial Content and 304 Not Modified must never overwrite a cached 200 entry.
    let partial = Response::from_parts(
        206,
        vec![("Content-Range".into(), "bytes 0-3/26".into())],
        b"FULL".to_vec(),
    );
    let not_modified = Response::from_parts(304, Vec::new(), Vec::new());
    engine.record_exchange(&target, &partial).unwrap();
    engine.record_exchange(&target, &not_modified).unwrap();

    engine.set_mode(OfflineMode::Offline).unwrap();

    // Accept-Encoding: gzip;q=0 must NOT receive gzip bytes.
    let mut reject_gzip = target.clone();
    reject_gzip.headers.push(("Accept-Encoding".into(), "gzip;q=0".into()));
    let decoded = engine.answer(&reject_gzip).unwrap();
    assert_eq!(decoded.status, 200);
    assert_eq!(decoded.body, plain);
    assert!(decoded.header("Content-Encoding").is_none());

    // RFC 7232: If-None-Match mismatch overrides a matching If-Modified-Since.
    let mut mismatched_etag = target.clone();
    mismatched_etag
        .headers
        .push(("If-None-Match".into(), "\"other-etag\"".into()));
    mismatched_etag
        .headers
        .push(("If-Modified-Since".into(), "Tue, 02 Jan 2024 00:00:00 GMT".into()));
    assert_eq!(engine.answer(&mismatched_etag).unwrap().status, 200);

    // If-Range mismatch must fall back to full 200 instead of 206.
    let mut stale_range = target.clone();
    stale_range.headers.push(("Range".into(), "bytes=0-3".into()));
    stale_range.headers.push(("If-Range".into(), "\"wrong\"".into()));
    let full_fallback = engine.answer(&stale_range).unwrap();
    assert_eq!(full_fallback.status, 200);
    assert_eq!(full_fallback.body, plain);

    // Tampering a blob before export must cause Vault::import_bundle to reject the archive.
    let blobs_folder = root.join(VAULT_SUBFOLDER).join("blobs");
    let first_blob = std::fs::read_dir(&blobs_folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let original_blob = std::fs::read(&first_blob).unwrap();
    let mut corrupted_blob = original_blob.clone();
    corrupted_blob[0] ^= 0xFF;
    std::fs::write(&first_blob, &corrupted_blob).unwrap();

    let bad_archive = root.join("corrupted.gbvault");
    engine.export_vault(&bad_archive).unwrap();
    let import_target = root.join("should-fail-import");
    assert!(Vault::import_bundle(&bad_archive, &import_target).is_err());
    assert!(!import_target.exists());

    // Restoring the blob and removing index.bin from the vault must also fail import when blobs exist.
    std::fs::write(&first_blob, &original_blob).unwrap();
    std::fs::remove_file(root.join(VAULT_SUBFOLDER).join(INDEX_FILE_NAME)).unwrap();
    let no_index_archive = root.join("no-index.gbvault");
    engine.export_vault(&no_index_archive).unwrap();
    assert!(Vault::import_bundle(&no_index_archive, &import_target).is_err());

    // Gzip-compressed Storm8 login must both auto-detect storm8 and enqueue catalog art URLs.
    let gzip_root = temp_folder("gzip-storm8-crawl");
    let gzip_engine = OfflineEngine::open(EngineOptions {
        files_folder: gzip_root.clone(),
        library_folder: None,
        apk_path: None,
        build_id: "1".into(),
    })
    .unwrap();
    gzip_engine.set_mode(OfflineMode::Record).unwrap();
    let login_json = json!({
        "callResult": {"success": true},
        "gameData": {
            "userInfo": {"cash": 1000, "favor": 10},
            "appConstants": {
                "serverImagePathRoot": "https://cdn.bakery.example.com/bs",
                "itemImagePath": "items/%s"
            },
            "items": {
                "1": {"id": 1, "image": "pie.s8i"}
            }
        }
    })
    .to_string();
    let login_gzipped = encode_gzip(login_json.as_bytes()).unwrap();
    let login_response = Response::from_parts(
        200,
        vec![
            ("Content-Type".into(), "application/json".into()),
            ("Content-Encoding".into(), "gzip".into()),
        ],
        login_gzipped,
    );
    gzip_engine
        .record_exchange(
            &get_request("bs.teamlava.com", "/api.php?method=login"),
            &login_response,
        )
        .unwrap();
    let status = gzip_engine.status_json();
    assert_eq!(status["game_family"], "storm8");
    assert_eq!(status["crawl"]["total"], 1);
    assert_eq!(status["crawl"]["pending"], 1);

    let _ = std::fs::remove_dir_all(&gzip_root);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn auto_switch_turns_offline_once_and_respects_manual_reenable() {
    let root = temp_folder("auto-switch-opt-out");
    let options = EngineOptions {
        files_folder: root.clone(),
        library_folder: None,
        apk_path: None,
        build_id: "1".into(),
    };
    let engine = OfflineEngine::open(options.clone()).unwrap();
    engine.set_mode_with_options(OfflineMode::Record, true, false).unwrap();

    // No data recorded yet: must not auto-switch.
    assert!(!engine.try_auto_switch_offline(false).unwrap());
    assert_eq!(engine.mode(), OfflineMode::Record);

    // Record a response with a catalog item so one pending download exists.
    let catalog_body = json!({
        "packageUrl": "https://cdn.example.com/patch/",
        "assets": { "art/tree.png": {"md5": "abc"} }
    })
    .to_string()
    .into_bytes();
    let catalog_response = Response::from_parts(
        200,
        vec![("Content-Type".into(), "application/json".into())],
        catalog_body,
    );
    engine
        .record_exchange(&get_request("cdn.example.com", "/project.manifest"), &catalog_response)
        .unwrap();
    assert_eq!(engine.status_json()["crawl"]["pending"], 1);

    // Pending crawl item blocks auto-switch.
    assert!(!engine.try_auto_switch_offline(false).unwrap());
    assert_eq!(engine.mode(), OfflineMode::Record);

    // Complete the pending crawl item.
    engine
        .report_crawl_result(
            "https://cdn.example.com/patch/art/tree.png",
            200,
            vec![("Content-Type".into(), "image/png".into())],
            b"PNG".to_vec(),
            None,
        )
        .unwrap();

    // Quiet window still active (just recorded): background check waits.
    assert!(!engine.try_auto_switch_offline(true).unwrap());

    // Close/launch check (no quiet wait): switches to Offline Play automatically.
    assert!(engine.try_auto_switch_offline(false).unwrap());
    assert_eq!(engine.mode(), OfflineMode::Offline);
    let after_auto = engine.status_json();
    assert_eq!(after_auto["auto_switched_offline"], true);
    assert_eq!(after_auto["auto_offline_disabled"], false);
    assert_eq!(after_auto["network_reminder_pending"], true);

    // Player manually re-enables Record -> permanent opt-out from future auto-switches.
    engine.set_mode_with_options(OfflineMode::Record, true, false).unwrap();
    let after_reenable = engine.status_json();
    assert_eq!(after_reenable["mode"], "record");
    assert_eq!(after_reenable["auto_switched_offline"], false);
    assert_eq!(after_reenable["auto_offline_disabled"], true);

    // Neither try_auto_switch_offline nor auto-flagged set_mode may turn Record off again.
    assert!(!engine.try_auto_switch_offline(false).unwrap());
    engine.set_mode_with_options(OfflineMode::Offline, false, true).unwrap();
    assert_eq!(engine.mode(), OfflineMode::Record);

    // Opt-out survives full reload from disk.
    let reloaded = OfflineEngine::open(options).unwrap();
    assert_eq!(reloaded.mode(), OfflineMode::Record);
    assert!(!reloaded.try_auto_switch_offline(false).unwrap());
    assert_eq!(reloaded.status_json()["auto_offline_disabled"], true);

    let _ = std::fs::remove_dir_all(&root);
}
