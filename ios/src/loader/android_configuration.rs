//! Android JNI entry points for activity rebuilds and live device configuration updates.
//!
//! Used by `IosGameActivity` when Android recreates the activity while the iOS engine keeps
//! running or delivers an `onConfigurationChanged` update (dark mode, Dynamic Type, layout
//! direction, and system languages).
//!
//! Uses `super::android` to update the JNI activity reference and decode Java strings, and
//! notifies `core_data::{files::locale, foundation, run_loop}`, `graphics::pictures`,
//! `media::media`, and `screens::{traits, typing}`.
//!
//! Main parts, in order: `nativeRebindActivity` and `nativeConfiguration`.

use jni_sys::*;

use super::android::{java_string, replace_java_activity};

/// Rebinds the running iOS engine to a newly recreated `IosGameActivity` instance.
///
/// Updates the JNI activity reference, forces a full UIKit picture resend on the game's thread
/// tied to `pictures_view_id`, and restores any active keyboard or video overlay.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeRebindActivity(
    environment: *mut JNIEnv,
    activity_object: jobject,
    pictures_view_id: jlong,
) {
    replace_java_activity(environment, activity_object);
    crate::apple::graphics::pictures::screen_replaced(pictures_view_id as u64);
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(|| {
        crate::apple::screens::scene_windows::rebind_screen();
        crate::apple::screens::typing::rebind_host();
        crate::apple::media::media::rebind_video_screen();
    })));
}

/// Applies Android configuration state (dark mode, Dynamic Type category, RTL direction, languages).
///
/// Pass `notify = false` before launch so initial values are set without sending Objective-C
/// notifications, and `notify = true` on live `onConfigurationChanged` updates.
#[no_mangle]
pub unsafe extern "C" fn Java_dev_braxten_gamebridge_IosGameActivity_nativeConfiguration(
    environment: *mut JNIEnv,
    _activity: jobject,
    dark: jboolean,
    content_size_category: jint,
    right_to_left: jboolean,
    languages: jstring,
    locale_identifier: jstring,
    notify: jboolean,
) {
    let language_list: Vec<String> = if languages.is_null() {
        Vec::new()
    } else {
        java_string(environment, languages)
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_string)
            .collect()
    };
    let locale = if locale_identifier.is_null() {
        String::new()
    } else {
        java_string(environment, locale_identifier)
    };
    let locale_changed = crate::apple::core_data::files::locale::set_device_languages(&language_list, &locale);
    let category = content_size_category.max(1) as usize;
    let is_dark = dark != 0;
    let is_right_to_left = right_to_left != 0;
    if notify == 0 {
        crate::apple::screens::traits::apply_device_configuration(is_dark, category, is_right_to_left, false);
        return;
    }
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        if locale_changed {
            crate::apple::core_data::foundation::clear_strings_cache();
            crate::apple::core_data::foundation::post("kCFLocaleCurrentLocaleDidChangeNotification", 0, 0);
        }
        crate::apple::screens::traits::apply_device_configuration(is_dark, category, is_right_to_left, true);
    })));
}
