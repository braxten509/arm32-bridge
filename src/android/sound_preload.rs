//! Loads a cocos2d-x game's sound effects ahead of time.
//!
//! Used by `crate::android::system_calls::jni_host` (to observe Java sound calls) and
//! `crate::android::app` (to preload one effect per frame). Uses `crate::engine::log` and `jni_sys`.
//!
//! cocos2d-x decodes SoundPool effects on first play, which queues behind Android's media service
//! and causes late first plays. Watching `...Effect` and `...Music` calls learns each game's
//! effect naming and persists it in the app's private files folder.
//!
//! Once an effect path is known, every non-music audio asset in the APK is queued smallest-first
//! and preloaded one per frame on the game's render thread. Main parts, in order: `Preloader`
//! state, saved-list persistence, `observe_java_call`, APK asset scan, and `on_frame`.

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::ffi::{CStr, CString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use jni_sys::*;

use crate::engine::log;

const HELPER_CLASS: &CStr = c"org/cocos2dx/lib/Cocos2dxHelper";
const AUDIO_EXTENSIONS: [&str; 9] = ["aac", "m4a", "ogg", "wav", "mp3", "3gp", "amr", "flac", "opus"];
/// Frames to wait after the first frame before preloading (lets the game set up its sound class).
const START_AFTER_FRAMES: u32 = 30;

#[derive(Default)]
struct Preloader {
    loaded_memory: bool,
    effects: BTreeSet<String>,
    music: BTreeSet<String>,
    queue: VecDeque<String>,
    /// Paths already asked for (by the game or by us).
    requested: HashSet<String>,
    swept: bool,
    frames: u32,
    disabled: bool,
    preload_method: Option<(jclass, jmethodID)>,
}

// The JNI class is a global reference, usable from any thread.
unsafe impl Send for Preloader {}

static PRELOADER: Mutex<Option<Preloader>> = Mutex::new(None);

macro_rules! jcall {
    ($env:expr, $function:ident $(, $arg:expr)*) => {
        unsafe { ((**$env).$function.unwrap())($env $(, $arg)*) }
    };
}

/// Runs `work` under PRELOADER (a leaf lock: no file or Java work inside).
fn with<R>(work: impl FnOnce(&mut Preloader) -> R) -> R {
    // The learned list is read once, before the lock is taken.
    static MEMORY: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let memory = MEMORY.get_or_init(|| std::fs::read_to_string(memory_file()?).ok());
    let mut guard = PRELOADER.lock().unwrap_or_else(|poison| poison.into_inner());
    let preloader = guard.get_or_insert_with(Preloader::default);
    if !preloader.loaded_memory {
        preloader.loaded_memory = true;
        if let Some(text) = memory {
            load_memory(preloader, text);
        }
    }
    work(preloader)
}

/// Where this game's learned sound list lives (the app's private files dir).
fn memory_file() -> Option<PathBuf> {
    let command_line = std::fs::read("/proc/self/cmdline").ok()?;
    let package = String::from_utf8_lossy(command_line.split(|&byte| byte == 0).next()?).into_owned();
    let package = package.split(':').next()?.to_string();
    Some(PathBuf::from(format!(
        "/data/data/{package}/files/arm32bridge-sounds.txt"
    )))
}

fn load_memory(preloader: &mut Preloader, text: &str) {
    for line in text.lines() {
        match line.split_once('\t') {
            Some(("effect", sound)) => {
                preloader.effects.insert(sound.to_string());
            }
            Some(("music", sound)) => {
                preloader.music.insert(sound.to_string());
            }
            _ => {}
        }
    }
    let effects: Vec<String> = preloader.effects.iter().cloned().collect();
    preloader.queue.extend(effects);
}

fn remember(kind: &str, sound: &str) {
    let Some(path) = memory_file() else { return };
    // A fresh game may not have its files folder yet.
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{kind}\t{sound}");
    }
}

fn is_audio(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, extension)| AUDIO_EXTENSIONS.contains(&extension.to_ascii_lowercase().as_str()))
}

fn without_assets_prefix(path: &str) -> &str {
    path.strip_prefix("assets/").unwrap_or(path)
}

/// Called for every Java method the game calls; learns its sound files.
pub fn observe_java_call(env: *mut JNIEnv, method: &str, signature: &str, arguments: &[jvalue]) {
    let is_effect = method.contains("Effect");
    let is_music = method.contains("Music");
    if !(is_effect || is_music) || !signature.starts_with("(Ljava/lang/String;") || arguments.is_empty() {
        return;
    }
    let string = unsafe { arguments[0].l };
    if string.is_null() {
        return;
    }
    let chars = jcall!(env, GetStringUTFChars, string, std::ptr::null_mut());
    if chars.is_null() {
        return;
    }
    let sound = unsafe { CStr::from_ptr(chars) }.to_string_lossy().into_owned();
    jcall!(env, ReleaseStringUTFChars, string, chars);
    if !is_audio(&sound) {
        return;
    }
    let new = with(|preloader| {
        preloader.requested.insert(sound.clone());
        let set = if is_effect {
            &mut preloader.effects
        } else {
            &mut preloader.music
        };
        set.insert(sound.clone())
    });
    if new {
        remember(if is_effect { "effect" } else { "music" }, &sound);
    }
}

