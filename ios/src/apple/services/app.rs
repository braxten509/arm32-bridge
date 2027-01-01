//! The UIApplication lifecycle, UIApplicationMain, autorelease pools, and block classes.
//!
//! Used by `crate::apple::register`, `crate::loader::android` (foreground/background transitions),
//! and `crate::apple::screens::views` (reading `STATE`).
//! Apps with a scene manifest get their scene, and hear it, through `screens::views`.
//!
//! Uses `crate::apple::shared::{bridge_hooks, counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, `super::game_center`, `crate::fw` UIKit/Foundation modules,
//! and `crate::loader::{describe_address, images, report, symbols}`.
//!
//! Main parts, in order: application state constants and statics, public lifecycle helpers
//! (`settled`, `change_state`, `register`), private UIApplication/pool/block entry points,
//! launch helpers, and lifecycle unit tests.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use super::{app_widgets, background_scheduler, background_tasks, game_center, links};
use crate::apple::core_data::foundation;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::graphics::texture_cache;
use crate::apple::screens::nib;
use crate::apple::screens::storyboard;
use crate::apple::screens::touch;
use crate::apple::screens::typing;
use crate::apple::screens::views;
use crate::apple::shared::bridge_hooks;
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::self_counted;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};
use crate::apple_system::mach;
use crate::loader::images::is_game_code;
use crate::loader::symbols::Registry;
use crate::loader::{describe_address, report};

/// `UIApplicationStateActive`.
const STATE_ACTIVE: usize = 0;
/// `UIApplicationStateInactive`.
const STATE_INACTIVE: usize = 1;
/// `UIApplicationStateBackground`.
const STATE_BACKGROUND: usize = 2;

/// How much longer than asked a timed run may take before it is ended from outside the run loop.
const OWN_WAIT_ROOM_SECONDS: f64 = 5.0;
const BACKGROUND_SETTLE_MAX_STEPS: usize = 60;
const BACKGROUND_SETTLE_MIN_STEPS: usize = 20;
const BACKGROUND_SETTLE_STEP_SECONDS: f64 = 0.5;
const NANOSECONDS_PER_SECOND: f64 = 1e9;

/// UIApplicationState: 0 active, 1 inactive, 2 background.
pub static STATE: AtomicUsize = AtomicUsize::new(STATE_ACTIVE);

/// The delegate's message and the notification for an app that is in front and in use.
const BECAME_ACTIVE: (&str, &str) = (
    "applicationDidBecomeActive:",
    "UIApplicationDidBecomeActiveNotification",
);

static APPLICATION: AtomicUsize = AtomicUsize::new(0);
static DELEGATE: AtomicUsize = AtomicUsize::new(0);

static UNANSWERED: AtomicUsize = AtomicUsize::new(0);
static LAUNCHED: AtomicBool = AtomicBool::new(false);
static LAUNCH_FOCUSED: AtomicBool = AtomicBool::new(true);

/// Pending lifecycle deliveries serialized so re-entrant run-loop pumps stay in order.
struct DeliveryQueue {
    delivering: bool,
    pending: VecDeque<Box<dyn FnOnce() + Send>>,
}

static DELIVERY: Mutex<DeliveryQueue> = Mutex::new(DeliveryQueue {
    delivering: false,
    pending: VecDeque::new(),
});

/// Clears `delivering` if a callback unwinds, and reschedules remaining deliveries.
struct DrainGuard;

impl Drop for DrainGuard {
    fn drop(&mut self) {
        let has_more = {
            let mut queue = DELIVERY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            queue.delivering = false;
            !queue.pending.is_empty()
        };
        if has_more {
            run_loop::post(run_loop::Work::Native(Box::new(drain_pending)));
        }
    }
}

/// Decrements `UNANSWERED` once a single queued delivery completes or unwinds.
struct CountGuard;

