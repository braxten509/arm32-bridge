//! Calls a method of the phone app's activity that takes bytes and gives bytes back.
//!
//! Used by `super::secure_channel::android` (encrypted connections) and `super::key_engine::java` (keys).
//! Uses `super::secret_bytes`, `crate::loader::android::current_java_environment` and `jni_sys`.
//!
//! Main parts, in order: `JavaFailure`, the calls (for plain and for secret bytes), and the
//! exception-checked helpers.

use std::ffi::CStr;

use jni_sys::*;

use super::secret_bytes::SecretBytes;
use crate::doors::base::current_java_environment;

/// Why a call into the activity gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JavaFailure {
    /// There is no activity, or it has no such method.
    Unavailable,
    /// The method threw.
    Thrown,
    /// Java could not make or hand over an array.
    Internal,
    /// The bytes don't fit in a Java array.
    TooLarge,
}

/// Runs the activity's `method_name(ByteArray): ByteArray` with `request`.
pub(crate) fn call_activity_with_bytes(method_name: &CStr, request: &[u8]) -> Result<Vec<u8>, JavaFailure> {
    call_activity(method_name, request, false)
}

/// The same for bytes that hold secrets: both Java arrays are zeroed once their bytes are not needed.
///
/// The method must answer with an array of its own, not one it keeps.
pub(crate) fn call_activity_with_secret_bytes(method_name: &CStr, request: &[u8]) -> Result<SecretBytes, JavaFailure> {
    call_activity(method_name, request, true).map(SecretBytes::from_vector)
}

struct ActivityLocalRef(*mut JNIEnv, jobject);

impl Drop for ActivityLocalRef {
    fn drop(&mut self) {
        unsafe { ((**self.0).DeleteLocalRef.unwrap())(self.0, self.1) };
    }
}

fn call_activity(method_name: &CStr, request: &[u8], is_secret: bool) -> Result<Vec<u8>, JavaFailure> {
    if request.len() > jsize::MAX as usize {
        return Err(JavaFailure::TooLarge);
    }
    unsafe {
        let (environment, activity) = current_java_environment().ok_or(JavaFailure::Unavailable)?;
        let _activity_ref = ActivityLocalRef(environment, activity);
        let functions = &**environment;
        let class = (functions.GetObjectClass.unwrap())(environment, activity);
        if clear_if_exception(environment) || class.is_null() {
            if !class.is_null() {
                (functions.DeleteLocalRef.unwrap())(environment, class);
            }
            return Err(JavaFailure::Unavailable);
        }
        let method = (functions.GetMethodID.unwrap())(environment, class, method_name.as_ptr(), c"([B)[B".as_ptr());
        (functions.DeleteLocalRef.unwrap())(environment, class);
        if clear_if_exception(environment) || method.is_null() {
            return Err(JavaFailure::Unavailable);
        }
        let java_request = make_java_byte_array(environment, request)?;
        let arguments = [jvalue { l: java_request }];
        let answer = (functions.CallObjectMethodA.unwrap())(environment, activity, method, arguments.as_ptr());
        // A pending exception must be cleared before any other call, the wiping included.
        let threw = clear_if_exception(environment);
        if is_secret {
            zero_java_byte_array(environment, java_request as jbyteArray);
        }
        (functions.DeleteLocalRef.unwrap())(environment, java_request);
        if threw {
            if !answer.is_null() {
                (functions.DeleteLocalRef.unwrap())(environment, answer);
            }
            return Err(JavaFailure::Thrown);
        }
        if answer.is_null() {
            return Err(JavaFailure::Internal);
        }
        let bytes = read_java_byte_array(environment, answer as jbyteArray);
        if is_secret {
            zero_java_byte_array(environment, answer as jbyteArray);
        }
        (functions.DeleteLocalRef.unwrap())(environment, answer);
        bytes
    }
}

unsafe fn zero_java_byte_array(environment: *mut JNIEnv, array: jbyteArray) {
    let functions = &**environment;
    let length = (functions.GetArrayLength.unwrap())(environment, array);
    if clear_if_exception(environment) || length <= 0 {
        return;
    }
    let zeros = vec![0u8; length as usize];
    (functions.SetByteArrayRegion.unwrap())(environment, array, 0, length, zeros.as_ptr() as *const jbyte);
    clear_if_exception(environment);
}

unsafe fn read_java_byte_array(environment: *mut JNIEnv, array: jbyteArray) -> Result<Vec<u8>, JavaFailure> {
    let functions = &**environment;
    let length = (functions.GetArrayLength.unwrap())(environment, array);
    if clear_if_exception(environment) || length < 0 {
        return Err(JavaFailure::Internal);
    }
    let mut bytes = vec![0u8; length as usize];
    if length > 0 {
        (functions.GetByteArrayRegion.unwrap())(environment, array, 0, length, bytes.as_mut_ptr() as *mut jbyte);
        if clear_if_exception(environment) {
            return Err(JavaFailure::Internal);
        }
    }
    Ok(bytes)
}

unsafe fn clear_if_exception(environment: *mut JNIEnv) -> bool {
    let functions = &**environment;
    if (functions.ExceptionCheck.unwrap())(environment) != 0 {
        (functions.ExceptionClear.unwrap())(environment);
        true
    } else {
        false
    }
}

unsafe fn make_java_byte_array(environment: *mut JNIEnv, bytes: &[u8]) -> Result<jobject, JavaFailure> {
    let functions = &**environment;
    let array = (functions.NewByteArray.unwrap())(environment, bytes.len() as jsize);
    if clear_if_exception(environment) || array.is_null() {
        if !array.is_null() {
            (functions.DeleteLocalRef.unwrap())(environment, array as jobject);
        }
        return Err(JavaFailure::Internal);
    }
    if !bytes.is_empty() {
        (functions.SetByteArrayRegion.unwrap())(
            environment,
            array,
            0,
            bytes.len() as jsize,
            bytes.as_ptr() as *const jbyte,
        );
        if clear_if_exception(environment) {
            (functions.DeleteLocalRef.unwrap())(environment, array as jobject);
            return Err(JavaFailure::Internal);
        }
    }
    Ok(array as jobject)
}
