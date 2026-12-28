//! Points a program about to start on the phone at its home folder, its log and the phone's defaults.
//!
//! Used by `super::android` (a game or extension screen) and `super::android_widgets` (the widgets' drawing).
//! Uses `gamebridge_offline`, the offline servers and `services::connectivity`.
//!
//! Main part: `prepare_home`, the environment the iPhone layer reads and what each setting means on a phone.

use std::sync::atomic::Ordering;

/// Points a program about to start on the phone at its home, its log (`log`.log) and the phone's defaults.
pub(super) fn prepare_home(home: &str, log: &str) {
    crate::apple::shared::entitlements::take_proof();
    let _ = std::fs::create_dir_all(home);
    std::env::set_var("IOS_HOME", home);
    arm32_bridge::offline_servers::register_families();
    let _ = gamebridge_offline::init_global(gamebridge_offline::EngineOptions {
        files_folder: std::path::PathBuf::from(home),
        library_folder: None,
        apk_path: None,
        build_id: String::new(),
    });
    crate::apple::services::connectivity::update(None);
    if std::env::var_os("IOS_LOG_FILE").is_none() {
        // Each start writes a new log; the one before is kept beside it.
        let _ = std::fs::rename(format!("{home}/{log}.log"), format!("{home}/{log}.prev.log"));
        std::env::set_var("IOS_LOG_FILE", format!("{home}/{log}.log"));
    }
    // Game Center lives on the phone itself, its player file in Game Bridge's own folder (two above the
    // game's). Set before the test switches, which may turn it off (GAME_CENTER=off).
    if std::env::var_os("GAME_CENTER").is_none() {
        std::env::set_var("GAME_CENTER", "local");
    }
    // The folder that holds "ios": an app's home is in it, and an extension's home is inside its app's.
    let in_ios = std::path::Path::new(home)
        .ancestors()
        .find(|folder| folder.file_name().is_some_and(|name| name == "ios"));
    if let Some(files) = in_ios.and_then(std::path::Path::parent) {
        std::env::set_var("GAME_CENTER_FOLDER", files.join("game-center"));
        // What one maker's apps share (`apple::shared::shared_folder`), each app in a process of its own.
        std::env::set_var("IOS_SHARED_FOLDER", files.join("ios-shared"));
        crate::apple::shared::shared_folder::finish_swaps();
    }
    // An Apple feature we do not have yet answers 0, as asking a missing object does on iOS.
    super::trap::KEEP_GOING.store(true, Ordering::Relaxed);
    // On the phone an app has its own iCloud, kept on the phone (`apple::shared::cloud_switch`).
    if std::env::var_os("ICLOUD").is_none() {
        std::env::set_var("ICLOUD", "local");
    }
}
