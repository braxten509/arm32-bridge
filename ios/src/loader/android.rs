//! Android JNI entry points that connect the Game Bridge phone app to the iOS runtime.
//!
//! Used by `IosGameActivity` in the Android phone app to start, pause, resume, resize, and send
//! touches, sensors, or callbacks into a running iPhone game. Uses `loader::{report, run, trap}`,
//! `jni_sys`, `libc`, and iOS framework hooks (`eagl`, `media`, `motion`, `pictures`, `runloop`,
//! `sound`, `touch`, `typing`, `app`).
//!
//! Main parts, in order: shared Java and window statics, the thread-detach guard, exported JNI
//! entry points, and private helpers for calling back into the Android activity.

use arm32_bridge::engine::missing_list::{self, FILE_NAME};
use jni_sys::*;
use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

/// The Java side, for calls back into the game screen: `(JavaVM, activity)`.
/// The screen reference is replaced when a new activity opens.
static JAVA: std::sync::Mutex<Option<(usize, usize)>> = std::sync::Mutex::new(None);

static WINDOW_WIDTH: AtomicU32 = AtomicU32::new(1);
static WINDOW_HEIGHT: AtomicU32 = AtomicU32::new(1);

/// The game's settings as `nativeSetSettings` received them, for `nativeStart`'s log.
static SETTINGS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// The Android window the game's frames go to, kept so it can be released on pause.
static NATIVE_WINDOW: AtomicUsize = AtomicUsize::new(0);

/// Detaches a thread this bridge attached to Java when the thread exits.
struct Attached(*mut JavaVM);

impl Drop for Attached {
    fn drop(&mut self) {
        unsafe { ((**self.0).DetachCurrentThread.unwrap())(self.0) };
    }
}

thread_local! {
    static ATTACHED: std::cell::RefCell<Option<Attached>> = const { std::cell::RefCell::new(None) };
}

/// Runs when Android loads the library, before any other call into it.
#[no_mangle]
pub extern "C" fn JNI_OnLoad(_: *mut JavaVM, _: *mut std::ffi::c_void) -> jint {
    crate::open_doors();
    JNI_VERSION_1_6
}

