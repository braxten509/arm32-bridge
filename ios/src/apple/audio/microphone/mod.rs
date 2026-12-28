//! The phone's microphone for every one of Apple's ways to record: who may hear it, and who hears it now.
//!
//! Used by `AVAudioEngine`'s input node, audio queue input and the output unit's input bus in this part, and by
//! `media::recording` (`AVAudioRecorder`, capture sessions, screen recording). The sound comes from the phone
//! app (`IosMicrophone.kt` through `loader::android_microphone`); uses `services::phone_services` for that door
//! and its permission.
//!
//! As an iPhone does, one that may not hear (refused, or still being asked) hears silence in real time.
//! Where there is no phone, `present` is false and every kit answers as a phone without a microphone,
//! unless a PC run asks for the tone of `pretend`.
//!
//! Main parts, in order: whether there is a microphone and whether the game may use it, `listen` and `Ear`,
//! what the phone app tells, and the thread that hands the sound out.

mod convert;
pub mod encode;
#[cfg(not(target_os = "android"))]
mod pretend;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use crate::apple::core_data::{collections, string};
use crate::apple::services::phone_services::{self, permission};
use crate::apple::shared::counted;
use crate::apple_objects::runtime;
use crate::apple_system::mach::now_nanos;

pub use convert::{levels, Converter, QUIETEST};
pub use permission::State;

/// The rate the microphone is read at, as an iPhone's runs: 48 kHz, one channel.
pub const RATE: f64 = 48_000.0;
/// The frames handed out at a time: a hundredth of a second.
pub const BLOCK_FRAMES: usize = 480;
const SERVICE: &str = "microphone";
const BLOCK_TIME: Duration = Duration::from_millis(10);
/// Sound nobody took yet; older than this is dropped.
const MOST_WAITING: usize = 48_000;
/// How long taking a listener away waits for a call of it that is under way.
const LONGEST_CALL: Duration = Duration::from_millis(500);

/// A block of what the microphone heard.
pub struct Heard<'a> {
    /// One channel at `RATE`.
    pub samples: &'a [f32],
    /// When its first frame was heard, in the phone's nanoseconds.
    pub host_time: u64,
}

/// Somebody listening; dropping it ends the listening, after which its function is not called again.
pub struct Ear {
    number: u64,
}

type Hear = Box<dyn FnMut(&Heard) + Send>;

struct Listener {
    number: u64,
    /// Wants the phone's sound cleaned for talking (echoes taken out).
    voice: bool,
    hear: Mutex<Hear>,
    gone: AtomicBool,
}

#[derive(Default)]
struct Hub {
    listeners: Vec<Arc<Listener>>,
    /// What the phone delivered and nobody took yet.
    waiting: VecDeque<f32>,
    /// The phone records now.
    delivering: bool,
    /// What the app was last asked: whether for talking.
    asked: Option<bool>,
    /// The number of that wish. The app drops one that a newer one overtook on the way.
    wish: u64,
    /// The seconds from a sound reaching the microphone until the game's side has it, while it records.
    delay: Option<f64>,
    /// The player left a game that may not listen meanwhile.
    away: bool,
    /// The listener being called, and on which thread.
    calling: Option<(u64, ThreadId)>,
    started: bool,
}

static HUB: Mutex<Option<Hub>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();

fn hub() -> MutexGuard<'static, Option<Hub>> {
    HUB.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_hub<Output>(work: impl FnOnce(&mut Hub) -> Output) -> Output {
    work(hub().get_or_insert_with(Hub::default))
}

/// Whether this PC run was told to make a microphone up; never so on a phone.
#[cfg(not(target_os = "android"))]
pub fn pretending() -> bool {
    pretend::on()
}

/// Whether this PC run was told to make a microphone up; never so on a phone.
#[cfg(target_os = "android")]
pub fn pretending() -> bool {
    false
}

/// Whether this phone has a microphone games can use.
pub fn present() -> bool {
    pretending() || phone_services::offers(SERVICE)
}

/// Whether this game may use the microphone, as far as the player has said.
pub fn state() -> State {
    if pretending() {
        return State::Allowed;
    }
    if !present() {
        return State::Refused;
    }
    permission::state(SERVICE)
}

