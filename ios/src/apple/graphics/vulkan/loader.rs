//! Loads the system's Vulkan library while running.
//!
//! Used by `super::device`. Uses `libc` to open the library and `ash` for the functions in it, so
//! the program links against no Vulkan and starts on systems without one.
//!
//! Main parts, in order: the library's names and `entry`.

use std::ffi::CStr;

use ash::vk;

const LIBRARY_NAMES: [&CStr; 2] = [c"libvulkan.so.1", c"libvulkan.so"];
const LOOKUP_NAME: &CStr = c"vkGetInstanceProcAddr";

/// The library's first functions, or why there are none. The library stays loaded for good.
pub(super) fn entry() -> Result<ash::Entry, String> {
    let library = LIBRARY_NAMES
        .iter()
        .map(|name| unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) })
        .find(|handle| !handle.is_null())
        .ok_or("the system has no Vulkan library")?;
    let found = unsafe { libc::dlsym(library, LOOKUP_NAME.as_ptr()) };
    if found.is_null() {
        return Err("the Vulkan library lacks vkGetInstanceProcAddr".to_string());
    }
    // SAFETY: the symbol of that name has this signature in every Vulkan library.
    let get_instance_proc_addr: vk::PFN_vkGetInstanceProcAddr = unsafe { std::mem::transmute(found) };
    Ok(unsafe { ash::Entry::from_static_fn(ash::StaticFn { get_instance_proc_addr }) })
}