/// Starts an iPhone game with its Android surface, app folder, home folder, and window size.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeStart(
    environment: *mut JNIEnv,
    activity_object: jobject,
    surface: jobject,
    app_path: jstring,
    home_path: jstring,
    width: jint,
    height: jint,
    focused: jboolean,
) -> jboolean {
    crate::apple::services::app::set_launch_focus(focused != 0);
    let app = java_string(environment, app_path);
    let home = java_string(environment, home_path);
    let _ = std::fs::create_dir_all(&home);
    std::env::set_var("IOS_HOME", &home);
    arm32_bridge::offline_servers::register_families();
    let _ = gamebridge_offline::init_global(gamebridge_offline::EngineOptions {
        files_folder: std::path::PathBuf::from(&home),
        library_folder: None,
        apk_path: None,
        build_id: String::new(),
    });
    crate::apple::services::connectivity::update(None);
    if std::env::var_os("IOS_LOG_FILE").is_none() {
        // Each start writes a new log; the one before is kept beside it.
        let _ = std::fs::rename(format!("{home}/ios-run.log"), format!("{home}/ios-run.prev.log"));
        std::env::set_var("IOS_LOG_FILE", format!("{home}/ios-run.log"));
    }
    // Game Center lives on the phone itself, its player file in Game Bridge's own folder (two above the
    // game's). Set before the test switches, which may turn it off (GAME_CENTER=off).
    if std::env::var_os("GAME_CENTER").is_none() {
        std::env::set_var("GAME_CENTER", "local");
    }
    if let Some(files) = std::path::Path::new(&home).parent().and_then(std::path::Path::parent) {
        std::env::set_var("GAME_CENTER_FOLDER", files.join("game-center"));
    }
    // An Apple feature we do not have yet answers 0, as asking a missing object does on iOS.
    super::trap::KEEP_GOING.store(true, Ordering::Relaxed);
    // On the phone an app has its own iCloud, kept on the phone (`apple::shared::cloud_switch`).
    if std::env::var_os("ICLOUD").is_none() {
        std::env::set_var("ICLOUD", "local");
    }
    // Test switches for the game screen override the defaults above (each property holds 91 chars).
    for name in [c"debug.gamebridge.ios.env", c"debug.gamebridge.ios.env2"] {
        let mut extra = [0u8; 128];
        if libc::__system_property_get(name.as_ptr(), extra.as_mut_ptr() as *mut c_char) > 0 {
            let extra = CStr::from_ptr(extra.as_ptr() as *const c_char)
                .to_string_lossy()
                .into_owned();
            for pair in extra.split(';') {
                if let Some((key, value)) = pair.split_once('=') {
                    std::env::set_var(key.trim(), value.trim());
                }
            }
        }
    }
    // The game's screen is sized from the real display (see screen_points).
    if std::env::var_os("IOS_DISPLAY").is_none() && width > 0 && height > 0 {
        std::env::set_var("IOS_DISPLAY", format!("{width}x{height}"));
    }
    WINDOW_WIDTH.store(width.max(1) as u32, Ordering::Relaxed);
    WINDOW_HEIGHT.store(height.max(1) as u32, Ordering::Relaxed);
    let window = native_window(environment, surface);
    if window == 0 {
        crate::log!("phone app: no window to draw in");
        return JNI_FALSE;
    }
    crate::apple::graphics::eagl::set_native_window(window);
    NATIVE_WINDOW.store(window, Ordering::SeqCst);
    let functions = &**environment;
    let mut virtual_machine: *mut JavaVM = std::ptr::null_mut();
    if (functions.GetJavaVM.unwrap())(environment, &mut virtual_machine) == 0 {
        let activity = (functions.NewGlobalRef.unwrap())(environment, activity_object);
        *JAVA.lock().unwrap() = Some((virtual_machine as usize, activity as usize));
        super::android_print::register();
        super::android_video::register();
        crate::apple::graphics::pictures::set_picture_screen(crate::apple::graphics::pictures::PictureScreen {
            show: show_pictures,
            says_when_up: true,
        });
        crate::apple::screens::typing::set_keyboard_screen(show_keyboard);
        super::android_pointing::install_callbacks();
    }
    crate::log!("phone app: starting {app} ({width}x{height} window)");
    crate::log!(
        "phone app: game settings: {:?}",
        *SETTINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    );
    let started = std::thread::Builder::new()
        .name("ios-main".into())
        .stack_size(16 << 20)
        .spawn(move || {
            if let Err(error) = super::start::run(&app) {
                crate::log!("STOP: can't start {app}: {error}");
                super::report::finish(1);
            }
        });
    if started.is_ok() {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

/// Sets the game name and folder where crash reports are saved (`IOS_GAME_NAME`, `IOS_REPORT_DIR`).
///
/// Set here rather than from Java because under ARM translation the native C library keeps its
/// own copy of the process environment.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSetReport(
    environment: *mut JNIEnv,
    _activity: jobject,
    name: jstring,
    folder: jstring,
) {
    let (name, folder) = (java_string(environment, name), java_string(environment, folder));
    // The list of missing functions sits beside the crash reports, one for all iPhone games.
    missing_list::keep_in(&std::path::Path::new(&folder).join(FILE_NAME), &name);
    std::env::set_var("IOS_GAME_NAME", name);
    std::env::set_var("IOS_REPORT_DIR", folder);
}

/// Applies `"NAME=VALUE;..."` per-game switches before `nativeStart` runs.
///
/// Called ahead of `nativeStart` so debug `setprop` test switches still take precedence.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSetSettings(
    environment: *mut JNIEnv,
    _activity: jobject,
    settings: jstring,
) {
    let settings = java_string(environment, settings);
    for pair in settings.split(';') {
        if let Some((key, value)) = pair.split_once('=') {
            std::env::set_var(key.trim(), value.trim());
        }
    }
    *SETTINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = settings;
}

/// Records that the phone drew picture list `number` on screen.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativePicturesUp(
    _environment: *mut JNIEnv,
    _activity: jobject,
    number: jlong,
) {
    crate::apple::graphics::pictures::phone_put_up(number as u64);
}

