//! The phone's cameras, and whether this game may use them.
//!
//! Used by `loader::android_camera` (which cameras there are, and the player's answer) and by its
//! siblings. Uses `core_data::foundation::bundle` for where the game's own answer is kept.
//!
//! As on an iPhone the player is asked once for each game, the first time it wants the camera. Android
//! is asked too, once for all of Game Bridge.
//!
//! Main parts, in order: `Camera`, `set_cameras`, commands, and asking the player.

use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// `AVAuthorizationStatus`.
pub(super) const NOT_ASKED: isize = 0;
pub(super) const DENIED: isize = 2;
pub(super) const ALLOWED: isize = 3;
const ANSWER_FILE: &str = "Library/Preferences/gamebridge-camera.txt";
const YES: &str = "yes";
const NO: &str = "no";

/// One of the phone's cameras, as Android describes it.
pub(super) struct Camera {
    pub id: String,
    pub front: bool,
    /// How far the picture is turned against a phone held upright, in degrees.
    pub turned: i32,
    pub field_of_view: f32,
    pub most_zoom: f64,
    pub has_light: bool,
    pub most_frames: i32,
    /// The sizes of its moving pictures, largest first, and of its photos.
    pub sizes: Vec<(u32, u32)>,
    pub photo: (u32, u32),
}

struct Phone {
    ask: fn(&str, &[&str]) -> bool,
    cameras: Vec<Camera>,
}

static PHONE: OnceLock<Phone> = OnceLock::new();
/// Whether Android lets Game Bridge use the camera.
static ANDROID_ALLOWS: Mutex<bool> = Mutex::new(false);
/// The game's blocks that wait for the player's answer.
static WAITING: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Tells before the game starts which cameras there are, one to a line with tabs between its parts, and
/// how to give the app commands.
pub fn set_cameras(lines: &str, allowed: bool, ask: fn(&str, &[&str]) -> bool) {
    let size = |text: &str| {
        let (width, height) = text.split_once('x')?;
        Some((width.parse().ok()?, height.parse().ok()?))
    };
    let read = |line: &str| {
        let parts: Vec<&str> = line.split('\t').collect();
        let [id, side, turned, view, zoom, light, frames, sizes, photo] = parts[..] else {
            return None;
        };
        let mut sizes: Vec<(u32, u32)> = sizes.split(',').filter_map(size).collect();
        sizes.sort_by_key(|&(width, height)| std::cmp::Reverse(width * height));
        Some(Camera {
            id: id.to_string(),
            front: side == "front",
            turned: turned.parse().ok()?,
            field_of_view: view.parse().ok()?,
            most_zoom: zoom.parse().ok()?,
            has_light: light == "1",
            most_frames: frames.parse().ok()?,
            photo: size(photo).or_else(|| sizes.first().copied())?,
            sizes,
        })
    };
    let cameras: Vec<Camera> = lines.lines().filter_map(read).collect();
    if !cameras.is_empty() {
        *lock(&ANDROID_ALLOWS) = allowed;
        let _ = PHONE.set(Phone { ask, cameras });
    }
}

fn lock<Kept>(kept: &Mutex<Kept>) -> std::sync::MutexGuard<'_, Kept> {
    kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The cameras; none on the PC and on phones without one.
pub(super) fn cameras() -> &'static [Camera] {
    PHONE.get().map_or(&[], |phone| &phone.cameras)
}

/// Gives the app a command; `false` when it could not take it.
pub(super) fn ask_app(command: &str, words: &[&str]) -> bool {
    PHONE.get().is_some_and(|phone| (phone.ask)(command, words))
}

fn first_on(front: bool) -> Option<&'static Camera> {
    cameras().iter().find(|camera| camera.front == front)
}

/// Whether the phone has a camera on its front or its back.
pub fn has_camera(front: bool) -> bool {
    first_on(front).is_some()
}

