//! Bridge diagnostic logging to standard error and Android logcat.
//!
//! Used across the engine, translator, Android bridge, iPhone host, and game tweaks. Uses
//! Android's `liblog` when targeting Android.
//!
//! Main parts, in order: `mirror_to` (an extra copy of every line, such as the iPhone layer's run
//! log), `line` (info-level helper), `write` (priority-tagged writer), and the Android
//! `__android_log_write` import.

use std::sync::OnceLock;

/// Where every log line is also copied, if anything asked for a copy.
static MIRROR: OnceLock<fn(&str)> = OnceLock::new();

/// Also sends every later log line to `copy`; only the first call counts.
///
/// The iPhone layer uses this so engine lines (missing functions, translator notes) land in its
/// saved run log, which players send in after a crash.
pub fn mirror_to(copy: fn(&str)) {
    let _ = MIRROR.set(copy);
}

pub fn line(text: &str) {
    write(4, "arm32bridge", text.as_bytes());
}

/// `priority` uses Android's numbers (2 verbose … 7 fatal).
pub fn write(priority: u32, tag: &str, message: &[u8]) {
    let text = String::from_utf8_lossy(message);
    let text = text.trim_end();
    #[cfg(target_os = "android")]
    {
        let tag = std::ffi::CString::new(tag).unwrap_or_default();
        let body = std::ffi::CString::new(text.replace('\0', "")).unwrap_or_default();
        unsafe { __android_log_write(priority as i32, tag.as_ptr(), body.as_ptr()) };
    }
    let letter = ["?", "?", "V", "D", "I", "W", "E", "F"]
        .get(priority as usize)
        .copied()
        .unwrap_or("?");
    eprintln!("[{letter}/{tag}] {text}");
    if let Some(copy) = MIRROR.get() {
        copy(&format!("[{letter}/{tag}] {text}"));
    }
}

#[cfg(target_os = "android")]
#[link(name = "log")]
extern "C" {
    fn __android_log_write(priority: i32, tag: *const libc::c_char, text: *const libc::c_char) -> i32;
}