/// Whether the game may hear now.
pub fn allowed() -> bool {
    state() == State::Allowed
}

/// Asks the player if nobody did yet; `then` hears whether the game may listen, now or on any thread.
pub fn ask(then: impl FnOnce(bool) + Send + 'static) {
    if pretending() {
        bring_up_to_date();
        return then(true);
    }
    if !present() {
        return then(false);
    }
    permission::request(SERVICE, question(), move |allowed| {
        bring_up_to_date();
        then(allowed);
    });
}

fn info_dictionary() -> usize {
    let program = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    runtime::send(program, "infoDictionary", &[])
}

fn question() -> permission::Question {
    let pool = counted::pool_mark();
    let reason = match collections::dictionary_named(info_dictionary(), "NSMicrophoneUsageDescription") {
        0 => String::new(),
        text => string::get(text),
    };
    let title = format!("“{}” Would Like to Access the Microphone", permission::game_name());
    counted::pool_drain(pool);
    permission::Question { title, message: reason }
}

/// Whether the game's `Info.plist` says it goes on with sound while the player is elsewhere.
pub fn records_in_background() -> bool {
    let pool = counted::pool_mark();
    let modes = collections::dictionary_named(info_dictionary(), "UIBackgroundModes");
    let audio = modes != 0
        && collections::array_items(modes)
            .into_iter()
            .any(|mode| string::get(mode) == "audio");
    counted::pool_drain(pool);
    audio
}

/// Has `hear` called with every block the microphone gives, on the microphone's own thread.
///
/// The player is asked the first time. `voice` wants the sound cleaned for talking.
pub fn listen(voice: bool, hear: impl FnMut(&Heard) + Send + 'static) -> Ear {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let listener = Arc::new(Listener {
        number,
        voice,
        hear: Mutex::new(Box::new(hear)),
        gone: AtomicBool::new(false),
    });
    let start = with_hub(|hub| {
        if hub.listeners.is_empty() {
            hub.waiting.clear();
        }
        hub.listeners.push(listener);
        !std::mem::replace(&mut hub.started, true)
    });
    if start {
        let made = std::thread::Builder::new()
            .name("ios-microphone".into())
            .spawn(hand_out);
        if let Err(problem) = made {
            crate::log!("microphone: no thread to hand the sound out: {problem}");
            with_hub(|hub| hub.started = false);
        }
    }
    CHANGED.notify_all();
    if state() == State::NotAsked {
        ask(|_| {});
    } else {
        bring_up_to_date();
    }
    Ear { number }
}

