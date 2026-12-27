//! The guest forms of `vImage_Buffer` and `vImage_CGImageFormat`, turned into the 64-bit ones.
//!
//! Used by `super::buffer_bridges` and `super::converter_bridges`. Uses `super::call` and the object
//! bridge of `super::super`.
//!
//! Main parts, in order: `HostBuffer` and its guest writing, then `HostFormat` and `Format`.

use arm32_bridge::engine::runtime::mem;

use super::super::{object_to_guest, object_to_host};
use super::call::{buffer_words, real_words};

/// The 64-bit `vImage_Buffer`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct HostBuffer {
    pub(super) data: u64,
    pub(super) height: u64,
    pub(super) width: u64,
    pub(super) row_bytes: u64,
}

impl HostBuffer {
    /// The guest buffer at `address`; all zeros for null.
    pub(super) fn read(address: u32) -> HostBuffer {
        if address == 0 {
            return HostBuffer::default();
        }
        let [data, height, width, row_bytes] = buffer_words(address);
        HostBuffer {
            data,
            height,
            width,
            row_bytes,
        }
    }

    /// Writes the sizes and the guest address of the pixels to the guest buffer at `address`.
    pub(super) fn write(&self, address: u32, data: u32) {
        let words = [data, self.height as u32, self.width as u32, self.row_bytes as u32];
        for (index, word) in words.into_iter().enumerate() {
            mem().write_u32(address + index as u32 * 4, word);
        }
    }
}

/// The 64-bit `vImage_CGImageFormat`.
#[repr(C)]
pub(super) struct HostFormat {
    pub(super) bits_per_component: u32,
    pub(super) bits_per_pixel: u32,
    color_space: usize,
    bitmap_info: u32,
    version: u32,
    decode: *const f64,
    rendering_intent: i32,
}

/// The bytes of the guest format: seven words.
const GUEST_DECODE: u32 = 20;
/// The most color components a format has, alpha included.
const MOST_COMPONENTS: u32 = 5;

/// A guest image format copied for one call, with the decode ramp it points at.
pub(super) struct Format {
    pub(super) host: HostFormat,
    _decode: Vec<f64>,
}

impl Format {
    /// The guest format at `address`, or none for null.
    pub(super) fn read(address: u32) -> Option<Format> {
        if address == 0 {
            return None;
        }
        let word = |index: u32| mem().read_u32(address + index * 4);
        let (bits_per_component, bits_per_pixel) = (word(0), word(1));
        let ramp = mem().read_u32(address + GUEST_DECODE);
        // A ramp has a low and a high value for each component.
        let components = bits_per_pixel
            .checked_div(bits_per_component)
            .map_or(0, |count| count.min(MOST_COMPONENTS));
        let decode: Vec<f64> = if ramp == 0 {
            Vec::new()
        } else {
            (0..components * 2)
                .map(|index| f64::from(f32::from_bits(mem().read_u32(ramp + index * 4))))
                .collect()
        };
        let host = HostFormat {
            bits_per_component,
            bits_per_pixel,
            color_space: object_to_host(word(2)),
            bitmap_info: word(3),
            version: word(4),
            decode: if decode.is_empty() {
                std::ptr::null()
            } else {
                decode.as_ptr()
            },
            rendering_intent: word(6) as i32,
        };
        Some(Format { host, _decode: decode })
    }

    /// The address to hand to the 64-bit side; null without a format.
    pub(super) fn address(format: &mut Option<Format>) -> u64 {
        format.as_mut().map_or(0, |format| &raw mut format.host as u64)
    }

    /// Puts back what a call filled into a format the game left blank.
    pub(super) fn write_back(&self, address: u32) {
        let words = [
            self.host.bits_per_component,
            self.host.bits_per_pixel,
            object_to_guest(self.host.color_space),
            self.host.bitmap_info,
            self.host.version,
        ];
        for (index, word) in words.into_iter().enumerate() {
            mem().write_u32(address + index as u32 * 4, word);
        }
        mem().write_u32(address + GUEST_DECODE + 4, self.host.rendering_intent as u32);
    }
}

/// The host address of a guest `CGFloat` color, copied into `keep`; null stays null.
pub(super) fn color(address: u32, keep: &mut Vec<u64>) -> u64 {
    if address == 0 {
        return 0;
    }
    *keep = real_words(address, MOST_COMPONENTS - 1);
    keep.as_ptr() as u64
}
