//! Unit tests for 2x texture pack upload matching and 16-bit in-place comparison.
//!
//! Included as `mod tests` by `texture_pack.rs`. Uses `super::*`.
//!
//! Main parts, in order: fake guest memory fixture (`Fake`), 16-bit conversion helper (`game_4444`),
//! and `Uploads::image`/`sub_image` decision tests.

use super::*;

fn call(width: i32, height: i32, format: u32, kind: u32, data: u32) -> Call {
    Call {
        width,
        height,
        format,
        kind,
        data,
        ..Call::default()
    }
}

/// Test memory: `bytes` from `at` on (zeros elsewhere), and every fingerprint is `print`.
#[derive(Clone, Copy)]
struct Fake<'a> {
    print: u64,
    at: u32,
    bytes: &'a [u8],
}

impl Memory for Fake<'_> {
    fn fingerprint(&self, _address: u32, _length: usize) -> u64 {
        self.print
    }

    fn read(&self, address: u32, length: usize) -> Vec<u8> {
        let start = (address as usize).wrapping_sub(self.at as usize);
        (0..length)
            .map(|i| self.bytes.get(start.wrapping_add(i)).copied().unwrap_or(0))
            .collect()
    }

    /// Memory outside `bytes` is unknown, so not zero.
    fn zero(&self, address: u32, length: usize) -> bool {
        let start = (address as usize).wrapping_sub(self.at as usize);
        self.bytes
            .get(start..start.wrapping_add(length))
            .is_some_and(|bytes| bytes.iter().all(|&byte| byte == 0))
    }
}

fn prints(print: u64) -> Fake<'static> {
    Fake {
        print,
        at: 0,
        bytes: &[],
    }
}

/// Simulates `Render::Convert32To16Bits` (RGBA4444 truncated, odd widths padded to 4 bytes).
fn game_4444(pixels: &[u8], width: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for row in pixels.chunks(width * 4) {
        for pixel in row.chunks_exact(4) {
            out.extend([pixel[2] & 0xF0 | pixel[3] >> 4, pixel[0] & 0xF0 | pixel[1] >> 4]);
        }
        if width % 2 == 1 {
            out.extend([0, 0]);
        }
    }
    out
}

#[test]
fn the_games_16_bit_conversion_of_odd_widths_is_the_picture() {
    let at = 0x6000;
    let loaded: Vec<u8> = (0..15 * 8 * 4).map(|i| (i * 13 % 256) as u8).collect();
    let upload = call(15, 8, GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4, at);
    let mut uploads = Uploads::default();
    uploads.add_pending(
        at,
        15,
        8,
        4,
        "anim.jpg",
        Fake {
            print: 7,
            at,
            bytes: &loaded,
        },
    );
    let converted = game_4444(&loaded, 15);
    let replaced = Image::Replace {
        path: "anim.jpg".into(),
        width: 15,
        height: 8,
        channels: 4,
    };
    assert_eq!(
        uploads.image(
            1,
            upload,
            4096,
            Fake {
                print: 8,
                at,
                bytes: &converted
            }
        ),
        replaced
    );
    let mut glowed = loaded.clone();
    for channel in &mut glowed[15 * 4 * 4..] {
        *channel = channel.saturating_add(96);
    }
    uploads.add_pending(
        at,
        15,
        8,
        4,
        "anim.jpg",
        Fake {
            print: 7,
            at,
            bytes: &loaded,
        },
    );
    let converted = game_4444(&glowed, 15);
    assert_eq!(
        uploads.image(
            1,
            upload,
            4096,
            Fake {
                print: 8,
                at,
                bytes: &converted
            }
        ),
        Image::AsAsked
    );
}

