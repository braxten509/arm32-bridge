//! `AVAssetResourceLoader`: films whose bytes the game hands over itself.
//!
//! A game gives an asset an address of its own making and a delegate that answers for its bytes
//! (Unity does so for films packed inside its data files). The whole film is asked for once, into
//! a file, and then opened like any other.
//!
//! Used by `super::tracks`, which asks here for the file of an asset that is not one itself. Uses
//! `crate::apple::core_data::{data, foundation, string}`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: limits and shared state, `Answer`, `register`, `is_game_fed` and
//! `film_file`, the asking, and the methods the game's delegate calls.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use crate::apple::core_data::{data, foundation, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{closure_block, dispatch_get_global_queue, is_in_turn_of, send_copied};

const BOOL_BYTE_MASK: usize = 0xFF;
/// iOS first asks for a film's kind and length together with its first two bytes.
const FIRST_LENGTH: u64 = 2;
/// How long a game may go without handing over a single byte before its film is given up.
const SILENCE_LIMIT: Duration = Duration::from_secs(30);
const ASK: &str = "resourceLoader:shouldWaitForLoadingOfRequestedResource:";
const CANCELLED: &str = "resourceLoader:didCancelLoadingRequest:";

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// Told whenever a request got bytes or ended, and when a film was gathered.
static CHANGED: Condvar = Condvar::new();
static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Set while this thread is inside a call to a game's delegate.
    static ASKING: Cell<bool> = const { Cell::new(false) };
}

#[derive(Default)]
struct State {
    /// What each open request (`AVAssetResourceLoadingRequest`) got so far.
    answers: HashMap<Id, Answer>,
    /// Loaders whose film is being gathered now.
    gathering: HashSet<Id>,
    /// The file for each loader that was asked; `None` when that failed.
    gathered: HashMap<Id, Option<String>>,
    /// Files by the film's address and length, for games that open the same film again and again.
    films: HashMap<(String, u64), String>,
}

/// What one request asked for and got.
struct Answer {
    file: Option<File>,
    start: u64,
    length: u64,
    received: u64,
    /// Set once the game ends the request: whether it went well.
    ended: Option<bool>,
}

/// Registers the loader and the classes of its requests.
pub(super) fn register() {
    methods(
        runtime::class_named("AVURLAsset"),
        &[("resourceLoader", asset_resource_loader as usize)],
    );
    let loader = define_class("AVAssetResourceLoader", "NSObject", 8);
    methods(loader, &[("setDelegate:queue:", loader_set_delegate as usize)]);
    stored_settings(
        loader,
        &[
            ("delegate", Setting::Weak),
            ("delegateQueue", Setting::Weak),
            ("preloadsEligibleContentKeys", Setting::Flag(false)),
        ],
    );
    let request = define_class("AVAssetResourceLoadingRequest", "NSObject", 8);
    stored_settings(
        request,
        &[
            ("request", Setting::Object),
            ("contentInformationRequest", Setting::Object),
            ("dataRequest", Setting::Object),
            ("requestor", Setting::Object),
            ("response", Setting::Copied),
            ("redirect", Setting::Copied),
            ("isCancelled", Setting::Flag(false)),
        ],
    );
    methods(
        request,
        &[
            ("isFinished", request_is_finished as usize),
            ("finishLoading", request_finish as usize),
            ("finishLoadingWithError:", request_finish_with_error as usize),
            (
                "finishLoadingWithResponse:data:redirect:",
                request_finish_with_response as usize,
            ),
        ],
    );
    let information = define_class("AVAssetResourceLoadingContentInformationRequest", "NSObject", 8);
    stored_settings(
        information,
        &[
            ("contentType", Setting::Copied),
            ("allowedContentTypes", Setting::Copied),
            ("contentLength", Setting::Integer(0)),
            ("isByteRangeAccessSupported", Setting::Flag(false)),
            ("isEntireLengthAvailableOnDemand", Setting::Flag(false)),
            ("renewalDate", Setting::Copied),
        ],
    );
    let data_request = define_class("AVAssetResourceLoadingDataRequest", "NSObject", 8);
    stored_settings(
        data_request,
        &[
            ("requestedOffset", Setting::Integer(0)),
            ("requestedLength", Setting::Integer(0)),
            ("requestsAllDataToEndOfResource", Setting::Flag(false)),
        ],
    );
    methods(
        data_request,
        &[
            ("currentOffset", data_request_current_offset as usize),
            ("respondWithData:", data_request_respond as usize),
        ],
    );
}