impl Drop for Ear {
    fn drop(&mut self) {
        let me = std::thread::current().id();
        let mut guard = hub();
        let Some(state) = guard.as_mut() else { return };
        if let Some(place) = state.listeners.iter().position(|one| one.number == self.number) {
            state.listeners.remove(place).gone.store(true, Ordering::Release);
        }
        let until = Instant::now() + LONGEST_CALL;
        // Its own function may take it away; nobody else goes on while it still runs.
        while guard
            .as_ref()
            .and_then(|hub| hub.calling)
            .is_some_and(|(number, thread)| number == self.number && thread != me)
        {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            guard = CHANGED
                .wait_timeout(guard, left)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        drop(guard);
        CHANGED.notify_all();
        bring_up_to_date();
    }
}

/// Gives a numbered wish to the phone app, or on a PC to the pretend microphone.
fn tell(command: &str, number: u64, more: &[&str]) {
    #[cfg(not(target_os = "android"))]
    if pretend::on() {
        return pretend::tell(command, number);
    }
    let number = number.to_string();
    let words: Vec<&str> = std::iter::once(number.as_str()).chain(more.iter().copied()).collect();
    phone_services::ask(SERVICE, command, &words);
}

/// Starts or stops the phone's recording so that it runs only while somebody allowed listens.
fn bring_up_to_date() {
    if !present() {
        return;
    }
    let may = allowed();
    let change = with_hub(|hub| {
        let wanted = (may && !hub.listeners.is_empty()).then(|| hub.listeners.iter().any(|one| one.voice));
        (wanted != hub.asked).then(|| {
            hub.asked = wanted;
            hub.wish += 1;
            if wanted.is_none() {
                hub.delivering = false;
                hub.delay = None;
                hub.waiting.clear();
            }
            (wanted, hub.wish)
        })
    });
    match change {
        Some((Some(voice), number)) => {
            let word = |yes: bool| if yes { "1" } else { "0" };
            let background = word(records_in_background());
            tell("start", number, &[word(voice), background]);
        }
        Some((None, number)) => tell("stop", number, &[]),
        None => {}
    }
}

/// Sound from the phone: one channel at `RATE`, 16 bits.
pub fn phone_heard(samples: &[i16]) {
    with_hub(|hub| {
        if hub.asked.is_none() || hub.away {
            return;
        }
        hub.delivering = true;
        hub.waiting
            .extend(samples.iter().map(|&sample| f32::from(sample) / 32768.0));
        let extra = hub.waiting.len().saturating_sub(MOST_WAITING);
        hub.waiting.drain(..extra);
    });
    CHANGED.notify_all();
}

/// How long ago, in nanoseconds, the phone's microphone heard what the app has just read.
pub fn phone_delay(nanos: i64) {
    with_hub(|hub| {
        if hub.asked.is_some() && nanos >= 0 {
            hub.delay = Some(nanos as f64 / 1e9);
        }
    });
}

/// The phone microphone's delay in seconds, known only while it records.
pub fn delay_seconds() -> Option<f64> {
    with_hub(|hub| hub.delay)
}

/// The phone's recording started, or ended with a problem.
pub fn phone_recording(running: bool) {
    with_hub(|hub| hub.delivering = running && hub.asked.is_some());
    CHANGED.notify_all();
}

/// The player left the game, which may not listen meanwhile, or came back.
pub fn phone_away(away: bool) {
    with_hub(|hub| {
        hub.away = away;
        hub.delivering = false;
        hub.delay = None;
        hub.waiting.clear();
    });
    CHANGED.notify_all();
}

/// The next block to hand out: the phone's, or silence at its pace when the phone gives none.
fn next_block(next_silence: &mut Instant) -> (Vec<f32>, Vec<Arc<Listener>>, usize) {
    let mut guard = hub();
    loop {
        let state = guard.get_or_insert_with(Hub::default);
        let now = Instant::now();
        if state.listeners.is_empty() || state.away {
            guard = CHANGED.wait(guard).unwrap_or_else(|poisoned| poisoned.into_inner());
            *next_silence = Instant::now();
            continue;
        }
        if state.delivering {
            if state.waiting.len() >= BLOCK_FRAMES {
                let block = state.waiting.drain(..BLOCK_FRAMES).collect();
                *next_silence = now;
                return (block, state.listeners.clone(), state.waiting.len());
            }
        } else if now >= *next_silence {
            // Far behind, as after a stall: going on from here is better than a burst.
            if now.duration_since(*next_silence) > BLOCK_TIME * 10 {
                *next_silence = now;
            }
            *next_silence += BLOCK_TIME;
            return (vec![0.0; BLOCK_FRAMES], state.listeners.clone(), 0);
        }
        let wait = if state.delivering {
            BLOCK_TIME * 5
        } else {
            next_silence.saturating_duration_since(now)
        };
        guard = CHANGED
            .wait_timeout(guard, wait)
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .0;
    }
}

fn hand_out() {
    let me = std::thread::current().id();
    let mut next_silence = Instant::now();
    loop {
        let (samples, listeners, behind) = next_block(&mut next_silence);
        let age = ((behind + BLOCK_FRAMES) as f64 / RATE * 1e9) as u64;
        let heard = Heard {
            samples: &samples,
            host_time: now_nanos().saturating_sub(age),
        };
        for listener in listeners {
            with_hub(|hub| hub.calling = Some((listener.number, me)));
            if !listener.gone.load(Ordering::Acquire) {
                let pool = counted::pool_mark();
                (listener.hear.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))(&heard);
                counted::pool_drain(pool);
            }
            with_hub(|hub| hub.calling = None);
            CHANGED.notify_all();
        }
    }
}
