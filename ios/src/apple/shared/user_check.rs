//! Whether the device's owner can be asked to prove it is them: finger, face or the phone's lock.
//!
//! Used by `crate::apple::services::local_authentication` (`LAContext`) and by the keychain and key code in
//! `crate::apple::core_data`. Uses `services::phone_services`, whose "authentication" service is the phone
//! app's `IosAuthentication.kt` (Android's `BiometricPrompt`).
//!
//! Where there is no phone nobody can be checked. Whatever needs that check has to fail: it is never done
//! without the check.
//!
//! A check is exactly the one an access control demands (`Method`, `Demand`). What was passed counts only
//! within the one call it was asked for, or as long as the caller's `LAContext` lets it be used again.
//! What the keychain keeps behind a check is locked with a key of Android's Keystore that opens only with
//! that check (`seal`, and `prove` with the sealed bytes).
//!
//! Main parts, in order: `Refusal`, what may be demanded, `Asking`, the prompt, what the phone can check, the
//! owner check, what an `LAContext` passed, and sealing.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, OnceLock};
use std::time::Instant;

use crate::apple::services::phone_services::{self, permission};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::Id;

/// The phone app's service (`IosAuthentication.kt`).
pub const SERVICE: &str = "authentication";
/// `LAErrorSystemCancel`, `LAErrorUserCancel` and `LAErrorAppCancel`: the check was not tried to its end.
const CANCELLED: [isize; 3] = [-4, -2, -9];
const KEYCHAIN_REASON: &str = "Use this phone's lock to continue";

/// Why the owner was not checked.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// There is no way to, or the check failed.
    CannotCheck,
    /// The caller forbade putting anything up.
    MayNotAsk,
    /// The owner, the system or the game gave the check up.
    Cancelled,
}

/// One way of proving it is the owner, as the phone's prompt takes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Method {
    /// A finger or face, or the phone's lock.
    Any,
    /// A finger or face only.
    Biometry,
    /// A finger or face of those enrolled when the item was saved.
    EnrolledBiometry,
    /// The phone's lock only.
    Passcode,
}

impl Method {
    /// The phone app's name for it.
    pub fn word(self) -> &'static str {
        match self {
            Method::Any => "any",
            Method::Biometry => "finger",
            Method::EnrolledBiometry => "set",
            Method::Passcode => "code",
        }
    }

    pub fn from_word(word: &str) -> Option<Method> {
        [
            Method::Any,
            Method::Biometry,
            Method::EnrolledBiometry,
            Method::Passcode,
        ]
        .into_iter()
        .find(|method| method.word() == word)
    }

    /// The `LAPolicy` that asks whether the phone can do this now.
    pub fn policy(self) -> isize {
        match self {
            Method::Biometry | Method::EnrolledBiometry => 1,
            Method::Any | Method::Passcode => 2,
        }
    }

    /// Whether having passed `self` also answers a demand for `demanded`.
    fn covers(self, demanded: Method) -> bool {
        use Method::{Biometry, EnrolledBiometry};
        demanded == self
            || demanded == Method::Any
            || matches!(
                (self, demanded),
                (Biometry, EnrolledBiometry) | (EnrolledBiometry, Biometry)
            )
    }
}

/// What an access control asks of the owner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Demand {
    pub method: Method,
    /// The phone's lock as well as a finger or face.
    pub passcode_too: bool,
}

// `SecAccessControlCreateFlags` that ask something of the owner.
const USER_PRESENCE: usize = 1;
const BIOMETRY_ANY: usize = 1 << 1;
const BIOMETRY_CURRENT_SET: usize = 1 << 3;
const DEVICE_PASSCODE: usize = 1 << 4;
const ALL_OF_THEM: usize = 1 << 15;
const APPLICATION_PASSWORD: usize = 1 << 31;

