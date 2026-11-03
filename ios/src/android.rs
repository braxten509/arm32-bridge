//! The Game Bridge phone app's way in: it hands over its window, the game's
//! folder and a writable home folder, then passes touches along.
//! (dev.braxten.gamebridge.IosGameActivity)

use jni_sys::*;
use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicU32, Ordering};

/// The Java side, for calls back into the game screen: (JavaVM, activity).
/// (JavaVM, game screen); the screen is replaced when a new one opens.
static JAVA: std::sync::Mutex<Option<(usize, usize)>> = std::sync::Mutex::new(None);

static WINDOW_WIDTH: AtomicU32 = AtomicU32::new(1);
static WINDOW_HEIGHT: AtomicU32 = AtomicU32::new(1);

unsafe fn text(env: *mut JNIEnv, value: jstring) -> String {
    let functions = &**env;
    let chars = (functions.GetStringUTFChars.unwrap())(env, value, std::ptr::null_mut());
    let out = CStr::from_ptr(chars as *const c_char).to_string_lossy().into_owned();
    (functions.ReleaseStringUTFChars.unwrap())(env, value, chars);
    out
}

/// ANativeWindow_fromSurface, from Android's own library.
unsafe fn native_window(env: *mut JNIEnv, surface: jobject) -> usize {
    let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
    let function = libc::dlsym(library, c"ANativeWindow_fromSurface".as_ptr());
    if function.is_null() {
        return 0;
    }
    let from_surface: unsafe extern "C" fn(*mut JNIEnv, jobject) -> usize = std::mem::transmute(function);
    from_surface(env, surface)
}

/// nativeStart(surface, app folder, home folder, window width, height).
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeStart(
    env: *mut JNIEnv,
    this: jobject,
    surface: jobject,
    app: jstring,
    home: jstring,
    width: jint,
    height: jint,
) -> jboolean {
    let app = text(env, app);
    let home = text(env, home);
    let _ = std::fs::create_dir_all(&home);
    std::env::set_var("IOS_HOME", &home);
    if std::env::var_os("IOS_LOG_FILE").is_none() {
        // Each start writes a new log; the one before is kept beside it.
        let _ = std::fs::rename(format!("{home}/ios-run.log"), format!("{home}/ios-run.prev.log"));
        std::env::set_var("IOS_LOG_FILE", format!("{home}/ios-run.log"));
    }
    // An Apple feature we don't have yet answers "nothing" (0), as asking a
    // missing object does on iOS, and the game carries on; the log notes it.
    crate::trap::KEEP_GOING.store(true, Ordering::Relaxed);
    // Test switches for the game screen (it has no command line; they win
    // over the settings above, IOS_HOME included):
    // setprop debug.gamebridge.ios.env "IOS_STACKS_AT=40;IOS_TAPS=20:550,300"
    // (a setting holds 91 characters, so more go in debug.gamebridge.ios.env2).
    for name in [c"debug.gamebridge.ios.env", c"debug.gamebridge.ios.env2"] {
        let mut extra = [0u8; 128];
        if libc::__system_property_get(name.as_ptr(), extra.as_mut_ptr() as *mut c_char) > 0 {
            let extra = CStr::from_ptr(extra.as_ptr() as *const c_char).to_string_lossy().into_owned();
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
    let window = native_window(env, surface);
    if window == 0 {
        crate::log!("phone app: no window to draw in");
        return JNI_FALSE;
    }
    crate::fw::eagl::set_native_window(window);
    NATIVE_WINDOW.store(window, Ordering::SeqCst);
    let functions = &**env;
    let mut vm: *mut JavaVM = std::ptr::null_mut();
    if (functions.GetJavaVM.unwrap())(env, &mut vm) == 0 {
        let activity = (functions.NewGlobalRef.unwrap())(env, this);
        *JAVA.lock().unwrap() = Some((vm as usize, activity as usize));
        crate::fw::media::set_video_screen(crate::fw::media::VideoScreen { show: show_video, pause: pause_video, resume: resume_video, stop: stop_video });
        crate::fw::pictures::set_picture_screen(crate::fw::pictures::PictureScreen { show: show_pictures, says_when_up: true });
        crate::fw::typing::set_keyboard_screen(show_keyboard);
    }
    crate::log!("phone app: starting {app} ({width}x{height} window)");
    crate::log!("phone app: game settings: {:?}", *SETTINGS.lock().unwrap_or_else(|e| e.into_inner()));
    let started = std::thread::Builder::new().name("ios-main".into()).stack_size(16 << 20).spawn(move || {
        if let Err(error) = crate::run::run(&app) {
            crate::log!("STOP: can't start {app}: {error}");
            crate::report::finish(1);
        }
    });
    if started.is_ok() { JNI_TRUE } else { JNI_FALSE }
}

/// nativeSetReport(game name, folder): where a report goes when the game
/// stops by mistake (IOS_GAME_NAME, IOS_REPORT_DIR). Set here, not from
/// Java: under the emulator's ARM translation the game's C library has its
/// own copy of the environment.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSetReport(env: *mut JNIEnv, _this: jobject, name: jstring, folder: jstring) {
    std::env::set_var("IOS_GAME_NAME", text(env, name));
    std::env::set_var("IOS_REPORT_DIR", text(env, folder));
}

/// nativeSetSettings("NAME=VALUE;..."): the switches of the game's settings
/// that are on (its card's Settings…, GameSettings.kt). Called before
/// nativeStart, so its test switches (setprop) still win.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSetSettings(env: *mut JNIEnv, _this: jobject, settings: jstring) {
    let settings = text(env, settings);
    for pair in settings.split(';') {
        if let Some((key, value)) = pair.split_once('=') {
            std::env::set_var(key.trim(), value.trim());
        }
    }
    *SETTINGS.lock().unwrap_or_else(|e| e.into_inner()) = settings;
}

