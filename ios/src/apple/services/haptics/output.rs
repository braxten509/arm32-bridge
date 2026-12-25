//! What the player feels: every tap and buzz now under way, put together for each device.
//!
//! Used by `super::timeline` (pattern players), `screens::controls::haptics` (feedback
//! generators), `audio::sound::system_sounds` (vibrate sounds), `game_controller::devices`, and
//! the host, which takes the result (`set_haptic_sink`).
//!
//! Uses `super::monotonic_seconds`, `super::players` (numbers) and `crate::apple::core_data::run_loop`.
//!
//! Main parts, in order: `Touch`, `Feeling` and the sink, taps and buzzes coming in, and what a
//! device should do now.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use super::monotonic_seconds;
use super::players::next_number;
use crate::apple::core_data::run_loop;

/// The device number that means the phone itself; a controller has its own.
pub const PHONE: i32 = -1;
/// A buzz with less left than this many seconds is over.
const SHORTEST_BUZZ: f64 = 0.004;
/// The most buzzes kept at once; past it the oldest goes.
const MOST_BUZZES: usize = 64;

/// How a tap or a buzz feels, each from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Touch {
    pub intensity: f32,
    pub sharpness: f32,
}

/// What one device should do from now on, in place of what it does.
///
/// With neither a tap nor a buzz it goes quiet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Feeling {
    pub device: i32,
    pub tap: Option<Touch>,
    /// The buzz that goes on (after the tap, if any), and for how many seconds.
    pub buzz: Option<(Touch, f64)>,
}

/// What the host (such as the phone app) does to make a feeling real; called on any thread.
pub type HapticSink = Arc<dyn Fn(Feeling) + Send + Sync>;

struct Buzz {
    number: u64,
    device: i32,
    touch: Touch,
    /// The engine time at which it is over.
    ends: f64,
}

static SINK: Mutex<Option<HapticSink>> = Mutex::new(None);
static BUZZES: Mutex<Vec<Buzz>> = Mutex::new(Vec::new());
/// Whether the phone itself can be felt; a controller may be even when it can't.
static PHONE_VIBRATES: AtomicBool = AtomicBool::new(false);
/// Held while the host is told, so that what it hears last is also what was decided last.
static TELLING: Mutex<()> = Mutex::new(());

/// Installs or clears the host's haptic output, and says whether the phone itself vibrates.
pub fn set_haptic_sink(sink: Option<HapticSink>, phone_vibrates: bool) {
    PHONE_VIBRATES.store(phone_vibrates && sink.is_some(), Ordering::Relaxed);
    *SINK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = sink;
}

/// Reports whether the host can make the phone itself be felt.
pub fn phone_vibrates() -> bool {
    PHONE_VIBRATES.load(Ordering::Relaxed)
}

/// One short tap on `device`.
pub(crate) fn tap(device: i32, intensity: f32, sharpness: f32) {
    if intensity > 0.0 {
        let touch = Touch { intensity, sharpness };
        send(device, Some(touch));
    }
}

/// Several taps on the phone, each at its own moment (in seconds from now).
pub(crate) fn taps(list: &[(f64, Touch)]) {
    if !phone_vibrates() {
        return;
    }
    for &(moment, touch) in list {
        if moment <= 0.0 {
            tap(PHONE, touch.intensity, touch.sharpness);
        } else {
            let later = move || tap(PHONE, touch.intensity, touch.sharpness);
            run_loop::post_after(moment, Box::new(later));
        }
    }
}

/// The plain vibration of a call or an alert.
pub(crate) fn plain_vibration() {
    const LENGTH: f64 = 0.4;
    const SHARPNESS: f32 = 0.3;
    if phone_vibrates() {
        let number = next_number();
        buzz(PHONE, number, 1.0, SHARPNESS, LENGTH);
        // A weaker buzz that lasts longer is felt again after it.
        run_loop::post_after(LENGTH, Box::new(move || end_buzz(number)));
    }
}

/// A steady buzz named `number` on `device` for `seconds`; again with the same number changes it.
///
/// It ends by itself, or at `end_buzz`.
pub(crate) fn buzz(device: i32, number: u64, intensity: f32, sharpness: f32, seconds: f64) {
    {
        let mut buzzes = buzzes();
        let now = monotonic_seconds();
        buzzes.retain(|old| old.number != number && old.ends - now > SHORTEST_BUZZ);
        if buzzes.len() >= MOST_BUZZES {
            buzzes.remove(0);
        }
        buzzes.push(Buzz {
            number,
            device,
            touch: Touch { intensity, sharpness },
            ends: now + seconds,
        });
    }
    send(device, None);
}

/// Ends the buzz named `number`.
///
/// The device hears of it unless the buzz ran out by itself and no other goes on, so a tap made
/// just then is not cut short.
pub(crate) fn end_buzz(number: u64) {
    let device = {
        let mut buzzes = buzzes();
        let Some(place) = buzzes.iter().position(|buzz| buzz.number == number) else {
            return;
        };
        let ended = buzzes.remove(place);
        let ran_out = ended.ends - monotonic_seconds() <= SHORTEST_BUZZ;
        if ran_out && !buzzes.iter().any(|buzz| buzz.device == ended.device) {
            return;
        }
        ended.device
    };
    send(device, None);
}

fn buzzes() -> MutexGuard<'static, Vec<Buzz>> {
    BUZZES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Tells the host what `device` does from now on: `tap`, then the strongest buzz still going.
fn send(device: i32, tap: Option<Touch>) {
    let _telling = TELLING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = monotonic_seconds();
    let buzz = {
        buzzes()
            .iter()
            .filter(|buzz| buzz.device == device && buzz.touch.intensity > 0.0 && buzz.ends - now > SHORTEST_BUZZ)
            .max_by(|first, second| first.touch.intensity.total_cmp(&second.touch.intensity))
            .map(|buzz| (buzz.touch, buzz.ends - now))
    };
    let sink = SINK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    if let Some(sink) = sink {
        sink(Feeling { device, tap, buzz });
    }
}