/// Every audio file in the APK's assets as (path inside assets/, size). Reads only the zip's file list.
fn apk_audio_assets(apk: &Path) -> Vec<(String, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let read = || -> std::io::Result<Vec<(String, u64)>> {
        let mut file = std::fs::File::open(apk)?;
        let length = file.metadata()?.len();
        // End of central directory record (signature 0x06054b50) within the last 64 KiB + 22 bytes.
        let tail_length = length.min(65_557);
        let mut tail = vec![0u8; tail_length as usize];
        file.seek(SeekFrom::Start(length - tail_length))?;
        file.read_exact(&mut tail)?;
        let u32_in =
            |data: &[u8], at: usize| u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
        let u16_in = |data: &[u8], at: usize| u16::from_le_bytes([data[at], data[at + 1]]) as usize;
        let Some(end) = (0..tail.len().saturating_sub(21))
            .rev()
            .find(|&i| u32_in(&tail, i) == 0x0605_4b50)
        else {
            return Ok(Vec::new());
        };
        let (count, size, offset) = (
            u16_in(&tail, end + 10),
            u32_in(&tail, end + 12),
            u32_in(&tail, end + 16),
        );
        let mut directory = vec![0u8; size];
        file.seek(SeekFrom::Start(offset as u64))?;
        file.read_exact(&mut directory)?;
        let mut assets = Vec::new();
        let mut at = 0;
        for _ in 0..count {
            if at + 46 > directory.len() || u32_in(&directory, at) != 0x0201_4b50 {
                break;
            }
            let uncompressed = u32_in(&directory, at + 24) as u64;
            let name_length = u16_in(&directory, at + 28);
            let skip = u16_in(&directory, at + 30) + u16_in(&directory, at + 32);
            let name =
                String::from_utf8_lossy(&directory[at + 46..(at + 46 + name_length).min(directory.len())]).into_owned();
            if let Some(inside) = name.strip_prefix("assets/") {
                if is_audio(inside) {
                    assets.push((inside.to_string(), uncompressed));
                }
            }
            at += 46 + name_length + skip;
        }
        Ok(assets)
    };
    read().unwrap_or_default()
}

/// The installed APK (…/<package>-<id>/base.apk), found from this library's folder (…/lib/arm64).
fn installed_apk(library_directory: &Path) -> PathBuf {
    library_directory
        .parent()
        .and_then(Path::parent)
        .map(|app| app.join("base.apk"))
        .unwrap_or_default()
}

/// Adds every audio asset that isn't known music, smallest first, written the
/// way the game writes effect paths. The APK is read without holding PRELOADER.
fn sweep(library_directory: &Path) {
    let claimed = with(|preloader| {
        if preloader.swept || preloader.disabled || preloader.frames < START_AFTER_FRAMES {
            return None;
        }
        let example = preloader.effects.iter().next()?;
        preloader.swept = true;
        let music: HashSet<String> = preloader
            .music
            .iter()
            .map(|music_path| without_assets_prefix(music_path).to_string())
            .collect();
        Some((example.starts_with("assets/"), music))
    });
    let Some((with_prefix, music)) = claimed else { return };
    let mut assets = apk_audio_assets(&installed_apk(library_directory));
    assets.sort_by_key(|(_, size)| *size);
    let count = assets.len();
    let queued = with(|preloader| {
        for (inside, _) in assets {
            if music.contains(&inside) {
                continue;
            }
            preloader.queue.push_back(if with_prefix {
                format!("assets/{inside}")
            } else {
                inside
            });
        }
        preloader.queue.len()
    });
    log::line(&format!(
        "[sound] preloading up to {queued} of {count} audio files in the background"
    ));
}

/// Looks up cocos2d-x's preload method. Called without holding PRELOADER:
/// loading a Java class can run native code that reports sounds back here.
fn find_preload_method(env: *mut JNIEnv) -> Option<(jclass, jmethodID)> {
    let class = jcall!(env, FindClass, HELPER_CLASS.as_ptr());
    if class.is_null() {
        jcall!(env, ExceptionClear);
        return None;
    }
    let method = jcall!(
        env,
        GetStaticMethodID,
        class,
        c"preloadEffect".as_ptr(),
        c"(Ljava/lang/String;)V".as_ptr()
    );
    if method.is_null() {
        jcall!(env, ExceptionClear);
        jcall!(env, DeleteLocalRef, class);
        return None;
    }
    let global = jcall!(env, NewGlobalRef, class) as jclass;
    jcall!(env, DeleteLocalRef, class);
    Some((global, method))
}

/// Called on the game's render thread before each frame; preloads at most one effect.
pub fn on_frame(env: *mut JNIEnv, library_directory: &Path) {
    sweep(library_directory);
    let next = with(|preloader| {
        if preloader.disabled {
            return None;
        }
        preloader.frames += 1;
        if preloader.frames < START_AFTER_FRAMES {
            return None;
        }
        while let Some(sound) = preloader.queue.pop_front() {
            if preloader.requested.insert(sound.clone()) {
                return Some((sound, preloader.preload_method));
            }
        }
        None
    });
    let Some((sound, known)) = next else { return };
    let Some((class, method)) = known.or_else(|| {
        let found = find_preload_method(env);
        with(|preloader| match (found, preloader.preload_method) {
            // Another thread found it first: keep that one.
            (Some((class, _)), Some(existing)) => {
                jcall!(env, DeleteGlobalRef, class);
                Some(existing)
            }
            (Some(found), None) => Some(*preloader.preload_method.insert(found)),
            (None, _) => {
                preloader.disabled = true;
                None
            }
        })
    }) else {
        return;
    };
    let Ok(text) = CString::new(sound) else { return };
    let string = jcall!(env, NewStringUTF, text.as_ptr());
    let arguments = [jvalue { l: string }];
    jcall!(env, CallStaticVoidMethodA, class, method, arguments.as_ptr());
    if jcall!(env, ExceptionCheck) != 0 {
        jcall!(env, ExceptionClear);
        log::line("[sound] cocos2d-x refused a preload; stopping background preloading");
        with(|preloader| preloader.disabled = true);
    }
    jcall!(env, DeleteLocalRef, string);
}