#[test]
fn zero_filled_textures_are_made_2x_like_empty_ones() {
    let blank = vec![0u8; 64 * 32 * 2];
    let atlas = call(64, 32, GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4, 0x8000);
    let mut uploads = Uploads::default();
    let made = uploads.image(
        1,
        atlas,
        4096,
        Fake {
            print: 7,
            at: 0x8000,
            bytes: &blank,
        },
    );
    assert_eq!(
        made,
        Image::Allocate {
            width: 128,
            height: 64,
            format: GL_RGBA
        }
    );
    uploads.add_pending(0x2_0000, 8, 4, 4, "decor.jpg", prints(7));
    let piece = Call {
        x: 16,
        y: 8,
        ..call(8, 4, GL_RGBA, GL_UNSIGNED_BYTE, 0x2_0000)
    };
    assert!(matches!(
        uploads.sub_image(1, piece, 32, prints(7)),
        SubImage::Rows {
            x: 32,
            y: 16,
            first_row: 0,
            rows: 8,
            ..
        }
    ));

    let mut drawn = blank.clone();
    drawn[100] = 1;
    assert_eq!(
        uploads.image(
            2,
            atlas,
            4096,
            Fake {
                print: 7,
                at: 0x8000,
                bytes: &drawn
            }
        ),
        Image::AsAsked
    );
    assert!(!uploads.doubled(2));
}

#[test]
fn sixteen_bit_uploads_are_the_picture_only_while_their_pixels_match() {
    let at = 0x5000;
    let loaded: Vec<u8> = (0..16 * 16 * 4).map(|i| (i * 7 % 256) as u8).collect();
    let to_4444 = |pixels: &[u8], round: bool| -> Vec<u8> {
        let four = |channel: u8| {
            if round {
                ((channel as u16 + 8) >> 4).min(15)
            } else {
                channel as u16 >> 4
            }
        };
        pixels
            .chunks_exact(4)
            .flat_map(|pixel| {
                (four(pixel[0]) << 12 | four(pixel[1]) << 8 | four(pixel[2]) << 4 | four(pixel[3])).to_le_bytes()
            })
            .collect()
    };
    let upload = call(16, 16, GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4, at);
    let replaced = Image::Replace {
        path: "c.png".into(),
        width: 16,
        height: 16,
        channels: 4,
    };
    let mut uploads = Uploads::default();
    for round in [false, true] {
        uploads.add_pending(
            at,
            16,
            16,
            4,
            "c.png",
            Fake {
                print: 7,
                at,
                bytes: &loaded,
            },
        );
        let converted = to_4444(&loaded, round);
        assert_eq!(
            uploads.image(
                1,
                upload,
                4096,
                Fake {
                    print: 8,
                    at,
                    bytes: &converted
                }
            ),
            replaced,
            "rounded: {round}"
        );
    }
    let mut glowed = loaded.clone();
    for channel in &mut glowed[..16 * 4 * 4] {
        *channel = channel.saturating_add(96);
    }
    uploads.add_pending(
        at,
        16,
        16,
        4,
        "c.png",
        Fake {
            print: 7,
            at,
            bytes: &loaded,
        },
    );
    let converted = to_4444(&glowed, false);
    assert_eq!(
        uploads.image(
            1,
            upload,
            4096,
            Fake {
                print: 8,
                at,
                bytes: &converted
            }
        ),
        Image::AsAsked
    );

    let rgb: Vec<u8> = (0..8 * 8 * 3).map(|i| (i * 11 % 256) as u8).collect();
    let to_565 = |pixels: &[u8]| -> Vec<u8> {
        pixels
            .chunks_exact(3)
            .flat_map(|pixel| {
                ((pixel[0] as u16 >> 3) << 11 | (pixel[1] as u16 >> 2) << 5 | pixel[2] as u16 >> 3).to_le_bytes()
            })
            .collect()
    };
    let upload = call(8, 8, GL_RGB, GL_UNSIGNED_SHORT_5_6_5, at);
    uploads.add_pending(
        at,
        8,
        8,
        3,
        "d.png",
        Fake {
            print: 7,
            at,
            bytes: &rgb,
        },
    );
    let converted = to_565(&rgb);
    assert!(matches!(
        uploads.image(
            2,
            upload,
            4096,
            Fake {
                print: 8,
                at,
                bytes: &converted
            }
        ),
        Image::Replace { .. }
    ));
    let mut glowed = rgb.clone();
    for channel in &mut glowed[..8 * 3 * 2] {
        *channel = channel.saturating_add(96);
    }
    uploads.add_pending(
        at,
        8,
        8,
        3,
        "d.png",
        Fake {
            print: 7,
            at,
            bytes: &rgb,
        },
    );
    let converted = to_565(&glowed);
    assert_eq!(
        uploads.image(
            2,
            upload,
            4096,
            Fake {
                print: 8,
                at,
                bytes: &converted
            }
        ),
        Image::AsAsked
    );
}