/// Renders one live-scene frame into a direct `ByteBuffer` on the UI thread.
///
/// Returns the byte length written, `-1` when the scene is gone or cannot draw, or `-2` when the
/// provided buffer is too small.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeLiveFrame(
    environment: *mut JNIEnv,
    _activity: jobject,
    scene: jlong,
    time: jlong,
    buffer: jobject,
) -> jint {
    thread_local! {
        static FRAME_BYTES: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let functions = &**environment;
    let address = (functions.GetDirectBufferAddress.unwrap())(environment, buffer) as *mut u8;
    let capacity = (functions.GetDirectBufferCapacity.unwrap())(environment, buffer);
    if address.is_null() || capacity < 0 {
        return -1;
    }
    FRAME_BYTES.with(|frame_bytes| {
        let mut frame_bytes = frame_bytes.borrow_mut();
        if !crate::apple::graphics::pictures::live::frame(scene as u64, time as f64 / 1e9, &mut frame_bytes) {
            return -1;
        }
        if frame_bytes.len() > capacity as usize {
            return -2;
        }
        std::ptr::copy_nonoverlapping(frame_bytes.as_ptr(), address, frame_bytes.len());
        frame_bytes.len() as jint
    })
}

/// Releases a live scene once the phone screen no longer displays it.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeLiveRelease(
    _environment: *mut JNIEnv,
    _activity: jobject,
    scene: jlong,
) {
    crate::apple::graphics::pictures::live::release(scene as u64);
}

/// Supplies how far ahead of presentation the phone draws a frame, in nanoseconds.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeAnimationLead(
    _environment: *mut JNIEnv,
    _activity: jobject,
    nanoseconds: jlong,
) {
    crate::apple::core_data::run_loop::set_animation_lead(nanoseconds as f64 / 1e9);
}

/// Sets the screen's top refresh rate (`IOS_SCREEN_HZ`) so frame caps can unlock up to it.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSetScreenRate(
    _environment: *mut JNIEnv,
    _activity: jobject,
    refresh_rate: jint,
) {
    if refresh_rate > 0 {
        std::env::set_var("IOS_SCREEN_HZ", refresh_rate.to_string());
    }
}

/// Records which hardware motion sensors exist on this Android device before the game starts.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSetSensors(
    _environment: *mut JNIEnv,
    _activity: jobject,
    accelerometer: jboolean,
    gyroscope: jboolean,
    magnetometer: jboolean,
    device_motion: jboolean,
    magnetic_attitude: jboolean,
) {
    crate::apple::services::system::set_hardware_availability(
        accelerometer != 0,
        gyroscope != 0,
        magnetometer != 0,
        device_motion != 0,
        magnetic_attitude != 0,
    );
}

/// Delivers one accelerometer reading (in Apple g-units and uptime seconds) from Android sensors.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeAccelerometer(
    _environment: *mut JNIEnv,
    _activity: jobject,
    x: jdouble,
    y: jdouble,
    z: jdouble,
    timestamp: jdouble,
) {
    crate::apple::services::system::deliver_accelerometer(x, y, z, timestamp);
}

/// Delivers one gyroscope reading (in rad/s and uptime seconds) from Android sensors.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeGyroscope(
    _environment: *mut JNIEnv,
    _activity: jobject,
    x: jdouble,
    y: jdouble,
    z: jdouble,
    timestamp: jdouble,
) {
    crate::apple::services::system::deliver_gyroscope(x, y, z, timestamp);
}

/// Delivers one magnetometer reading (in microteslas, accuracy, and uptime seconds) from Android sensors.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeMagnetometer(
    _environment: *mut JNIEnv,
    _activity: jobject,
    x: jdouble,
    y: jdouble,
    z: jdouble,
    accuracy: jint,
    timestamp: jdouble,
) {
    crate::apple::services::system::deliver_magnetometer(x, y, z, accuracy, timestamp);
}

/// Delivers one fused attitude quaternion (`x, y, z, w`, magnetic flag, and monotonic seconds).
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeAttitude(
    _environment: *mut JNIEnv,
    _activity: jobject,
    x: jdouble,
    y: jdouble,
    z: jdouble,
    w: jdouble,
    magnetic: jboolean,
    timestamp: jdouble,
) {
    crate::apple::services::system::deliver_attitude(x, y, z, w, magnetic != 0, timestamp);
}