/// Whether the game answers for this asset's bytes itself.
///
/// Web films are never asked for: iOS loads those on its own.
pub(super) fn is_game_fed(asset: Id) -> bool {
    if delegate_of(loader_of(asset)) == 0 {
        return false;
    }
    let url = property_get(asset, "url").unwrap_or(0) as Id;
    let scheme = string::get(runtime::send(url, "scheme", &[])).to_ascii_lowercase();
    !matches!(scheme.as_str(), "http" | "https" | "file")
}

/// Whether what is known of the asset's film is final: `false` until the game has handed it over.
pub(in crate::apple::media) fn is_ready(asset: Id) -> bool {
    let loader = loader_of(asset);
    let asked = || {
        state()
            .as_ref()
            .is_some_and(|known| known.gathered.contains_key(&loader))
    };
    !is_game_fed(asset) || asked()
}

/// Gets the film on another thread, then runs `work` there.
pub(in crate::apple::media) fn gather_then(asset: Id, work: impl FnOnce() + Send + 'static) {
    // The game may let go of the asset while this runs.
    counted::retain(asset);
    let gathering = closure_block(Box::new(move || {
        film_file(asset);
        work();
        counted::release(asset);
    }));
    send_copied(dispatch_get_global_queue(0, 0), gathering);
}

/// The file with all bytes of a film the game hands over, asking for them the first time.
///
/// Waits until the game has answered, as reading an unloaded asset does on an iPhone. Where the
/// game could not answer meanwhile (on its delegate's own queue) it says `None` until it is ready.
pub(super) fn film_file(asset: Id) -> Option<String> {
    if !is_game_fed(asset) {
        return None;
    }
    let loader = loader_of(asset);
    if !is_ready(asset) {
        if ASKING.get() {
            return None;
        }
        if is_in_turn_of(runtime::send(loader, "delegateQueue", &[])) {
            let under_way = state().as_ref().is_some_and(|known| known.gathering.contains(&loader));
            if !under_way {
                gather_then(asset, || {});
            }
            return None;
        }
    }
    {
        let mut guard = state();
        loop {
            let known = guard.get_or_insert_with(State::default);
            if let Some(film) = known.gathered.get(&loader) {
                return film.clone();
            }
            if known.gathering.insert(loader) {
                break;
            }
            guard = CHANGED.wait(guard).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }
    let film = gather(asset, loader);
    let mut guard = state();
    let known = guard.get_or_insert_with(State::default);
    known.gathering.remove(&loader);
    known.gathered.insert(loader, film.clone());
    CHANGED.notify_all();
    film
}

fn state() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn loader_of(asset: Id) -> Id {
    property_get(asset, "resourceLoader").unwrap_or(0) as Id
}

fn delegate_of(loader: Id) -> Id {
    if loader == 0 {
        return 0;
    }
    let delegate = runtime::send(loader, "delegate", &[]);
    if delegate != 0 && runtime::responds(delegate, ASK) {
        delegate
    } else {
        0
    }
}

/// Asks the game for the film's length, then for its bytes until it has them all.
fn gather(asset: Id, loader: Id) -> Option<String> {
    let url = property_get(asset, "url").unwrap_or(0) as Id;
    let address = string::get(runtime::send(url, "absoluteString", &[]));
    let information = new_object("AVAssetResourceLoadingContentInformationRequest");
    if !ask(loader, url, information, None, 0..FIRST_LENGTH).1 {
        crate::log!("AVAssetResourceLoader: the game did not tell of its film {address}");
        return None;
    }
    let length = runtime::send(information, "contentLength", &[]) as u64;
    if length == 0 {
        crate::log!("AVAssetResourceLoader: the game gave no length for its film {address}");
        return None;
    }
    let film = (address, length);
    if let Some(path) = state().as_ref().and_then(|known| known.films.get(&film).cloned()) {
        return Some(path);
    }
    let path = format!("{}/{}.mp4", film_folder(), NEXT_FILE.fetch_add(1, Ordering::Relaxed));
    let mut file = File::create(&path)
        .map_err(|error| crate::log!("AVAssetResourceLoader: {path}: {error}"))
        .ok()?;
    let mut offset = 0;
    while offset < length {
        let part = file.try_clone().ok()?;
        let (received, went_well) = ask(loader, url, 0, Some(part), offset..length);
        offset += received;
        // A game may end a request early and wait for the next one, but not without any bytes.
        if !went_well || received == 0 {
            crate::log!("AVAssetResourceLoader: got {offset} of {length} bytes of {}", film.0);
            drop(file);
            let _ = std::fs::remove_file(&path);
            return None;
        }
    }
    file.flush().ok()?;
    crate::log!(
        "AVAssetResourceLoader: the game handed over {length} bytes of {}",
        film.0
    );
    let mut guard = state();
    guard
        .get_or_insert_with(State::default)
        .films
        .insert(film, path.clone());
    Some(path)
}

/// Hands the delegate one request for `range` and waits for its end: the bytes got, and whether it went well.
fn ask(loader: Id, url: Id, information: Id, file: Option<File>, range: std::ops::Range<u64>) -> (u64, bool) {
    let request = new_object("AVAssetResourceLoadingRequest");
    let bytes = new_object("AVAssetResourceLoadingDataRequest");
    let length = range.end - range.start;
    runtime::send(bytes, "setRequestedOffset:", &[range.start as usize]);
    runtime::send(bytes, "setRequestedLength:", &[length as usize]);
    runtime::send(
        bytes,
        "setRequestsAllDataToEndOfResource:",
        &[usize::from(information == 0)],
    );
    property_set(bytes, "loadingRequest", request as u64);
    let web_request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]);
    runtime::send(request, "setRequest:", &[web_request]);
    runtime::send(request, "setRequestor:", &[new_object("NSObject")]);
    runtime::send(request, "setContentInformationRequest:", &[information]);
    runtime::send(request, "setDataRequest:", &[bytes]);
    state().get_or_insert_with(State::default).answers.insert(
        request,
        Answer {
            file,
            start: range.start,
            length,
            received: 0,
            ended: None,
        },
    );
    on_delegate_queue(loader, move || {
        if call_delegate(loader, ASK, request) & BOOL_BYTE_MASK == 0 {
            end(request, false);
        }
    });
    let answer = wait_for_end(request);
    if answer.1.is_none() {
        crate::log!("AVAssetResourceLoader: the game stopped handing over its film");
        runtime::send(request, "setCancelled:", &[1]);
        on_delegate_queue(loader, move || {
            call_delegate(loader, CANCELLED, request);
        });
    }
    (answer.0, answer.1.unwrap_or(false))
}

