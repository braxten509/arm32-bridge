//! Starts an iPhone app: opens the doors, registers every stand-in, loads the program and calls its `main`.
//!
//! Used by `ios/src/main.rs` (PC runner) and `super::android` (phone app). Uses `super::{load, report, run,
//! start_up, program_loader_image}`, `crate::apple_system`, `crate::apple_objects`, and
//! `super::translator_link` for a 32-bit iPhone program.
//!
//! Main parts, in order: `run` and `find_program`.

pub fn run(app_folder: &str) -> Result<(), String> {
    crate::open_doors();
    let app_folder = std::fs::canonicalize(app_folder).map_err(|error| format!("{app_folder}: {error}"))?;
    let app_folder = app_folder.to_string_lossy().into_owned();
    super::report::seconds_since_start();
    super::report::install_crash_handler();
    super::report::schedule_stack_dump();
    super::report::schedule_test_crash();
    crate::apple_system::threads::note_this_thread();
    crate::apple::core_data::run_loop::mark_main_thread();
    arm32_bridge::offline_servers::register_families();
    if gamebridge_offline::global_engine().is_none() {
        let home = crate::apple::core_data::foundation::home();
        let _ = gamebridge_offline::init_global(gamebridge_offline::EngineOptions {
            files_folder: std::path::PathBuf::from(home),
            library_folder: None,
            apk_path: None,
            build_id: String::new(),
        });
    }
    super::run::setup();
    crate::apple::media::web::cleanup_stale_temp_files();
    let program = find_program(&app_folder)?;
    // armv7-only programs run on the translator; the window, run loop and the rest stay ours.
    let file = std::fs::read(&program).map_err(|error| format!("can't read {program}: {error}"))?;
    if let Some(ended) = super::translator_link::run_32_bit(file, &app_folder, &program) {
        return ended;
    }
    crate::apple_objects::endings::install();
    crate::log!("loading {program}");
    let loaded = super::load::load(&app_folder, &program)?;
    crate::log!(
        "loaded at {:#x}..{:#x} (moved by {:#x}), {} rebases, {} binds",
        loaded.start,
        loaded.end,
        loaded.slide,
        loaded.image.rebases.len(),
        loaded.image.binds.len()
    );
    // Before any of the game's code, which may ask for Game Center at once.
    crate::apple::services::game_center::start();
    // `+load` methods and start-up functions may already ask for them (`_NSGetArgv`).
    let arguments = super::start_up::arguments(&program, loaded.start);
    // Each library's start-up code, then the program's own.
    super::start_up::initialize(loaded.number);

    let entry = loaded.image.entry_offset.ok_or("program has no main entry point")?;
    let main_address = loaded.start + entry as usize;
    crate::log!("calling main at {}", super::load::describe_address(main_address));
    let code = super::program_loader_image::call(
        main_address,
        arguments.count,
        arguments.values,
        arguments.environment,
        arguments.apple,
        arguments.program_variables,
    );
    crate::log!("main returned {code}");
    super::report::finish(code);
}

fn find_program(app_folder: &str) -> Result<String, String> {
    let info = std::path::Path::new(app_folder).join("Info.plist");
    // Info.plist may be XML or binary (common in App Store files), so read it with the full reader.
    let declared = std::fs::read(&info)
        .ok()
        .and_then(|bytes| crate::apple::core_data::plist::parse(&bytes))
        .and_then(|value| match value.get("CFBundleExecutable") {
            Some(crate::apple::core_data::plist::Value::String(name)) => Some(name.clone()),
            _ => None,
        });
    if let Some(name) = declared {
        return Ok(format!("{app_folder}/{name}"));
    }
    let name = std::path::Path::new(app_folder)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or("can't tell the program name")?;
    Ok(format!("{app_folder}/{name}"))
}
