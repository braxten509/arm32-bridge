# Game Bridge (arm32-bridge)

## Project Summary

Game Bridge lets modern 64-bit-only Android phones (like the Pixel 10) play older 32-bit Android games and (in VERY early experimental stages) 64-bit or 32-bit **iPhone games** directly on the device without root. It converts 32-bit Android apps by pairing them with an on-device ARM32-to-ARM64 translator, runs iPhone games through a native Mach-O loader and Apple compatibility layer, and can also lift frame-rate caps on 64-bit (and 32-bit) Android/iOS games. It includes an offline play engine for games whose original servers have shut down, along with on-device and external folder backups.

## Diagrams

For the complete system data model, storage layout, and runtime tables, see the **[Full Data Model & Entity-Relationship Diagram](docs/entity_relationship_diagram.md)**.

### 1. From Downloaded Game to Playing

```mermaid
flowchart LR
    A["Downloaded Game File (.apk, .xapk, .ipa, .app, .obb)"] --> B["Game Bridge App (Scans and lists cards)"]
    B --> C["Convert or Unpack (Rewrites APK or sets up iOS sandbox)"]
    C --> D["Install or Launch (Signed on-device, no root)"]
    D --> E["Play on Phone (Saves, offline vault, backups)"]
```

### 2. The Four Game Paths

```mermaid
flowchart TD
    Root["Game Bridge"] --> A32["32-bit Android Game"]
    Root --> A64["64-bit Android Game"]
    Root --> I64["64-bit iPhone Game"]
    Root --> I32["32-bit iPhone Game"]

    A32 --> A32R["APK Converter + ARM32-to-ARM64 Translator (src/translator, src/android)"]
    A64 --> A64R["Frame-Rate Helper (pacer/)"]
    I64 --> I64R["Native Mach-O Loader + Apple Layer (ios/)"]
    I32 --> I32R["Apple Layer + Shared 32-bit Translator (ios/src/iphone_32bit, src/translator)"]
```

### 3. High-Level Entity-Relationship Diagram

```mermaid
erDiagram
    GAME_BRIDGE_APP {
        string package_name PK "dev.braxten.gamebridge"
        string files_dir "App-private storage"
        string backup_tree_uri "SAF backup folder URI"
    }

    DOWNLOADED_GAME_FILE {
        string file_path PK "Shared storage path"
        enum format "apk, xapk, apkm, apks, ipa, app, obb"
        enum arch "arm32, arm64, ios64, ios32"
        int size_bytes
    }

    GAMES_SCAN_CACHE {
        string file_path PK,FK "Indexed by downloaded file path"
        string display_name
        string package_or_bundle_id
        string icon_path "Cached icon PNG"
    }

    APP_PREFERENCES {
        string pref_file PK "7 SharedPreferences XML files"
        string key PK
        string value
    }

    SIGNING_KEY {
        string alias PK "Android KeyStore RSA key"
        string cert_sha256 "Signs v1/v2 APKs and pins IPC"
    }

    CONVERTER_PIPELINE {
        string job_id PK "libapkconvert.so run"
        string input_path FK
        enum mode "bridge32, pacer64"
        bool embed_offline_pack
    }

    CONVERTED_ANDROID_APK {
        string package_name PK "Installed game package"
        string obb_dir "Android/obb/package"
        enum runtime_lib "libarm32_bridge.so or libgamebridge_pacer.so"
        string signer_sha256 FK
    }

    IPHONE_HOME_SANDBOX {
        string game_name PK "files/ios/name"
        string bundle_id UK "CFBundleIdentifier"
        enum arch "ios64 or ios32"
        string settings_path "game-settings/bundleId"
    }

    OFFLINE_VAULT {
        string vault_dir PK "gamebridge-offline/"
        string owner_id FK "Android package or iOS game"
        bool record_live_http
        int stored_entries "Captured responses & state"
    }

    BACKUP_TREE {
        string saf_root PK "External/cloud Game Bridge/"
        string fingerprints_sha256 "Incremental sync hashes"
        bool include_originals "Optional Games/ copy"
    }

    GAME_BRIDGE_APP ||--|| GAMES_SCAN_CACHE : "caches scan results"
    GAME_BRIDGE_APP ||--|{ APP_PREFERENCES : "persists settings"
    GAME_BRIDGE_APP ||--|| SIGNING_KEY : "owns signing key"
    GAME_BRIDGE_APP ||--o{ IPHONE_HOME_SANDBOX : "manages iOS sandboxes"
    GAME_BRIDGE_APP ||..o| BACKUP_TREE : "mirrors & restores via SAF"

    DOWNLOADED_GAME_FILE }o..o{ GAMES_SCAN_CACHE : "indexed in"
    DOWNLOADED_GAME_FILE ||--o| CONVERTER_PIPELINE : "feeds"
    SIGNING_KEY ||..o{ CONVERTED_ANDROID_APK : "signs"
    CONVERTER_PIPELINE ||--o{ CONVERTED_ANDROID_APK : "produces"

    CONVERTED_ANDROID_APK ||--o| OFFLINE_VAULT : "owns Android vault"
    IPHONE_HOME_SANDBOX ||--o| OFFLINE_VAULT : "owns iOS vault"
    GAME_BRIDGE_APP ||..o{ OFFLINE_VAULT : "controls via IPC or files"

    DOWNLOADED_GAME_FILE }o..o| BACKUP_TREE : "backed up to Games/"
    CONVERTED_ANDROID_APK }o..o| BACKUP_TREE : "backed up with OBB & vault"
    IPHONE_HOME_SANDBOX }o..o| BACKUP_TREE : "backed up with saves"
```