impl Drop for CountGuard {
    fn drop(&mut self) {
        UNANSWERED.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Records initial focus before UIApplicationMain can run on the game thread.
#[cfg(target_os = "android")]
pub fn set_launch_focus(focused: bool) {
    LAUNCH_FOCUSED.store(focused, Ordering::Release);
}

/// Reports whether `UIApplicationMain` has created the shared application.
pub fn is_running() -> bool {
    APPLICATION.load(Ordering::Acquire) != 0
}

/// Whether the app's launch is over.
pub fn has_launched() -> bool {
    LAUNCHED.load(Ordering::Acquire)
}

/// Reports whether lifecycle callbacks and the accompanying settings save have finished.
pub fn settled() -> bool {
    UNANSWERED.load(Ordering::Acquire) == 0
}

/// Queues a transition from the host without blocking its UI thread.
pub fn change_state(visible: bool, focused: bool) {
    let target = match (visible, focused) {
        (false, _) => STATE_BACKGROUND,
        (true, false) => STATE_INACTIVE,
        (true, true) => STATE_ACTIVE,
    };
    enqueue(move || transition(target));
}

fn enqueue(work: impl FnOnce() + Send + 'static) {
    UNANSWERED.fetch_add(1, Ordering::AcqRel);
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        deliver(Box::new(work));
    })));
}

fn deliver(work: Box<dyn FnOnce() + Send>) {
    {
        let mut queue = DELIVERY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        queue.pending.push_back(work);
        if queue.delivering {
            return;
        }
        queue.delivering = true;
    }
    drain_deliveries();
}

fn drain_pending() {
    {
        let mut queue = DELIVERY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if queue.delivering || queue.pending.is_empty() {
            return;
        }
        queue.delivering = true;
    }
    drain_deliveries();
}

fn drain_deliveries() {
    let active = DrainGuard;
    loop {
        let next = {
            let mut queue = DELIVERY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let next = queue.pending.pop_front();
            if next.is_none() {
                queue.delivering = false;
                std::mem::forget(active);
                return;
            }
            next
        };
        if let Some(work) = next {
            let _count = CountGuard;
            work();
        }
    }
}

fn transition(target: usize) {
    let current = STATE.load(Ordering::Acquire);
    if current == target {
        return;
    }
    if current == STATE_ACTIVE {
        announce(
            "applicationWillResignActive:",
            "UIApplicationWillResignActiveNotification",
            STATE_INACTIVE,
        );
    }
    if target == STATE_BACKGROUND {
        background_scheduler::entered_background();
        background_tasks::enter_background();
        announce(
            "applicationDidEnterBackground:",
            "UIApplicationDidEnterBackgroundNotification",
            STATE_BACKGROUND,
        );
    } else {
        if current == STATE_BACKGROUND {
            background_scheduler::entered_foreground();
            background_tasks::enter_foreground();
            announce(
                "applicationWillEnterForeground:",
                "UIApplicationWillEnterForegroundNotification",
                STATE_INACTIVE,
            );
        }
        if target == STATE_ACTIVE {
            announce(BECAME_ACTIVE.0, BECAME_ACTIVE.1, STATE_ACTIVE);
            game_center::ask_authenticate_handler_again();
        }
    }
}

fn announce(method: &str, notification: &str, state: usize) {
    let app = APPLICATION.load(Ordering::Relaxed);
    announce_to(app, DELEGATE.load(Ordering::Relaxed), method, notification, state);
}

/// Tells the delegate, then posts the notification. As on the iPhone, a "will" message still finds the
/// state it leaves, and a "did" message the new one; an app with scenes hears its scene delegate instead.
fn announce_to(app: Id, delegate: Id, method: &str, notification: &str, state: usize) {
    let did = method.contains("Did");
    if did {
        STATE.store(state, Ordering::Release);
    }
    if !views::scene_state_changed(method) && delegate != 0 && runtime::responds(delegate, method) {
        crate::log!("calling {method}");
        runtime::send(delegate, method, &[app]);
    }
    foundation::post(notification, app, 0);
    if !did {
        STATE.store(state, Ordering::Release);
    }
}

/// Gives the game its last background callback and expires outstanding work before a host exit.
#[cfg(target_os = "android")]
pub fn prepare_shutdown() {
    enqueue(|| {
        transition(STATE_BACKGROUND);
        background_tasks::expire();
        foundation::save_changed_defaults_final();
        foundation::save_changed_key_value_store();
    });
}