/// Waits until the game ends `request`: the bytes got and how it ended, `None` if it fell silent.
fn wait_for_end(request: Id) -> (u64, Option<bool>) {
    let mut guard = state();
    let mut before = 0;
    loop {
        let known = guard.get_or_insert_with(State::default);
        let Some((received, ended)) = known
            .answers
            .get(&request)
            .map(|answer| (answer.received, answer.ended))
        else {
            return (0, None);
        };
        if ended.is_some() {
            known.answers.remove(&request);
            return (received, ended);
        }
        let (next, waited) = CHANGED
            .wait_timeout(guard, SILENCE_LIMIT)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard = next;
        if waited.timed_out() && received == before {
            guard.get_or_insert_with(State::default).answers.remove(&request);
            return (received, None);
        }
        before = received;
    }
}

/// Runs `work` on the queue the delegate wants to be called on.
fn on_delegate_queue(loader: Id, work: impl FnOnce() + Send + 'static) {
    match runtime::send(loader, "delegateQueue", &[]) {
        0 => work(),
        queue => send_copied(queue, closure_block(Box::new(work))),
    }
}

/// Calls one of the delegate's methods, keeping it alive meanwhile; 0 if it is gone or has no such method.
fn call_delegate(loader: Id, method: &str, request: Id) -> usize {
    let delegate = runtime::send(loader, "delegate", &[]);
    let kept = counted::try_retain_live(delegate);
    if kept == Some(false) {
        return 0;
    }
    let mut answer = 0;
    if runtime::responds(delegate, method) {
        let before = ASKING.replace(true);
        answer = runtime::send(delegate, method, &[loader, request]);
        ASKING.set(before);
    }
    if kept == Some(true) {
        counted::release(delegate);
    }
    answer
}