/// Delivers an Android audio focus loss or gain as an iOS audio session interruption.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeAudioInterruption(
    _environment: *mut JNIEnv,
    _activity: jobject,
    began: jboolean,
    should_resume: jboolean,
) {
    crate::apple::media::media::audio_interruption(began != 0, should_resume != 0);
}

/// Reports Android's selected output device for game audio.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeAudioRoute(
    _environment: *mut JNIEnv,
    _activity: jobject,
    kind: jint,
    device: jint,
    reason: jint,
) {
    crate::apple::media::media::audio_route_changed(kind as u32, device as u32, reason as u32);
}

/// Returns the readable end of the game-stopped notification pipe, or `-1`.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeNoticeFd(
    _environment: *mut JNIEnv,
    _activity: jobject,
) -> jint {
    super::report::notice_pipe()
}

/// Releases the drawing surface before Android destroys it.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativePause(
    _environment: *mut JNIEnv,
    _activity: jobject,
) {
    crate::log!("phone app: left the game");
    crate::apple::graphics::eagl::release_window();
    release_native_window(NATIVE_WINDOW.swap(0, Ordering::SeqCst));
}

/// Applies activity visibility and window focus independently of the drawing surface.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeLifecycle(
    _environment: *mut JNIEnv,
    _activity: jobject,
    visible: jboolean,
    focused: jboolean,
) {
    crate::apple::audio::sound::set_away(visible == 0);
    if visible == 0 || focused == 0 {
        crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(|| {
            crate::apple::screens::controls::cancel_all();
        })));
    }
    if visible == 0 {
        crate::apple::services::system::on_app_paused();
    }
    crate::apple::services::app::change_state(visible != 0, focused != 0);
}

/// Lets the iOS game save settings and finish its background tasks before Android exits.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativePrepareShutdown(
    _environment: *mut JNIEnv,
    _activity: jobject,
) {
    crate::apple::services::app::prepare_shutdown();
}

/// Receives the current Android default network from ConnectivityManager.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeConnectivity(
    _environment: *mut JNIEnv,
    _activity: jobject,
    transport: jint,
) {
    use crate::apple::services::connectivity::{self, Path};
    connectivity::update(Some(match transport {
        1 => Path::Wifi,
        2 => Path::Cellular,
        3 => Path::Wired,
        4 => Path::Other,
        _ => Path::Unavailable,
    }));
}

/// Reloads the game's changed network setting.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeNetworkModeChanged(
    _environment: *mut JNIEnv,
    _activity: jobject,
) {
    if gamebridge_offline::reload_global().is_ok() {
        crate::apple::services::connectivity::update(None);
    }
}

/// Delivers Android memory pressure to the game's main thread.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeMemoryWarning(
    _environment: *mut JNIEnv,
    _activity: jobject,
) {
    crate::apple::services::app::memory_warning();
}

/// Reports whether the game finished handling its last background state transition.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSettled(
    _environment: *mut JNIEnv,
    _activity: jobject,
) -> jboolean {
    crate::apple::services::app::settled() as jboolean
}

/// Reattaches a fresh Android window when the player returns to the game.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeResume(
    environment: *mut JNIEnv,
    activity_object: jobject,
    surface: jobject,
    width: jint,
    height: jint,
) {
    crate::log!("phone app: back in the game ({width}x{height} window)");
    WINDOW_WIDTH.store(width.max(1) as u32, Ordering::Relaxed);
    WINDOW_HEIGHT.store(height.max(1) as u32, Ordering::Relaxed);
    // Replace the Java activity reference because Android may have created a new activity.
    let mut java = JAVA.lock().unwrap();
    if let Some((virtual_machine, _)) = *java {
        let activity = ((**environment).NewGlobalRef.unwrap())(environment, activity_object);
        *java = Some((virtual_machine, activity as usize));
    }
    drop(java);
    let window = native_window(environment, surface);
    NATIVE_WINDOW.store(window, Ordering::SeqCst);
    crate::apple::graphics::eagl::attach_window(window);
}

/// Updates the stored window size used to map touch coordinates.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeResize(
    _environment: *mut JNIEnv,
    _activity: jobject,
    width: jint,
    height: jint,
) {
    WINDOW_WIDTH.store(width.max(1) as u32, Ordering::Relaxed);
    WINDOW_HEIGHT.store(height.max(1) as u32, Ordering::Relaxed);
}

