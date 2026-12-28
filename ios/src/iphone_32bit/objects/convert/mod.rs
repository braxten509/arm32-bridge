//! Converting message arguments and results between armv7 guest code and the 64-bit host.
//!
//! Used by `objects::{bridge, classes, forward, functions, mirror, wire}` to marshal Objective-C
//! messages, C functions, and blocks across the 32-bit/64-bit ABI boundary. Uses
//! `objects::{encoding, selectors}` and operates purely through [`Boundary`] so tests run
//! without the translator.
//!
//! Values travel as bytes in each side's layout (armv7 4-byte pointers and `float` `CGFloat`
//! versus AAPCS64 8-byte pointers, `double` `CGFloat`, and separate integer/float register
//! files) and convert back on return.
//!
//! Main parts, in order: job submodules (`values`, `registers`, `format`, `host_call`,
//! `guest_call`), public and sibling re-exports, and the [`Boundary`] trait.

mod format;
mod guest_call;
mod host_call;
mod registers;
mod values;

#[cfg(feature = "own_tests")]
mod guest_call_tests;
#[cfg(feature = "own_tests")]
mod host_call_tests;
#[cfg(feature = "own_tests")]
mod test_boundary;

pub use guest_call::{finish_guest_call, prepare_guest_call, prepare_guest_call_typed, PreparedGuestCall};
pub use host_call::{
    finish_host_call, prepare_host_call, prepare_planned, CallPlan, HostCallOptions, PreparedHostCall, COUNTED_OUT_MOST,
};
pub use registers::{GuestRet, HostArgs, HostFrame, HostRet};
pub use values::{host_ty, HostTy};

pub(super) use registers::{guest_bytes, guest_ret_from_bytes};

/// Guest memory, object identity, and selector operations needed by boundary conversion.
pub trait Boundary {
    fn read(&self, address: u32, length: u32) -> Vec<u8>;
    fn write(&mut self, address: u32, data: &[u8]);
    /// Allocates guest memory valid until [`Boundary::free`] (or until copied C strings expire).
    fn alloc(&mut self, size: u32) -> u32;
    fn free(&mut self, address: u32);
    /// Returns the host pointer corresponding to guest `address`.
    fn host_address(&self, address: u32) -> usize;
    /// Returns the guest address for a host pointer that lies inside guest memory.
    fn guest_address(&self, host: usize) -> Option<u32>;
    fn id_to_host(&mut self, guest: u32) -> Result<usize, String>;
    fn id_to_guest(&mut self, host: usize) -> Result<u32, String>;
    fn sel_to_host(&mut self, guest: u32) -> Result<usize, String>;
    fn sel_to_guest(&mut self, host: usize) -> Result<u32, String>;
    /// Returns the UTF-8 text of a guest string object (used for format arguments).
    fn object_text(&mut self, guest: u32) -> Option<String>;
    /// Returns the guest handle word representing an opaque host pointer outside guest memory.
    fn opaque_to_guest(&mut self, host: usize) -> Result<u32, String>;
    /// Resolves an opaque guest pointer word back to its host pointer, if registered as opaque.
    fn opaque_to_host(&mut self, guest: u32) -> Option<usize>;
}
