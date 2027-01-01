//! A thread's own value that still answers while the thread ends.
//!
//! Used for the per-thread lists that game code reaches from a thread's end: pthread key destructors (see
//! `super::storage_table`) and C++ thread-locals. Uses `libc` keys.
//!
//! An iPhone keeps everything working there. Rust's own `thread_local!` values may be gone by then, and
//! asking for one stops the program. A `Lasting` is a pthread key instead: its value is made on first use,
//! let go by the key's destructor, and made again if something still asks after that.
//!
//! Main parts, in order: `Lasting` and letting a value go.

use std::marker::PhantomData;
use std::sync::OnceLock;

/// One value for each thread, for a `static`, that code at a thread's end can still use.
///
/// `thread_local!` stays right for a value with nothing to let go of, such as a `Cell` of a number.
pub struct Lasting<T> {
    key: OnceLock<libc::pthread_key_t>,
    value: PhantomData<fn() -> T>,
}

impl<T: Default> Default for Lasting<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Default> Lasting<T> {
    pub const fn new() -> Self {
        Lasting {
            key: OnceLock::new(),
            value: PhantomData,
        }
    }

    /// Works on the calling thread's value, made if it has none.
    pub fn with<R>(&'static self, work: impl FnOnce(&T) -> R) -> R {
        let key = *self.key.get_or_init(|| {
            let mut key = 0;
            let result = unsafe { libc::pthread_key_create(&mut key, Some(let_go::<T>)) };
            assert!(result == 0, "no key for a thread's own value");
            key
        });
        let mut value = unsafe { libc::pthread_getspecific(key) }.cast::<T>();
        if value.is_null() {
            value = Box::into_raw(Box::<T>::default());
            let result = unsafe { libc::pthread_setspecific(key, value.cast()) };
            assert!(result == 0, "no room for a thread's own value");
        }
        // Only this thread has the pointer, and only its end lets the value go.
        work(unsafe { &*value })
    }
}

/// The system empties the thread's slot before this, so what asks from here on gets a new value.
unsafe extern "C" fn let_go<T>(value: *mut libc::c_void) {
    drop(Box::from_raw(value.cast::<T>()));
}
