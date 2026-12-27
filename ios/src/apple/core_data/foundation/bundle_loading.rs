//! Loading the code of a bundle: what `NSBundle` and `CFBundle` do with an executable.
//!
//! Used by `super::bundle_extras` (`NSBundle` methods) and
//! `crate::apple::core_data::core_foundation::bundles` (`CFBundle` functions).
//!
//! Uses `crate::apple::shared::counted`, `crate::loader` (the loaded files and `dlopen`'s loading),
//! `crate::apple_system::mach` (symbol search) and `super::{bundle, bundle_info}`.
//!
//! The app's own bundle is loaded from the start. Apple's frameworks have no file here and
//! always succeed. Other bundles are real files inside the app. A 32-bit game has no
//! 64-bit program, so its bundles answer as loaded.
//!
//! Main parts, in order: Apple's error codes, `Code` and `Failure`, `is_loaded`,
//! `preflight`, `load`, `symbol_address`, `principal_class`, and the private helpers.

use std::path::Path;

use super::bundle::{bundle_path_of, is_main_bundle, program_file};
use super::bundle_info::{framework_at, info_for_bundle};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, lock, Class, Id};
use crate::apple_system::mach;
use crate::loader::macho::{Image, FILE_TYPE_EXECUTABLE};
use crate::loader::{self, images, start_up, system_symbols, Opened};

/// `NSError` codes in `NSCocoaErrorDomain` for bundle loading.
const FILE_MISSING_ERROR: isize = 4;
const NOT_LOADABLE_ERROR: isize = 3584;
const ARCHITECTURE_ERROR: isize = 3585;
const LOAD_ERROR: isize = 3587;
const LINK_ERROR: isize = 3588;
/// How `crate::loader` words its refusal to load a program as a library.
const PROGRAM_NOT_LIBRARY: &str = "is a program, not a library";

/// What is behind a bundle's executable.
enum Code {
    /// Loaded from the start: the app itself (its file number), or a 32-bit game's.
    Present(Option<usize>),
    /// One of Apple's frameworks.
    Apple,
    /// A program file of the app's own (it may be missing).
    File(String),
}

/// Why a bundle's code can't be loaded.
pub(crate) struct Failure {
    code: isize,
    bundle_path: String,
    file_path: String,
    /// The loader's own words.
    reason: String,
}

