//! Filtering of unbridged EGL extension names from `eglQueryString(EGL_EXTENSIONS)`.
//!
//! Used by `super::host` (`eglQueryString`) on Android builds and verified directly in host unit
//! tests. Contains only the static EGL extension denylist derived from the NDK `EGL/eglext.h`
//! entry points that are not bridged or declined for 32-bit safety.
//!
//! Main parts, in order: `UNSUPPORTED_EGL_EXTENSIONS` table and `filter_egl_extensions`.

/// EGL extensions whose entry points are unbridged or declined for 32-bit pointer safety.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
const UNSUPPORTED_EGL_EXTENSIONS: &[&str] = &[
    "EGL_ANDROID_blob_cache",
    "EGL_ANDROID_native_fence_sync",
    "EGL_ANGLE_query_surface_pointer",
    "EGL_ANGLE_sync_control_rate",
    "EGL_EXT_client_sync",
    "EGL_EXT_compositor",
    "EGL_EXT_device_base",
    "EGL_EXT_device_enumeration",
    "EGL_EXT_device_persistent_id",
    "EGL_EXT_device_query",
    "EGL_EXT_image_dma_buf_import_modifiers",
    "EGL_EXT_output_base",
    "EGL_EXT_platform_base",
    "EGL_EXT_stream_consumer_egloutput",
    "EGL_EXT_surface_compression",
    "EGL_EXT_sync_reuse",
    "EGL_HI_clientpixmap",
    "EGL_KHR_cl_event2",
    "EGL_KHR_debug",
    "EGL_KHR_display_reference",
    "EGL_KHR_lock_surface",
    "EGL_KHR_lock_surface2",
    "EGL_KHR_lock_surface3",
    "EGL_KHR_stream_attrib",
    "EGL_MESA_drm_image",
    "EGL_MESA_image_dma_buf_export",
    "EGL_MESA_query_driver",
    "EGL_NOK_swap_region",
    "EGL_NOK_swap_region2",
    "EGL_NV_native_query",
    "EGL_NV_post_sub_buffer",
    "EGL_NV_stream_consumer_eglimage",
    "EGL_NV_stream_consumer_gltexture_yuv",
    "EGL_NV_stream_flush",
    "EGL_NV_stream_metadata",
    "EGL_NV_stream_reset",
    "EGL_NV_stream_sync",
    "EGL_NV_sync",
    "EGL_WL_bind_wayland_display",
    "EGL_WL_create_wayland_buffer_from_image",
];

/// Drops unbridged EGL extensions from a space-separated `eglQueryString(EGL_EXTENSIONS)` list.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub(super) fn filter_egl_extensions(text: &str) -> String {
    text.split_ascii_whitespace()
        .filter(|name| !UNSUPPORTED_EGL_EXTENSIONS.contains(name))
        .collect::<Vec<_>>()
        .join(" ")
}
