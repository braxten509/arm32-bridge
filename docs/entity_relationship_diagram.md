# Game Bridge — Comprehensive Data Model & Entity-Relationship Diagram

Game Bridge (`arm32-bridge`) has no single central SQL database. Instead, it stores data across plain files on shared storage, private app folders, Android preference files (`SharedPreferences`), keystores, custom binary containers, and live in-memory tables across three Android process boundaries:

1. **Game Bridge phone app** (`dev.braxten.gamebridge`) — scans games, runs conversions, manages backups, and controls offline vaults.
2. **iPhone game process** (`dev.braxten.gamebridge:ios`) — runs unpacked 64-bit and 32-bit iPhone games inside per-game home folders.
3. **Converted Android game process** (`<package>`) — runs the game's own code with the 32-bit bridge (`libarm32_bridge.so`) or 64-bit frame helper (`libgamebridge_pacer.so`), `LegacyCompat`, and `GameBridgeOfflineProvider`.

This document maps both **saved data** (files, settings, keys, archives, logs) and **live runtime data** (in-memory structures while scanning, converting, backing up, recording offline traffic, and playing), along with **how each piece of data is created, read, updated, deleted, and used**.

## Contents

- [Legend](#legend)
- [1. System-Wide Overview](#1-system-wide-overview)
- [2. Phone App, Storage & Settings (`android/`)](#2-phone-app-storage--settings-android)
- [3. Backups & Restore (`android/`)](#3-backups--restore-android)
- [4. Offline Play Engine, Vault, Packs & Storm8 (`offline_engine/`, `offline/`, `src/offline_servers/`)](#4-offline-play-engine-vault-packs--storm8-offline_engine-offline-srcoffline_servers)
- [5. Game Converter & 64-bit Frame Helper (`converter/`, `pacer/`)](#5-game-converter--64-bit-frame-helper-converter-pacer)
- [6. 32-bit Bridge Runtime, Translator & Game Tweaks (`src/`)](#6-32-bit-bridge-runtime-translator--game-tweaks-src)
- [7. iPhone Layer — 64-bit & 32-bit (`ios/`, `src/iphone_32bit/`)](#7-iphone-layer--64-bit--32-bit-ios-srciphone_32bit)
- [8. Master Binary Format & Saved File Index](#8-master-binary-format--saved-file-index)

## Legend

- **Keys in ERDs:** `PK` = primary or natural key, `FK` = link to another entity, `UK` = unique constraint.
- **Line style:** solid lines (`--`) show direct ownership or stored links; dashed lines (`..`) show derived, runtime, cached, or cross-process links.
- **Storage tags in tables:**
  - **Disk (shared)** — user-visible shared phone or SD/USB storage.
  - **Disk (private)** — app-private internal storage (`filesDir` / `cacheDir` / installed app dir).
  - **Disk (SAF)** — user-picked external or cloud folder accessed through Android's Storage Access Framework (`DocumentsContract`).
  - **Prefs** — Android `SharedPreferences` XML under app private storage.
  - **Keystore** — Android KeyStore or bundled PKCS#12 asset.
  - **Live memory** — created while a process runs and discarded on exit.
  - **Prop / Env** — Android system property (`setprop`) or process environment variable.
- **Arrow labels:** prefixed with `[C]` create, `[R]` read, `[U]` update, `[D]` delete, or `[Use]` runtime lookup/dispatch where helpful.

---

## 1. System-Wide Overview

### 1.1 High-Level Entity-Relationship Diagram

```mermaid
erDiagram
    SHARED_STORAGE_DRIVE ||--o{ DOWNLOADED_GAME_FILE : "holds [R] APKs, bundles, .ipa, .app, .obb"
    GAME_BRIDGE_APP ||--|| GAMES_SCAN_CACHE : "saves/reads [C/R/U] games.json + icons/"
    GAME_BRIDGE_APP ||--|{ APP_PREFERENCES : "persists [C/R/U] 7 SharedPreferences files"
    GAME_BRIDGE_APP ||--|| SIGNING_KEY : "uses [C/R] RSA key to sign APKs"
    GAME_BRIDGE_APP ||--o{ IPHONE_LAUNCHER_APK : "builds [C] per-game shortcut app"
    GAME_BRIDGE_APP ||--o{ IPHONE_GAME_SETTINGS : "saves [C/R/U] game-settings/bundleId"
    GAME_BRIDGE_APP ||--o{ IPHONE_HOME_SANDBOX : "owns [C/R/U/D] files/ios/name"
    GAME_BRIDGE_APP ||--o| BACKUP_FINGERPRINTS : "caches [C/R/U] SHA-256 hashes"

    DOWNLOADED_GAME_FILE }o..o{ GAMES_SCAN_CACHE : "indexed by path [R]"
    DOWNLOADED_GAME_FILE ||--o| CONVERTER_PIPELINE : "input to [R] apk-convert"
    SIGNING_KEY ||..o{ CONVERTED_ANDROID_APK : "signs v1/v2 [Use]"
    CONVERTER_PIPELINE ||--o{ CONVERTED_ANDROID_APK : "emits [C] bridged or paced APK"
    CONVERTER_PIPELINE ||--o| LEGACY_OFFLINE_PACK : "optionally embeds [C] GBOFFLN1"

    CONVERTED_ANDROID_APK ||--o| ANDROID_OBB_FOLDER : "reads [R] Android/obb/package"
    CONVERTED_ANDROID_APK ||--o| BRIDGE_32BIT_RUNTIME : "32-bit loads [Use] libarm32_bridge.so"
    CONVERTED_ANDROID_APK ||--o| PACER_64BIT_RUNTIME : "64-bit loads [Use] libgamebridge_pacer.so"
    CONVERTED_ANDROID_APK ||--o| OFFLINE_VAULT : "owns [C/R/U] files/gamebridge-offline"
    LEGACY_OFFLINE_PACK |o..o| OFFLINE_VAULT : "read-only fallback under [R]"

    GAME_BRIDGE_APP ||..o{ OFFLINE_VAULT : "IPC [R/U] via GameBridgeOfflineProvider"
    IPHONE_HOME_SANDBOX ||--o| OFFLINE_VAULT : "contains [C/R/U] gamebridge-offline/"
    IPHONE_HOME_SANDBOX ||--|| IPHONE_LAYER_RUNTIME : "used by [R/U] libgamebridge_ios.so or libgamebridge_ios_32bit.so"
    IPHONE_LAYER_RUNTIME |o..o| BRIDGE_32BIT_RUNTIME : "32-bit iPhone reuses [Use] translator"
    IPHONE_LAYER_RUNTIME ||--o{ CRASH_REPORT_LOG : "writes [C] Download/Game Bridge/logs"

    GAME_BRIDGE_APP ||..o| BACKUP_TREE : "mirrors/restores [C/R/U/D] via SAF"
    SHARED_STORAGE_DRIVE ||..o{ BACKUP_TREE : "copied to [C/R] Games/ + Games.txt"
    CONVERTED_ANDROID_APK ||..o{ BACKUP_TREE : "saved to [C/R] package/ + vault.bin"
    IPHONE_HOME_SANDBOX ||..o{ BACKUP_TREE : "saved to [C/R] ios/name/save/"
```

### 1.2 Cross-Process Data Boundaries

```mermaid
flowchart LR
    subgraph proc_app["Process: dev.braxten.gamebridge (Main App)"]
        app_ui["MainScreen / Sheets / Dialogs"]
        app_scan["Games.scan + games.json"]
        app_conv["Converter + Signing + Installer"]
        app_bak["Backups + AutoBackupJob"]
        app_upd["Updates + UpdateJob"]
        app_off["OfflineBridge + OfflineVaultArchive"]
    end

    subgraph proc_ios["Process: dev.braxten.gamebridge:ios"]
        ios_act["IosGameActivity"]
        ios_http["OfflineIosHttp (Record live HTTP)"]
        ios_native["libgamebridge_ios.so (64-bit games) or libgamebridge_ios_32bit.so (32-bit games)"]
        ios_off["gamebridge_offline (in-process)"]
    end

    subgraph proc_game["Process: Android Game (package)"]
        game_compat["LegacyCompat (initOrder MAX)"]
        game_pacer["Pacer + libgamebridge_pacer.so (64-bit)"]
        game_bridge["Stand-in .so + libarm32_bridge.so (32-bit)"]
        game_prov["GameBridgeOfflineProvider (initOrder MAX-1)"]
        game_off["Offline.java + gamebridge_offline"]
    end

    subgraph storage["On-Phone and External Storage"]
        disk_shared[("Shared storage: Game Bridge/ and Android/obb/")]
        disk_app[("App filesDir: games.json, icons/, ios/, game-settings/")]
        disk_game[("Game filesDir: gamebridge-offline/, ExpansionPrefs")]
        disk_saf[("SAF Backup Folder: Game Bridge/")]
        net_live(("Real Game Servers"))
    end

    app_scan <-->|"Read game files / cache"| disk_shared
    app_scan <-->|"Write/read games.json"| disk_app
    app_conv -->|"Spawn libapkconvert.so + sign + install"| proc_game
    app_bak <-->|"Stream apks, obbs, saves, Games/"| disk_saf
    app_bak <-->|"Read/swap iOS homes"| disk_app

    app_off <-->|"Cert-pinned ContentProvider call() + openFile()"| game_prov
    app_off <-->|"Direct file read/write"| disk_app

    app_ui -->|"Intent extra: app folder path"| ios_act
    ios_act <-->|"JNI: surface, touch, sensors, settings, pipe"| ios_native
    ios_native <-->|"Documents, Library, Caches, logs"| disk_app
    ios_native <--> ios_off
    ios_off <-->|"gamebridge-offline/"| disk_app
    ios_native <-->|"Record mode JNI HTTP"| ios_http
    ios_http <-->|"HTTP/HTTPS"| net_live

    game_prov <--> game_off
    game_bridge <--> game_off
    game_pacer <--> game_off
    game_off <-->|"index.bin, blobs/, config.json, state/"| disk_game
    game_compat -->|"Seed OBB names"| disk_game
    game_off <-->|"Record mode / crawler"| net_live
```

---

## 2. Phone App, Storage & Settings (`android/`)

### 2.1 Phone App ERD

```mermaid
erDiagram
    STORAGE_ROOT ||--o{ SHARED_GAME_FILE : "contains"
    STORAGE_ROOT {
        string path PK "Internal root or SD/USB volume"
        string display_name "Phone or volume name"
        string uuid "Nullable volume UUID for backup copy name"
    }

    SHARED_GAME_FILE {
        path file_path PK "Game Bridge/Android, /iPhone, /Originals, or Download"
        enum kind "apk | xapk | apkm | apks | ipa | app_dir | obb | zip"
        long length "Bytes"
        long modified "Last modified epoch ms"
    }

    GAMES_JSON ||--o{ GAME_RECORD : "stores games[] and originals[]"
    GAMES_JSON ||--o{ SEEN_ENTRY : "stores seen[] file-stat cache"
    GAMES_JSON {
        path file_path PK "filesDir/games.json"
        long app "App lastUpdateTime; invalidates seen[] on update"
    }

    SEEN_ENTRY |o--o| GAME_RECORD : "caches parsed result"
    SEEN_ENTRY {
        path path PK "Scanned file path"
        long length "Cached size in bytes"
        long modified "Cached mtime ms"
    }

    GAME_RECORD |o--o| ICON_PNG : "references icon filename"
    GAME_RECORD |o--o| DATA_SOURCE : "matches looseData"
    GAME_RECORD |o--o| KNOWN_DATA : "verified against SHA-256"
    GAME_RECORD |o--o| APP_ISSUE : "carries detected blocker"
    GAME_RECORD {
        string state_key PK "packageName, ios:path, or ipa:path"
        path file "Nullable path if installed without file"
        string place "Human-readable folder label"
        string label "Display name (or custom iPhone rename)"
        string package_name "Android package or CFBundleIdentifier"
        long version_code "Android versionCode (0 for iPhone)"
        enum action "Convert | Install | PlayIphone | UnpackIphone"
        string data_file "Expected main.ver.pkg.obb name or null"
        list copies "Duplicate APK/bundle file paths"
        list other_data "Extra matching OBB file paths"
    }

    ICON_PNG {
        string file_name PK "filesDir/icons/UUID.png (hashed path+ver+pixels)"
        bytes png_data "Lossless PNG bitmap"
    }

    DATA_SOURCE {
        path file PK "Loose .obb or enclosing .zip"
        string entry "Zip entry name or null"
        string name "OBB file name"
        long size "Uncompressed byte size"
    }

    KNOWN_DATA {
        string obb_name PK "e.g. main.253.com.ubisoft.assassin.pirates.obb"
        long size "Expected exact byte size"
        string sha256 "Expected SHA-256 hex"
    }

    APP_ISSUE {
        string summary "Short blocker headline"
        string detail "Detailed incompatibility explanation"
    }

    GAME_RECORD ||..o| CONVERSION_CARD_STATE : "tracked live in Conversions.states"
    CONVERSION_CARD_STATE {
        string state_key PK "Matches Game.stateKey"
        enum status "Working | Done | Failed | OtherCopy"
        int percent "0..100 progress"
        string text "Current converter step line"
    }

    GAME_RECORD |o..o| GAME_SETTINGS_FILE : "iPhone switches by bundleId"
    GAME_SETTINGS_FILE {
        string bundle_id PK "filesDir/game-settings/bundleId"
        bool anim_lead "anim_lead=0|1 (env IOS_ANIM_LEAD)"
    }

    GAME_RECORD |o..o| IPHONE_HOME_DIR : "unpacked iPhone active saves"
    IPHONE_HOME_DIR |o..o| IPHONE_RESET_DIR : "Reset progress moves to undo slot"
    IPHONE_HOME_DIR |o..o| IPHONE_REPLACED_DIR : "Restore moves previous saves aside"
    IPHONE_HOME_DIR {
        string home_name PK "filesDir/ios/appNameWithoutExt"
        path documents "Documents/"
        path library "Library/ (Preferences, keychain, device-id, Caches)"
        path tmp "tmp/"
        path offline_vault "gamebridge-offline/"
    }

    IPHONE_RESET_DIR {
        string home_name PK "filesDir/ios-reset/name (one undo copy)"
    }

    IPHONE_REPLACED_DIR {
        string home_name PK "filesDir/ios-replaced/name (pre-restore copy)"
    }

    PREFS_CONVERTER {
        string pref_file PK "SharedPrefs: converter"
        int oldest_target_sdk "Min targetSdkVersion learned from Android"
    }

    PREFS_HIDDEN_GAMES {
        string pref_file PK "SharedPrefs: hidden_games"
        list hidden_state_keys "Set of hidden Game.stateKey strings"
    }

    PREFS_OFFLINE_AUTO_SWITCH {
        string pref_file PK "SharedPrefs: offline_auto_switch"
        list auto_switched_games "Fallback set for older converted APKs"
        list keep_recording_games "Manual Record opt-out set"
    }

    PREFS_IPHONE_NAMES {
        string pref_file PK "SharedPrefs: iphone-names"
        string bundle_id FK "Key = CFBundleIdentifier"
        string custom_name "Value = user rename"
    }

    PREFS_IPHONE_APPS {
        string pref_file PK "SharedPrefs: iphone-apps"
        list declined "Launcher package names user cancelled"
    }

    PREFS_MOVED_FOLDERS {
        string pref_file PK "SharedPrefs: moved-folders"
        string old_path PK "Previous .app folder path"
        string new_path "Current .app folder path (up to 7 redirects)"
    }

    SIGNING_KEY ||..o{ IPHONE_LAUNCHER_APP : "signs v1/v2"
    SIGNING_KEY {
        string alias PK "gamebridge-games (AndroidKeyStore) or assets/debug.keystore"
        string algorithm "RSA 2048 PKCS#1 (SHA-256 + SHA-1)"
        string cert_sha256 "Exported via existingCertificateDigests()"
    }

    IPHONE_LAUNCHER_APP {
        string package_name PK "dev.braxten.gamebridge.iphone.sanitizedId"
        string game_folder "meta-data dev.braxten.gamebridge.game"
        string stamp "meta-data dev.braxten.gamebridge.stamp (24-hex SHA-256)"
        bytes adaptive_icon "432x432 PNG from game icon (template APK provides fallback)"
    }

    GAME_RECORD |o..o| IPHONE_LAUNCHER_APP : "optional home-screen wrapper"
    PREFS_IPHONE_NAMES |o..o| GAME_RECORD : "overrides label [R]"
    PREFS_HIDDEN_GAMES }o..o{ GAME_RECORD : "filters Games tab [R]"
    PREFS_OFFLINE_AUTO_SWITCH }o..o{ GAME_RECORD : "controls Record->Offline [R/U]"
    PREFS_MOVED_FOLDERS }o..o| IPHONE_LAUNCHER_APP : "resolves old app path [R]"
```

### 2.2 Created / Read / Updated / Used Table (`android/`)

| Data Store / Entity | Storage | Exact Location | Format | Created / Updated By | Read / Used By | Cleanup / Delete |
|---|---|---|---|---|---|---|
| Shared game folders | Disk (shared) | `<drive>/Game Bridge/{Android,iPhone,Originals}/` | Folders of APK/bundle/`.ipa`/`.app`/`.obb` | User downloads; `GameFolders.kt` (Move all); `GameIphone.kt` (`unpackIpa`) | `Games.scan`, `Converter`, `Backups`, `OpenIphoneGame`, `IosGameActivity` | User card delete; stale `.unpack-*` dirs pruned on scan |
| Android OBB folder | Disk (shared) | `<ext>/Android/obb/<package>/` | Raw `.obb` files | `Installer.copyDataFile`, `BackupRestore.restore` | `Games.dataInPlace`, `BackupWriter`, `LegacyCompat`, game process | Android deletes on game uninstall |
| Scan cache (`games.json`) | Disk (private) | `filesDir/games.json` | JSON (`games`, `originals`, `seen`, `app`) | `Games.save` (atomic `.part` rename) after `Games.scan` | `Games.saved` on startup, `Backups.backUpAutomatic` | Overwritten each scan; `seen[]` reset when app updates |
| Cached card icons | Disk (private) | `filesDir/icons/<uuid>.png` | PNG (UUID from path + version + pixels) | `Games.jsonOf` (atomic `.part` rename) | `Games.gameFrom` (`BitmapFactory.decodeFile`) | `Games.save` deletes unreferenced icon files |
| iPhone per-game settings | Disk (private) | `filesDir/game-settings/<bundleId>` | `key=0\|1\n` text lines | `GameSettings.set` (`GameDialogs.kt`) | `GameSettings.choices`, `GameSettings.env` (`IosGameActivity` -> `nativeSetSettings`) | Stays across restarts |
| iPhone active home | Disk (private) | `filesDir/ios/<appNameWithoutExt>/` | Directory (`Documents`, `Library`, `tmp`, `gamebridge-offline`) | `IosGameActivity` passes path; `bundle.rs` creates subfolders | `libgamebridge_ios.so`, `OfflineBridge`, `BackupWriter`, `GameResets` | Moved to `ios-reset/` on reset or `ios-replaced/` on restore |
| iPhone reset undo copy | Disk (private) | `filesDir/ios-reset/<name>/` | Directory snapshot | `GameResets.reset` (atomic rename from `ios/<name>`) | `GameResets.canUndo`, `GameResets.undo` (swaps via `<name>.since-reset`) | Replaced on next reset |
| iPhone pre-restore copy | Disk (private) | `filesDir/ios-replaced/<name>/` | Directory snapshot | `BackupRestore.restoreIphone` (atomic rename from `ios/<name>`) | Safety copy if restore swap fails or user needs previous saves | Replaced on next restore of same game |
| Signing key | Keystore | Owner: `assets/debug.keystore` (PKCS#12); Public: `AndroidKeyStore` alias `gamebridge-games` | RSA-2048 private key + X.509 cert chain | Generated lazily once by `Signing.phoneKey` (public builds) | `Signing.sign` (`Converter`, `IphoneApps`), `Signing.existingCertificateDigests` (offline provider cert pin) | Removed if Game Bridge is uninstalled |
| `converter` prefs | Prefs | `shared_prefs/converter.xml` | Android XML (`oldest_target_sdk`) | `Converter.rememberMinimumTarget` when Android rejects old `targetSdkVersion` | `Converter.knownMinimumTarget`, `Converter.convert`, `BackupRestore.restore` | Monotonically increases |
| `hidden_games` prefs | Prefs | `shared_prefs/hidden_games.xml` | Android XML (`hidden_state_keys` string set) | `HiddenGames.hide` / `unhide` | `HiddenGames.keys` (`MainScreen`, Move all, backups) | Entry removed on unhide |
| `offline_auto_switch` prefs | Prefs | `shared_prefs/offline_auto_switch.xml` | Android XML (`auto_switched_games`, `keep_recording_games`) | `OfflineAutoSwitch.noteUserSelectedMode`, `maybeAutoSwitchToOffline` | `OfflineAutoSwitch.isManualRecordKept`, `wasAutoSwitched` | Updated on mode changes |
| `iphone-names` prefs | Prefs | `shared_prefs/iphone-names.xml` | Android XML (`<bundleId> -> customName`) | `IphoneGames.rename` | `IphoneGames.customName` (`Games`, `IosGameActivity`) | Key removed when renamed blank |
| `iphone-apps` prefs | Prefs | `shared_prefs/iphone-apps.xml` | Android XML (`declined` string set) | `IphoneApps.setDeclined` when user cancels install prompt | `IphoneApps.update` (skips declined apps) | Cleared when user taps Install app manually |
| `moved-folders` prefs | Prefs | `shared_prefs/moved-folders.xml` | Android XML (`oldPath -> newPath`) | `Games.remember` (`GameFolders.kt`) after moving `.app` | `Games.current` (`OpenIphoneGame`, `BackupWriter`, `BackupRestore`) | Follows up to 7 redirects (8 paths incl. start) |
| `trusted-games` prefs | Prefs | `shared_prefs/trusted-games.xml` | Android XML (`canonical .app path -> SHA-256 of its CFBundleExecutable`, plus `:existing-added`) | `TrustedGames.trust` on `.ipa` unpack, game app install, Play from a card, a yes to the question; `TrustedGames.move` after moving `.app`; `trustExistingApps` once for apps and shortcuts made before the list | `OpenIphoneGame` (opens without asking only on a matching fingerprint) | Entry moved with the folder; stale entries of deleted games stay harmless |
| Scratch cache dirs | Disk (private) | `cacheDir/{convert,restore,iphone-app,inspect,inspect-data,inspect-engine}` | Temporary working folders | `Converter`, `BackupRestore`, `IphoneApps`, `GameApks` | Same callers during active job | `deleteRecursively()` in `finally` blocks |
| `Conversions` live state | Live memory | `Conversions` singleton (`Conversions.kt`) | Compose `mutableStateMapOf` + flags | `Conversions.convert`, `unpack`, `move` | `MainScreen`, `GameCards`, `Backups` (locks concurrent ops) | Process lifetime |
| `OfflineStatus` / `OfflineBadges` | Live memory | `OfflineBridge.kt`, `OfflineAutoSwitch.kt` | In-memory snapshot + poll loop (2 s) | `OfflineBridge.queryStatus` / `setMode` | `OfflineSheet`, `GameCards`, `ObserveOfflineAutoSwitch` | Refreshed on resume and poll |

### 2.3 Game Discovery, Unpack & iPhone Launch Flow

```mermaid
flowchart TD
    start["App Launch or Refresh"] --> load_cache["Games.saved: read filesDir/games.json + icons/"]
    load_cache --> show_ui["Show cached cards immediately"]
    start --> walk["Walk storage roots (skip top Android/)"]
    walk --> stat_check{"Path size + mtime in seen[]?"}
    stat_check -->|"Yes"| reuse["Reuse cached Game entry"]
    stat_check -->|"No"| parse_file["Read APK/bundle manifest, .ipa zip, or .app/Info.plist"]
    parse_file --> update_seen["Store result in seen[]"]
    reuse --> merge["Attach loose .obb/.zip, merge duplicate copies, add installed converted apps"]
    update_seen --> merge
    merge --> rename_check["Apply custom name from iphone-names prefs"]
    rename_check --> hide_filter["Split Games / Originals / Hidden (hidden_games prefs)"]
    hide_filter --> save_cache["Atomic write games.json + prune unused icons/*.png"]

    ipa_tap["User taps Unpack on .ipa"] --> stage_unpack["Extract into .name.unpack-ns staging dir"]
    stage_unpack --> verify_plist{"Info.plist exists?"}
    verify_plist -->|"Yes"| commit_app["Move to Game Bridge/iPhone/name.app + move .ipa to Originals/"]
    verify_plist -->|"No"| fail_unpack["Delete staging dir + report failure"]

    launch_icon["Home-screen Launcher app tapped"] --> read_meta["Launcher.java reads meta-data game path"]
    read_meta --> open_act["OpenIphoneGame resolves moved-folders prefs"]
    open_act --> check_ext{"Inside shared storage & ends in .app & has Info.plist?"}
    check_ext -->|"Yes"| check_trust{"trusted-games has it with the same program fingerprint?"}
    check_ext -->|"No"| toast_err["Show missing-folder toast and exit"]
    check_trust -->|"Yes, or new and the user pressed Play on its card"| start_ios["Start IosGameActivity in :ios process"]
    check_trust -->|"No"| ask_user{"Ask: Open this game?"}
    ask_user -->|"Open: trust it as it is now"| start_ios
    ask_user -->|"Cancel"| close_act["Close without opening the game"]
```

---

## 3. Backups & Restore (`android/`)

### 3.1 Backups & Restore ERD

```mermaid
erDiagram
    PREFS_BACKUPS ||--o| BACKUP_TREE : "stores persistable SAF tree URI"
    PREFS_BACKUPS {
        string pref_file PK "SharedPrefs: backups"
        uri folder "SAF document tree URI"
        string folder_name "Cached provider + display name"
        long last "Last completed backup epoch ms"
        int last_games "Backed-up game count"
        long last_size "Total backed-up bytes"
        bool auto_enabled "Default true"
        int auto_days "1, 3, or 7 (JobScheduler ID 4201)"
    }

    BACKUP_FINGERPRINTS {
        path file_path PK "filesDir/backup-fingerprints.txt"
        long size "Cached file size"
        long modified "Cached mtime ms"
        string sha256 "64-hex SHA-256"
        path source_path UK "One line per local file"
    }

    BACKUP_TREE ||--o{ ANDROID_GAME_BACKUP : "Game Bridge/package/"
    BACKUP_TREE ||--o{ IPHONE_GAME_BACKUP : "Game Bridge/ios/name/"
    BACKUP_TREE ||--o{ DRIVE_MIRROR : "Games/ or Games on uuid/"
    BACKUP_TREE ||--o{ DRIVE_MIRROR_INDEX : "Games.txt or Games on uuid.txt"
    BACKUP_TREE {
        uri tree_uri PK "User-picked WebDAV, Drive, or USB tree"
        string top_folder "Game Bridge"
    }

    ANDROID_GAME_BACKUP ||--|| BACKUP_INFO_TXT : "info.txt (written last = commit marker)"
    ANDROID_GAME_BACKUP ||--o| BACKUP_ICON_PNG : "icon.png"
    ANDROID_GAME_BACKUP ||--|{ BACKUP_APK_FILE : "apk/base.apk + splits"
    ANDROID_GAME_BACKUP ||--o{ BACKUP_OBB_FILE : "obb/*.obb"
    ANDROID_GAME_BACKUP ||--o| BACKUP_VAULT_BIN : "offline/vault.bin (GBVEXPT1)"
    ANDROID_GAME_BACKUP ||--o{ BACKUP_LEGACY_COPY : "legacy original/* (pruned after mirror)"
    ANDROID_GAME_BACKUP {
        string package_name PK "Folder name under Game Bridge/"
    }

    IPHONE_GAME_BACKUP ||--|| BACKUP_INFO_TXT : "info.txt (kind=iphone)"
    IPHONE_GAME_BACKUP ||--o| BACKUP_ICON_PNG : "icon.png"
    IPHONE_GAME_BACKUP ||--|{ BACKUP_SAVE_FILE : "save/Documents, Library, gamebridge-offline"
    IPHONE_GAME_BACKUP ||--o{ BACKUP_LEGACY_COPY : "legacy app/* (pruned after mirror)"
    IPHONE_GAME_BACKUP {
        string home_name PK "Folder name under Game Bridge/ios/"
    }

    BACKUP_INFO_TXT {
        string kind "null for Android, iphone for iOS"
        string package_name "Android package or CFBundleIdentifier"
        string label "Display label"
        long version_code "Android versionCode"
        string version_name "Android versionName"
        long installed "Android lastUpdateTime"
        string original "Android original file path"
        string name "iPhone homeName"
        string place "iPhone .app path"
        long saved "iPhone backup timestamp ms"
        map files "file=size relPath lines"
        map hashes "hash=sha256 relPath lines"
    }

    BACKUP_ICON_PNG {
        string name PK "icon.png"
        bytes png_data "Lossless PNG icon"
    }

    BACKUP_APK_FILE {
        string rel_path PK "apk/{name}.apk"
        long size "Byte length"
        string sha256 "Verified on incremental sync & restore"
    }

    BACKUP_OBB_FILE {
        string rel_path PK "obb/{name}.obb"
        long size "Byte length"
        string sha256 "Verified against Android/obb/"
    }

    BACKUP_VAULT_BIN {
        string rel_path PK "offline/vault.bin"
        string magic "GBVEXPT1 v1"
        long size "Streamed bytes"
        string sha256 "Verified on commit_import"
    }

    BACKUP_SAVE_FILE {
        string rel_path PK "save/{rel} (excludes Library/Caches and *.tmp)"
        long size "Byte length"
        string sha256 "Always hashed fresh (never cached)"
    }

    BACKUP_LEGACY_COPY {
        string rel_path PK "original/* or app/*"
        long size "Removed once Games/ mirror matches hash"
    }

    DRIVE_MIRROR ||--o{ MIRROR_ENTRY : "mirrors local Game Bridge/"
    DRIVE_MIRROR {
        string folder_name PK "Games or Games on {uuid}"
    }

    MIRROR_ENTRY {
        string rel_path PK "Single file or {name}.app.zip (uncompressed)"
        long size "Bytes on backup storage"
        string sha256 "File or zip SHA-256"
        string bundle_sha256 "Sorted content hash for .app.zip"
    }

    DRIVE_MIRROR_INDEX ||--o{ MIRROR_ENTRY : "indexes"
    DRIVE_MIRROR_INDEX {
        string file_name PK "Games.txt or Games on {uuid}.txt"
        map files "size sha256 relPath lines"
        map bundles "bundle sha256 relPath.app.zip lines"
        bool finished "Trailing 'finished' line marks complete mirror"
    }

    BACKUP_INFO_TXT ||..o| SAVED_GAME : "parsed by Backups.list()"
    SAVED_GAME {
        string key PK "packageName or ios:homeName"
        string label "Shown in Restore dialog"
        long size "Total bytes in info.txt"
        uri folder "SAF document URI"
    }

    RESTORE_STATE ||--|{ SAVED_GAME : "restores selected queue"
    RESTORE_STATE {
        int index "0-based active game index"
        int current_percent "0..100 progress"
        map items "SavedGame.key -> Waiting|Working|Done|Failed|Stopped"
        bool running "True while active"
        bool stopping "Cancel requested"
    }

    BACKUP_FINGERPRINTS }o..o{ MIRROR_ENTRY : "skips unchanged reads [R/U]"
```

### 3.2 Created / Read / Updated / Used Table (Backups)

| Data Store / Entity | Storage | Exact Location | Format | Created / Updated By | Read / Used By | Commit Safety / Cleanup |
|---|---|---|---|---|---|---|
| `backups` prefs | Prefs | `shared_prefs/backups.xml` | Android XML (`folder`, `folder_name`, `last*`, `auto_*`) | `Backups.setFolder`, `setAutoEnabled`, `setAutoDays`, `backUp`, `backUpAutomatic` | `Backups.folder`, `syncAutoBackup` (JobScheduler ID `4201`, unmetered Wi-Fi + battery not low) | Survives reboot (`setPersisted(true)`) |
| `updates` prefs | Prefs | `shared_prefs/updates.xml` | Android XML (`enabled`, `ready_version`, `tried_version`, `refused_version`) | `Updates` | `Updates.start`, `UpdateJob` (JobScheduler IDs `4202` daily check, `4203` install) | `ready_version` goes once that version is installed |
| Downloaded app update | Disk (private) | `filesDir/updates/<version>.apk` (`.part` while downloading) | APK, checked against the release's SHA-256 | `Updates.check` | `Updates.installNow`, `installUnattended` | Deleted on the first start after the update |
| Local hash cache | Disk (private) | `filesDir/backup-fingerprints.txt` | Text lines: `<size> <mtime> <sha256> <path>` | `Fingerprints.learn` + `save` (atomic `.part` rename in `finally`) | `Backups.fingerprint`, `bundleFingerprint` (skipped when `fresh=true`, e.g. iOS saves) | Prunes paths that no longer exist on save |
| Per-game manifest (`info.txt`) | Disk (SAF) | `<tree>/Game Bridge/<pkg>/info.txt` and `ios/<name>/info.txt` | `key=value` header + `file=` + `hash=` lines | `BackupWriter.writeInfo` (deleted *before* modifying files, written *last*) | `BackupFolder.list`, `BackupWriter`, `BackupRestore` | Missing `info.txt` = incomplete backup, hidden from Restore |
| Android game APK & OBB copies | Disk (SAF) | `<tree>/Game Bridge/<pkg>/{apk,obb}/*` | Raw APK and OBB files | `BackupWriter.backUpAll` (copies only when SHA-256 differs) | `BackupRestore.restore` (verifies SHA-256; raises `targetSdk` if needed) | Stale files deleted after copying new ones |
| Android offline vault copy | Disk (SAF) | `<tree>/Game Bridge/<pkg>/offline/vault.bin` | `GBVEXPT1` binary stream | `OfflineBridge.exportAndroidVaultToDocument` via `GameBridgeOfflineProvider` | `BackupRestore.restore` -> `OfflineBridge.importAndroidVaultFromDocument` | Replaced every backup when vault has entries or mode != Off |
| iPhone save tree | Disk (SAF) | `<tree>/Game Bridge/ios/<name>/save/*` | Plain file tree (`Documents/`, `Library/` excl. `Caches/`, `gamebridge-offline/` excl. `*.tmp`) | `BackupWriter.backUpAll` (`fresh=true` re-hashes every time) | `BackupRestore.restoreIphone` (stages in `ios/<name>.restoring`) | Deleted saves removed from backup folder |
| Drive mirror & index | Disk (SAF) | `<tree>/Game Bridge/Games/` + `Games.txt` (or `... on <uuid>`) | Uncompressed `<name>.app.zip` bundles + single files; index text | `BackupWriter.mirror` (checkpoints every 30 s; appends `finished` when complete) | `BackupRestore.inCopy`, `BackupWriter.removeOldCopies` | Old unpacked `.app` folders removed *after* `finished` is written |
| `RestoreState` & `Backups.progress` | Live memory | `Backups` singleton (`Backups.kt`) | Compose observable state | `BackupWriter.backUpAll`, `BackupRestore.restoreAll` | `BackupSheet`, `RestoreDialog`, `AutoBackupJob` | Cleared when run or dialog ends |

### 3.3 Incremental Backup & Verified Restore Flow

```mermaid
flowchart TD
    subgraph backup_flow["Backup Flow (Manual or AutoBackupJob 4201)"]
        b_start["Build Plan list: installed converted APKs + iOS homes with saves"] --> b_walk["Walk each drive's Game Bridge/ folder (.app -> .app.zip Bundle)"]
        b_walk --> b_hash["Compare local SHA-256 (backup-fingerprints.txt; fresh for iOS saves) against info.txt"]
        b_hash --> b_changed{"Any file changed or Android vault present?"}
        b_changed -->|"Yes"| b_del_info["Delete old info.txt first (prevent half-written commit)"]
        b_changed -->|"No"| b_skip["Reuse recorded hashes"]
        b_del_info --> b_copy["Stream changed APK/OBB/save files + offline/vault.bin"]
        b_copy --> b_prune["Remove obsolete files + write icon.png + write info.txt last"]
        b_skip --> b_mirror
        b_prune --> b_mirror["Mirror drive Game Bridge/ into Games/ (checkpoint Games.txt every 30s)"]
        b_mirror --> b_finish["Write 'finished' line in Games.txt, delete replaced .app dirs + verified legacy copies"]
        b_finish --> b_save_fp["Save backup-fingerprints.txt + update backups prefs"]
    end

    subgraph restore_flow["Restore Flow (Android & iPhone)"]
        r_start["Read info.txt + verify safe relative paths"] --> r_kind{"Android or iPhone?"}
        r_kind -->|"Android"| r_apk["Download apk/* to cacheDir/restore with SHA-256 check"]
        r_apk --> r_sdk{"targetSdk below phone minimum?"}
        r_sdk -->|"Yes"| r_raise["Run libapkconvert.so --raise-target + re-sign"]
        r_sdk -->|"No"| r_inst["Install APK(s) via Installer"]
        r_raise --> r_inst
        r_inst --> r_obb["Copy obb/* to Android/obb/package (skip matching SHA-256)"]
        r_obb --> r_vault["If offline/vault.bin: stream to /vault/import + commit_import(sha256)"]
        r_vault --> r_orig["Restore missing original APK from Games/ mirror"]

        r_kind -->|"iPhone"| r_stage["Download save/* to filesDir/ios/name.restoring"]
        r_stage --> r_app["If .app missing: extract .app.zip from Games/ mirror"]
        r_app --> r_kill["Kill :ios process so saves cannot race"]
        r_kill --> r_swap["Atomic rename: ios/name -> ios-replaced/name, .restoring -> ios/name"]
    end
```

---

## 4. Offline Play Engine, Vault, Packs & Storm8 (`offline_engine/`, `offline/`, `src/offline_servers/`)

Shared crate `gamebridge-offline` runs identically inside 32-bit Android (`src/offline_servers/jni.rs`), 64-bit Android (`pacer/src/offline_jni.rs`), and iPhone (`ios/src/loader/`). Every game's writable vault lives at `<filesDir>/gamebridge-offline/` (or `<ios_home>/gamebridge-offline/`).

### 4.1 Offline Engine & Storm8 ERD

```mermaid
erDiagram
    OFFLINE_ENGINE ||--|| VAULT_CONFIG : "holds RwLock (config.json)"
    OFFLINE_ENGINE ||--|| VAULT : "holds RwLock (index.bin + blobs/)"
    OFFLINE_ENGINE ||--o| LEGACY_PACK : "optional read-only GBOFFLN1"
    OFFLINE_ENGINE ||--|| CRAWL_QUEUE : "holds Mutex (crawl_queue.json)"
    OFFLINE_ENGINE ||--|| DIAGNOSTICS_STORE : "holds Mutex (diagnostics.json)"
    OFFLINE_ENGINE ||--o{ FAMILY_SERVER : "lazy per-host stand-in map"
    OFFLINE_ENGINE {
        path vault_folder PK "filesDir/gamebridge-offline"
        u8 global_mode "AtomicU8: 0=Off, 1=Record, 2=Offline"
        string build_id "From EngineOptions (versionCode or empty on iOS)"
        path apk_path "Optional path for APK asset dedup scan"
    }

    VAULT_CONFIG ||--o{ HOST_ROUTE : "host_routes map"
    VAULT_CONFIG {
        path file_path PK "gamebridge-offline/config.json (version=1)"
        enum mode "off | record | offline"
        string game_family "Nullable e.g. storm8"
        string build_id "Game version code"
        path apk_path "Nullable APK path"
        bool network_reminder_pending "Prompt to revoke internet on GrapheneOS"
        bool auto_offline_disabled "True if user manually re-enabled Record"
        bool auto_switched_offline "True if switched automatically"
        i64 updated_at "Unix seconds"
    }

    HOST_ROUTE {
        string host PK "Lowercase hostname"
        enum kind "family | files | replay | block"
        string argument "Family id (storm8) or folder prefix"
    }

    VAULT ||--o{ VAULT_ENTRY : "stores in index.bin (GBVAULT1 v1 + SHA-256)"
    VAULT {
        path index_path PK "gamebridge-offline/index.bin"
        string magic "GBVAULT1 (version=1, u32 len, JSON, 32B SHA-256)"
        u64 quota_bytes "MAX_TOTAL_VAULT_BYTES = 4 GiB (record/crawl only)"
    }

    VAULT_ENTRY }o--o| BLOB_FILE : "FK blob_sha256 (empty body has no file)"
    VAULT_ENTRY {
        string method PK "Normalized HTTP method"
        string origin PK "scheme://host:port"
        string host "Lowercase host"
        string normalized_path PK "Normalized request path"
        string canonical_query PK "Sorted query string"
        list vary_headers PK "Extracted Vary (name,value) pairs"
        string body_fingerprint PK "Optional request body SHA-256 hex"
        string build_id PK "Game build id"
        u16 status "HTTP response status"
        list headers "Stored response headers"
        string original_encoding "Original Content-Encoding"
        string blob_sha256 FK "64-hex SHA-256 of raw response bytes"
        u64 blob_size "Bytes (64 MiB cap on record/crawl)"
        i64 recorded_at "Unix seconds"
    }

    BLOB_FILE {
        string sha256 PK "gamebridge-offline/blobs/{64-hex-sha256}"
        bytes raw_body "Immutable deduplicated bytes as server sent"
    }

    CRAWL_QUEUE ||--o{ CRAWL_ITEM : "items[] (cap 50,000)"
    CRAWL_QUEUE {
        path file_path PK "gamebridge-offline/crawl_queue.json (version=1)"
        bool apk_scanned "True after APK zip entries scanned"
    }

    CRAWL_ITEM |o..o| VAULT_ENTRY : "Done item populates vault by URL"
    CRAWL_ITEM {
        string url PK "Absolute asset URL"
        string source_catalog "Catalog response URL where discovered"
        bool optional "True for optional art"
        enum status "Pending | Done | AlreadyInApk | ServerGone | FailedRetryable"
        u32 attempts "Fetch attempt count"
        u16 last_status_code "Last HTTP code"
        string last_error "Last transport error"
    }

    DIAGNOSTICS_STORE ||--o{ DIAGNOSTIC_ISSUE : "issues[] (cap 64)"
    DIAGNOSTICS_STORE {
        path file_path PK "gamebridge-offline/diagnostics.json (version=1)"
        int missing_requests "Counter"
        int unsupported_methods "Counter"
        int unsupported_events "Counter"
        int skipped_dexes "Counter"
        int locked_connections "Counter"
        enum readiness "not_configured | ready | playable_missing_optional_art | blocked"
    }

    DIAGNOSTIC_ISSUE {
        enum kind PK "missing_file | unsupported_api_method | unsupported_change_event | skipped_dex | locked_encrypted_connection | unsupported_webview_feature | server_gone"
        string target PK "Host/path, dex name, or storm8 token"
        string detail "Plain explanation"
        bool blocking "Blocks ready state when true"
        i64 timestamp "Unix seconds"
    }

    LEGACY_PACK ||--|{ PACK_FILE_ENTRY : "indexes by relative path"
    LEGACY_PACK {
        path file_path PK "nativeLibraryDir/libarm32_bridge_offline.so"
        string magic "GBOFFLN1 (u32 count + index + raw bytes)"
        string routes_file "pack.txt (host handler [argument])"
    }

    PACK_FILE_ENTRY {
        string name PK "Forward-slash path (e.g. storm8/login.json)"
        u64 offset "Byte offset from pack start"
        u64 size "Byte length"
    }

    VAULT_EXPORT_BUNDLE ||..|| VAULT : "serializes entire folder tree"
    VAULT_EXPORT_BUNDLE {
        string magic "GBVEXPT1 (v1, u32 file_count)"
        path staging_export "cacheDir/vault-export-staging.bin"
        path staging_import "cacheDir/vault-import-staging.bin"
    }

    FAMILY_SERVER ||--|| STORM8_CATALOG : "parsed from login response"
    FAMILY_SERVER ||--o| STORM8_FARM_STATE : "persists state/{host}.json"
    FAMILY_SERVER {
        string host PK "Lowercase API host"
        string family_id "storm8"
        string system_data_version "Controls resending items/quests/slots"
        int tile_size "Default 120"
    }

    STORM8_CATALOG ||--o{ STORM8_ITEM : "gameData.items"
    STORM8_CATALOG {
        map mastery "itemId -> Reward[]"
        map quests "questId -> Reward"
        map ensembles "ensembleId -> Ensemble"
        list levels "levelSchedule XP thresholds"
        int cash_per_bundle "Gems-to-coins ratio"
        int favors_per_bundle "Bundle favor cost"
    }

    STORM8_ITEM {
        i64 id PK "Item id"
        string name "Item display name"
        i64 cost "Coin cost"
        i64 favor_cost "Gem cost"
        i64 income "Harvest coins"
        i64 maturity "Growth duration"
        i64 flags "Bit 8 = storable"
        list parts "Building (partId, qty) list"
    }

    STORM8_FARM_STATE ||--o{ STORM8_CELL : "serializedCells (; separated)"
    STORM8_FARM_STATE {
        path file_path PK "gamebridge-offline/state/{host}.json"
        map user_info "cash, level, favorAmount, experience, serverTime"
        i64 version "Last applied changeEventVersion (dedup retries)"
        i64 width "Board width"
        i64 height "Board height"
        map stored_items "itemId -> count + lastStoredTime"
        map user_item_mastery "itemId -> level + progress"
        map user_ensemble_mastery "ensembleId -> level + progress"
    }

    STORM8_CELL {
        i64 x "Grid X"
        i64 z "Grid Z"
        i64 item_id FK "References Storm8 Item"
        i64 start_time "Plant/build start Unix time"
        i64 flags "1=WATERED, 2=FERTILIZED, 256=UNDER_CONSTRUCTION"
        i64 secondary_item_id "Secondary item"
        i64 state "Cell state"
    }

    DOWNLOAD_FILE {
        path file_path PK "gamebridge-offline/downloads/{id}-{name}"
        long id "Starts at 900001 in OfflineDownloadManager"
    }
    OFFLINE_ENGINE ||..o{ DOWNLOAD_FILE : "included in GBVEXPT1 exports"

    SYNTHETIC_NET_STATE {
        map host_to_ip "Synthetic 198.18.0.0/15 mappings (memory only)"
        map sockets "AF_UNIX socketpair responders (64 KiB hdr / 16 MiB body)"
        map tls_sessions "SSL* -> TlsStreamSession (native_http.rs)"
        map curl_sessions "CURL* -> CurlEasySession (native_http.rs)"
    }
    OFFLINE_ENGINE ||..o| SYNTHETIC_NET_STATE : "feeds socket/TLS/curl replay"
```

### 4.2 Created / Read / Updated / Used Table (Offline Engine)

| Data Store / Entity | Storage | Exact Location | Format | Created / Updated By | Read / Used By | Cleanup / Quotas |
|---|---|---|---|---|---|---|
| `index.bin` | Disk (private) | `<vault>/index.bin` | `GBVAULT1` header + JSON array + 32B SHA-256 | `Vault::store_exchange`, `store_crawled_asset`, `import_bundle` (atomic write) | `Vault::open`, `matching::match_vault`, `Storm8Factory::create`, `status_json` | Rewritten whole on upsert; no per-entry delete; 4 GiB total blob quota applies to record/crawl (not archive import) |
| `blobs/<sha256>` | Disk (private) | `<vault>/blobs/<64-hex>` | Raw response body bytes (kept as sent, incl. compression) | `Vault::write_blob_if_missing` (skipped if `blob_size == 0` or same size exists) | `matching::materialize_response`, `Storm8Factory::create` | Deduplicated by SHA-256; replaced only on whole-vault import; 64 MiB single-body cap applies to record/crawl (not import) |
| `config.json` | Disk (private) | `<vault>/config.json` | Pretty JSON (`version: 1`) | Rust `OfflineEngine` (`set_mode_with_options`, `try_auto_switch_offline`, `record_exchange`, `set_host_route`); iOS: `OfflineBridge.writeLocalVaultMode` | `VaultConfig::load`; `Offline.readQuickMode` (fast 64 KiB plain-Java substring scan); `OfflineBridge.readLocalVaultStatus` | Atomic `.tmp` rename |
| `crawl_queue.json` | Disk (private) | `<vault>/crawl_queue.json` | Compact JSON (`version: 1`, `apk_scanned`, `items[]`) | `OfflineEngine::record_exchange` (`parse_catalog_urls`), `scan_apk`, `report_crawl_result`, `retry_failed` | `OfflineEngine::pop_crawl_batch` -> `OfflineCrawler.runCrawlerLoop`, `status_json` | Capped at `50,000` items |
| `diagnostics.json` | Disk (private) | `<vault>/diagnostics.json` | Pretty JSON (`version: 1`, counters, `issues[]`) | `OfflineEngine::record_diagnostic`, `Offline.recordSkippedDexMetadata` (`offline_skipped_dex` meta-data) | `DiagnosticsStore::readiness`, `status_json`, `OfflineBridge.kt` | Cleared when switching into `Record`; capped at `64` unique `(kind, target)` items |
| `state/<host>.json` | Disk (private) | `<vault>/state/<host>.json` | Compact JSON (login-shaped `userInfo`, `board`, `storedItems`, masteries) | `storm8::Server::save` (atomic) on `login` or change to `(version, cash, favor, width, stored, user)` | `storm8::Server::load` on first host request | Corrupt file renamed to `<host>.broken-<now>.json` and reset to new player |
| `downloads/<id>-<name>` | Disk (private) | `<vault>/downloads/` | Raw downloaded files | `OfflineDownloadManager` (or requested destination path) | Game process (`DownloadManager` shim), `collect_vault_files` | Included in `GBVEXPT1` exports |
| Export/Import staging | Disk (private) | `cacheDir/vault-{export,import}-staging.bin` | `GBVEXPT1` v1 stream (64 KiB chunks) | `GameBridgeOfflineProvider.openFile` (`/vault/export` or `/vault/import`) | `OfflineBridge` export/import + `Offline.importVault` | Deleted by `cleanup_export`, `commit_import`, or `cancel_import`; temp dirs `.gamebridge-offline-{import,previous}-<ts>` |
| Legacy offline pack | Disk (private) | `nativeLibraryDir/libarm32_bridge_offline.so` | `GBOFFLN1` binary container (no checksum) with `pack.txt` | PC converter `converter/src/offline.rs::pack_folder` (`--offline-pack`) | `OfflineEngine::open`, `answer` (`Files` fallback), `Storm8Factory::create`, `Offline.init` | Read-only; vault routes override `pack.txt` |
| Synthetic network & TLS maps | Live memory | `socket_http.rs`, `native_http.rs`, `OfflineSockets.java`, `OfflineDownloadManager.java` | HashMaps (`198.18.0.0/15`, `SSL*`, `CURL*`, download IDs) | Socket/DNS/TLS/curl/Java hooks | Active replay/record sessions | Process lifetime; socketpair caps 64 KiB headers / 16 MiB body |

### 4.3 `GameBridgeOfflineProvider` Cross-Process Contract

Authority: `<package>.gamebridge.offline` (`android:exported="true"`, `initOrder = Integer.MAX_VALUE - 1`). Every call enforces caller identity: either same UID, or package `dev.braxten.gamebridge` signed with a SHA-256 certificate digest matching `<meta-data android:name="dev.braxten.gamebridge.offline_cert">` (falling back to the game's own signing cert for dev conversions). Standard CRUD (`query`, `insert`, `delete`, `update`) are no-op stubs.

| Entrypoint | Method / URI | Input | Output / Side Effect |
|---|---|---|---|
| `call()` | `status` | none | Returns `json`, `crawler_running`, `game_open` |
| `call()` | `diagnostics` | none | Returns `json` only |
| `call()` | `set_mode` | `off` \| `record` \| `offline` + `manual`, `auto_switched` | Updates `config.json`; clears diagnostics & starts crawler on `record`; pauses crawler otherwise |
| `call()` | `dismiss_reminder` | none | Sets `network_reminder_pending = false` |
| `call()` | `start_crawl` / `pause_crawl` / `retry_crawl` | none | Controls `OfflineCrawler` or resets `FailedRetryable` items to `Pending` |
| `call()` | `commit_import` | 64-hex expected SHA-256 | Re-hashes `vault-import-staging.bin`; calls `Offline.importVault` only on exact match; always deletes staging file |
| `call()` | `cancel_import` / `cleanup_export` | none | Deletes import or export staging file |
| `openFile()` | `content://<auth>/vault/export` (`"r"`) | read-only descriptor | Exports vault to `vault-export-staging.bin` and streams back |
| `openFile()` | `content://<auth>/vault/import` (`"w"` / `"wt"`) | write-only descriptor | Writes incoming `GBVEXPT1` stream to `vault-import-staging.bin` |

### 4.4 Offline Request Routing, Capture & Replay Flow

```mermaid
flowchart TD
    req["Game HTTP / HTTPS / Socket / TLS / Curl Request"] --> mode{"GLOBAL_MODE atomic"}
    mode -->|"0: Off"| passthrough["Call real network directly (zero vault I/O)"]

    mode -->|"1: Record"| live_send["Send request to real server (Android net or iOS OfflineIosHttp)"]
    live_send --> priv_check{"privacy.rs filter: ad/billing host, /oauth/, secret body, status >=500/206/304, >64 MiB?"}
    priv_check -->|"Skip"| ret_live["Return live response to game"]
    priv_check -->|"Keep"| quota{"Vault <= 4 GiB?"}
    quota -->|"No"| ret_live
    quota -->|"Yes"| store["Write blobs/sha256 if new + upsert index.bin atomically"]
    store --> fp["Fingerprint response (e.g. Storm8 /api.php?method=login) -> update config.json host_routes"]
    fp --> cat["Parse catalog URLs -> enqueue in crawl_queue.json (OfflineCrawler downloads in background)"]
    cat --> ret_live

    mode -->|"2: Offline"| ad_check{"Empty or ad/tracker host or Block route?"}
    ad_check -->|"Yes"| miss_none["Return no connection (zero packets leave phone)"]
    ad_check -->|"No"| fam_check{"Route is Family (e.g. storm8)?"}
    fam_check -->|"Yes"| storm8["Load Catalog + state/{host}.json -> apply changeEvents -> save if mutated -> reply"]
    fam_check -->|"No"| match["4-tier match_vault: 1 exact, 2 any scheme/port, 3 strip volatile query keys, 4 static/Files path"]
    match -->|"Hit"| read_blob["Read blobs/sha256 -> return HTTP/1.1 bytes (same build_id, newest wins)"]
    match -->|"Miss"| pack_check{"Files route + legacy GBOFFLN1 pack hit?"}
    pack_check -->|"Yes"| ret_pack["Return embedded pack bytes"]
    pack_check -->|"No"| diag["Record missing_file in diagnostics.json (non-blocking if image ext)"]
    diag --> miss_none
```

---

## 5. Game Converter & 64-bit Frame Helper (`converter/`, `pacer/`)

### 5.1 Converter & Pacer ERD

```mermaid
erDiagram
    CLI_OPTIONS ||--|| INPUT_ARCHIVE : "opens"
    CLI_OPTIONS {
        enum command "Convert | Inspect | RaiseTarget"
        path input "Source APK or bundle (.xapk/.apkm/.apks)"
        path output "Output APK or folder (for bundles)"
        path bridge "libarm32_bridge.so"
        path standin "Stand-in .so template"
        path pacer "Optional libgamebridge_pacer.so"
        string abi "Default arm64-v8a"
        u32 min_target_sdk "Optional minimum targetSdkVersion"
        path offline_pack "Optional folder with pack.txt"
        string gamebridge_cert "Comma-separated SHA-256 cert digests"
    }

    INPUT_ARCHIVE ||--o{ BUNDLE_PIECE : "1 APK or N bundle pieces"
    INPUT_ARCHIVE ||--o{ BUNDLE_OBB : "Android/obb/* entries"
    INPUT_ARCHIVE {
        path file_path PK "Source file path"
        bool carries_game_data "True if file > 100 MiB"
        enum bits "SixtyFour | ThirtyTwo(abi) | None"
    }

    BUNDLE_PIECE ||--|| WINDOW_SLICE : "Stored in place or unlinked temp"
    BUNDLE_PIECE {
        string name PK "Unique piece file name"
        bool has_code "Has top-level classes*.dex"
        bool is_base "has_code and no manifest split attr"
    }

    WINDOW_SLICE {
        u64 start "Byte offset in zip or temp file"
        u64 len "Byte length"
    }

    BUNDLE_OBB {
        int zip_index PK "Index in outer bundle zip"
        string rel_path "Path under Android/obb/"
    }

    BUNDLE_CONTEXT ||..|{ BUNDLE_PIECE : "merged across all code pieces"
    BUNDLE_CONTEXT {
        bool uses_apache_http "Any string matches Lorg/apache/http/"
        map superclasses "class descriptor -> superclass descriptor"
        map interfaces "class descriptor -> interface descriptors[]"
        bool allow_split_offline_shims "Base has contiguous dex numbering"
    }

    ABI_FILES ||--o{ ELF_LIBRARY : "starts with 0x7fELF"
    ABI_FILES ||--o{ NON_ELF_SO : "copied verbatim"
    ABI_FILES {
        string existing_settings "Recovered on re-conversion"
        bytes existing_offline_pack "Recovered GBOFFLN1 on re-conversion"
    }

    ELF_LIBRARY |o..o| KNOWN_FIX_ENTRY : "matched by file name + SHA-256"
    ELF_LIBRARY {
        string name PK "e.g. libSparkApp.so"
        bytes elf_bytes "Original 32-bit ELF (patched if fix matches)"
        list dt_needed "Read via ELF32/64 PT_DYNAMIC"
    }

    NON_ELF_SO {
        string name PK "Non-ELF .so data blob"
        bytes raw_bytes "Copied unchanged"
    }

    KNOWN_FIX_ENTRY {
        string game "e.g. Assassin's Creed Pirates 2.9.1"
        string library PK "Target library name"
        string sha256 PK "Exact ELF SHA-256"
        list patches "(vaddr, old_bytes, new_bytes)"
        list settings "(key, value) lines -> libarm32_bridge_settings.so"
    }

    DEX_REBUILD_PLAN ||--o{ METHOD_SPEC : "appends new method_ids"
    DEX_REBUILD_PLAN {
        bool notification_channels "SDK crossing 26"
        bool background_services "SDK crossing 26"
        bool translucent_orientation "SDK crossing 27"
        bool restricted_serial "SDK crossing 23 / 29"
        bool pending_intent_flags "SDK crossing 31"
        bool exact_alarms "SDK crossing 31"
        bool receiver_export_flags "SDK crossing 34"
        bool offline_shims_enabled "Redirects network/socket/OkHttp/Apache/WebView"
        bool patch_phone_ids "Nulls TelephonyManager getters crossing 23"
    }

    METHOD_SPEC {
        string class_descriptor PK "LegacyCompat or Offline* class"
        string method_name PK "Target static shim method"
        string return_type PK "DEX type descriptor"
        list parameter_types PK "DEX parameter descriptors"
    }

    MANIFEST_MODEL {
        string package_name PK "App package"
        string split_name "Nullable split identifier"
        u32 target_sdk "Raised when < min_target_sdk"
        bool extract_native_libs "Forced true in 32-bit bridged mode"
        bool cleartext_traffic "Added when crossing SDK 28"
        bool legacy_external_storage "Added when crossing or at SDK 29"
        bool apache_http_legacy "Added if uses Apache HTTP & SDK >= 28"
        list injected_providers "Pacer, LegacyCompat, GameBridgeOfflineProvider"
        map injected_metadata "offline_cert, offline_skipped_dex"
    }

    ROUND_ICONS {
        bytes resources_arsc "Rewritten with anydpi-v26 entries (4-aligned)"
        list xml_files "res/gamebridge/round_icon_{hex}.xml"
        list switched "(old_resid, new_resid) icon swaps"
    }

    OUTPUT_APK ||--|| MANIFEST_MODEL : "contains edited AndroidManifest.xml"
    OUTPUT_APK ||--o| ROUND_ICONS : "optional adaptive icon wrapper"
    OUTPUT_APK ||--o{ INJECTED_ASSET : "bridge/standins/pacer/dex/settings/pack"
    OUTPUT_APK {
        path output_path PK "Unsigned APK (caller signs v1+v2)"
        string dropped "META-INF signatures & dir entries stripped"
    }

    INJECTED_ASSET {
        string apk_path PK "lib/{abi}/*.so or classes{N}.dex"
        int alignment "4096 (32-bit) or 16384 (64-bit) or Deflated"
        string role "bridge | standin | orig-arm32 | pacer | settings | pack | dex"
    }

    LEGACY_COMPAT ||--o| EXPANSION_PREFS : "seeds onCreate when authority ends in .obb"
    LEGACY_COMPAT {
        string authority PK "{package}.gamebridge.compat.{sdk}[.obb]"
        int lowered_sdk "Original targetSdk when crossing 24"
        string env_exported "GAMEBRIDGE_EXTERNAL_FILES_DIR"
    }

    EXPANSION_PREFS {
        string pref_file PK "SharedPrefs: ExpansionPrefs"
        string main_file_name "Highest main.{ver}.{pkg}.obb"
        string patch_file_name "Highest patch.{ver}.{pkg}.obb"
        long timestamp "Epoch seconds (written once if absent)"
    }

    PACER_RUNTIME ||--|| PACING_SETTING : "reads debug.arm32bridge.unlock.{pkg}"
    PACER_RUNTIME ||--o{ THREAD_PACING : "thread-local per render thread"
    PACER_RUNTIME ||--o| UNITY_FRAME_STATE : "if Unity lib detected"
    PACER_RUNTIME ||--|{ GOT_HOOK_SLOT : "patches ELF JUMP_SLOT/GLOB_DAT/ABS64"
    PACER_RUNTIME {
        string provider_authority PK "{package}.gamebridge.pacer"
        f32 desired_refresh_rate "Default 120.0 Hz (0 keeps game cap)"
    }

    PACING_SETTING {
        string property_name PK "debug.arm32bridge.unlock.{package}"
        f32 fps "Nullable target fps (None = 0 = keep limits)"
        u64 frame_ns "Whole screen refresh period"
    }

    THREAD_PACING {
        u64 last_frame "Instant of last eglSwapBuffers/vkQueuePresentKHR"
        u64 sleep_end "Target end of limiter sleep"
        list after_window "Last 8 post-sleep work durations"
    }

    UNITY_FRAME_STATE {
        ptr getter "UnityEngine.Application::get_targetFrameRate"
        ptr setter "Adjacent engine setter in libunity"
        ptr game_setter "Wrapped game setter if present"
        int game_asked "Last fps game asked for"
        ptr reachability_getter "Returns 2 (Wi-Fi) when Offline"
    }

    GOT_HOOK_SLOT {
        string symbol PK "21 pacing/loader/Unity + 22 socket/DNS/TLS/curl"
        ptr original_fn "Saved real function pointer"
        ptr hook_fn "Stand-in replacement"
    }
```

### 5.2 Injected APK Entries & Manifest Artifacts Table (`converter/`, `pacer/`)

| Artifact / Entity | Path / Scope | Format | Created By | Read / Used By | Condition / Notes |
|---|---|---|---|---|---|
| 32-bit bridge library | `lib/<abi>/libarm32_bridge.so` | Stored ELF64, 4096-aligned | `rewrite::rewrite` (`--bridge`) | Stand-in `.so` libraries at load | 32-bit bridged mode only (first piece with libs in bundles) |
| Stand-in wrappers | `lib/<abi>/<stem>.so` | Stored ELF64, 4096-aligned | `rewrite::rewrite` (`--standin`) | Android `System.loadLibrary` / `dlopen` | One copy per original 32-bit ELF library |
| Original 32-bit libs | `lib/<abi>/<stem>-arm32.so` | Stored ELF32, 4096-aligned | `rewrite::rewrite` (patched by `fixes::apply`) | `src/engine/elf.rs` (`find_guest_library`) | Recovered on re-conversion |
| Bridge settings file | `lib/<abi>/libarm32_bridge_settings.so` | UTF-8 `key=value\n` text | `fixes::apply` + `merge_settings` | `src/android/app.rs::game_setting` | Written only when non-empty; real `setprop` wins |
| Embedded offline pack | `lib/<abi>/libarm32_bridge_offline.so` | `GBOFFLN1` binary (4096 or 16384 aligned) | `converter/src/offline.rs::pack_folder` | `offline_engine::Pack::parse` | Preserved across re-conversions if `--offline-pack` omitted |
| 64-bit frame helper | `lib/arm64-v8a/libgamebridge_pacer.so` | Stored ELF64, 16384-aligned | `rewrite::rewrite` (`--pacer`) | `Pacer.java` static initializer -> `JNI_OnLoad` | 64-bit paced mode only |
| `pacer.dex` | `classes<N>.dex` (9,044 B) | Deflated DEX (`Pacer.java`) | `tools/build-pacer-dex.sh` -> embedded in `apk-convert` | Android runtime (`<package>.gamebridge.pacer`, `initOrder=MAX`) | Replaced idempotently if standalone |
| `compat.dex` | `classes<N>.dex` (12,896 B) | Deflated DEX (`LegacyCompat.java`) | `tools/build-compat-dex.sh` -> embedded in `apk-convert` | Android runtime (`<package>.gamebridge.compat.<sdk>[.obb]`, `initOrder=MAX`) | Requires contiguous DEX numbering; creates channel `gamebridge_default` |
| `offline.dex` | `classes<N>.dex` (78,140 B) | Deflated DEX (`offline/java/*`) | `tools/build-offline-dex.sh` -> embedded in `apk-convert` | Android runtime (`<package>.gamebridge.offline`, `initOrder=MAX-1`) | Exposes `GameBridgeOfflineProvider` + Java HTTP/socket shims |
| Adaptive icon XML & `resources.arsc` | `res/gamebridge/round_icon_<hex>.xml` + `resources.arsc` | Compiled AXML + 4-aligned resource table | `converter/src/icon.rs::round_icons` | Android launcher | Only when all configs are plain PNG/WebP/JPG below SDK 26 |
| `AndroidManifest.xml` | Root of APK | Binary AXML (strings appended only) | `manifest.rs` / `manifest_edits.rs` | Android `PackageManager`, `LegacyCompat`, `GameBridgeOfflineProvider` | Written last; sets compat flags, providers, `offline_cert`, `offline_skipped_dex` |
| `ExpansionPrefs` | Prefs (`shared_prefs/ExpansionPrefs.xml`) | Android XML (`mainFileName`, `patchFileName`, `TimeStamp`) | `LegacyCompat.seedExpansionPrefs` | Games built with Google Play expansion downloader | Only updated when missing, deleted, or newer version found |
| `stdout` line protocol & exit codes | Process pipe | `step`, `abi`, `fix`, `warn`, `missing`, `piece`, `obb`, `done`, `error`; exits `0` ok, `1` other failure, `2` bad CLI args, `3` `Already64`, `4` `No32` | `apk-convert` binary (`libapkconvert.so`) | `Converter.kt`, `GameApks.kt`, `tools/convert.sh` | Inspect adds `kind`, `data`, `download`, `bits`, `engine`, `blocker` |

### 5.3 Conversion & 64-bit Pacer Pipelines

```mermaid
flowchart TD
    in_file["Input APK or Bundle (.xapk/.apkm/.apks)"] --> cmd{"Command mode"}
    cmd -->|"--inspect"| insp["Detect bits, engine libs, expansion download, anti-cheat/packer blockers -> stdout"]
    cmd -->|"--raise-target N"| raise["Raise targetSdk + phone IDs + runtime shims + compat.dex + strip sigs -> APK"]
    cmd -->|"Convert"| open_b{"Has root AndroidManifest.xml?"}

    open_b -->|"No (Bundle)"| filter_p["Drop foreign-ABI splits; collect BundleContext + resource tables"]
    open_b -->|"Yes (APK)"| det_bits
    filter_p --> det_bits{"Detect ABI (arm64-v8a first, else armeabi-v7a / armeabi)"}

    det_bits -->|"32-bit"| read_32["Extract ELF32 (or recover *-arm32.so), check collisions, report missing imports"]
    read_32 --> apply_fix["Match known fixes by name+SHA-256 -> patch ELF + merge settings"]
    apply_fix --> rewrite_32["Pack libarm32_bridge.so, stand-ins, *-arm32.so, settings, optional pack"]

    det_bits -->|"None"| exit4["Exit code 4 (No32); bad CLI args -> 2, other failure -> 1"]
    det_bits -->|"64-bit"| check_pacer{"--pacer provided?"}
    check_pacer -->|"No"| exit3["Exit code 3 (Already64)"]
    check_pacer -->|"Yes"| rewrite_64["Keep original arm64 libs (16 KiB aligned) + inject libgamebridge_pacer.so + pacer.dex"]

    rewrite_32 --> dex_pass["Patch DEX in place (fixes 1-6, 8) + rebuild DEX with runtime & offline shims (fallback if >65K)"]
    rewrite_64 --> dex_pass
    dex_pass --> icon_pass["Build adaptive round_icon XML + rewrite resources.arsc if eligible"]
    icon_pass --> man_pass["Edit AndroidManifest.xml (targetSdk, providers, cert meta-data, compat flags) + strip META-INF"]
    man_pass --> obb_copy["If bundle: copy Android/obb/* to output/obb/"]
    obb_copy --> sign_step["Caller (Signing.kt or convert.sh) signs APK v1+v2 -> Installer"]

    sign_step -.->|"64-bit launch"| pacer_init["Pacer static init -> System.loadLibrary -> dl_iterate_phdr GOT patch + watcher thread"]
    pacer_init --> pacer_run["Pacer.onCreate reads targetRefreshRate -> 120 Hz window, shorter sleeps, Unity cap, socket/TLS/curl hooks"]
```

---

## 6. 32-bit Bridge Runtime, Translator & Game Tweaks (`src/`)

### 6.1 32-bit Bridge & Translator ERD

```mermaid
erDiagram
    MEMORY_LAYOUT ||--|| GUEST_MEM : "defines mapped ranges inside 4 GiB mmap"
    MEMORY_LAYOUT {
        list regions "(start, end, executable) - 7 Android ranges or custom iOS32"
        u32 stub_base "0x0001_0000 (+1 MiB) on Android"
        u32 libraries_range "0x0100_0000..0x1000_0000"
        u32 heap_range "0x1000_0000..0x7000_0000"
        u32 mmap_range "0x7000_0000..0xC000_0000"
        u32 misc_range "0xC000_0000..0xD000_0000"
        u32 stack_range "0xE000_0000..0xF000_0000"
        u32 kuser_page "0xFFFF_0000..0xFFFF_1000 (Android)"
    }

    GUEST_MEM ||--|| GUEST_HEAP : "dlmalloc over heap range"
    GUEST_MEM ||--|| VIRTUAL_MEMORY_ARENA : "manages mmap range"
    GUEST_MEM ||--|| SHARED_RUNTIME : "misc Bump over misc range"
    GUEST_MEM {
        ptr base PK "Host base of 4 GiB reservation (guest g -> base+g)"
        list fixed_ranges "FIXED RwLock read-only library segments"
    }

    GUEST_HEAP {
        u32 next_page "Bump-only dlmalloc page source"
        u32 end "Heap limit"
    }

    VIRTUAL_MEMORY_ARENA ||--o{ VM_MAPPING : "mappings BTreeMap"
    VIRTUAL_MEMORY_ARENA ||--o{ INTERNAL_ALIASED_REGION : "Vulkan coherent aliases"
    VIRTUAL_MEMORY_ARENA {
        u32 start "MMAP_BASE"
        u32 end "MMAP_END"
        u32 granularity "Page granularity"
        u32 next_hint "Next allocation cursor"
    }

    VM_MAPPING {
        u32 guest_addr PK "Mapping start"
        u32 length "Byte size"
        int protection "Current PROT_*"
        int max_protection "Max allowed PROT_*"
        int flags "MAP_* flags"
        bool file_backed "True if mapped from fd"
        bool internal "True for bridge-owned mapping"
    }

    INTERNAL_ALIASED_REGION {
        u32 guest_base PK "Guest address"
        u32 size "Byte length"
        ptr host_alias "Host alias pointer"
    }

    WRITE_WATCH ||..o| INTERNAL_ALIASED_REGION : "tracks dirty pages via SIGSEGV"
    WRITE_WATCH {
        int slot_index PK "0..255 global SLOTS array"
        ptr host_start "Protected range start (PROT_READ)"
        u64 byte_length "Range length"
        u64 page_count "Dirty bitmap size"
        bytes bitmap "AtomicU64 dirty bits (drained on sync)"
    }

    ELF_LOADER ||--o{ ELF_LIBRARY_LOADED : "loads *-arm32.so + built-in libz.so"
    ELF_LOADER {
        u32 next_base "Next library load address"
        list search_folders "nativeLibraryDir"
        bool platform_abi "ABI mode"
    }

    ELF_LIBRARY_LOADED ||--o{ ELF_SYMBOL : "exports to Shared.guest_exports"
    ELF_LIBRARY_LOADED |o--o| TLS_MODULE : "optional TLS block"
    ELF_LIBRARY_LOADED ||..o{ WRAP_HOOK : "patches STT_FUNC entry after reloc"
    ELF_LIBRARY_LOADED {
        string name PK "Library file name"
        path path "Disk path (None for built-in)"
        u32 base "Guest load base"
        u32 size "Mapped span"
        u32 tls_module_id FK "Nullable TLS module id"
        list init_functions "DT_INIT / DT_INIT_ARRAY addresses"
        list irelative_fixups "IFUNC pairs"
        bool started "True once initializers ran"
    }

    ELF_SYMBOL {
        string name PK "Exported symbol"
        u32 value "Guest address"
        u32 size "Symbol bytes"
        bool weak "Weak flag"
    }

    TLS_STATE ||--o{ TLS_MODULE : "modules map"
    TLS_STATE {
        u32 next_module_id "Allocator"
        u32 next_static_offset "Starts at 0x80 (block size 0x1000)"
        list descriptors "TlsDescriptor (module_id, offset)"
        map dynamic_blocks "(thread_tls, module_id) -> guest_addr"
    }

    TLS_MODULE {
        u32 module_id PK "Assigned module id"
        bytes initial_bytes "Initialization image"
        u32 memory_size "Total size incl. BSS"
        u32 static_offset "Offset in static TLS block"
    }

    TRANSLATOR_CACHE ||--|| CODE_MEMORY : "owns 128 MiB RWX mmap"
    TRANSLATOR_CACHE ||--o{ TRANSLATED_BLOCK : "blocks PcMap"
    TRANSLATOR_CACHE {
        map blocks "guest_pc -> (host_code, guest_end)"
        map pending "Exit sites waiting to link"
        map incoming "Linked inbound sites"
        map made_blocks "Runtime-generated guest code + byte snapshots"
        map fallbacks "guest_pc -> Unicorn fallback hit count"
        u64 fallback_total "Total fallbacks (ARM32_STATS=1)"
    }

    CODE_MEMORY {
        ptr base PK "128 MiB RWX anonymous mmap"
        u64 jump_table_bytes "First 16 MiB (2^21 AtomicU64 entries)"
        u64 used "Current emission cursor"
        ptr enter "Host->translated entry glue"
        ptr exit_stub "Translated->host exit glue"
    }

    TRANSLATED_BLOCK {
        u32 guest_pc PK "ARM/Thumb start (max 64 insns, span 4096)"
        u32 guest_end "Guest end PC"
        ptr code_addr "ARM64 code pointer inside CodeMemory"
        list links "(patch_offset, target_pc)"
    }

    GUEST_THREAD ||--o| CPU_STATE : "Box Native (when translator active)"
    GUEST_THREAD ||--|| RUNNER : "parallel execution state"
    GUEST_THREAD ||--|| THREAD_IDENTITY : "pthread signal & TSD identity"
    GUEST_THREAD }o..o| UNICORN_ENGINE : "borrows from ENGINE_POOL on fallback"
    GUEST_THREAD {
        u32 id PK "Bridge thread id"
        int depth "Nested call_guest depth (max 64)"
        u32 errno_slot "Guest errno address"
        u32 tls_block "Guest TLS block address"
        u32 stack_top "Guest stack top"
        u64 code_generation "Invalidation epoch"
    }

    CPU_STATE {
        list r "u32[16] ARM core registers (x19 holds ptr)"
        u64 nzcv "Condition flags"
        u32 exit_pc "Next guest PC on exit"
        u32 exit_reason "0=JUMP, 1=FALLBACK, 2=YIELD, 3=SYSCALL"
        u32 tls "Guest thread pointer"
        u64 preempt_flag "Address of global PREEMPT atomic"
        list q "16x128-bit NEON/VFP registers"
    }

    RUNNER {
        u32 state "0=IN_GUEST, 1=OUTSIDE, 2=WAITING, 3=PARKED"
        u32 thread_id PK "Matches thread id"
        list parked "16 saved regs during stop-the-world"
    }

    THREAD_IDENTITY {
        u32 handle PK "pthread_t guest handle"
        int host_tid "Linux tid"
        u64 pending "Pending signal bitmask"
        u64 blocked "Blocked signal bitmask"
        list values "pthread_key thread-specific data"
    }

    UNICORN_ENGINE {
        int pool_size "SPARE_ENGINES=2, KEPT_ENGINES=4"
    }

    SHARED_RUNTIME ||--|{ STUB_ENTRY : "stub_by_name (slots 64..N, 8B UDF each)"
    SHARED_RUNTIME ||--|| ANDROID_STATE : "state (shared even on iOS32)"
    SHARED_RUNTIME ||--|| PLATFORM_HOOKS : "ANDROID or APPLE32"
    SHARED_RUNTIME {
        map guest_exports "symbol -> guest_addr"
        list missing "Unresolved import names"
        u32 next_thread_id "Thread id allocator"
    }

    STUB_ENTRY |o--o| SEND_CACHE : "optional 4096-slot ObjC inline cache"
    STUB_ENTRY {
        u32 slot PK "Index >= 64 (0..63 are return traps)"
        string name UK "Function or wrap:{sym} or jni:{fn}"
        ptr handler "Rust host Handler fn or None"
        u64 calls "Atomic call counter"
    }

    SEND_CACHE {
        ptr table "4096 x 16B atomic slots (class, sel, target)"
        u32 tables "Active/retired table count (max 256)"
    }

    PLATFORM_HOOKS {
        string name PK "ANDROID or APPLE32"
        ptr resolve_stub "Maps import name -> Handler"
        ptr syscall "Handles SVC exits"
    }

    ANDROID_STATE ||--|| JNI_BRIDGE : "jni + jni_refs (0xD000_0000 / 0xD800_0000)"
    ANDROID_STATE ||--|| SOUND_AND_GFX_TABLES : "SLES, OpenMAX, AAudio, GLES, Vulkan, EGL"
    ANDROID_STATE ||--|| SIGNALS_TABLE : "actions + pending metadata"
    ANDROID_STATE {
        map files "guest FILE* -> Descriptor or Stream"
        map directories "guest DIR* -> host handle"
        map data_imports "Imported C globals (__sF, SL_IID_*, etc.)"
        list unwind_tables "(start, end, exidx, count)"
    }

    JNI_BRIDGE ||..o{ NATIVE_METHOD_STUB : "32B ARM64 trampolines"
    JNI_BRIDGE ||..o{ JAVA_CACHE_ENTRY : "caches static 0-arg primitive calls"
    JNI_BRIDGE {
        ptr host_vm "HOST_VM JavaVM*"
        u32 guest_vm "GUEST_VM pointer"
        list objects "0xD000_0000 + index*8 handles"
        list members "0xD800_0000 member handles"
    }

    NATIVE_METHOD_STUB {
        string symbol PK "JNI export or RegisterNatives entry"
        u32 guest_addr "32-bit target function"
        ptr host_stub "32B trampoline in 64 KiB RWX block"
    }

    JAVA_CACHE_ENTRY {
        ptr method_id PK "jmethodID key"
        u64 value "Cached after 60 identical calls; refreshes 250ms"
    }

    SOUND_AND_GFX_TABLES {
        map gles_contexts "host ctx -> Bindings + ShareGroup"
        map vulkan_handles "host <-> guest slot maps + MemoryState"
        map egl_windows "Configured window refresh tracking"
        map audio_handles "OpenSL / OpenMAX AL / AAudio streams"
    }

    SIGNALS_TABLE {
        map actions "signo -> (handler, mask, flags, restorer)"
        u64 process_pending "AtomicU64 pending mask"
    }

    PROPERTY_STORE ||..o| BRIDGE_SETTINGS_FILE : "fallback when setprop unset"
    PROPERTY_STORE {
        list records "name, value (<=92B), serial, guest_address"
    }

    BRIDGE_SETTINGS_FILE {
        path file_path PK "nativeLibraryDir/libarm32_bridge_settings.so"
        map entries "name=value lines (e.g. unlock.{pkg}=60)"
    }

    SOUND_PRELOAD_FILE {
        path file_path PK "/data/data/{pkg}/files/arm32bridge-sounds.txt"
        list lines "effect TAB path or music TAB path"
    }

    WRAP_HOOK {
        string symbol PK "Wrapped game C/C++ symbol"
        string library "Nullable library prefix filter"
        ptr handler "Tweak handler + displaced-insn trampoline"
    }

    TEXTURE_PACK ||--o{ TEXTURE_PACK_ENTRY : "indexes 2x WebP by path"
    TEXTURE_PACK {
        path apk_entry PK "assets/gamebridge-textures.pack (or env/prop)"
        string magic "GBTX1 + 3 zero bytes"
        u64 max_pixels "64 Mi pixels safety limit"
    }

    TEXTURE_PACK_ENTRY {
        string image_path PK "Game picture path"
        u32 width "1x width"
        u32 height "1x height"
        u8 channels "3=RGB, 4=RGBA"
        u64 offset "Offset in pack"
        u32 length "2x WebP byte length"
    }

    TRANSLATOR_LOG_FILES {
        path blockmap "ARM32_BLOCKMAP: ns host_addr bytes guest_pc"
        path flushlog "ARM32_FLUSHLOG: one line per cache flush"
    }
    TRANSLATOR_CACHE ||..o| TRANSLATOR_LOG_FILES : "optional append logs"
    JNI_BRIDGE ||..o| SOUND_PRELOAD_FILE : "Cocos2dxHelper audio log [C/R]"
    SOUND_AND_GFX_TABLES ||..o| TEXTURE_PACK : "glTexImage2D / glTexSubImage2D [R]"
```

### 6.2 Created / Read / Updated / Used Table (32-bit Bridge & Tweaks)

| Data Store / Entity | Storage | Exact Location | Format | Created / Updated By | Read / Used By | Notes / Cleanup |
|---|---|---|---|---|---|---|
| `libarm32_bridge_settings.so` | Disk (private) | `nativeLibraryDir/libarm32_bridge_settings.so` | `name=value\n` UTF-8 text | Converter (`fixes.rs`) | `android/app.rs::game_setting` (fallback for `translator::property`) | Real `setprop` overrides file value |
| `arm32bridge-sounds.txt` | Disk (private) | `/data/data/<pkg>/files/arm32bridge-sounds.txt` | TSV: `effect\t<path>` or `music\t<path>` | `sound_preload.rs::remember` (observes `Cocos2dxHelper`) | `sound_preload.rs::on_frame` (starts after frame 30; also scans APK audio smallest-first) | Appended incrementally |
| `gamebridge-textures.pack` | Disk (APK asset) | `assets/gamebridge-textures.pack` (override `GAMEBRIDGE_TEXTURE_PACK` / `debug.arm32bridge.texturepack`) | `GBTX1\0\0\0` index + 2x WebP images (stored uncompressed) | Offline build/upscale tool (external) | `texture_pack.rs` via `rule_the_kingdom_textures.rs` + `gles` `glTexImage2D`/`glTexSubImage2D` | `"0"` disables pack; max 32 pending loads |
| Optional `blockmap` log | Disk | Path from `ARM32_BLOCKMAP` / `debug.arm32bridge.blockmap` | `<time_ns> <host_addr> <bytes> <guest_pc>` | `translator/engine.rs` | Profiling tools | Only written when property/env set |
| Optional `flushlog` log | Disk | Path from `ARM32_FLUSHLOG` / `debug.arm32bridge.flushlog` | One line per code-cache flush | `translator/invalidation.rs` | Profiling / debugging | Only written when property/env set |
| System properties & env vars | Prop / Env | `debug.arm32bridge.{engine,check,link,parallel,stats,sample,spin,trace,env,hint,javacache,glcheck,flashblend,texturepack,unlock.<pkg>,lse,flagm,fence,fallback_sync}` | Android properties / env vars | User (`adb setprop`) or `settings.so` | `translator/*`, `runtime/*`, `android/*`, `game_tweaks/*` | `debug.arm32bridge.env` calls `setenv` once before game code runs |
| `GuestMem` (4 GiB) | Live memory | Process `mmap` (`runtime::MEMORY`) | 32-bit flat address space at `base + g` | `runtime::set_up` -> `GuestMem::reserve` | Translated ARM64 code (`x20`), all syscall handlers, Unicorn | `PROT_NONE` outside `MemoryLayout` regions |
| `CodeMemory` & `Cache` | Live memory | 128 MiB RWX `mmap` (`translator::CACHE`) | 16 MiB jump table + ARM64 blocks | `translator/engine.rs` (batch publish: 32 blocks or 500 us) | Direct branch dispatch in translated code | Invalidated on `munmap`/self-modifying code (`CODE_GENERATION`) |
| `WriteWatch` slots | Live memory | Global `SLOTS[256]` (`write_watch.rs`) | `PROT_READ` + `AtomicU64` dirty-page bitmap | Vulkan `memory.rs` (`WriteWatch::register`) | `translator/fault.rs::on_fault` (write), `drain_dirty_pages` (read) | `prepare_kernel_write` pre-marks pages before host syscalls write |
| `Stub` table & `SendCache` | Live memory | Guest `STUB_BASE` + leaked `Stub` array | 8B `UDF,UDF` slots; 4096-slot atomic hash table | `runtime::stubs::make_stub`, `send_cache` | `elf_relocations`, `iphone_32bit::loader`, `objc_msgSend` fast lane | Slots 0..63 reserved for return traps (`MAX_DEPTH=64`) |
| `Wrap` tweak hooks | Live memory | `src/game_tweaks/wraps.rs::WRAPS` | Static symbol table + ARM/Thumb trampolines | Installed by `elf::load_bytes` after relocations | Monster Life Flash menus/store, Rule the Kingdom zoom/textures, self-test | Isolated per library prefix |
| `PerformanceHint` | Live memory | `src/android/performance_hint.rs` | Android ADPF hint session (`libandroid.so`) | `frame_done` (`app.rs`) | Reports frame durations minus `SWAP_WAIT` | Disabled with `debug.arm32bridge.hint=0` |

### 6.3 32-bit Game Launch, Translation & Fallback Flow

```mermaid
flowchart TD
    java_load["Game calls System.loadLibrary(name)"] --> standin["Stand-in libname.so JNI_OnLoad -> arm32_bridge_load()"]
    standin --> init_rt["Load settings.so fallback, reserve 4 GiB GuestMem, create Guest VM"]
    init_rt --> elf_open["elf::open reads libname-arm32.so (and DT_NEEDED deps)"]
    elf_open --> reloc["Apply RELR, APS2 packed, REL/RELA, PLT -> bind missing imports to Stubs"]
    reloc --> wrap_inst["Install matching game_tweaks::wraps trampolines on STT_FUNC exports"]
    wrap_inst --> reg_jni["Register JNI exports as 32B ARM64 trampolines -> run DT_INIT + JNI_OnLoad"]

    reg_jni --> exec_pc["Enter guest_pc via CodeMemory enter glue (x19=CpuState, x20=GuestMem)"]
    exec_pc --> jtbl{"Hit in 16 MiB jump table?"}
    jtbl -->|"Yes"| run_arm64["Run translated ARM64 block (parallel if GIL off)"]
    jtbl -->|"No"| compile["Translate ARM/Thumb/VFP/NEON (<=64 insns) + link exits"]
    compile -->|"Supported"| run_arm64
    compile -->|"Unsupported opcode"| unicorn["Borrow Unicorn engine from pool, step block, count fallback"]
    unicorn --> exec_pc

    run_arm64 --> exit_why{"Exit reason"}
    exit_why -->|"JUMP into STUB_BASE"| stub_call["Run Rust Handler (libc/GLES/Vulkan/audio/JNI/offline socket/wrap)"]
    stub_call --> jni_cache{"Static 0-arg primitive Java call?"}
    jni_cache -->|"Cached (60+ same)"| ret_guest["Return cached value to CpuState"]
    jni_cache -->|"No"| host_call["Call host Android/NDK/Java + observe Cocos2dx sound preload"]
    host_call --> ret_guest
    ret_guest --> exec_pc
    exit_why -->|"YIELD / PREEMPT"| sched["Deliver pending signals / time-slice 2 ms"] --> exec_pc
    exit_why -->|"SYSCALL (SVC)"| sys_call["Dispatch PlatformHooks.syscall (Android or APPLE32)"] --> exec_pc
    exit_why -->|"SIGSEGV on WriteWatch"| dirty["Mark dirty bit in AtomicU64 bitmap, unprotect page, resume"] --> run_arm64
```

---

## 7. iPhone Layer — 64-bit & 32-bit (`ios/`, `src/iphone_32bit/`)

Runs inside process `dev.braxten.gamebridge:ios`: `libgamebridge_ios.so` (with Swift's libraries) for 64-bit games, `libgamebridge_ios_32bit.so` (with Unicorn) for 32-bit ones, never both in one process, because their licenses don't allow Swift's libraries and Unicorn in one program (`ios/Cargo.toml`). Both 64-bit native Mach-O binaries and 32-bit ARMv7 Mach-O binaries share the same home folder, Objective-C host frameworks (`ios/src/apple/`), and offline vault engine (`gamebridge-offline`).

### 7.1 iPhone Layer ERD

```mermaid
erDiagram
    IOS_APP_BUNDLE ||--|| INFO_PLIST : "read-only Info.plist"
    IOS_APP_BUNDLE ||--|| MACHO_EXECUTABLE : "CFBundleExecutable"
    IOS_APP_BUNDLE ||--o| MERGED_TEXTURES_TXT : "optional GameBridgeTextures.txt"
    IOS_APP_BUNDLE ||--o{ NIB_OR_STORYBOARD : "cached in READ_NIBS"
    IOS_APP_BUNDLE {
        path app_folder PK "Shared storage .app folder (read-only)"
        string bundle_id "CFBundleIdentifier"
    }

    INFO_PLIST {
        string bundle_id PK "CFBundleIdentifier"
        string executable "CFBundleExecutable"
        string display_name "CFBundleDisplayName / CFBundleName"
        string main_nib "NSMainNibFile (~iphone / ~ipad)"
        string main_storyboard "UIMainStoryboardFile"
        list app_fonts "UIAppFonts"
    }

    MERGED_TEXTURES_TXT {
        path file_path PK "{app}/GameBridgeTextures.txt"
        int width "Texture width"
        int height "Texture height"
        int size "Byte size"
        u64 fnv1a_key PK "FNV-1a texture hash"
        int astc_block "ASTC block width x height"
    }

    NIB_OR_STORYBOARD {
        string nib_name PK "(bundle_folder, nib_name)"
        enum payload "Archive(Arc) | KeyedPlist(bytes)"
    }

    IOS_HOME_SANDBOX ||--o| USER_DEFAULTS_PLIST : "Library/Preferences/{bundleId}.plist"
    IOS_HOME_SANDBOX ||--o| UBIQUITOUS_KVS_PLIST : "Library/Preferences/ubiquitous-kvs.plist"
    IOS_HOME_SANDBOX ||--o| KEYCHAIN_PLIST : "Library/keychain.plist"
    IOS_HOME_SANDBOX ||--o| DEVICE_ID_FILE : "Library/device-id"
    IOS_HOME_SANDBOX ||--o{ GBTX_TEXTURE_CACHE : "Library/Caches/GameBridge textures/*.rgba"
    IOS_HOME_SANDBOX ||--o{ UE3_PATCHED_TMP : "tmp/gamebridge/*"
    IOS_HOME_SANDBOX ||--o| IOS_RUN_LOG : "ios-run.log + ios-run.prev.log"
    IOS_HOME_SANDBOX ||--o{ GAME_OWN_SAVES : "Documents/* and SQLite DBs"
    IOS_HOME_SANDBOX {
        path home_path PK "$IOS_HOME (Android: filesDir/ios/{name})"
        path app_support "Library/Application Support"
        path tmp_dir "tmp/ (.gamebridge-pictures, gb-download-*.bin)"
        path offline_vault "gamebridge-offline/ (Section 4)"
    }

    USER_DEFAULTS_PLIST {
        path file_path PK "XML plist (atomic .part rename)"
        int flush_delay_s "5 s debounce, -synchronize, or background"
        map registered "registerDefaults: kept in memory only"
    }

    UBIQUITOUS_KVS_PLIST {
        path file_path PK "Binary plist (NSUbiquitousKeyValueStore)"
        string staging ".gamebridge-icloud-tmp-{pid}-{n}"
    }

    KEYCHAIN_PLIST {
        path file_path PK "XML plist array of item dicts"
    }

    DEVICE_ID_FILE {
        path file_path PK "UUID text from getrandom (identifierForVendor)"
    }

    GBTX_TEXTURE_CACHE {
        string file_name PK "{hash16}-{w}x{h}.rgba"
        string magic "GBTX + u32 width + u32 height (12B) + RGBA"
        u64 limit_bytes "1 GiB LRU cap; 256 MB startup read-ahead"
    }

    UE3_PATCHED_TMP {
        string file_name PK "{hash16}-UE3CommandLine/GameBridgeCommands/Coalesced_*"
    }

    IOS_RUN_LOG ||..o{ CRASH_REPORT_TXT : "copied on nonzero exit"
    IOS_RUN_LOG {
        path file_path PK "{home}/ios-run.log (prev -> ios-run.prev.log)"
    }

    CRASH_REPORT_TXT {
        path file_path PK "Download/Game Bridge/logs/{game} {YYYY-MM-DD HHMMSS}.txt"
    }

    GAME_OWN_SAVES {
        path path PK "NSData/plist/NSKeyedArchiver/sqlite3_open paths"
    }

    MACHO_EXECUTABLE ||--o| LOADED_IMAGE_64 : "64-bit thin 0xFEEDFACF or fat slice"
    MACHO_EXECUTABLE ||--o| GUEST32_PROGRAM : "32-bit ARMv7 (V7 > V7S > V6)"
    MACHO_EXECUTABLE {
        string path PK "Executable binary inside .app"
        bool encrypted "Detected encryption info"
    }

    LOADED_IMAGE_64 ||--|| SYMBOL_REGISTRY : "resolves binds"
    LOADED_IMAGE_64 ||--|| LOAD_REPORT : "records found/missing imports"
    LOADED_IMAGE_64 ||--o| MISSING_TRAP_PAGE : "6-word ARM64 stubs for missing fns"
    LOADED_IMAGE_64 {
        u64 slide "ASLR load slide"
        ptr start "Mapped start"
        ptr end "Mapped end"
        list segments "Segment + Section list"
        list rebases "Rebase offsets"
        list binds "Bind records (weak_import aware)"
    }

    SYMBOL_REGISTRY {
        map entries "C symbol -> (address, Function|Data)"
    }

    LOAD_REPORT {
        int functions_found "Count"
        list functions_missing "Sorted BTreeSet"
        int data_found "Count"
        list data_missing "Missing globals"
        list classes_missing "Missing ObjC classes"
    }

    MISSING_TRAP_PAGE {
        list names "Indexed missing function names"
        map hits "name -> call count"
        bool keep_going "AtomicBool: return 0 if true, else stop"
    }

    OBJC_RUNTIME ||--o{ OBJC_CLASS_REC : "classes map (class/metaclass pairs)"
    OBJC_RUNTIME ||--o{ KVO_OBSERVER : "OBSERVING table (no isa-swizzle)"
    OBJC_RUNTIME ||--o{ ASSOCIATED_OBJECT : "ASSOCIATED (object,key)->(val,retained)"
    OBJC_RUNTIME ||--|| REFCOUNT_STORE : "LIVE (host) + 64-shard GAME + WEAK"
    OBJC_RUNTIME {
        map by_name "class name -> Class ptr"
        map selectors "string <-> Sel"
        map cache "(Class, Sel) -> Imp (64-slot fast cache)"
        map protocols "name -> protocol ptr"
        map missing_methods "selector -> hit count"
    }

    OBJC_CLASS_REC {
        ptr class_ptr PK "ClassObject address"
        string name "Class name"
        ptr superclass FK "Parent class"
        ptr partner FK "Class <-> metaclass link"
        map methods "Sel -> Imp"
        int instance_size "calloc size (min 16B)"
        bool from_game "True if loaded from Mach-O"
        enum init "No | Running(thread) | Done"
    }

    KVO_OBSERVER {
        u64 serial PK "Unique subscription id"
        ptr object FK "Observed object"
        string path "Key path"
        ptr observer FK "Observer object"
    }

    ASSOCIATED_OBJECT {
        ptr object PK "Target object"
        ptr key PK "Association key"
        ptr value "Associated value"
        bool retained "False only for ASSIGN"
    }

    REFCOUNT_STORE {
        map live "Host counted classes (<=256 classes)"
        map game_shards "64 shards for 32-bit game objects"
        map weak "object -> weak slot addresses"
    }

    APPLE_SYSTEM_STATE {
        ptr near_area "12 GiB PROT_NONE aligned to 4 GiB (dlmalloc + mmap)"
        bytes heap_bitmap "1 bit / 16B ownership map (BIG >= 256 KiB host)"
        list suspend_slots "512 thread suspend slots (34 regs each)"
        map semaphores "port -> Arc Semaphore"
        map timers "ptr -> Timer + AFTER min-heap"
        map queues "SerialQueue + ConcurrentQueue + WORKERS pool"
    }

    VIEW_STATE ||--|| LAYER_STATE : "1-to-1 UIView <-> CALayer"
    VIEW_STATE ||--o{ VIEW_STATE : "superview / subviews tree"
    LAYER_STATE ||--o{ RUNNING_ANIMATION : "animated properties"
    LAYER_STATE ||..o{ RENDER_NODE : "encoded TSV picture list to Java"
    VIEW_STATE {
        ptr id PK "UIView Id (state ptr at offset 8)"
        string frame "Rect (x, y, w, h)"
        ptr superview FK "Parent view"
        ptr layer FK "Backing CALayer Id"
        ptr window FK "Owning UIWindow"
        bool needs_layout "Dirty layout flag"
        bool needs_display "Dirty draw flag"
    }

    LAYER_STATE {
        ptr id PK "CALayer Id"
        string bounds "Bounds rect"
        string position "Center position"
        string anchor "Anchor point"
        string transform "3D transform matrix"
        bool committed "Committed to render tree"
    }

    RUNNING_ANIMATION {
        string key PK "Animated property key"
        f32 duration "Seconds"
        f32 delay "Seconds"
        string curve "Timing curve"
        bool autoreverses "Reverse flag"
    }

    RENDER_NODE {
        u64 id PK "Encoded in tab-separated text (IOS_TRACE_LISTS -> lists/)"
        ptr layer FK "Source layer"
        list pictures "Shown items (path, mode, size, rect, caps, text, alpha)"
        f32 alpha "Opacity"
        bool hidden "Visibility flag"
    }

    EAGL_CONTEXT_STATE {
        ptr context_id PK "EAGLContext Id"
        int api_version "1, 2 (default), or 3"
        ptr egl "Host EGL context"
        bool window_owner "First current context owns screen"
        map merged_textures "ASTC lookup backed by GameBridgeTextures.txt"
    }

    GUEST32_PROGRAM ||--|| GUEST32_LOAD_PLAN : "guest32-image MemoryLayout -> LoadPlan"
    GUEST32_PROGRAM ||--|| GUEST32_OBJC_BRIDGE : "maps 32-bit <-> 64-bit objects"
    GUEST32_PROGRAM {
        string subtype "ArmSubtype V7 | V7S | V6"
        bytes embedded_cxx "Embedded libguest32cxx.so"
        list segments "Segment32 list"
        list objc_classes "ObjcMetadata32 (classes, categories, cfstrings)"
    }

    GUEST32_LOAD_PLAN {
        u32 slide "Guest slide"
        u32 entry "Entry PC"
        u32 span "Total mapped span"
        list fixups "Rebase / bind fixups"
    }

    GUEST32_OBJC_BRIDGE ||--o{ GUEST32_CLASS : "mirrors into ObjC Runtime"
    GUEST32_OBJC_BRIDGE ||--|| FRAMEWORK_SELECTORS_TSV : "7,133 embedded selector encodings"
    GUEST32_OBJC_BRIDGE ||--|| BLOCK_SIGNATURES_TSV : "238 embedded block encodings"
    GUEST32_OBJC_BRIDGE {
        map to_host "guest u32 -> host usize"
        map to_guest "host usize -> guest u32"
        map mirrors "game class -> host mirror class"
        map dead "Deallocated host forms -> nil"
        map specials "ConstantString, Stack/Malloc/GlobalBlock"
    }

    GUEST32_CLASS {
        u32 address PK "32-bit guest class addr"
        string name "Class name"
        map methods "selector -> GuestMethod(imp, types)"
        list ivars "Ivar32 list"
    }

    FRAMEWORK_SELECTORS_TSV {
        string selector PK "Embedded via include_str!"
        string type_encoding "ARMv7 ObjC encoding"
        string notes "format, nil-list, va-list, float, in/out-array"
    }

    BLOCK_SIGNATURES_TSV {
        string key PK "objects/bridge/block_signatures.tsv (238 lines)"
        string signature "Block call encoding"
    }

    OBJC_RUNTIME ||..o{ GUEST32_OBJC_BRIDGE : "ios_guest32_trampoline dispatch"
    EAGL_CONTEXT_STATE ||..o{ GBTX_TEXTURE_CACHE : "caches decoded PVRTC [C/R]"
    EAGL_CONTEXT_STATE ||..o| MERGED_TEXTURES_TXT : "reads ASTC table [R]"
```

### 7.2 Created / Read / Updated / Used Table (iPhone Layer)

| Data Store / Entity | Storage | Exact Location | Format | Created / Updated By | Read / Used By | Cleanup / Notes |
|---|---|---|---|---|---|---|
| `.app` bundle & `Info.plist` | Disk (shared) | `<app>/` (e.g. `Game Bridge/iPhone/<name>.app/`) | Apple bundle (XML/binary plist, Mach-O, nibs, assets) | User / `Games.unpackIpa` | `loader/run.rs`, `bundle.rs` (`INFO`), `nib/loader.rs`, `storyboard/launch.rs`, `fonts.rs` | Read-only during play |
| `GameBridgeTextures.txt` | Disk (shared) | `<app>/GameBridgeTextures.txt` | 6 whitespace fields/line (`w h size fnv1a astc_w astc_h`) | `tools/merge-unreal-textures.py` (offline) | `graphics/opengl/merged_textures.rs` | Read-only optional table |
| `NSUserDefaults` plist | Disk (private) | `<home>/Library/Preferences/<bundleId>.plist` | XML plist | `foundation/defaults.rs::defaults_synchronize` (atomic `.part`, 5 s debounce, `-synchronize`, or background) | `with_defaults` (`NSUserDefaults` / `CFPreferences`) | App's own domain only; `registerDefaults:` stays in memory |
| `NSUbiquitousKeyValueStore` | Disk (private) | `<home>/Library/Preferences/ubiquitous-kvs.plist` | Binary plist | `foundation/cloud.rs::store_synchronize` (atomic `.gamebridge-icloud-tmp-*`) | `ensure_store_loaded` | Offline iCloud KVS stand-in; writes on `-synchronize` only |
| Keychain store | Disk (private) | `<home>/Library/keychain.plist` | XML plist (array of dicts) | `core_data/keychain.rs::save` | `core_data/keychain.rs::load` | Corrupt file left untouched (`IO_ERROR = -36`) |
| Vendor device ID | Disk (private) | `<home>/Library/device-id` | UUID plain text | `screens/views/device.rs::stable_id` (via `getrandom` on first use) | `UIDevice.identifierForVendor` | Stable per game home folder |
| Decoded PVRTC cache | Disk (private) | `<home>/Library/Caches/GameBridge textures/<hash16>-<w>x<h>.rgba` | `GBTX` + `w` + `h` (12B header) + raw RGBA | `graphics/texture_cache.rs` | Texture upload (256 MB startup read-ahead) | 1 GiB LRU cap; excluded from backups; `IOS_TEXTURE_CACHE=0` disables |
| UE3 patched files | Disk (private) | `<home>/tmp/gamebridge/<hash16>-<name>` | Text / binary (`UE3CommandLine.txt`, `GameBridgeCommands.txt`, `Coalesced_*.bin`) | `services/paths.rs::write_copy` | 64-bit `apple_system/io.rs` (`paths::host_path_c`) | Created when `IOS_SCREEN_HZ` or full-size textures apply |
| Temp rendered pictures | Disk (private) | `<home>/tmp/.gamebridge-pictures/<pid>-<n>.png` | PNG files | `graphics/drawing/picture_files.rs` | Android `IosPicturesView` (`IosPictureDrawing.kt`) | Wiped at each app start |
| Temp download bodies | Disk (private) | `<home>/tmp/gb-download-<id>.bin` | Raw bytes | `media/web/session.rs` | `NSURLSessionDownloadTask` completion | Temporary per download |
| Run logs | Disk (private) | `<home>/ios-run.log`, `<home>/ios-run.prev.log` | Plain text | `loader/android.rs` + `loader/output.rs` (stdout/stderr pipe) | `loader/report.rs`, debugging | Rotated to `.prev.log` on every start |
| Crash reports | Disk (shared) | `Download/Game Bridge/logs/<game> <YYYY-MM-DD HHMMSS>.txt` | Copy of run log + `imports:` + crash stacks + milestones | `loader/report.rs::save_report` on nonzero exit | User / developer (readable without root) | 1-byte pipe alerts `IosGameActivity` (`1`=saved, `2`=failed) |
| Game-created saves & SQLite | Disk (private) | `<home>/Documents/*` (or path requested by game) | Game files, XML/binary plists, `NSKeyedArchiver`, SQLite 3 (`libsqlite3_sys`) | Game via `NSData`/`NSString`/`NSArray`/`NSDictionary`/`sqlite3_*` | Game process; backed up by `Backups` | 64-bit C I/O rewrites paths via `paths::host_path_c`; 32-bit `sqlite3_open` passes path unchanged |
| Trace picture lists (debug) | Disk (private) | `<home>/lists/pictures-NNNNN.txt` | Tab-separated `Node`/`Shown` snapshot | `graphics/pictures/encode.rs` when `IOS_TRACE_LISTS` set | Debugging | Off by default |
| Non-persisted iOS state | Live memory | Cookies, URL cache, `UIPasteboard`, xattrs, Game Center, StoreKit queues, OpenAL | In-memory Rust maps | `media/web/*`, `services/*`, `apple_system/extra/attributes.rs`, `audio/*` | Same frameworks during session | Discarded on process exit |
| `framework_selectors.tsv` & `block_signatures.tsv` | Compiled-in | `ios/src/iphone_32bit/objects/` | TSV (7,133 + 238 lines) | `tools/generate_ios32_{selectors,block_signatures}.py` | `objects/selectors.rs` (`include_str!`), `objects/bridge/` | Generated from local iOS 6.1 SDK headers |
| 32-bit game fixes | Live memory | `ios/src/iphone_32bit/game_fixes/` | Class-name hooks (`SC*`, `AELiveBarView`, `CCTMXTiledMap`) | Registered at 32-bit launch | SpellCraft & Dungeon Plunder fixes (`IOS_SPELLCRAFT_HZ`, `IOS_SPELLCRAFT_HALF`) | Writes nothing to disk |

### 7.3 iPhone Launch, Rendering, Offline Record & Crash Flow

```mermaid
flowchart TD
    act["IosGameActivity.surfaceChanged (:ios process)"] --> setup_jni["nativeSetReport, nativeSetSettings (GameSettings + debug.gamebridge.ios.env), nativeSetScreenRate, nativeSetSensors"]
    setup_jni --> native_start["nativeStart(surface, app, home, w, h)"]
    native_start --> init_env["Rotate ios-run.log -> .prev.log; create Documents/Library/Caches/tmp; init_global offline vault + auto-switch check"]
    init_env --> pick_arch{"Mach-O architecture"}

    pick_arch -->|"64-bit arm64"| load64["Mach-O Image -> map in memory -> bind via Symbol Registry (missing -> StubPage trap) -> load ObjC classes"]
    pick_arch -->|"32-bit ARMv7"| load32["guest32-image Image32 + LoadPlan -> src/iphone_32bit::loader::prepare + libguest32cxx.so -> mirror ObjC via Bridge + TSVs"]

    load64 --> run_loop["Run Loop + UIKit/CALayer/Animations/OpenAL/EAGL"]
    load32 --> trans32["Shared 32-bit translator (APPLE32 hooks + SendCache)"]
    trans32 --> run_loop

    run_loop --> draw_choice{"Rendering path"}
    draw_choice -->|"OpenGL ES / EAGL"| egl_draw["Draw to Android ANativeWindow + GBTX texture cache / GameBridgeTextures.txt"]
    draw_choice -->|"UIKit Views / Layers"| pic_enc["Encode Render Node/Shown tree as TSV + temp PNGs -> Android IosPicturesView"]

    run_loop --> http_req["NSURLConnection / NSURLSession / NSData URL fetch"]
    http_req --> ios_mode{"gamebridge_offline mode"}
    ios_mode -->|"Off"| err_net["Return NSURLErrorNotConnectedToInternet (-1009)"]
    ios_mode -->|"Offline"| ans_vault["answer_global (family / vault index.bin + blobs/)"]
    ios_mode -->|"Record"| live_jni["JNI -> IosGameActivity -> OfflineIosHttp (big-endian response) -> record_global_exchange"]

    run_loop --> stop_ev{"How process ends"}
    stop_ev -->|"Clean swipe-away"| settle["Wait for background save (<=10s) -> tryAutoSwitchLocalVault -> kill :ios"]
    stop_ev -->|"Crash / fatal trap"| crash_rep["Drain output pipe + stacks + imports -> copy ios-run.log to Download/Game Bridge/logs -> write 1 byte to notice pipe -> AlertDialog"]
```

---

## 8. Master Binary Format & Saved File Index

### 8.1 Custom & Standard Binary Formats

| Magic / Signature | Version | Byte Order | Integrity Check | Used By | Location |
|---|---|---|---|---|---|
| `GBVAULT1` | `u32 = 1` | Little-endian | Trailing 32-byte SHA-256 over magic, version, length, and JSON payload | `offline_engine/src/vault.rs`, `OfflineVaultArchive.kt` | `<vault>/index.bin` |
| `GBVEXPT1` | `u32 = 1` | Little-endian | Verified via per-blob SHA-256 on import + `commit_import` stream SHA-256 | `offline_engine/src/vault.rs`, `OfflineVaultArchive.kt`, `BackupWriter` | `offline/vault.bin`, user-exported packs, staging files |
| `GBOFFLN1` | none | Little-endian | Bounds check only (no checksum) | `converter/src/offline.rs`, `offline_engine/src/pack.rs` | `lib/<abi>/libarm32_bridge_offline.so` |
| `GBTX1\0\0\0` | v1 in magic | Little-endian | Max 64 Mi pixels check | `src/game_tweaks/texture_pack_pixels.rs` | `assets/gamebridge-textures.pack` |
| `GBTX` | none (12B header) | Little-endian (`u32 w, h`) | Length check vs `w * h * 4` | `ios/src/apple/graphics/texture_cache.rs` | `<home>/Library/Caches/GameBridge textures/*.rgba` |
| `APS2` | Android packed relocs | Little-endian (SLEB128) | ELF bounds | `src/engine/elf_modern.rs`, `pacer/src/got.rs` | Inside ELF32/ELF64 dynamic tables |
| `\x7fELF` | ELF32 / ELF64 | Little-endian | Header + section checks | `converter/`, `src/engine/elf.rs`, `pacer/src/got.rs` | Native `.so` libraries |
| `0xFEEDFACF` / `MH_MAGIC` / `0xCAFEBABE` | Mach-O 64 / 32 / Fat | LE (thin) / BE (fat) | Command & slice checks | `ios/src/loader/macho.rs`, `ios/iphone_32bit_reader/` | iPhone `.app` executables |

### 8.2 Quick Directory Map of All Saved Data

```text
<shared storage>/
├── Game Bridge/
│   ├── Android/                 # Downloaded Android APKs, bundles (.xapk/.apkm/.apks), .obb
│   ├── iPhone/                  # Unpacked iPhone <Game>.app/ folders (Info.plist, executable, GameBridgeTextures.txt)
│   └── Originals/               # Spare copies and already-unpacked .ipa archives
├── Android/obb/<package>/       # Active Android expansion files (main.<ver>.<pkg>.obb, patch.*)
└── Download/Game Bridge/logs/   # Saved iPhone crash/error reports (<Game> YYYY-MM-DD HHMMSS.txt)

<Game Bridge app filesDir>/
├── games.json                   # Last scan snapshot + seen[] file stat cache
├── icons/<uuid>.png             # Content-hashed card icons
├── backup-fingerprints.txt      # Local SHA-256 cache for incremental backups
├── game-settings/<bundleId>     # Per-iPhone-game on/off switches (key=0|1)
├── ios/<name>/                  # Active iPhone game home sandbox
│   ├── Documents/               # Game save files & SQLite databases
│   ├── Library/
│   │   ├── Preferences/
│   │   │   ├── <bundleId>.plist         # NSUserDefaults (XML plist)
│   │   │   └── ubiquitous-kvs.plist     # NSUbiquitousKeyValueStore (binary plist)
│   │   ├── Application Support/
│   │   ├── Caches/GameBridge textures/  # GBTX decoded PVRTC RGBA cache (<=1 GiB LRU, not backed up)
│   │   ├── keychain.plist               # Keychain items (XML plist)
│   │   └── device-id                    # Vendor UUID text
│   ├── tmp/                     # UE3 patched files, .gamebridge-pictures/, gb-download-*.bin
│   ├── gamebridge-offline/      # Shared Offline Vault (same layout as Android below)
│   ├── ios-run.log              # Current run log (plus ios-run.prev.log)
│   └── lists/pictures-*.txt     # Optional debug render snapshots (IOS_TRACE_LISTS)
├── ios-reset/<name>/            # Single undo copy after Reset progress
└── ios-replaced/<name>/         # Safety copy of saves replaced by Restore

<Game Bridge shared_prefs>/
├── converter.xml                # oldest_target_sdk
├── backups.xml                  # SAF folder URI/name, last stats, auto_enabled, auto_days
├── hidden_games.xml             # hidden_state_keys
├── offline_auto_switch.xml      # auto_switched_games, keep_recording_games
├── iphone-names.xml             # CFBundleIdentifier -> custom name
├── iphone-apps.xml              # declined launcher packages
└── moved-folders.xml            # old .app path -> new .app path

<Converted Android game filesDir>/
├── arm32bridge-sounds.txt       # Cocos2dx audio preload log (32-bit games)
└── gamebridge-offline/          # Offline Vault (32-bit & 64-bit games)
    ├── config.json              # OfflineMode, game_family, host_routes, auto-switch flags
    ├── index.bin                # GBVAULT1 binary index + SHA-256
    ├── blobs/<sha256>           # Immutable deduplicated raw HTTP response bodies (<=4 GiB)
    ├── state/<host>.json        # Transactional dynamic server save (e.g. Storm8 Farm)
    ├── crawl_queue.json         # Resumable catalog asset queue (<=50,000 URLs)
    ├── diagnostics.json         # Counters, readiness, <=64 unique issues
    └── downloads/<id>-<name>    # Files saved by OfflineDownloadManager

<Converted Android game shared_prefs>/
└── ExpansionPrefs.xml           # mainFileName, patchFileName, TimeStamp (seeded by LegacyCompat)

<SAF Backup Folder>/Game Bridge/
├── Games/ & Games.txt           # Mirrored shared Game Bridge/ (.app zipped as .app.zip)
├── Games on <uuid>/ & .txt      # Mirrored SD/USB drive Game Bridge/ folders
├── <package>/                   # Android backup: apk/, obb/, offline/vault.bin, icon.png, info.txt
└── ios/<name>/                  # iPhone backup: save/, icon.png, info.txt
```