impl Failure {
    /// The `NSError` (toll-free a `CFError`) a real iPhone gives for this.
    pub(crate) fn error(&self) -> Id {
        let name = Path::new(&self.bundle_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let (why, reason, suggestion) = match self.code {
            FILE_MISSING_ERROR => (
                "its executable couldn\u{2019}t be located",
                "The bundle\u{2019}s executable couldn\u{2019}t be located.",
                "Try reinstalling the bundle.",
            ),
            NOT_LOADABLE_ERROR => (
                "its executable isn\u{2019}t loadable",
                "The bundle\u{2019}s executable isn\u{2019}t loadable.",
                "Try reinstalling the bundle.",
            ),
            ARCHITECTURE_ERROR => (
                "it doesn\u{2019}t contain a version for the current architecture",
                "The bundle doesn\u{2019}t contain a version for the current architecture.",
                "Try installing a universal version of the bundle.",
            ),
            _ => (
                "it is damaged or missing necessary resources",
                "The bundle is damaged or missing necessary resources.",
                "Try reinstalling the bundle.",
            ),
        };
        let description = format!("The bundle \u{201c}{name}\u{201d} couldn\u{2019}t be loaded because {why}.");
        let pairs: Vec<(Id, Id)> = [
            ("NSLocalizedDescription", description.as_str()),
            ("NSLocalizedFailureReason", reason),
            ("NSLocalizedRecoverySuggestion", suggestion),
            ("NSBundlePath", self.bundle_path.as_str()),
            ("NSFilePath", self.file_path.as_str()),
            ("NSDebugDescription", self.reason.as_str()),
        ]
        .iter()
        .map(|(key, value)| (string::hand_out(key), string::hand_out(value)))
        .collect();
        runtime::send(
            runtime::class_named("NSError"),
            "errorWithDomain:code:userInfo:",
            &[
                string::hand_out("NSCocoaErrorDomain"),
                self.code as usize,
                counted::autorelease(collections::dictionary_from(&pairs)),
            ],
        )
    }
}

pub(crate) fn is_loaded(bundle: Id) -> bool {
    if bundle == 0 {
        return false;
    }
    match code_of(bundle) {
        Code::Present(_) | Code::Apple => true,
        Code::File(path) => loaded_number(&path).is_some(),
    }
}

/// Whether the code could be loaded, without loading it (the libraries it needs are not
/// looked at).
pub(crate) fn preflight(bundle: Id) -> Result<(), Failure> {
    let Code::File(path) = code_of(bundle) else {
        return Ok(());
    };
    if loaded_number(&path).is_some() {
        return Ok(());
    }
    let fail = |code, reason: String| Err(failure(bundle, &path, code, reason));
    let Ok(file) = std::fs::read(&path) else {
        return fail(FILE_MISSING_ERROR, "no such file".into());
    };
    match Image::parse(&file) {
        Err(error) => fail(code_for(&error.0), error.0),
        Ok(image) if image.encrypted => fail(LOAD_ERROR, "the file is still encrypted".into()),
        Ok(image) if image.file_type == FILE_TYPE_EXECUTABLE => {
            fail(NOT_LOADABLE_ERROR, format!("{path} {PROGRAM_NOT_LIBRARY}"))
        }
        Ok(_) => Ok(()),
    }
}

/// Loads the code and runs its start-up. Gives the names of the classes this call brought
/// in, or `None` if nothing new was loaded.
pub(crate) fn load(bundle: Id) -> Result<Option<Vec<Id>>, Failure> {
    let path = match code_of(bundle) {
        Code::Present(_) | Code::Apple => return Ok(None),
        Code::File(path) => path,
    };
    if !Path::new(&path).is_file() {
        return Err(failure(bundle, &path, FILE_MISSING_ERROR, "no such file".into()));
    }
    let before = images::image_count();
    match loader::open(&path, 0, false) {
        Ok(Some(Opened::Image(number))) => {
            // The program's own start-up runs when it is its turn.
            if number != 0 {
                start_up::initialize(number);
            }
        }
        Ok(Some(Opened::System(_))) => return Ok(None),
        Ok(None) => return Err(failure(bundle, &path, LOAD_ERROR, "not loaded".into())),
        Err(reason) => {
            crate::log!("bundle {path}: {reason}");
            return Err(failure(bundle, &path, code_for(&reason), reason));
        }
    }
    let added = images::all_images().split_off(before);
    if added.is_empty() {
        return Ok(None);
    }
    let names = runtime::image_classes()
        .into_iter()
        .filter(|&class| added.iter().any(|file| class >= file.start && class < file.end))
        .map(|class| {
            // The lock must be gone before a string is made, which takes it again.
            let name = lock().class_name(class);
            string::make(&name)
        })
        .collect();
    Ok(Some(names))
}

/// The address of a function or variable asked of a bundle (0: none): its own file and
/// what that is linked with first, then everything else. Its code is loaded if need be.
pub(crate) fn symbol_address(bundle: Id, name: &str) -> usize {
    let own = if bundle == 0 {
        None
    } else {
        if load(bundle).is_err() {
            return 0;
        }
        match code_of(bundle) {
            Code::Present(number) => number,
            Code::File(path) => loaded_number(&path),
            Code::Apple => {
                if let Some((address, _)) = system_symbols::find(&format!("_{name}"), None) {
                    return address;
                }
                None
            }
        }
    };
    mach::find_symbol(own, name).unwrap_or(0)
}

/// The class `NSPrincipalClass` names, else the first one in the bundle's own file.
pub(crate) fn principal_class(bundle: Id) -> Class {
    let value = collections::dictionary_named(info_for_bundle(bundle), "NSPrincipalClass");
    if value != 0 {
        return runtime::class_named(&string::get(value));
    }
    let number = match code_of(bundle) {
        Code::Present(number) => number,
        Code::File(path) => loaded_number(&path),
        Code::Apple => None,
    };
    let Some(file) = number.and_then(images::image_at) else {
        return 0;
    };
    runtime::image_classes()
        .into_iter()
        .find(|&class| class >= file.start && class < file.end)
        .unwrap_or(0)
}

fn code_of(bundle: Id) -> Code {
    if loader::try_loaded().is_none() {
        return Code::Present(None);
    }
    if is_main_bundle(bundle) {
        return Code::Present(Some(0));
    }
    if framework_at(&bundle_path_of(bundle)).is_some() {
        return Code::Apple;
    }
    Code::File(program_file(bundle).0)
}

/// The number of the loaded file at `path`, if it is loaded.
fn loaded_number(path: &str) -> Option<usize> {
    match loader::open(path, 0, true) {
        Ok(Some(Opened::Image(number))) => Some(number),
        _ => None,
    }
}

fn failure(bundle: Id, file_path: &str, code: isize, reason: String) -> Failure {
    Failure {
        code,
        bundle_path: bundle_path_of(bundle),
        file_path: file_path.to_string(),
        reason,
    }
}

/// Apple's code for what the loader said.
fn code_for(reason: &str) -> isize {
    if reason.contains("Library not loaded") {
        LINK_ERROR
    } else if reason.contains("no 64-bit ARM part") {
        ARCHITECTURE_ERROR
    } else if reason.contains("not a 64-bit ARM") || reason.contains(PROGRAM_NOT_LIBRARY) {
        NOT_LOADABLE_ERROR
    } else {
        LOAD_ERROR
    }
}