/// Queues a memory warning for a launched game that is still visible.
#[cfg(target_os = "android")]
pub fn memory_warning() {
    if !LAUNCHED.load(Ordering::Acquire) {
        return;
    }
    run_loop::post(run_loop::Work::Native(Box::new(|| {
        if STATE.load(Ordering::Acquire) == STATE_BACKGROUND {
            return;
        }
        static LAST: AtomicUsize = AtomicUsize::new(0);
        let now = (crate::apple_system::mach::host_nanoseconds(libc::CLOCK_BOOTTIME) / 1_000_000_000) as usize;
        let previous = LAST.load(Ordering::Relaxed);
        if previous != 0 && now.saturating_sub(previous) < 30 {
            return;
        }
        LAST.store(now.max(1), Ordering::Relaxed);
        let app = APPLICATION.load(Ordering::Relaxed);
        let delegate = DELEGATE.load(Ordering::Relaxed);
        let method = "applicationDidReceiveMemoryWarning:";
        if delegate != 0 && runtime::responds(delegate, method) {
            runtime::send(delegate, method, &[app]);
        }
        views::warn_loaded_controllers();
        foundation::post("UIApplicationDidReceiveMemoryWarningNotification", app, 0);
    })));
}

/// Registers UIApplication, UIResponder, NSAutoreleasePool, NSBlock classes, and UIApplicationMain.
pub fn register(registry: &mut Registry) {
    let responder = define_class("UIResponder", "NSObject", 8);
    let application = define_class("UIApplication", "UIResponder", 8);
    class_methods(application, &[("sharedApplication", shared_application as usize)]);
    methods(
        application,
        &[("delegate", delegate as usize), ("setDelegate:", set_delegate as usize)],
    );
    let _ = responder;
    registry.function("UIApplicationMain", ui_application_main as usize);

    let pool = define_class("NSAutoreleasePool", "NSObject", 8);
    methods(
        pool,
        &[
            ("init", pool_init as usize),
            ("drain", pool_drain as usize),
            ("release", pool_drain as usize),
        ],
    );

    let block = define_class("NSBlock", "NSObject", 8);
    methods(
        block,
        &[
            ("copy", block_copy_method as usize),
            ("copyWithZone:", block_copy_method as usize),
            ("retain", block_retain_method as usize),
            ("release", block_release_method as usize),
            ("autorelease", block_autorelease_method as usize),
            ("retainCount", block_retain_count_method as usize),
            ("retainWeakReference", block_retain_weakly_method as usize),
            ("invoke", block_invoke_method as usize),
        ],
    );
    let stack = define_class("__NSStackBlock__", "NSBlock", 8);
    let malloc = define_class("__NSMallocBlock__", "NSBlock", 8);
    let global = define_class("__NSGlobalBlock__", "NSBlock", 8);
    let auto = define_class("__NSAutoBlock__", "NSBlock", 8);
    let finalizing = define_class("__NSFinalizingBlock__", "NSBlock", 8);
    let weak_variable = define_class("__NSWeakBlockVariable__", "NSBlock", 8);
    mach::STACK_BLOCK_CLASS.store(stack, Ordering::Relaxed);
    mach::MALLOC_BLOCK_CLASS.store(malloc, Ordering::Relaxed);
    mach::GLOBAL_BLOCK_CLASS.store(global, Ordering::Relaxed);
    // Blocks count their references themselves; without this ARC could never free one.
    let own = self_counted::OwnMethods {
        retain: Some(block_retain_method as usize),
        release: Some(block_release_method as usize),
        retain_weakly: Some(block_retain_weakly_method as usize),
        autorelease: Some(block_autorelease_method as usize),
        try_retain: None,
        allows_weak: None,
        is_deallocating: None,
    };
    self_counted::note_blocks(malloc, own);
    self_counted::note_class(block, 0, own);
    for subclass in [stack, global, auto, finalizing, weak_variable] {
        self_counted::note_class(subclass, block, self_counted::OwnMethods::default());
    }
    registry.data("_NSConcreteStackBlock", stack);
    registry.data("_NSConcreteMallocBlock", malloc);
    registry.data("_NSConcreteGlobalBlock", global);
    registry.data("_NSConcreteAutoBlock", auto);
    registry.data("_NSConcreteFinalizingBlock", finalizing);
    registry.data("_NSConcreteWeakBlockVariable", weak_variable);
}

extern "C" fn shared_application(_: Class, _: Sel) -> Id {
    APPLICATION.load(Ordering::Relaxed)
}

extern "C" fn delegate(_this: Id, _: Sel) -> Id {
    DELEGATE.load(Ordering::Relaxed)
}

extern "C" fn set_delegate(_this: Id, _: Sel, value: Id) {
    note_named(value);
    DELEGATE.store(value, Ordering::Relaxed);
}

extern "C" fn pool_init(this: Id, _: Sel) -> Id {
    counted::pool_object_open(this);
    this
}