## Demo Video or GIF

https://github.com/user-attachments/assets/09c6e29e-2017-4837-8f19-2e738c417572

This is a demo showing an old 32-bit game called "Assasin's Creed: Pirates" successfully running on a Pixel 10 GrapheneOS android system. It also includes optimizations the original game did not have, including allowing the game to run at 60 fps instead of the 30 fps cap it had when the game was live.

## What Did You Learn?

- **The importance of structure and code-cleanliness in large AI projects.** While it was built by AI, a common problem in programs where AI is the programmer is that it compounds dumber-and-dumber organization/code decisions (especially a lack of any semblance of modularity) and you will notice that the same AI in the same codebase 1-2 months later seems to be making the most rookie mistakes. I have found that enforcing good structure via a small harness (in the project it's the STRUCTURE.md file) along with some styling rules makes a monumental difference. One of the reasons is that even tohugh I may not be thoroughly reading the code, being able to read and undersrtand the project structure, such as folder and file names, helps me guide the AI and point out dumb decisions it makes and correct it. The code *also* must follow code-cleanliness rules that make it so I can read and critique its decisions.
- **AI is an awful architect.** If you have ever tried to have AI make something that *just works*, it often has many bugs on the first run, and then when you want to change things but want it to make decisions, it becomes even worse. **Do not let AI drive the project**, it will absolutely fail you and the outcome will be very disappointing. The human is the architect, not the AI.
- **You still need to think.** The moment you start just acceptng every decision AI proposes or even let it make most decisions autonomously, you will find yourself quite disapointed with the outcome (similar to the point above). Even with you being the architect, it's essential that you are *reading* the things the AI reports and asking it to explain so that the outcome can be somewhat decent. Critique it, ask questions and make the AI consider if the code/functionality would work in a difficult situation (it often won't). AI does not replace humans nor thinking.

## Does This Project Integrate With AI?

No. Game Bridge runs locally on the phone and does not integrate with AI.

## How Did You Use AI to Build This Project?

- AI did all the coding, I did all the thinking, decision making, leading of the architecture, most of the testing, etc.

## Why This Project Is Interesting to Me

I just switched from iOS to Android and I was really disappointed to see that some of the old Android games I used to love were no longer player without a massive entire-system emulator. I also wanted to still play some old 32bit iOS games, and so I made this program to make that a possibilty.

## License

Copyright (C) 2026 Braxten Chenay

This program is free software; you can redistribute it and/or modify it under the terms of the GNU General
Public License as published by the Free Software Foundation; either version 2 of the License, or (at your
option) any later version. See [LICENSE](LICENSE).

The bridge, the converter and the engine for 32-bit iPhone games are built with
[Unicorn](https://www.unicorn-engine.org/) (GPL version 2, patched copy in `vendor/unicorn-engine-sys`, changes
listed in its ARM32-BRIDGE.md), so those programs as built are shared under GPL version 2.

The engine for 64-bit iPhone games is a separate program without Unicorn. It can carry Swift's open libraries
([Apache 2.0 with Swift's runtime exception](ios/swift_libraries/license.txt)) and OpenCombine
([MIT](ios/swift_libraries/combine/license.txt), changes to both listed in
[their README](ios/swift_libraries/README.md)), which you build yourself; none are in this repository. As built, it
is shared under [GPL version 3](docs/licenses/gpl_3.txt), because the Apache license doesn't go together with version 2.
Its script engine is a patched copy of rquickjs-sys with QuickJS (MIT) in `vendor/rquickjs-sys`, changes listed in its
ARM32-BRIDGE.md.

The app's **Licenses** link lists every part and its license (made by `tools/collect_licenses.py`).
