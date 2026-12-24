//! Startup runner for an iPhone app bundle: registers stand-ins, loads binary, and calls `main`.
//!
//! Used by `ios/src/main.rs` (PC runner) and `super::android` (phone launcher). Uses
//! `super::{cxx, load, report, symbols}`, `crate::apple_objects`, `crate::apple_system` (with its
//! `program_arguments`),
//! `crate::fw`, and `crate::iphone_32bit` (when launching a 32-bit iPhone program).
//!
//! Main parts, in order: `setup` symbol registration, `run` launcher, and `find_program`.

use std::ffi::CString;

pub fn setup() {
    super::symbols::with(|registry| {
        crate::apple::register(registry);
        crate::apple_objects::register(registry);
        crate::apple_system::register(registry);
        super::cxx::register(registry);
    });
    crate::log!(
        "{} stand-in symbols ready",
        super::symbols::with(|registry| registry.len())
    );
}

pub fn run(app_folder: &str) -> Result<(), String> {
    let app_folder = std::fs::canonicalize(app_folder).map_err(|error| format!("{app_folder}: {error}"))?;
    let app_folder = app_folder.to_string_lossy().into_owned();
    super::report::seconds_since_start();
    super::report::install_crash_handler();
    super::report::schedule_stack_dump();
    super::report::schedule_test_crash();
    crate::apple_system::threads::note_this_thread();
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
    setup();
    let program = find_program(&app_folder)?;
    // armv7-only programs run on the translator; the window, run loop and the rest stay ours.
    let file = std::fs::read(&program).map_err(|error| format!("can't read {program}: {error}"))?;
    if crate::iphone_32bit::is_guest32_program(&file) {
        drop(file);
        crate::log!("loading {program} (32-bit: runs on the translator)");
        return crate::iphone_32bit::run(&app_folder, &program);
    }
    drop(file);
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
    // `+load` methods may already ask for them (`_NSGetArgv`).
    crate::apple_system::program_arguments::set(&program);
    crate::apple_objects::runtime::run_load_methods();

    let count = crate::apple_system::program_arguments::count();
    let argv = crate::apple_system::program_arguments::arguments();
    let envp = crate::apple_system::program_arguments::environment();
    let apple_strings = [CString::new(format!("executable_path={program}")).unwrap()];
    let apple: Vec<usize> = apple_strings
        .iter()
        .map(|text| text.as_ptr() as usize)
        .chain([0])
        .collect();
    let program_vars = [loaded.start, 0, 0, 0, 0];

    if let Some(section) = loaded.image.section("__DATA", "__mod_init_func") {
        let start = section.address.wrapping_add(loaded.slide) as usize;
        let functions = section.size as usize / 8;
        crate::log!("running {functions} start-up functions");
        for index in 0..functions {
            let function = unsafe { *((start + index * 8) as *const usize) };
            let initializer: extern "C" fn(i32, usize, usize, usize, usize) = unsafe { std::mem::transmute(function) };
            initializer(
                count,
                argv,
                envp,
                apple.as_ptr() as usize,
                program_vars.as_ptr() as usize,
            );
        }
        crate::log!("start-up functions done");
    }

    let entry = loaded.image.entry_offset.ok_or("program has no main entry point")?;
    let main_address = loaded.start + entry as usize;
    crate::log!("calling main at {}", super::load::describe_address(main_address));
    let main: extern "C" fn(i32, usize, usize, usize) -> i32 = unsafe { std::mem::transmute(main_address) };
    let code = main(count, argv, envp, apple.as_ptr() as usize);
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