extern "C" fn pool_drain(this: Id, _: Sel) {
    counted::pool_object_close(this);
}

extern "C" fn block_copy_method(this: Id, _: Sel) -> Id {
    mach::block_copy(this as *mut _) as Id
}

/// Only a block already copied counts; one still on the stack goes with its function.
extern "C" fn block_retain_method(this: Id, _: Sel) -> Id {
    mach::block_retain(this as *mut _);
    this
}

extern "C" fn block_retain_weakly_method(this: Id, _: Sel) -> bool {
    mach::block_retain_weakly(this as *mut _)
}

extern "C" fn block_release_method(this: Id, _: Sel) {
    mach::block_release(this as *mut _);
}

extern "C" fn block_autorelease_method(this: Id, _: Sel) -> Id {
    if mach::block_is_heap(this as *const _) {
        counted::autorelease_block(this)
    } else {
        this
    }
}

extern "C" fn block_retain_count_method(this: Id, _: Sel) -> usize {
    mach::block_retain_count(this as *const _)
}

extern "C" fn block_invoke_method(this: Id, _: Sel) {
    if this != 0 {
        unsafe { mach::call_block(this) };
    }
}

fn class_for_name(name: Id, fallback: &str) -> Class {
    let name = if name == 0 {
        fallback.to_string()
    } else {
        string::get(name)
    };
    let class = runtime::class_named(&name);
    if class == 0 {
        crate::log!("STOP: UIApplicationMain was asked for class {name}, which does not exist");
        report::finish(1);
    }
    class
}

fn monotonic_seconds() -> f64 {
    let mut clock_time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut clock_time) };
    clock_time.tv_sec as f64 + clock_time.tv_nsec as f64 / NANOSECONDS_PER_SECOND
}

/// UIApplicationMain(argc, argv, principal class name, delegate class name).
extern "C" fn ui_application_main(_argc: i32, _argv: usize, principal: Id, delegate_name: Id) -> i32 {
    run_loop::mark_main_thread();
    texture_cache::start();
    // Before anything is shown: the first screen's line must find its tap.
    touch::schedule_test_taps();
    report::stop_when_line_appears();
    let app = make_app(class_for_name(principal, "UIApplication"));
    APPLICATION.store(app, Ordering::Relaxed);
    if delegate_name != 0 {
        let delegate_class = class_for_name(delegate_name, "");
        let delegate_object = runtime::send(runtime::send(delegate_class, "alloc", &[]), "init", &[]);
        DELEGATE.store(delegate_object, Ordering::Relaxed);
    }
    // Older apps name their delegate in the main nib (owner: the app), not here.
    nib::load_main_nib(app);
    let delegate_object = DELEGATE.load(Ordering::Relaxed);
    if delegate_object == 0 {
        crate::log!("STOP: UIApplicationMain without a delegate (no delegate class, and no main nib gave one)");
        report::finish(1);
    }
    let class_name = {
        let runtime_state = lock();
        runtime_state.class_name(runtime_state.class_of(delegate_object))
    };
    crate::log!("UIApplicationMain: app {app:#x}, delegate {class_name} {delegate_object:#x}");

    // Apple's launch order: the main storyboard (window, root view
    // controller) first, then willFinish..., didFinish..., and the window
    // is shown after them unless the app showed one.
    // An app with a scene manifest gets its window with its scene, after didFinish....
    let storyboard_window = if views::manifest_uses_scenes(delegate_object) {
        0
    } else {
        storyboard::load_main_interface(delegate_object)
    };
    // What the game only lent itself meanwhile goes now, as on Apple, not when the game ends.
    let pool = counted::pool_mark();
    app_widgets::connect();
    finish_launching(app, delegate_object, &class_name, storyboard_window);
    counted::pool_drain(pool);
    LAUNCHED.store(true, Ordering::Release);
    // As on the iPhone, after what the game put on the main queue while it launched.
    enqueue(become_active);
    let seconds: f64 = std::env::var("IOS_RUN_SECONDS")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0.0);
    report::reached_run_loop();
    typing::schedule_test_typing();
    if seconds > 0.0 {
        crate::log!("run loop running for {seconds} s");
        let end = monotonic_seconds() + seconds;
        end_inside_the_games_own_wait(seconds);
        run_loop::run_main_loop(Some(end));
        crate::log!("run loop time is up ({} timer calls)", run_loop::timers_fired());
        // Test switch IOS_HOME_AT_END: leave as through the Home button first
        // (games save then), so a later run can start from the saved game.
        if std::env::var_os("IOS_HOME_AT_END").is_some() {
            crate::log!("going to the background (IOS_HOME_AT_END)");
            change_state(false, false);
            let start = monotonic_seconds();
            // Until the game has answered (or 30 s on a slow PC run), and at
            // least 10 s: games often save on their next update, not in the call.
            for step in 1..=BACKGROUND_SETTLE_MAX_STEPS {
                run_loop::run_main_loop(Some(start + step as f64 * BACKGROUND_SETTLE_STEP_SECONDS));
                if step >= BACKGROUND_SETTLE_MIN_STEPS && settled() {
                    break;
                }
            }
            crate::log!(
                "in the background; the game {}",
                if settled() {
                    "has answered"
                } else {
                    "is still answering"
                }
            );
        }
        report::finish(0);
    }
    crate::log!("run loop running");
    run_loop::run_main_loop(None);
    report::finish(0);
}

