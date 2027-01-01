//! Process-wide JNI VM and `IosGameActivity` reference lifecycle with thread-safe local references.
//!
//! Used by `super::android` and every `android_*` JNI bridge module (plus `apple_system::java_bytes`
//! via `open_doors`). Holds one `JavaVM` pointer and one global reference to the latest
//! `IosGameActivity`, handing callers a short-lived RAII local reference taken under the mutex so
//! replaced global references can be deleted safely without affecting in-flight calls on other threads.
//!
//! Main parts, in order: `JavaActivity` RAII guard, VM/activity registration and replacement, and
//! void-method invocation helpers.

use jni_sys::*;
use std::ffi::CStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Process-wide JavaVM pointer, recorded once on load/start.
static JAVA_VM: AtomicUsize = AtomicUsize::new(0);

/// Current `IosGameActivity` JNI global reference; replaced safely under this mutex.
static JAVA_ACTIVITY: Mutex<usize> = Mutex::new(0);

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

/// RAII local reference to the current `IosGameActivity`, taken under `JAVA_ACTIVITY` so replaced
/// global references can be deleted safely without affecting in-flight calls on other threads.
pub(crate) struct JavaActivity {
    pub(crate) environment: *mut JNIEnv,
    pub(crate) activity: jobject,
}

impl JavaActivity {
    /// Transfers ownership of the local `activity` reference to the caller (which must call `DeleteLocalRef`).
    pub(crate) fn into_raw(self) -> (*mut JNIEnv, jobject) {
        let pair = (self.environment, self.activity);
        std::mem::forget(self);
        pair
    }
}

impl Drop for JavaActivity {
    fn drop(&mut self) {
        unsafe { ((**self.environment).DeleteLocalRef.unwrap())(self.environment, self.activity) };
    }
}

/// Records the process-wide `JavaVM` handle once loaded.
pub(super) fn set_java_vm(virtual_machine: *mut JavaVM) {
    if !virtual_machine.is_null() {
        JAVA_VM.store(virtual_machine as usize, Ordering::Release);
    }
}

/// Updates the stored JNI global reference when `activity_object` differs from the current one,
/// releasing the old global reference once no new thread can read it.
pub(super) unsafe fn replace_java_activity(environment: *mut JNIEnv, activity_object: jobject) {
    let functions = &**environment;
    let mut guard = JAVA_ACTIVITY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = *guard as jobject;
    if !old.is_null() && (functions.IsSameObject.unwrap())(environment, old, activity_object) != 0 {
        return;
    }
    let fresh = (functions.NewGlobalRef.unwrap())(environment, activity_object);
    if fresh.is_null() {
        return;
    }
    *guard = fresh as usize;
    drop(guard);
    if !old.is_null() {
        (functions.DeleteGlobalRef.unwrap())(environment, old);
    }
}

/// Returns this thread's JNI environment and a fresh local reference to the current activity,
/// attaching and registering auto-detach if needed.
pub(crate) unsafe fn current_java_activity() -> Option<JavaActivity> {
    let virtual_machine = JAVA_VM.load(Ordering::Acquire) as *mut JavaVM;
    if virtual_machine.is_null() {
        return None;
    }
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
    let guard = JAVA_ACTIVITY.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let global = *guard as jobject;
    if global.is_null() {
        return None;
    }
    let local = ((**environment).NewLocalRef.unwrap())(environment, global);
    drop(guard);
    if local.is_null() {
        return None;
    }
    Some(JavaActivity {
        environment,
        activity: local,
    })
}

/// Calls a void method on an already-acquired `JavaActivity` local reference.
pub(super) unsafe fn call_activity_on(
    java: &JavaActivity,
    name: &CStr,
    signature: &CStr,
    arguments: &[jvalue],
) -> bool {
    let environment = java.environment;
    let activity = java.activity;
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

/// Calls a void method of the Android game activity with the given arguments.
pub(super) unsafe fn call_activity(name: &CStr, signature: &CStr, arguments: &[jvalue]) -> bool {
    let Some(java) = current_java_activity() else {
        return false;
    };
    call_activity_on(&java, name, signature, arguments)
}