/// Receives one pointer change and any historical samples supplied by Android. More pointers of the same event
/// follow until `is_last`.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeTouch(
    environment: *mut JNIEnv,
    _activity: jobject,
    finger: jint,
    phase: jint,
    x: jfloat,
    y: jfloat,
    time: jlong,
    history: jdoubleArray,
    is_last: jboolean,
) {
    use crate::apple::screens::touch::{self, Phase, Sample};
    let phase = match phase {
        0 => Phase::Began,
        1 => Phase::Moved,
        3 => Phase::Ended,
        _ => Phase::Cancelled,
    };
    let width = WINDOW_WIDTH.load(Ordering::Relaxed) as i32;
    let height = WINDOW_HEIGHT.load(Ordering::Relaxed) as i32;
    let sample = |x, y, milliseconds| Sample {
        point: touch::window_to_points(x, y, width, height),
        stamp: milliseconds / 1000.0,
    };
    let history = if history.is_null() {
        Vec::new()
    } else {
        let functions = &**environment;
        let Some(array_length) = functions.GetArrayLength else {
            return;
        };
        let Some(copy) = functions.GetDoubleArrayRegion else {
            return;
        };
        let length = array_length(environment, history);
        let mut values = vec![0.0; length.max(0) as usize];
        copy(environment, history, 0, length, values.as_mut_ptr());
        values
            .chunks_exact(3)
            .map(|value| sample(value[0], value[1], value[2]))
            .collect()
    };
    touch::deliver(
        finger,
        phase,
        sample(f64::from(x), f64::from(y), time as f64),
        history,
        is_last != 0,
    );
}

/// Current Android surface dimensions in physical pixels.
pub(super) fn window_size() -> (i32, i32) {
    (
        WINDOW_WIDTH.load(Ordering::Relaxed) as i32,
        WINDOW_HEIGHT.load(Ordering::Relaxed) as i32,
    )
}

pub(super) unsafe fn java_string(environment: *mut JNIEnv, value: jstring) -> String {
    let functions = &**environment;
    let chars = (functions.GetStringUTFChars.unwrap())(environment, value, std::ptr::null_mut());
    let result = CStr::from_ptr(chars as *const c_char).to_string_lossy().into_owned();
    (functions.ReleaseStringUTFChars.unwrap())(environment, value, chars);
    result
}

/// Resolves `ANativeWindow_fromSurface` from Android's `libandroid.so`.
unsafe fn native_window(environment: *mut JNIEnv, surface: jobject) -> usize {
    let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
    let function = libc::dlsym(library, c"ANativeWindow_fromSurface".as_ptr());
    if function.is_null() {
        return 0;
    }
    let from_surface: unsafe extern "C" fn(*mut JNIEnv, jobject) -> usize = std::mem::transmute(function);
    from_surface(environment, surface)
}

/// Resolves and calls `ANativeWindow_release` from Android's `libandroid.so`.
unsafe fn release_native_window(window: usize) {
    let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
    let function = libc::dlsym(library, c"ANativeWindow_release".as_ptr());
    if window != 0 && !function.is_null() {
        let release: unsafe extern "C" fn(usize) = std::mem::transmute(function);
        release(window);
    }
}

/// Shows or hides the Android soft keyboard when the game starts or stops editing text.
fn show_keyboard(visible: bool) {
    unsafe {
        call_activity(c"showKeyboard", c"(Z)V", &[jvalue { z: visible as jboolean }]);
    }
}

/// Returns this thread's JNI environment, attaching and registering auto-detach if needed.
pub(crate) unsafe fn current_java_environment() -> Option<(*mut JNIEnv, jobject)> {
    let (virtual_machine, activity) = (*JAVA.lock().unwrap())?;
    let virtual_machine = virtual_machine as *mut JavaVM;
    let mut environment: *mut JNIEnv = std::ptr::null_mut();
    let environment_out = &mut environment as *mut *mut JNIEnv as *mut *mut std::ffi::c_void;
    match ((**virtual_machine).GetEnv.unwrap())(virtual_machine, environment_out, JNI_VERSION_1_6) {
        JNI_OK => {}
        JNI_EDETACHED => {
            if ((**virtual_machine).AttachCurrentThread.unwrap())(
                virtual_machine,
                environment_out,
                std::ptr::null_mut(),
            ) != JNI_OK
            {
                return None;
            }
            ATTACHED.with(|slot| *slot.borrow_mut() = Some(Attached(virtual_machine)));
        }
        _ => return None,
    }
    Some((environment, activity as jobject))
}