#[test]
fn uploads_of_loaded_pictures_are_replaced_and_their_textures_doubled() {
    let same = prints(7);
    let changed = prints(8);
    let mut uploads = Uploads::default();
    uploads.add_pending(0x1000, 64, 32, 4, "a.png", same);
    assert_eq!(
        uploads.image(1, call(64, 32, GL_RGBA, GL_UNSIGNED_BYTE, 0x2000), 4096, same),
        Image::AsAsked
    );
    assert_eq!(
        uploads.image(1, call(64, 16, GL_RGBA, GL_UNSIGNED_BYTE, 0x1000), 4096, same),
        Image::AsAsked
    );
    assert_eq!(
        uploads.image(1, call(64, 32, GL_RGB, GL_UNSIGNED_BYTE, 0x1000), 4096, same),
        Image::AsAsked
    );
    assert!(!uploads.doubled(1));
    let replaced = Image::Replace {
        path: "a.png".into(),
        width: 64,
        height: 32,
        channels: 4,
    };
    assert_eq!(
        uploads.image(1, call(64, 32, GL_RGBA, GL_UNSIGNED_BYTE, 0x1000), 4096, same),
        replaced
    );
    assert!(uploads.doubled(1));
    assert_eq!(
        uploads.image(2, call(64, 32, GL_RGBA, GL_UNSIGNED_BYTE, 0x1000), 4096, same),
        Image::AsAsked
    );

    uploads.add_pending(0x1000, 64, 32, 4, "a.png", same);
    assert_eq!(
        uploads.image(2, call(64, 32, GL_RGBA, GL_UNSIGNED_BYTE, 0x1000), 4096, changed),
        Image::AsAsked
    );
    uploads.add_pending(0x1000, 64, 32, 4, "a.png", same);
    assert_eq!(
        uploads.image(
            2,
            call(64, 32, GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4, 0x1000),
            4096,
            changed
        ),
        replaced
    );
    uploads.add_pending(0x1000, 64, 32, 4, "a.png", same);
    assert_eq!(
        uploads.image(3, call(64, 32, GL_RGBA, GL_UNSIGNED_BYTE, 0x1000), 100, same),
        Image::AsAsked
    );

    let empty = uploads.image(4, call(2048, 1024, GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4, 0), 4096, same);
    assert_eq!(
        empty,
        Image::Allocate {
            width: 4096,
            height: 2048,
            format: GL_RGBA
        }
    );
    assert!(uploads.doubled(4));
    assert_eq!(
        uploads.image(4, call(4096, 1024, GL_RGBA, GL_UNSIGNED_BYTE, 0), 4096, same),
        Image::AsAsked
    );
    assert!(!uploads.doubled(4), "redone at 1x");
    assert_eq!(
        uploads.image(5, call(16, 16, 0x1902, 0x1405, 0), 4096, same),
        Image::AsAsked,
        "depth stays 1x"
    );
    uploads.forget(1);
    assert!(!uploads.doubled(1));

    for i in 0..MAX_PENDING as u32 + 1 {
        uploads.add_pending(0x10_0000 + i * 0x1000, 8, 8, 3, "b.png", same);
    }
    assert_eq!(
        uploads.image(6, call(8, 8, GL_RGB, GL_UNSIGNED_BYTE, 0x10_0000), 4096, same),
        Image::AsAsked
    );
    assert!(matches!(
        uploads.image(6, call(8, 8, GL_RGB, GL_UNSIGNED_BYTE, 0x10_1000), 4096, same),
        Image::Replace { .. }
    ));
}