fn new_object(class: &str) -> Id {
    runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[])
}

/// The folder for gathered films, emptied once per run.
fn film_folder() -> &'static str {
    static FOLDER: OnceLock<String> = OnceLock::new();
    FOLDER.get_or_init(|| {
        let folder = format!("{}/tmp/.gamebridge-films", foundation::home());
        let _ = std::fs::remove_dir_all(&folder);
        let _ = std::fs::create_dir_all(&folder);
        folder
    })
}

/// Ends a request; the first end counts.
fn end(request: Id, went_well: bool) {
    let mut guard = state();
    if let Some(answer) = guard.as_mut().and_then(|known| known.answers.get_mut(&request)) {
        answer.ended.get_or_insert(went_well);
        CHANGED.notify_all();
    }
}

extern "C" fn asset_resource_loader(this: Id, _: Sel) -> Id {
    if let Some(kept) = property_get(this, "resourceLoader") {
        return kept as Id;
    }
    let loader = new_object("AVAssetResourceLoader");
    property_set_held(this, "resourceLoader", loader);
    loader
}

extern "C" fn loader_set_delegate(this: Id, _: Sel, delegate: Id, queue: usize) {
    runtime::send(this, "setDelegate:", &[delegate]);
    runtime::send(this, "setDelegateQueue:", &[queue]);
}

extern "C" fn request_is_finished(this: Id, _: Sel) -> bool {
    // A request that is not listed any more has ended.
    state()
        .as_ref()
        .and_then(|known| known.answers.get(&this))
        .is_none_or(|answer| answer.ended.is_some())
}

extern "C" fn request_finish(this: Id, _: Sel) {
    end(this, true);
}

extern "C" fn request_finish_with_error(this: Id, _: Sel, error: Id) {
    if error != 0 {
        let reason = string::get(runtime::send(error, "localizedDescription", &[]));
        crate::log!("AVAssetResourceLoader: the game's film failed: {reason}");
    }
    end(this, false);
}

/// iOS 6's way to end a request: the response tells the kind and length, `bytes` is the film.
extern "C" fn request_finish_with_response(this: Id, selector: Sel, response: Id, bytes: Id, redirect: Id) {
    if redirect != 0 {
        crate::log!("AVAssetResourceLoader: a film sent on to another address is not followed");
        return end(this, false);
    }
    let information = runtime::send(this, "contentInformationRequest", &[]);
    if information != 0 && runtime::send(information, "contentLength", &[]) == 0 {
        let told = match response {
            0 => 0,
            response => runtime::send(response, "expectedContentLength", &[]) as i64,
        };
        let length = if told > 0 {
            told
        } else {
            data::bytes(bytes).len() as i64
        };
        runtime::send(information, "setContentLength:", &[length as usize]);
    }
    if bytes != 0 {
        data_request_respond(runtime::send(this, "dataRequest", &[]), selector, bytes);
    }
    end(this, true);
}

/// Where the next byte handed over goes.
extern "C" fn data_request_current_offset(this: Id, _: Sel) -> i64 {
    let request = property_get(this, "loadingRequest").unwrap_or(0) as Id;
    let open = state()
        .as_ref()
        .and_then(|known| known.answers.get(&request))
        .map(|answer| (answer.start + answer.received) as i64);
    open.unwrap_or_else(|| runtime::send(this, "requestedOffset", &[]) as i64)
}

/// Takes the next bytes; those past what was asked for are left out.
extern "C" fn data_request_respond(this: Id, _: Sel, bytes: Id) {
    let request = property_get(this, "loadingRequest").unwrap_or(0) as Id;
    let bytes = data::bytes(bytes);
    let mut guard = state();
    let Some(answer) = guard.as_mut().and_then(|known| known.answers.get_mut(&request)) else {
        return;
    };
    if answer.ended.is_some() {
        return;
    }
    let wanted = bytes.len().min((answer.length - answer.received) as usize);
    let written = answer
        .file
        .as_mut()
        .map_or(Ok(()), |file| file.write_all(&bytes[..wanted]));
    match written {
        Ok(()) => answer.received += wanted as u64,
        Err(error) => {
            crate::log!("AVAssetResourceLoader: the film can't be kept: {error}");
            answer.ended = Some(false);
        }
    }
    CHANGED.notify_all();
}