/// Runs an app extension, which has no delegate of its own: the application object, then `start` and the run loop.
pub(crate) fn run_without_delegate(start: fn()) -> ! {
    run_loop::mark_main_thread();
    texture_cache::start();
    let app = make_app(class_for_name(0, "UIApplication"));
    APPLICATION.store(app, Ordering::Relaxed);
    let pool = counted::pool_mark();
    start();
    counted::pool_drain(pool);
    LAUNCHED.store(true, Ordering::Release);
    enqueue(become_active);
    report::reached_run_loop();
    run_loop::run_main_loop(None);
    report::finish(0);
}

/// Ends a timed run that never comes back to our run loop, as when the game shows a message and waits for a tap.
fn end_inside_the_games_own_wait(seconds: f64) {
    let limit = std::time::Duration::from_secs_f64(seconds + OWN_WAIT_ROOM_SECONDS);
    if std::env::var_os("IOS_HOME_AT_END").is_some() {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        crate::log!("run loop time is up, inside a wait of the game's own");
        report::finish(0);
    });
}

/// Creates the application object in the inactive state, matching iOS launch.
///
/// The app stays inactive while the main nib or storyboard loads until
/// `become_active` runs.
fn make_app(app_class: Class) -> Id {
    STATE.store(STATE_INACTIVE, Ordering::SeqCst);
    runtime::send(runtime::send(app_class, "alloc", &[]), "init", &[])
}

/// Sends delegate launch messages after the main nib or storyboard loads.
///
/// Delivers willFinish, didFinish (or legacy applicationDidFinishLaunching:),
/// shows the window and draws it. `become_active` comes after what the game put on the main queue.
fn finish_launching(app: Id, delegate_object: Id, class_name: &str, storyboard_window: Id) {
    STATE.store(STATE_INACTIVE, Ordering::SeqCst);
    // A link from another app that the app is being started with.
    let arrival = links::take_start_link();
    let options = arrival.as_ref().map_or(0, links::launch_options);
    let mut takes_link = true;
    for name in [
        "application:willFinishLaunchingWithOptions:",
        "application:didFinishLaunchingWithOptions:",
    ] {
        if let Some(implementation) = runtime::imp_to_tell(delegate_object, runtime::sel(name)) {
            let place = describe_address(implementation);
            // A 32-bit game's methods all start at the mirror trampoline.
            let in_game = is_game_code(implementation) || bridge_hooks::is_trampoline(implementation);
            crate::log!("calling -[{class_name} {name}] at {place}");
            if name.starts_with("application:didFinish") {
                report::reached_did_finish(in_game, &place);
            }
            let result = runtime::send(delegate_object, name, &[app, options]);
            crate::log!("-[{class_name} {name}] returned {}", result & 0xFF);
            takes_link &= result & 0xFF != 0;
        }
    }
    if runtime::imp_for(
        delegate_object,
        runtime::sel("application:didFinishLaunchingWithOptions:"),
    )
    .is_none()
        && runtime::responds(delegate_object, "applicationDidFinishLaunching:")
    {
        let implementation =
            runtime::imp_to_tell(delegate_object, runtime::sel("applicationDidFinishLaunching:")).unwrap();
        let place = describe_address(implementation);
        report::reached_did_finish(true, &place);
        runtime::send(delegate_object, "applicationDidFinishLaunching:", &[app]);
    }
    let opened = arrival.as_ref().map_or([0; 3], links::scene_options);
    // Without a manifest the delegate is asked before the classic window shows: a scene app has none.
    let mut scene = views::scene_asked_by_delegate(app, delegate_object, opened);
    let asked_by_delegate = scene.is_some();
    if scene.is_none() {
        storyboard::show_main_window(delegate_object, storyboard_window);
    }
    foundation::post("UIApplicationDidFinishLaunchingNotification", app, 0);
    if scene.is_none() {
        scene = views::scene_of_manifest(app, delegate_object, opened);
    }
    let scene_based = scene.is_some();
    match scene {
        Some(scene) => {
            views::connect_launch_scene(scene);
            // Without a manifest the scene delegate may count on the main storyboard's window.
            if asked_by_delegate && storyboard_window != 0 && views::scene_lacks_window() {
                views::join_scene(storyboard::main_window(delegate_object, storyboard_window));
                storyboard::show_main_window(delegate_object, storyboard_window);
            }
        }
        // The manifest's scene delegate class could not be found after all: the classic window instead.
        None if storyboard_window == 0 && views::manifest_uses_scenes(delegate_object) => {
            storyboard::show_main_window(delegate_object, storyboard::load_main_interface(delegate_object));
        }
        None => {}
    }
    counted::release(options);
    // A scene heard of the link as it connected; an app without one hears it now, unless it said no.
    if let Some(arrival) = arrival.filter(|_| !scene_based && takes_link) {
        links::deliver_after_launch(arrival);
    }
    // The first picture is laid out and drawn before the app becomes active.
    views::layout_pass();
    views::display_pass();
}