/// What these flags demand; `None` when nothing this phone can ask would do (an app password, a watch).
pub fn demand(flags: usize) -> Option<Demand> {
    if flags & APPLICATION_PASSWORD != 0 {
        return None;
    }
    let presence = flags & USER_PRESENCE != 0;
    let passcode = flags & DEVICE_PASSCODE != 0;
    let biometry = if flags & BIOMETRY_CURRENT_SET != 0 {
        Some(Method::EnrolledBiometry)
    } else if flags & BIOMETRY_ANY != 0 {
        Some(Method::Biometry)
    } else {
        None
    };
    let one = |method| {
        Some(Demand {
            method,
            passcode_too: false,
        })
    };
    if flags & ALL_OF_THEM != 0 {
        return match biometry {
            Some(method) => Some(Demand {
                method,
                passcode_too: passcode,
            }),
            None if passcode => one(Method::Passcode),
            None if presence => one(Method::Any),
            None => None,
        };
    }
    match biometry {
        _ if presence => one(Method::Any),
        Some(_) if passcode => one(Method::Any),
        Some(method) => one(method),
        None if passcode => one(Method::Passcode),
        None => None,
    }
}

/// What the call in hand says about asking: its words, whether it may ask, and what already passed.
#[derive(Clone, Default)]
pub struct Asking {
    pub reason: String,
    pub silent: bool,
    /// What the caller's `LAContext` may use again, and then what passed during this call.
    pub passed: Vec<Method>,
}

/// What Android's prompt shows and accepts.
pub struct Prompt {
    pub method: Method,
    pub reason: String,
    /// The words of the button that leaves for the game's own way in; the Cancel button when empty.
    pub fallback: String,
    pub cancel: String,
    /// Names the prompt, so that it can be taken down.
    pub number: u64,
}

thread_local! {
    static ASKING: RefCell<Option<Asking>> = const { RefCell::new(None) };
}

static PROMPTS: AtomicU64 = AtomicU64::new(1);

/// A number for a new prompt.
pub fn next_prompt() -> u64 {
    PROMPTS.fetch_add(1, Ordering::Relaxed)
}

/// Puts up the prompt; `then` hears 0 when the owner passed, else the `LAError` code, on any thread.
///
/// With `sealed` bytes the check unlocks the key they are locked with, and `then` hears them opened.
/// `false`: there is no phone to ask, and `then` never runs.
pub fn authenticate(
    prompt: &Prompt,
    sealed: Option<&[u8]>,
    then: impl FnOnce(isize, Vec<u8>) + Send + 'static,
) -> bool {
    let number = prompt.number.to_string();
    let title = permission::game_name();
    let words = [
        prompt.method.word(),
        &prompt.reason,
        &prompt.fallback,
        &prompt.cancel,
        &number,
        &title,
    ];
    phone_services::ask_and_wait_for_news(SERVICE, "ask", &words, sealed, move |news| match news {
        Some(news) if news.event == "ok" => then(0, news.bytes),
        Some(news) => then(
            news.words.first().and_then(|word| word.parse().ok()).unwrap_or(-4),
            Vec::new(),
        ),
        None => then(-4, Vec::new()),
    })
}

/// Takes down the prompt of this number.
pub fn cancel(number: u64) {
    phone_services::ask(SERVICE, "cancel", &[&number.to_string()]);
}

/// Whether the phone could check by this policy now: 0, else the `LAError` code; `None` without a phone.
pub fn could_check(policy: isize) -> Option<isize> {
    phone_services::ask_now(SERVICE, "can", &[&policy.to_string()]).and_then(|code| code.parse().ok())
}

/// The phone's `LABiometryType`: 0 none, 1 finger, 2 face.
pub fn biometry_type() -> isize {
    phone_services::ask_now(SERVICE, "type", &[])
        .and_then(|kind| kind.parse().ok())
        .unwrap_or(0)
}

/// Runs a keychain or key call that may have to check the owner, as `asking` says.
pub fn with_asking<Answer>(asking: Asking, work: impl FnOnce() -> Answer) -> Answer {
    let before = ASKING.replace(Some(asking));
    let answer = work();
    ASKING.replace(before);
    answer
}

/// Checks what is demanded of the owner, waiting for them; only success lets a caller go on.
///
/// Called on the game's own thread, as Apple's keychain waits there; the phone's answer comes on the screen's.
pub fn check_owner(demand: Demand) -> Result<(), Refusal> {
    let first = demand.passcode_too.then_some(Method::Passcode);
    for method in first.into_iter().chain([demand.method]) {
        if !has_passed(method) {
            prove(method, None)?;
        }
    }
    Ok(())
}