/// Whether that camera has a light.
pub fn has_light(front: bool) -> bool {
    first_on(front).is_some_and(|camera| camera.has_light)
}

// ----- Asking the player -----

fn answer_file() -> String {
    format!("{}/{ANSWER_FILE}", bundle::home())
}

/// The game's `AVAuthorizationStatus` for the camera.
pub(super) fn status() -> isize {
    if cameras().is_empty() {
        return DENIED;
    }
    match std::fs::read_to_string(answer_file()).as_deref().map(str::trim) {
        Ok(NO) => DENIED,
        // Taken back in Android's settings since.
        Ok(YES) if !*lock(&ANDROID_ALLOWS) => DENIED,
        Ok(YES) => ALLOWED,
        _ => NOT_ASKED,
    }
}

/// Asks the player if nobody did yet; `handler` (0: none) hears whether the camera may be used.
pub fn request(handler: usize) {
    let known = status();
    if known != NOT_ASKED && handler == 0 {
        return;
    }
    if known != NOT_ASKED {
        return done_blocks::tell_words(handler, [usize::from(known == ALLOWED), 0, 0], Vec::new());
    }
    let first = {
        let mut waiting = lock(&WAITING);
        waiting.push(match handler {
            0 => 0,
            handler => block_copy(handler as *mut BlockHeader) as usize,
        });
        waiting.len() == 1
    };
    if first {
        if *lock(&ANDROID_ALLOWS) {
            crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(
                put_up_question,
            )));
        } else if !ask_app("access", &[]) {
            answered(false);
        }
    }
}

/// Android's own question was answered.
pub fn android_answered(allowed: bool) {
    *lock(&ANDROID_ALLOWS) = allowed;
    answered(allowed);
}

/// The player's answer for this game, which is kept.
fn answered(allowed: bool) {
    let file = answer_file();
    if let Err(problem) = std::fs::write(&file, if allowed { YES } else { NO }) {
        crate::log!("the answer about the camera can't be kept in {file}: {problem}");
    }
    let waiting = std::mem::take(&mut *lock(&WAITING));
    for handler in waiting.into_iter().filter(|&handler| handler != 0) {
        done_blocks::tell_words(handler, [usize::from(allowed), 0, 0], Vec::new());
        block_release(handler as *mut BlockHeader);
    }
    if allowed {
        super::session::allowed_now();
    }
}

/// The question an iPhone puts up, with the game's own reason.
fn put_up_question() {
    const LISTENER: &str = "GameBridgeCameraQuestion";
    if runtime::class_named(LISTENER) == 0 {
        let class = define_class(LISTENER, "NSObject", 8);
        methods(class, &[("alertView:clickedButtonAtIndex:", chosen as usize)]);
    }
    let program = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let info = runtime::send(program, "infoDictionary", &[]);
    let named = |key: &str| match collections::dictionary_named(info, key) {
        0 => String::new(),
        text => string::get(text),
    };
    let name = match named("CFBundleDisplayName") {
        name if name.is_empty() => named("CFBundleName"),
        name => name,
    };
    let make = |class: &str| runtime::send(runtime::class_named(class), "alloc", &[]);
    let listener = runtime::send(make(LISTENER), "init", &[]);
    let words = [
        string::hand_out(&format!("“{name}” Would Like to Access the Camera")),
        string::hand_out(&named("NSCameraUsageDescription")),
        listener,
        string::hand_out("Don’t Allow"),
        0,
    ];
    let message = "initWithTitle:message:delegate:cancelButtonTitle:otherButtonTitles:";
    let alert = runtime::send(make("UIAlertView"), message, &words);
    runtime::send(alert, "addButtonWithTitle:", &[string::hand_out("Allow")]);
    runtime::send(alert, "show", &[]);
    counted::release(alert);
}

extern "C" fn chosen(this: Id, _: Sel, _alert: Id, button: isize) {
    answered(button == 1);
    counted::autorelease(this);
}