/// Makes a launched app active, unless the phone shows something over it or the player already left.
fn become_active() {
    if LAUNCH_FOCUSED.load(Ordering::Acquire) && STATE.load(Ordering::Acquire) == STATE_INACTIVE {
        announce(BECAME_ACTIVE.0, BECAME_ACTIVE.1, STATE_ACTIVE);
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The app's state each launch message saw.
    static SEEN: Mutex<Vec<(&'static str, usize)>> = Mutex::new(Vec::new());

    fn note(message: &'static str) {
        // What -[UIApplication applicationState] answers (fw/uikit.rs).
        SEEN.lock().unwrap().push((message, STATE.load(Ordering::SeqCst)));
    }

    extern "C" fn will_finish(_this: Id, _: Sel, _app: Id, _options: Id) -> bool {
        note("willFinish");
        true
    }

    extern "C" fn did_finish(_this: Id, _: Sel, _app: Id, _options: Id) -> bool {
        note("didFinish");
        true
    }

    extern "C" fn did_become_active(_this: Id, _: Sel, _app: Id) {
        note("didBecomeActive");
    }

    /// Verifies iOS launch state order: inactive through launch, then active.
    #[own_test]
    fn app_is_inactive_until_it_becomes_active() {
        crate::loader::run::setup();
        let delegate_class = define_class("AppTestLaunchDelegate", "NSObject", 8);
        methods(
            delegate_class,
            &[
                ("application:willFinishLaunchingWithOptions:", will_finish as usize),
                ("application:didFinishLaunchingWithOptions:", did_finish as usize),
                ("applicationDidBecomeActive:", did_become_active as usize),
            ],
        );
        let delegate_object = runtime::send(runtime::send(delegate_class, "alloc", &[]), "init", &[]);
        // The shared app object (+sharedApplication) is left alone: other
        // tests running at the same time follow the responder chain to it.
        // The state is read only by this test.
        let app = make_app(runtime::class_named("UIApplication"));
        assert_eq!(
            STATE.load(Ordering::SeqCst),
            STATE_INACTIVE,
            "inactive while the main nib or storyboard loads"
        );
        finish_launching(app, delegate_object, "AppTestLaunchDelegate", 0);
        assert_eq!(STATE.load(Ordering::SeqCst), STATE_INACTIVE);
        announce_to(app, delegate_object, BECAME_ACTIVE.0, BECAME_ACTIVE.1, STATE_ACTIVE);
        assert_eq!(
            *SEEN.lock().unwrap(),
            [
                ("willFinish", STATE_INACTIVE),
                ("didFinish", STATE_INACTIVE),
                ("didBecomeActive", STATE_ACTIVE),
            ]
        );
        assert_eq!(STATE.load(Ordering::SeqCst), STATE_ACTIVE);
    }
}