/// The game's settings as nativeSetSettings got them, for nativeStart's log.
static SETTINGS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

/// nativePicturesUp(number): the phone put picture list `number` up on its
/// screen (fw/pictures.rs `phone_put_up`).
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativePicturesUp(_env: *mut JNIEnv, _this: jobject, number: jlong) {
    crate::fw::pictures::phone_put_up(number as u64);
}

/// nativeLiveFrame(scene, time, buffer): the frame of a live scene (IOS_PHONE_ANIM=1,
/// fw/pictures/live.rs) at `time` (System.nanoTime's clock) into a direct
/// ByteBuffer, from the screen's own thread: its length, -1 when the scene is
/// gone or can't draw it, -2 when the buffer is too small.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeLiveFrame(env: *mut JNIEnv, _this: jobject, scene: jlong, time: jlong, buffer: jobject) -> jint {
    thread_local! {
        static OUT: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let functions = &**env;
    let address = (functions.GetDirectBufferAddress.unwrap())(env, buffer) as *mut u8;
    let capacity = (functions.GetDirectBufferCapacity.unwrap())(env, buffer);
    if address.is_null() || capacity < 0 {
        return -1;
    }
    OUT.with(|out| {
        let mut out = out.borrow_mut();
        if !crate::fw::pictures::live::frame(scene as u64, time as f64 / 1e9, &mut out) {
            return -1;
        }
        if out.len() > capacity as usize {
            return -2;
        }
        std::ptr::copy_nonoverlapping(out.as_ptr(), address, out.len());
        out.len() as jint
    })
}

/// nativeLiveRelease(scene): the screen let a live scene go (no longer shown
/// nor on its way): its frames and files go (fw/pictures/live.rs).
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeLiveRelease(_env: *mut JNIEnv, _this: jobject, scene: jlong) {
    crate::fw::pictures::live::release(scene as u64);
}

/// nativeAnimationLead(nanos): how long before it is on the screen the
/// phone draws a frame (its Choreographer presentation time ahead of the
/// draw), for Core Animation's clock (IOS_ANIM_LEAD=1, runloop::animation_time).
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeAnimationLead(_env: *mut JNIEnv, _this: jobject, nanos: jlong) {
    crate::fw::runloop::set_animation_lead(nanos as f64 / 1e9);
}

/// nativeSetScreenRate(hz): the screen's top refresh rate (IOS_SCREEN_HZ),
/// so games with their own frame limit can be let up to it (fw::paths).
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSetScreenRate(_env: *mut JNIEnv, _this: jobject, hz: jint) {
    if hz > 0 {
        std::env::set_var("IOS_SCREEN_HZ", hz.to_string());
    }
}

/// nativeAudioInterruption(began, shouldResume): Android's audio focus went
/// (a call, another app's sound) or came back: an iOS sound session
/// interruption (fw::media::audio_interruption).
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeAudioInterruption(_env: *mut JNIEnv, _this: jobject, began: jboolean, should_resume: jboolean) {
    crate::fw::media::audio_interruption(began != 0, should_resume != 0);
}

/// nativeNoticeFd(): the end of the "game stopped" pipe the screen watches
/// (see report::notice_pipe), or -1.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeNoticeFd(_env: *mut JNIEnv, _this: jobject) -> jint {
    crate::report::notice_pipe()
}

