//! Command-line runner for inspecting Mach-O fixups and launching 64-bit iOS app bundles.
//!
//! Used by PC test scripts (`ios/tools/run-pc.sh`, `ios/tools/check-fixups.sh`) and developer
//! runs under QEMU. Uses `gamebridge_ios::loader::{macho, pretend_video, start, trap}`
//! and `gamebridge_offline` (web access, off by default).
//!
//! Main parts, in order: usage message, `main` argument dispatch, `go_online`, `run` launcher, and
//! `print_fixups` Mach-O inspector.

use std::process::ExitCode;

use gamebridge_ios::loader::macho::{BindKind, Image};

fn usage() -> ExitCode {
    eprintln!("usage: ios-run fixups <program>          print the program's fix-up lists");
    eprintln!("       ios-run run <App.app> [--keep-going]  start the game (64-bit ARM only)");
    eprintln!("       ios-run own-tests [part of a name] [--ignored]  run the own tests (builds with own_tests only)");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("fixups") if args.len() == 3 => print_fixups(&args[2]),
        Some("run") if args.len() >= 3 => run(&args[2], args[3..].iter().any(|arg| arg == "--keep-going")),
        #[cfg(all(target_arch = "aarch64", feature = "own_tests"))]
        Some("own-tests") => {
            let wanted = args[2..].iter().find(|arg| !arg.starts_with("--"));
            let ignored = args[2..].iter().any(|arg| arg == "--ignored");
            gamebridge_ios::open_doors();
            match gamebridge_ios::own_tests::run_all(wanted.map_or("", String::as_str), ignored) {
                true => ExitCode::SUCCESS,
                false => ExitCode::FAILURE,
            }
        }
        _ => usage(),
    }
}

/// Set to a file to keep the lasting list of missing functions on the PC too.
#[cfg(target_arch = "aarch64")]
const LIST_VARIABLE: &str = "IOS_MISSING_LIST";

/// Set to a folder to let the game reach the internet on the PC; what it fetches is kept there.
#[cfg(target_arch = "aarch64")]
const WEB_VARIABLE: &str = "IOS_WEB_FOLDER";

/// How many seconds every video lasts on the PC, which shows none; without it they are skipped.
#[cfg(target_arch = "aarch64")]
const VIDEO_VARIABLE: &str = "IOS_VIDEO_SECONDS";

#[cfg(target_arch = "aarch64")]
fn go_online(folder: std::path::PathBuf) -> Result<(), String> {
    gamebridge_offline::init_global(gamebridge_offline::EngineOptions {
        files_folder: folder,
        library_folder: None,
        apk_path: None,
        build_id: String::new(),
    })?;
    gamebridge_offline::set_global_mode(gamebridge_offline::OfflineMode::Record)
}

#[cfg(target_arch = "aarch64")]
fn run(app: &str, keep_going: bool) -> ExitCode {
    if let Some(folder) = std::env::var_os(WEB_VARIABLE) {
        if let Err(error) = go_online(folder.into()) {
            eprintln!("can't go online: {error}");
            return ExitCode::FAILURE;
        }
    }
    let length = std::env::var(VIDEO_VARIABLE).ok();
    if let Some(length) = length.and_then(|length| length.parse().ok()) {
        gamebridge_ios::loader::pretend_video::register(length);
    }
    if let Some(file) = std::env::var_os(LIST_VARIABLE) {
        let game = std::path::Path::new(app).file_stem().unwrap_or_default();
        arm32_bridge::engine::missing_list::keep_in(file.as_ref(), &game.to_string_lossy());
    }
    gamebridge_ios::loader::trap::KEEP_GOING.store(keep_going, std::sync::atomic::Ordering::Relaxed);
    match gamebridge_ios::loader::start::run(app) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("can't start {app}: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(target_arch = "aarch64"))]
fn run(_app: &str, _keep_going: bool) -> ExitCode {
    eprintln!("running games needs a 64-bit ARM build (use qemu-aarch64 on a PC)");
    ExitCode::FAILURE
}

fn print_fixups(path: &str) -> ExitCode {
    let file = match std::fs::read(path) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("can't read {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let image = match Image::parse(&file) {
        Ok(image) => image,
        Err(error) => {
            eprintln!("can't read {path}: {error}");
            return ExitCode::FAILURE;
        }
    };
    for address in &image.rebases {
        println!("rebase {address:#x}");
    }
    for bind in &image.binds {
        let kind = match bind.kind {
            BindKind::Normal => "bind",
            BindKind::Lazy => "lazy",
            BindKind::Weak => "weak",
        };
        println!(
            "{kind} {:#x} {} {} {}",
            bind.address,
            bind.addend,
            image.library_name(bind.library_ordinal),
            bind.symbol
        );
    }
    ExitCode::SUCCESS
}
