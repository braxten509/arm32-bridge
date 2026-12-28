//! Unit tests for `CMTime` arithmetic/rounding, planar `CVPixelBuffer` layout, and BGRA swizzling.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Uses `super::{pixel_buffer, texture_cache, time}`
//! to exercise CoreMedia time operations, planar headers, texture deletion filtering, and pixel
//! packing round-trips.
//!
//! Main parts, in order: `CMTime` comparison/arithmetic/rounding test and pixel-buffer/BGRA test.

use super::pixel_buffer::{bytes_per_row, layout, PixelBuffer, FORMAT_BGRA, FORMAT_YUV420_VIDEO_RANGE};
use super::texture_cache::{packed_pixels, store_pixels, take_owned, BGRA};
use super::time::{
    combine, compare_times, time_convert_scale, time_from_seconds, CmTime, TIME_INDEFINITE, TIME_NEGATIVE_INFINITY,
    TIME_POSITIVE_INFINITY, TIME_ROUNDED, TIME_VALID,
};

#[own_test]
fn times_compare_and_round_like_ios() {
    let half = CmTime::new(1, 2);
    let thirds = CmTime::new(2, 3);
    assert_eq!(compare_times(&half, &thirds), -1);
    assert_eq!(
        compare_times(&CmTime::new(300, 600), &half),
        0,
        "same time, other timescale"
    );
    let infinite = CmTime {
        flags: TIME_VALID | TIME_POSITIVE_INFINITY,
        ..CmTime::INVALID
    };
    let indefinite = CmTime {
        flags: TIME_VALID | TIME_INDEFINITE,
        ..CmTime::INVALID
    };
    let minus = CmTime {
        flags: TIME_VALID | TIME_NEGATIVE_INFINITY,
        ..CmTime::INVALID
    };
    assert_eq!(compare_times(&indefinite, &infinite), -1);
    assert_eq!(compare_times(&CmTime::INVALID, &infinite), 1, "invalid is the largest");
    assert_eq!(compare_times(&minus, &CmTime::new(i64::MIN, 1)), -1);
    assert_eq!(
        compare_times(&CmTime { epoch: 1, ..half }, &CmTime::new(5, 1)),
        1,
        "a later epoch is later"
    );

    let exact_time = time_from_seconds(1.5, 600);
    assert_eq!(
        (exact_time.value, exact_time.timescale, exact_time.flags),
        (900, 600, TIME_VALID)
    );
    let rounded_time = time_from_seconds(0.1234, 600);
    assert_eq!(
        (rounded_time.value, rounded_time.flags & TIME_ROUNDED),
        (74, TIME_ROUNDED),
        "74.04 rounds to 74"
    );
    assert_eq!(time_from_seconds(f64::NAN, 600).flags & TIME_VALID, 0);
    let big = time_from_seconds(1e17, 1_000_000_000);
    assert!(
        big.timescale < 1_000_000_000 && (big.seconds() - 1e17).abs() < 1e3,
        "{big:?}"
    );
    let sum = combine(&half, &thirds, false);
    assert_eq!(
        (sum.value, sum.timescale, sum.flags),
        (7, 6, TIME_VALID),
        "1/2 + 2/3 = 7/6 exactly"
    );
    let difference = combine(&half, &thirds, true);
    assert_eq!((difference.value, difference.timescale), (-1, 6));
    // Past timescale 1 a time is infinite; sums too big halve, then overflow to infinity.
    assert_eq!(time_from_seconds(-1e30, 600), CmTime::NEGATIVE_INFINITY);
    let huge = CmTime::new(i64::MAX, 2);
    let doubled = combine(&huge, &huge, false);
    assert_eq!(
        (doubled.value, doubled.timescale, doubled.flags),
        (i64::MAX, 1, TIME_VALID),
        "{doubled:?}"
    );
    assert_eq!(
        combine(&CmTime::new(i64::MAX, 1), &CmTime::new(1, 1), false),
        CmTime::POSITIVE_INFINITY
    );
    // Epochs: a duration (epoch 0) moves a time within its epoch; two times of one epoch
    // differ by a duration; different epochs don't mix.
    let later = combine(&CmTime { epoch: 3, ..half }, &half, false);
    assert_eq!((later.value, later.timescale, later.epoch), (2, 2, 3), "{later:?}");
    assert_eq!(
        combine(&CmTime { epoch: 3, ..thirds }, &CmTime { epoch: 3, ..half }, true).epoch,
        0
    );
    assert_eq!(
        combine(&CmTime { epoch: 1, ..half }, &CmTime { epoch: 2, ..half }, false),
        CmTime::INVALID
    );
    // Infinities win over indefinite; opposite infinities and timescale 0 are invalid.
    assert_eq!(combine(&infinite, &infinite, true), CmTime::INVALID);
    assert_eq!(combine(&indefinite, &infinite, false), CmTime::POSITIVE_INFINITY);
    assert_eq!(combine(&indefinite, &half, false), CmTime::INDEFINITE);
    // The exact sum is rounded once (not each side on its own).
    let fine = combine(&half, &CmTime::new(1, 1_073_741_825), false);
    assert_eq!((fine.value, fine.timescale), (1_073_741_825, i32::MAX), "{fine:?}");
    // Seconds that fit in 64 bits stay finite.
    assert_eq!(time_from_seconds(9.21e18, 1).value, 9_210_000_000_000_000_000);
    let broken = CmTime {
        value: 5,
        timescale: 0,
        flags: TIME_VALID,
        epoch: 0,
    };
    assert_eq!(combine(&broken, &half, false), CmTime::INVALID);
    assert_eq!(time_convert_scale(broken, 600, 0), CmTime::INVALID);
    // CMTimeConvertScale rounds by the method asked for and says so.
    let sample_time = CmTime::new(-5, 4); // -1.25 s
                                          // Apple's kCMTimeRoundingMethod numbers: 1 half away from zero, 2 toward zero,
                                          // 3 away from zero, 4 QuickTime, 5 toward +inf, 6 toward -inf.
    let converted = |method| time_convert_scale(sample_time, 2, method).value;
    assert_eq!(
        (converted(1), converted(2), converted(3), converted(5), converted(6)),
        (-3, -2, -3, -2, -3)
    );
    assert_eq!(time_convert_scale(sample_time, 2, 5).flags, TIME_VALID | TIME_ROUNDED);
    assert_eq!(
        time_convert_scale(sample_time, 8, 1),
        CmTime::new(-10, 8),
        "exact: not rounded"
    );
    // QuickTime: toward zero to a coarser timescale (negative never becomes 0, at least -1),
    // away from zero to a finer one.
    assert_eq!(converted(4), -2);
    assert_eq!(time_convert_scale(CmTime::new(-1, 4), 2, 4).value, -1);
    assert_eq!(time_convert_scale(CmTime::new(1, 4), 2, 4).value, 0);
    assert_eq!(time_convert_scale(CmTime::new(1, 3), 4, 4).value, 2);
}