/// The Android window the game's frames go to (to hand back when it goes).
static NATIVE_WINDOW: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// ANativeWindow_release, from Android's own library.
unsafe fn release_native_window(window: usize) {
    let library = libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW);
    let function = libc::dlsym(library, c"ANativeWindow_release".as_ptr());
    if window != 0 && !function.is_null() {
        let release: unsafe extern "C" fn(usize) = std::mem::transmute(function);
        release(window);
    }
}

/// nativePause(): the window is going (the player left the game). The
/// game lets go of it before this returns, then is told it is in the
/// background, like on iOS; its sound stops.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativePause(_env: *mut JNIEnv, _this: jobject) {
    crate::log!("phone app: left the game");
    crate::fw::eagl::release_window();
    release_native_window(NATIVE_WINDOW.swap(0, Ordering::SeqCst));
    crate::fw::sound::set_away(true);
    crate::fw::app::change_state(true);
}

/// nativeSettled(): the game has finished answering its last change of state
/// (it saves when told it is in the background), so its process may end.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeSettled(_env: *mut JNIEnv, _this: jobject) -> jboolean {
    crate::fw::app::settled() as jboolean
}

/// nativeResume(surface, width, height): the player came back with a new window.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeResume(
    env: *mut JNIEnv,
    this: jobject,
    surface: jobject,
    width: jint,
    height: jint,
) {
    crate::log!("phone app: back in the game ({width}x{height} window)");
    WINDOW_WIDTH.store(width.max(1) as u32, Ordering::Relaxed);
    WINDOW_HEIGHT.store(height.max(1) as u32, Ordering::Relaxed);
    // The game screen may be a new one (the old one was closed): calls
    // back into Java (videos) go to this one. The old reference is kept.
    let mut java = JAVA.lock().unwrap();
    if let Some((vm, _)) = *java {
        let activity = ((**env).NewGlobalRef.unwrap())(env, this);
        *java = Some((vm, activity as usize));
    }
    drop(java);
    let window = native_window(env, surface);
    NATIVE_WINDOW.store(window, Ordering::SeqCst);
    crate::fw::eagl::attach_window(window);
    crate::fw::sound::set_away(false);
    crate::fw::app::change_state(false);
}

/// nativeResize(width, height): the window changed size (touches map through it).
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeResize(_env: *mut JNIEnv, _this: jobject, width: jint, height: jint) {
    WINDOW_WIDTH.store(width.max(1) as u32, Ordering::Relaxed);
    WINDOW_HEIGHT.store(height.max(1) as u32, Ordering::Relaxed);
}

/// nativeTouch(finger, phase 0 began / 1 moved / 3 ended / 4 cancelled, x, y) in window pixels.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeTouch(
    _env: *mut JNIEnv,
    _this: jobject,
    finger: jint,
    phase: jint,
    x: jfloat,
    y: jfloat,
) {
    use crate::fw::touch::Phase;
    let phase = match phase {
        0 => Phase::Began,
        1 => Phase::Moved,
        3 => Phase::Ended,
        _ => Phase::Cancelled,
    };
    let (window_width, window_height) = (WINDOW_WIDTH.load(Ordering::Relaxed) as f32, WINDOW_HEIGHT.load(Ordering::Relaxed) as f32);
    crate::fw::touch::deliver(finger, phase, x, y, window_width, window_height);
}

/// The game is editing text (true) or stopped (false): the phone's keyboard comes up or goes.
fn show_keyboard(up: bool) {
    unsafe {
        call_activity(c"showKeyboard", c"(Z)V", &[jvalue { z: up as jboolean }]);
    }
}

/// Detaches a thread this bridge attached to Java, when the thread ends.
struct Attached(*mut JavaVM);

impl Drop for Attached {
    fn drop(&mut self) {
        unsafe { ((**self.0).DetachCurrentThread.unwrap())(self.0) };
    }
}

thread_local! {
    static ATTACHED: std::cell::RefCell<Option<Attached>> = const { std::cell::RefCell::new(None) };
}

/// This thread's JNI environment (attached the first time if needed, and
/// detached again when the thread ends).
unsafe fn java_env() -> Option<(*mut JNIEnv, jobject)> {
    let (vm, activity) = (*JAVA.lock().unwrap())?;
    let vm = vm as *mut JavaVM;
    let mut env: *mut JNIEnv = std::ptr::null_mut();
    let env_out = &mut env as *mut *mut JNIEnv as *mut *mut std::ffi::c_void;
    match ((**vm).GetEnv.unwrap())(vm, env_out, JNI_VERSION_1_6) {
        JNI_OK => {}
        JNI_EDETACHED => {
            if ((**vm).AttachCurrentThread.unwrap())(vm, env_out, std::ptr::null_mut()) != JNI_OK {
                return None;
            }
            ATTACHED.with(|a| *a.borrow_mut() = Some(Attached(vm)));
        }
        _ => return None,
    }
    Some((env, activity as jobject))
}

