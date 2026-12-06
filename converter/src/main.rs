//! apk-convert: turns a 32-bit-only Android game APK into one that runs on 64-bit-only phones.
//!
//! It works the same way on the PC (tools/convert.sh) and on the phone (the Game Bridge app). The result is
//! unsigned; the caller signs it.
//!
//! - Every 32-bit library lib<name>.so is replaced by the shared stand-in and
//!   kept next to it as lib<name>-arm32.so. The bridge is added once as
//!   libarm32_bridge.so; each stand-in hands its original to it when Java
//!   loads the stand-in.
//! - Known fixes for particular games (fixes.rs) are applied to their exact
//!   libraries, and their bridge settings go in a settings file next to the bridge.
//! - Known Java-side problems are fixed in the dex files (dex.rs), and
//!   android:extractNativeLibs is turned on so the parts are files (manifest.rs).
//! - Phone functions the libraries import that the bridge lacks are listed.
//! - A 64-bit game (with --pacer) keeps its own libraries and gets Game
//!   Bridge's frame helper instead (pacer/): libgamebridge_pacer.so next to its
//!   libraries, the Java class that loads it as the next classesN.dex, and that
//!   class listed in the manifest as a content provider (manifest.rs). The dex
//!   fixes apply too (the onDrawFrame frame limiter one matters here).
//! - A bundle (.xapk, .apkm, .apks: one game split over several APKs, see
//!   bundle.rs) becomes a folder instead: every piece, converted or copied, as
//!   its own APK (sign them all with the same key and install them together),
//!   plus the game data under obb/ (copy it to /sdcard/Android/obb/).
//!   Pieces made only for other kinds of phones (x86) are left out.
//!
//! Usage (the options are read in `cli.rs`):
//!
//! ```text
//! apk-convert <game.apk|bundle> <out.apk|out folder> --bridge <libarm32_bridge.so> --standin <libstandin.so>
//!             [--pacer <libgamebridge_pacer.so>] [--work <scratch dir>] [--abi <output ABI, default arm64-v8a>]
//!             [--min-target-sdk <N>] [--offline-pack <folder>]
//! apk-convert --inspect <game.apk|bundle> [--base <out.apk>] [--work <scratch dir>]
//! ```
//!
//! - `--abi x86_64` makes a copy for the PC's Android emulator, with an x86_64 bridge and stand-in.
//! - `--min-target-sdk N` raises the game's target Android version to N: phones without root refuse older ones.
//! - `--offline-pack folder` makes the game play offline: its servers are answered on the phone from the folder
//!   (offline.rs).
//! - `--inspect` only looks and prints `kind apk|bundle`, `data yes|no` for a bundle (carries game data),
//!   `download yes|no` (the game's own code starts Google Play's expansion-file download, and doesn't download
//!   its data file itself from a web address in its code), `bits 32|64|none` (what native code the game has) and
//!   `engine yes|no` (built with a known game engine, or with its own: see `own_engine` in inspect.rs). With
//!   --base it copies a bundle's base APK (the piece with the Java code) out, for reading its name and icon.
//!
//! Progress goes to stdout, one line each: `step <text>`, `abi <abi>`, `fix <file>: <what>`, `warn <text>`,
//! `missing <name>`, `piece <file>`, `obb <path>`, `done <out>`, or `error <text>`.
//!
//! Exit codes: 0 converted, 2 usage, 3 already 64-bit (and no --pacer given), 4 no ARM code, 1 other failure.
//!
//! Main parts: `main()` below picks the job; `cli.rs` reads the options, `convert.rs` runs a conversion,
//! `rewrite.rs` rewrites one APK, `raise_target.rs` and `inspect.rs` are the two smaller jobs. `bundle.rs`,
//! `dex.rs`, `fixes.rs`, `icon.rs`, `manifest.rs`, `needed.rs` and `offline.rs` are the helpers they use.

mod bundle;
mod cli;
mod convert;
mod dex;
mod dex_http_client;
mod dex_offline_client_shims;
mod dex_offline_shims;
mod dex_phone_ids;
mod dex_queries;
mod dex_reader;
mod dex_runtime_shims;
mod dex_sections;
mod dex_shim_rules;
mod dex_table_merge;
mod dex_tables;
mod fixes;
mod icon;
mod inspect;
mod little_endian;
mod manifest;
mod manifest_edits;
mod needed;
mod offline;
mod raise_target;
mod rewrite;

use std::process::ExitCode;

use crate::cli::{parse, Command};
use crate::convert::{convert, convert_bundle};
use crate::inspect::inspect;
use crate::raise_target::raise_target_apk;

fn main() -> ExitCode {
    let options = match parse() {
        Ok(Command::Convert(options)) => options,
        Ok(Command::Inspect { input, base, work }) => {
            return match inspect(&input, base.as_deref(), &work) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    println!("error {error}");
                    ExitCode::FAILURE
                }
            };
        }
        Ok(Command::RaiseTarget { input, output, minimum }) => {
            return match raise_target_apk(&input, &output, minimum) {
                Ok(()) => ExitCode::SUCCESS,
                Err(Failure::Other(error)) => {
                    println!("error {error}");
                    ExitCode::FAILURE
                }
                Err(_) => ExitCode::FAILURE,
            };
        }
        Err(error) => {
            eprintln!("apk-convert: {error}");
            eprintln!("usage: apk-convert <game.apk|bundle> <out.apk|folder> --bridge <lib> --standin <lib> [--work <dir>] [--abi <abi>]");
            eprintln!("       apk-convert --inspect <game.apk|bundle> [--base <out.apk>] [--work <dir>]");
            return ExitCode::from(2);
        }
    };
    let scratch = options.work.join(format!("apk-convert-pieces-{}", std::process::id()));
    let result = match bundle::open(&options.input, &scratch) {
        Ok(Some(bundle)) => convert_bundle(&options, bundle),
        Ok(None) => convert(&options),
        Err(error) => Err(Failure::Other(error)),
    };
    let _ = std::fs::remove_dir_all(&scratch);
    match result {
        Ok(()) => {
            println!("done {}", options.output.display());
            ExitCode::SUCCESS
        }
        Err(Failure::Already64) => {
            println!("error This game already has 64-bit code, so it doesn't need converting.");
            ExitCode::from(3)
        }
        Err(Failure::No32) => {
            println!("error This app has no ARM code, so there is nothing to convert.");
            ExitCode::from(4)
        }
        Err(Failure::Other(error)) => {
            println!("error {error}");
            ExitCode::FAILURE
        }
    }
}

enum Failure {
    Already64,
    No32,
    Other(String),
}

impl<E: std::fmt::Display> From<E> for Failure {
    fn from(error: E) -> Self {
        Failure::Other(error.to_string())
    }
}
