//! Running each file's start-up code once, a library's before that of the files using it.
//!
//! Used by `super::run` (before `main`) and `super::load` (after `dlopen`). Uses
//! `super::{images, macho}`, `crate::apple_objects` (+load methods), and
//! `crate::apple_system::program_arguments`.
//!
//! For each file, after the libraries it depends on: its Objective-C +load methods, then
//! its C++ constructors (`__mod_init_func` and `__init_offsets`), as dyld does.
//!
//! As in dyld, one re-entrant lock covers all start-up code, so two threads whose
//! libraries open each other can't wait for one another.
//!
//! Main parts, in order: `Arguments` (what every initializer and `main` get), `initialize`,
//! one file's start-up code, and `Turn` (the lock).

use std::collections::HashSet;
use std::ffi::CString;
use std::sync::{Condvar, LazyLock, Mutex, MutexGuard, OnceLock};

use super::images::{self, Loaded};
use super::macho::{SECTION_INITIALIZER_OFFSETS, SECTION_INITIALIZER_POINTERS, SECTION_TYPE_MASK};

type Initializer = extern "C" fn(i32, usize, usize, usize, usize);

/// What `main` and every start-up function are given.
pub struct Arguments {
    pub count: i32,
    pub values: usize,
    pub environment: usize,
    pub apple: usize,
    /// Apple's ProgramVars: header, then places for argc, argv, environ and the name.
    program_variables: usize,
}

static ARGUMENTS: OnceLock<Arguments> = OnceLock::new();
/// The thread running start-up code, and how deep it is in it.
static OWNER: Mutex<Option<(u64, usize)>> = Mutex::new(None);
static FREED: Condvar = Condvar::new();
/// The files whose start-up code has begun, and those whose has ended.
static STARTED: LazyLock<Mutex<HashSet<usize>>> = LazyLock::new(Default::default);
static FINISHED: LazyLock<Mutex<HashSet<usize>>> = LazyLock::new(Default::default);

/// Makes the program's arguments (once), kept for the rest of the run.
pub fn arguments(program: &str, header: usize) -> &'static Arguments {
    ARGUMENTS.get_or_init(|| {
        crate::apple_system::program_arguments::set(program);
        let text = |text: String| CString::new(text).unwrap_or_default().into_raw() as usize;
        let list = |words: Vec<usize>| Box::leak(words.into_boxed_slice()).as_ptr() as usize;
        Arguments {
            count: crate::apple_system::program_arguments::count(),
            values: crate::apple_system::program_arguments::arguments(),
            environment: crate::apple_system::program_arguments::environment(),
            apple: list(vec![text(format!("executable_path={program}")), 0]),
            program_variables: list(vec![header, 0, 0, 0, 0]),
        }
    })
}

/// Runs the start-up code of file `number` and of what it needs, if not run yet. One
/// thread at a time runs start-up code; it may ask again from inside it (`dlopen`).
pub fn initialize(number: usize) {
    // Without this, a `dlopen` of a ready file would wait for another file's start-up.
    if is_finished(number, &mut HashSet::new()) {
        return;
    }
    let _turn = Turn::take();
    visit(number, &mut HashSet::new());
}

fn visit(number: usize, visited: &mut HashSet<usize>) {
    if !visited.insert(number) {
        return;
    }
    let Some(file) = images::image_at(number) else {
        return;
    };
    for dependency in file.needed(false) {
        visit(dependency, visited);
    }
    run_once(file);
    // Files that need each other: the one marked "upward" comes after.
    for dependency in file.needed(true) {
        visit(dependency, visited);
    }
}

/// Runs one file's start-up code, unless it has run or is running further up this thread.
fn run_once(file: &Loaded) {
    if !lock(&STARTED).insert(file.number) {
        return;
    }
    crate::apple_objects::runtime::run_load_methods(file.number);
    run_initializers(file);
    lock(&FINISHED).insert(file.number);
}

/// Whether file `number` and all it needs have run their start-up code.
fn is_finished(number: usize, seen: &mut HashSet<usize>) -> bool {
    if !seen.insert(number) {
        return true;
    }
    if !lock(&FINISHED).contains(&number) {
        return false;
    }
    images::image_at(number).is_some_and(|file| {
        file.needed(false)
            .chain(file.needed(true))
            .all(|next| is_finished(next, seen))
    })
}

/// This thread's turn to run start-up code. It is the only lock of ours held while the
/// game's code runs.
struct Turn;

impl Turn {
    fn take() -> Turn {
        let me = unsafe { libc::pthread_self() } as u64;
        let mut owner = lock(&OWNER);
        loop {
            match &mut *owner {
                None => {
                    *owner = Some((me, 1));
                    return Turn;
                }
                Some((thread, depth)) if *thread == me => {
                    *depth += 1;
                    return Turn;
                }
                Some(_) => owner = FREED.wait(owner).unwrap_or_else(|poisoned| poisoned.into_inner()),
            }
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut owner = lock(&OWNER);
        if let Some((_, depth)) = &mut *owner {
            *depth -= 1;
            if *depth == 0 {
                *owner = None;
                FREED.notify_one();
            }
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn run_initializers(file: &Loaded) {
    let mut functions = Vec::new();
    for section in file.image.segments.iter().flat_map(|segment| &segment.sections) {
        let start = section.address.wrapping_add(file.slide) as usize;
        match section.flags & SECTION_TYPE_MASK {
            SECTION_INITIALIZER_POINTERS => {
                for index in 0..section.size as usize / 8 {
                    functions.push(unsafe { ((start + index * 8) as *const usize).read_unaligned() });
                }
            }
            SECTION_INITIALIZER_OFFSETS => {
                for index in 0..section.size as usize / 4 {
                    let offset = unsafe { ((start + index * 4) as *const u32).read_unaligned() };
                    functions.push(file.start + offset as usize);
                }
            }
            _ => {}
        }
    }
    if functions.is_empty() {
        return;
    }
    let program = images::image_at(0).map_or(file, |program| program);
    let arguments = arguments(&program.path, program.start);
    let name = file.path.rsplit('/').next().unwrap_or("game");
    crate::log!("running {} start-up functions of {name}", functions.len());
    for function in functions {
        let initializer: Initializer = unsafe { std::mem::transmute(function) };
        initializer(
            arguments.count,
            arguments.values,
            arguments.environment,
            arguments.apple,
            arguments.program_variables,
        );
    }
    crate::log!("start-up functions of {name} done");
}
