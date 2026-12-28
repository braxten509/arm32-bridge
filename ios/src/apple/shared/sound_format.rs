//! How sound in memory or a file is laid out, as Core Audio and Core Media describe it.
//!
//! Used by `apple::audio`, Core Media's formats and sample buffers. Uses nothing else.
//!
//! Main parts, in order: `Asbd` and `four_cc`.

/// `AudioStreamBasicDescription`, matching iOS's 40-byte C layout.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Asbd {
    pub rate: f64,
    pub format: u32,
    pub flags: u32,
    pub bytes_per_packet: u32,
    pub frames_per_packet: u32,
    pub bytes_per_frame: u32,
    pub channels: u32,
    pub bits: u32,
    pub reserved: u32,
}

impl Asbd {
    pub unsafe fn read(pointer: *const u8) -> Asbd {
        (pointer as *const Asbd).read_unaligned()
    }
}

/// Formats a big-endian four-character Apple code as printable ASCII (or `?` for non-graphic bytes).
pub fn four_cc(value: u32) -> String {
    value
        .to_be_bytes()
        .iter()
        .map(|&byte| if byte.is_ascii_graphic() { byte as char } else { '?' })
        .collect()
}