#[test]
fn pieces_of_loaded_picture_get_matching_2x_rows() {
    let same = prints(7);
    let mut uploads = Uploads::default();
    assert!(matches!(
        uploads.image(1, call(2048, 1500, GL_RGBA, GL_UNSIGNED_BYTE, 0), 4096, same),
        Image::Allocate { .. }
    ));
    uploads.add_pending(0x10_0000, 1024, 3000, 4, "tall.png", same);
    let stride = 1024 * 4;
    let first = Call {
        x: 0,
        y: 0,
        ..call(1024, 1500, GL_RGBA, GL_UNSIGNED_BYTE, 0x10_0000)
    };
    assert_eq!(
        uploads.sub_image(1, first, stride, same),
        SubImage::Rows {
            path: "tall.png".into(),
            width: 1024,
            channels: 4,
            first_row: 0,
            rows: 3000,
            x: 0,
            y: 0,
            last: false,
        }
    );
    let second = Call {
        x: 1024,
        y: 0,
        ..call(1024, 1500, GL_RGBA, GL_UNSIGNED_BYTE, 0x10_0000 + 1500 * stride)
    };
    assert_eq!(
        uploads.sub_image(1, second, stride, same),
        SubImage::Rows {
            path: "tall.png".into(),
            width: 1024,
            channels: 4,
            first_row: 3000,
            rows: 3000,
            x: 2048,
            y: 0,
            last: true,
        }
    );
    assert_eq!(
        uploads.sub_image(1, first, stride, same),
        SubImage::Upscale { x: 0, y: 0 }
    );

    uploads.add_pending(0x20_0000, 30, 10, 3, "icon.png", same);
    let rgb_stride = row_stride(30, 3, 4);
    assert_eq!(rgb_stride, 92);
    let middle = Call {
        x: 100,
        y: 40,
        ..call(30, 4, GL_RGB, GL_UNSIGNED_BYTE, 0x20_0000 + 3 * rgb_stride)
    };
    assert_eq!(
        uploads.sub_image(1, middle, rgb_stride, same),
        SubImage::Rows {
            path: "icon.png".into(),
            width: 30,
            channels: 3,
            first_row: 6,
            rows: 8,
            x: 200,
            y: 80,
            last: false,
        }
    );
    let off_row = Call {
        x: 5,
        y: 6,
        ..call(30, 4, GL_RGB, GL_UNSIGNED_BYTE, 0x20_0000 + 3 * rgb_stride + 3)
    };
    assert_eq!(
        uploads.sub_image(1, off_row, rgb_stride, same),
        SubImage::Upscale { x: 10, y: 12 }
    );
    let past = call(30, 8, GL_RGB, GL_UNSIGNED_BYTE, 0x20_0000 + 3 * rgb_stride);
    assert_eq!(
        uploads.sub_image(1, past, rgb_stride, same),
        SubImage::Upscale { x: 0, y: 0 }
    );
    uploads.add_pending(0x30_0000, 8, 8, 4, "glow.png", same);
    let glow = call(8, 8, GL_RGBA, GL_UNSIGNED_BYTE, 0x30_0000);
    assert_eq!(
        uploads.sub_image(1, glow, 32, prints(9)),
        SubImage::Upscale { x: 0, y: 0 }
    );

    uploads.add_pending(0x40_0000, 8, 8, 4, "small.png", same);
    assert_eq!(
        uploads.sub_image(9, call(8, 8, GL_RGBA, GL_UNSIGNED_BYTE, 0x40_0000), 32, same),
        SubImage::AsAsked
    );
}