/// Calls a void method of the game screen with the given arguments.
unsafe fn call_activity(name: &CStr, signature: &CStr, arguments: &[jvalue]) -> bool {
    let Some((env, activity)) = java_env() else { return false };
    let functions = &**env;
    let class = (functions.GetObjectClass.unwrap())(env, activity);
    let method = (functions.GetMethodID.unwrap())(env, class, name.as_ptr(), signature.as_ptr());
    (functions.DeleteLocalRef.unwrap())(env, class);
    if method.is_null() {
        (functions.ExceptionClear.unwrap())(env);
        return false;
    }
    (functions.CallVoidMethodA.unwrap())(env, activity, method, arguments.as_ptr());
    if (functions.ExceptionCheck.unwrap())(env) != 0 {
        (functions.ExceptionClear.unwrap())(env);
        return false;
    }
    true
}

fn show_video(path: &str, token: u64) -> bool {
    unsafe {
        let Some((env, _)) = java_env() else { return false };
        let Ok(text) = std::ffi::CString::new(path) else { return false };
        let functions = &**env;
        let string = (functions.NewStringUTF.unwrap())(env, text.as_ptr());
        let shown = call_activity(c"playVideo", c"(Ljava/lang/String;J)V", &[jvalue { l: string }, jvalue { j: token as jlong }]);
        (functions.DeleteLocalRef.unwrap())(env, string);
        shown
    }
}

/// The game's UIKit pictures to draw over it (fw/pictures.rs `encode`), list
/// `number` (the phone says when it is up: nativePicturesUp).
/// Hands a picture list to the phone app. Making the Java string of a list
/// (often hundreds of KB while animations run) took ~0.5 ms a list on the
/// game's main thread, the thread that also draws its GL frames; the lists
/// now go to the app from their own thread, in the order they were made.
fn show_pictures(list: &str, number: u64) {
    use std::sync::mpsc::{channel, Sender};
    static SENDER: std::sync::Mutex<Option<Sender<(String, u64)>>> = std::sync::Mutex::new(None);
    let mut sender = SENDER.lock().unwrap_or_else(|e| e.into_inner());
    let send = sender.get_or_insert_with(|| {
        let (send, receive) = channel::<(String, u64)>();
        let started = std::thread::Builder::new().name("ios-list-send".into()).spawn(move || {
            let mut counted = (std::time::Instant::now(), 0usize, 0usize, 0usize);
            while let Ok((list, number)) = receive.recv() {
                counted.1 += 1;
                counted.2 += list.len();
                counted.3 = counted.3.max(list.len());
                show_pictures_now(&list, number);
                // Test switch IOS_TRACE_LISTS=N: every Nth list is saved in the
                // game's home, folder lists (to see what the lists carry).
                static EVERY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
                let every = *EVERY.get_or_init(|| std::env::var("IOS_TRACE_LISTS").ok().and_then(|v| v.parse().ok()).unwrap_or(0));
                static SENT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                if every > 0 && SENT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % every == 0 {
                    crate::fw::pictures::save_list_in(&format!("{}/lists", crate::fw::foundation::home()), &list);
                }
                if counted.0.elapsed().as_secs() >= 60 {
                    let seconds = counted.0.elapsed().as_secs_f64();
                    crate::log!("pictures: {} lists in {seconds:.0} s, {:.0} KB/s, largest {} KB", counted.1, counted.2 as f64 / 1024.0 / seconds, counted.3 / 1024);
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
        let Some((env, _)) = java_env() else { return };
        let Ok(text) = std::ffi::CString::new(list) else { return };
        let functions = &**env;
        let string = (functions.NewStringUTF.unwrap())(env, text.as_ptr());
        call_activity(c"showPictures", c"(Ljava/lang/String;J)V", &[jvalue { l: string }, jvalue { j: number as jlong }]);
        (functions.DeleteLocalRef.unwrap())(env, string);
    }
}

fn video_call(name: &CStr, token: u64) {
    unsafe {
        call_activity(name, c"(J)V", &[jvalue { j: token as jlong }]);
    }
}

fn pause_video(token: u64) {
    video_call(c"pauseVideo", token);
}

fn resume_video(token: u64) {
    video_call(c"resumeVideo", token);
}

fn stop_video(token: u64) {
    video_call(c"stopVideo", token);
}

/// nativeVideoEnded(token): the video played to its end, or failed.
#[no_mangle]
pub extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeVideoEnded(_env: *mut JNIEnv, _this: jobject, token: jlong) {
    crate::fw::media::video_ended(token as u64);
}