#[own_test]
fn pixel_planes_and_bgra_round_trip() {
    let planes = layout(FORMAT_YUV420_VIDEO_RANGE, 33, 17).unwrap();
    assert_eq!(planes[0].stride, 64);
    assert_eq!(
        (planes[1].width, planes[1].height, planes[1].offset),
        (17, 9, 64 + 64 * 17)
    );
    assert_eq!(planes[1].stride, 64);
    // A planar buffer's base address holds CVPlanarPixelBufferInfo_YCbCrBiPlanar.
    let planar = PixelBuffer::new(FORMAT_YUV420_VIDEO_RANGE, 33, 17).unwrap();
    let header: Vec<u32> = planar.bytes()[..16]
        .chunks_exact(4)
        .map(|chunk| u32::from_be_bytes(chunk.try_into().unwrap()))
        .collect();
    assert_eq!(header, [64, 64, 64 + 64 * 17, 64]);
    // Its bytes per row times the height covers every plane.
    let end = planar.planes[1].offset + planar.planes[1].stride * planar.planes[1].height;
    assert!(bytes_per_row(&planar) * 17 >= end && bytes_per_row(&planar) * 16 < end);
    // Texture names are deleted only in the context they were made in.
    let mut waiting = vec![(1, 0xA), (2, 0xB), (3, 0xA)];
    assert!(take_owned(&mut waiting, 0).is_empty(), "no context: nothing deleted");
    assert_eq!(take_owned(&mut waiting, 0xA), [1, 3]);
    assert_eq!(waiting, [(2, 0xB)]);
    let mut buffer = PixelBuffer::new(FORMAT_BGRA, 3, 2).unwrap();
    let plane = buffer.planes[0];
    assert_eq!(plane.stride, 64);
    for (i, byte) in buffer.bytes_mut().iter_mut().enumerate() {
        *byte = i as u8;
    }
    let rgba = packed_pixels(buffer.bytes(), &plane, 3, 2, BGRA);
    assert_eq!(&rgba[..4], &[2, 1, 0, 3]);
    assert_eq!(&rgba[12..16], &[66, 65, 64, 67], "second row starts at the stride");
    let mut back = vec![0u8; buffer.bytes().len()];
    store_pixels(&rgba, &plane, 3, 2, BGRA, &mut back);
    assert_eq!(&back[..12], &buffer.bytes()[..12]);
    assert_eq!(&back[64..76], &buffer.bytes()[64..76]);
}