/// Calls a void method of the Android game activity with the given arguments.
pub(super) unsafe fn call_activity(name: &CStr, signature: &CStr, arguments: &[jvalue]) -> bool {
    let Some((environment, activity)) = current_java_environment() else {
        return false;
    };
    let functions = &**environment;
    let class = (functions.GetObjectClass.unwrap())(environment, activity);
    let method = (functions.GetMethodID.unwrap())(environment, class, name.as_ptr(), signature.as_ptr());
    (functions.DeleteLocalRef.unwrap())(environment, class);
    if method.is_null() {
        (functions.ExceptionClear.unwrap())(environment);
        return false;
    }
    (functions.CallVoidMethodA.unwrap())(environment, activity, method, arguments.as_ptr());
    if (functions.ExceptionCheck.unwrap())(environment) != 0 {
        (functions.ExceptionClear.unwrap())(environment);
        return false;
    }
    true
}

/// Hands an encoded UIKit picture list to the phone app from a dedicated sender thread.
///
/// Building a Java string for a large picture list took ~0.5 ms on the game's main GL thread,
/// so lists are sent asynchronously in creation order and acknowledged via `nativePicturesUp`.
fn show_pictures(list: &str, number: u64) {
    use std::sync::mpsc::{channel, Sender};
    static SENDER: std::sync::Mutex<Option<Sender<(String, u64)>>> = std::sync::Mutex::new(None);
    let mut sender = SENDER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let send = sender.get_or_insert_with(|| {
        let (send, receive) = channel::<(String, u64)>();
        let started = std::thread::Builder::new().name("ios-list-send".into()).spawn(move || {
            let mut counted = (std::time::Instant::now(), 0usize, 0usize, 0usize);
            while let Ok((list, number)) = receive.recv() {
                counted.1 += 1;
                counted.2 += list.len();
                counted.3 = counted.3.max(list.len());
                show_pictures_now(&list, number);
                // Test switch IOS_TRACE_LISTS=N saves every Nth list in `<home>/lists`.
                static EVERY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
                let every = *EVERY.get_or_init(|| {
                    std::env::var("IOS_TRACE_LISTS")
                        .ok()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0)
                });
                static SENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                if every > 0 && SENT.fetch_add(1, Ordering::Relaxed).is_multiple_of(every) {
                    crate::apple::graphics::pictures::save_list_in(
                        &format!("{}/lists", crate::apple::core_data::foundation::home()),
                        &list,
                    );
                }
                if counted.0.elapsed().as_secs() >= 60 {
                    let seconds = counted.0.elapsed().as_secs_f64();
                    crate::log!(
                        "pictures: {} lists in {seconds:.0} s, {:.0} KB/s, largest {} KB",
                        counted.1,
                        counted.2 as f64 / 1024.0 / seconds,
                        counted.3 / 1024
                    );
                    counted = (std::time::Instant::now(), 0, 0, 0);
                }
            }
        });
        if started.is_err() {
            crate::log!("pictures: no list thread; lists go from the game's thread");
        }
        send
    });
    if let Err(unsent) = send.send((list.to_owned(), number)) {
        let (list, number) = unsent.0;
        show_pictures_now(&list, number);
    }
}

fn show_pictures_now(list: &str, number: u64) {
    unsafe {
        let Some((environment, _)) = current_java_environment() else {
            return;
        };
        let Ok(text) = std::ffi::CString::new(list) else {
            return;
        };
        let functions = &**environment;
        let string = (functions.NewStringUTF.unwrap())(environment, text.as_ptr());
        call_activity(
            c"showPictures",
            c"(Ljava/lang/String;J)V",
            &[jvalue { l: string }, jvalue { j: number as jlong }],
        );
        (functions.DeleteLocalRef.unwrap())(environment, string);
    }
}