/// The sealed bytes opened, once the owner passed what is demanded: always asked, as only that opens them.
pub fn open_sealed(demand: Demand, sealed: &[u8]) -> Result<Vec<u8>, Refusal> {
    if demand.passcode_too && !has_passed(Method::Passcode) {
        prove(Method::Passcode, None)?;
    }
    prove(demand.method, Some(sealed))
}

fn has_passed(method: Method) -> bool {
    ASKING.with_borrow(|asking| {
        asking
            .as_ref()
            .is_some_and(|asking| asking.passed.iter().any(|passed| passed.covers(method)))
    })
}

/// Puts up one prompt and waits for it.
fn prove(method: Method, sealed: Option<&[u8]>) -> Result<Vec<u8>, Refusal> {
    let asking = ASKING.with_borrow(Clone::clone).unwrap_or_default();
    if !phone_services::offers(SERVICE) {
        return Err(Refusal::CannotCheck);
    }
    if asking.silent {
        return Err(Refusal::MayNotAsk);
    }
    let reason = if asking.reason.is_empty() {
        KEYCHAIN_REASON.to_string()
    } else {
        asking.reason
    };
    let prompt = Prompt {
        method,
        reason,
        fallback: String::new(),
        cancel: String::new(),
        number: next_prompt(),
    };
    let (answer, waiting) = mpsc::channel();
    let sent = authenticate(&prompt, sealed, move |code, opened| {
        let _ = answer.send((code, opened));
    });
    if !sent {
        return Err(Refusal::CannotCheck);
    }
    // The answer, or the end of the channel, wakes this.
    match waiting.recv() {
        Ok((0, opened)) => {
            ASKING.with_borrow_mut(|asking| {
                if let Some(asking) = asking {
                    asking.passed.push(method);
                }
            });
            Ok(opened)
        }
        Ok((code, _)) if CANCELLED.contains(&code) => Err(Refusal::Cancelled),
        _ => Err(Refusal::CannotCheck),
    }
}

// ----- What a context passed -----

/// The longest Apple lets an earlier success be used again (`LATouchIDAuthenticationMaximumAllowableReuseDuration`).
const LONGEST_REUSE_SECONDS: f64 = 300.0;

/// Seconds since the first call, on a clock that setting the time does not move.
fn steady_seconds() -> f64 {
    static FIRST: OnceLock<Instant> = OnceLock::new();
    FIRST.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Notes what an `LAContext` just passed.
pub fn remember(context: Id, method: Method) {
    property_set(context, "passedMethod", method as u64 + 1);
    property_set(context, "passedAt", steady_seconds().to_bits());
}

pub fn forget(context: Id) {
    property_set(context, "passedMethod", 0);
}

/// What this context's last success may still answer for: only within the time it lets a success be used
/// again (`touchIDAuthenticationAllowableReuseDuration`, 0 unless the game says otherwise).
pub fn passed(context: Id) -> Option<Method> {
    if context == 0 || property_get(context, "invalidated").is_some_and(|flag| flag != 0) {
        return None;
    }
    let number = property_get(context, "passedMethod").filter(|&number| number != 0)?;
    let at = f64::from_bits(property_get(context, "passedAt")?);
    let allowed = property_get(context, "reuseDuration").map_or(0.0, f64::from_bits);
    if allowed <= 0.0 || steady_seconds() - at > allowed.min(LONGEST_REUSE_SECONDS) {
        return None;
    }
    [
        Method::Any,
        Method::Biometry,
        Method::EnrolledBiometry,
        Method::Passcode,
    ]
    .get(usize::try_from(number - 1).ok()?)
    .copied()
}

// ----- Sealing -----

/// Locks bytes with a key that opens only when the owner passes `method`; nobody is asked for this.
///
/// `None` when the phone cannot keep such a key: no lock is set, nothing is enrolled, or there is no phone.
pub fn seal(method: Method, bytes: &[u8]) -> Option<Vec<u8>> {
    let (answer, waiting) = mpsc::channel();
    let sent = phone_services::ask_and_wait_for_news(SERVICE, "seal", &[method.word()], Some(bytes), move |news| {
        let sealed = news.filter(|news| news.event == "ok").map(|news| news.bytes);
        let _ = answer.send(sealed);
    });
    if !sent {
        return None;
    }
    waiting.recv().ok().flatten().filter(|sealed| !sealed.is_empty())
}
