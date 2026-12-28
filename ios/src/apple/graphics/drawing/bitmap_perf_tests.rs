//! Multi-core correctness, pixel-read optimization, edge-step, and timing tests for `Canvas`.
//!
//! Used by `cargo test` inside `super` (`apple::graphics::drawing`). Verifies multi-threaded
//! row-band consistency, single-tap pixel reads on 1:1 draws, interior run splitting on solid
//! fills, and optional ignored micro-benchmarks for SpellCraft card snapshots.
//!
//! Uses `super::bitmap_fast_tests::speckle`, `super::canvas_bitmap::{FOUR_TAPS, PICTURE_READS}`,
//! `super::canvas_paint::FILL_PIXEL_STEPS`, `super::drawing_tests::test_canvas`, `super::shapes`,
//! and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: card-picture test builder, multi-core/read-count/edge-step tests,
//! and ignored timing benchmarks.

use std::time::{Duration, Instant};

use super::bitmap_fast_tests::speckle;
use super::canvas_bitmap::{FOUR_TAPS, PICTURE_READS};
use super::canvas_paint::FILL_PIXEL_STEPS;
use super::drawing_tests::test_canvas;
use super::*;
use crate::apple::graphics::geometry::{Rect, Transform};

/// Synthesizes a test bitmap in `info` layout whose alpha comes from `edge(x, y)`.
fn card_picture(width: usize, height: usize, info: u32, edge: &dyn Fn(usize, usize) -> u8) -> Bitmap {
    let mut data = vec![0u8; width * height * 4];
    let layout = layout(Space::Rgb, 8, 32, info).unwrap();
    for y in 0..height {
        for x in 0..width {
            let alpha = edge(x, y) as f32 / 255.0;
            let color = [
                (x % 251) as f32 / 255.0 * alpha,
                (y % 241) as f32 / 255.0 * alpha,
                ((x ^ y) % 256) as f32 / 255.0 * alpha,
                alpha,
            ];
            layout.write(&mut data[(y * width + x) * 4..(y * width + x) * 4 + 4], color);
        }
    }
    Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info,
        space: Space::Rgb,
        data,
    }
}

/// Multi-core row-band rendering produces byte-identical pixels to single-core rendering.
#[own_test]
fn pictures_drawn_on_several_cores_match_one_core() {
    let mut data = vec![0u8; 37 * 23 * 4];
    let mut state = 3u32;
    for pixel in data.chunks_mut(4) {
        state = state.wrapping_mul(1103515245).wrapping_add(12345);
        let alpha = (state >> 24) as u8 | 0x0f;
        pixel.copy_from_slice(&[
            ((state >> 8) as u8).min(alpha),
            ((state >> 16) as u8).min(alpha),
            (state as u8).min(alpha),
            alpha,
        ]);
    }
    let picture = Bitmap {
        width: 37,
        height: 23,
        bits_per_pixel: 32,
        bytes_per_row: 37 * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    };
    let source = picture.layout().unwrap();
    let draw = |cores: usize| {
        let mut canvas_mut = test_canvas(301, 203, PREMULTIPLIED_FIRST | ORDER_32_LITTLE);
        speckle(&mut canvas_mut, 11);
        canvas_mut.state.ctm = Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: -2.0,
            tx: 3.5,
            ty: 200.25,
        };
        canvas_mut.state.alpha = 0.8;
        let mut outline = shapes::Outline::default();
        outline.rect(Rect::new(4.0, 3.0, 120.0, 80.0), &canvas_mut.to_device());
        canvas_mut.clip_to(&outline, false);
        assert!(canvas_mut.draw_bitmap_fast_on(
            Rect::new(1.0, 2.0, 140.0, 90.5),
            &picture,
            &source,
            &|across, down| (across, 1.0 - down),
            cores
        ));
        canvas_mut.memory().to_vec()
    };
    let one = draw(1);
    for cores in [2, 3, 8] {
        assert!(draw(cores) == one, "{cores} cores");
    }
}

/// Pictures aligned pixel-for-pixel read one source pixel per output pixel, matching 4-tap reads.
#[own_test]
fn pictures_drawn_pixel_for_pixel_read_each_picture_pixel_once() {
    for info in [PREMULTIPLIED_LAST, ALPHA_LAST, NONE_SKIP_LAST] {
        let picture = card_picture(37, 23, info, &|x, y| [255u8, 0, 128, 37, 200][(x * 7 + y * 3) % 5]);
        let source = picture.layout().unwrap();
        // (rect, faded_and_clipped, device_pixels_drawn, max_reads_per_pixel)
        let cases = [
            (Rect::new(3.0, 4.5, 18.5, 11.5), false, 37 * 23, 1),
            (Rect::new(3.0, 4.5, 37.0, 11.5), false, 74 * 23, 2),
            (Rect::new(3.0, 4.5, 18.5, 23.0), false, 37 * 46, 2),
            (Rect::new(2.25, 3.0, 21.0, 13.0), true, 0, 4),
            (Rect::new(3.0, 4.5, 18.5, 11.5), true, 0, 1),
        ];
        for (i, (rect, faded, drawn, most)) in cases.into_iter().enumerate() {
            let draw = |four: bool| {
                let mut canvas_mut = test_canvas(90, 60, PREMULTIPLIED_FIRST | ORDER_32_LITTLE);
                speckle(&mut canvas_mut, 17);
                canvas_mut.state.ctm = Transform {
                    a: 2.0,
                    b: 0.0,
                    c: 0.0,
                    d: -2.0,
                    tx: 0.0,
                    ty: 60.0,
                };
                if faded {
                    canvas_mut.state.alpha = 0.8;
                    let mut outline = shapes::Outline::default();
                    outline.rect(Rect::new(4.0, 5.0, 12.0, 8.0), &canvas_mut.to_device());
                    canvas_mut.clip_to(&outline, false);
                }
                FOUR_TAPS.with(|flag_cell| flag_cell.set(four));
                PICTURE_READS.with(|reads_cell| reads_cell.set(0));
                assert!(canvas_mut.draw_bitmap_fast_on(
                    rect,
                    &picture,
                    &source,
                    &|across, down| (across, 1.0 - down),
                    1
                ));
                FOUR_TAPS.with(|flag_cell| flag_cell.set(false));
                (
                    canvas_mut.memory().to_vec(),
                    PICTURE_READS.with(|reads_cell| reads_cell.get()),
                )
            };
            let ((quick, reads), (four, _)) = (draw(false), draw(true));
            assert!(quick == four, "{info:#x} case {i}: same bytes as reading four pixels");
            if drawn > 0 {
                assert!(
                    reads <= drawn * most,
                    "{info:#x} case {i}: {reads} reads for {drawn} pixels"
                );
            }
        }
    }
}

/// Fast solid fills process only perimeter pixels individually, filling row interiors in runs.
#[own_test]
fn plain_fill_works_out_only_its_edge_pixels_one_by_one() {
    for fill in [[0.1, 0.05, 0.0, 0.6], [0.3, 0.6, 0.9, 1.0]] {
        for info in [
            PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
            PREMULTIPLIED_LAST,
            NONE_SKIP_FIRST | ORDER_32_LITTLE,
        ] {
            let mut canvas_mut = test_canvas(64, 48, info);
            speckle(&mut canvas_mut, 5);
            canvas_mut.state.ctm = Transform {
                a: 2.0,
                b: 0.0,
                c: 0.0,
                d: -2.0,
                tx: 0.0,
                ty: 48.0,
            };
            assert!(canvas_mut.fill_rect_quickly(Rect::new(0.25, 0.5, 30.0, 20.0), premultiply(fill)));
            let steps = FILL_PIXEL_STEPS.with(|steps_cell| steps_cell.get());
            assert!(steps <= 2 * (61 + 40), "{info:#x} {fill:?}: {steps} pixels one by one");
        }
    }
}

#[own_test(ignore)]
fn timing_scaled_bitmap_with_rectangle_clip() {
    let (w, h) = (512usize, 512usize);
    let data: Vec<u8> = (0..(w * h) as u32)
        .flat_map(|i| {
            let (x, y) = ((i as usize % w) as u8, (i as usize / w) as u8);
            [x, y, x ^ y, 255]
        })
        .collect();
    let bitmap = Bitmap {
        width: w,
        height: h,
        bits_per_pixel: 32,
        bytes_per_row: w * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    };
    let source = bitmap.layout().unwrap();
    let map = |across: f64, down: f64| (across, 1.0 - down);

    let start = Instant::now();
    for _ in 0..14 {
        let mut canvas_mut = test_canvas(710, 300, PREMULTIPLIED_LAST);
        let mut outline = shapes::Outline::default();
        outline.rect(Rect::new(10.0, 10.0, 690.0, 280.0), &|point| point);
        canvas_mut.clip_to(&outline, false);
        canvas_mut.draw_bitmap(Rect::new(0.0, 0.0, 710.0, 300.0), &bitmap, &map);
    }
    eprintln!(
        "TIMING whole scenario (fast clip + fast draw) 14x: {:?}",
        start.elapsed()
    );

    let start = Instant::now();
    for _ in 0..14 {
        let mut canvas_mut = test_canvas(710, 300, PREMULTIPLIED_LAST);
        let mut outline = shapes::Outline::default();
        outline.rect(Rect::new(10.0, 10.0, 690.0, 280.0), &|point| point);
        canvas_mut.clip_to(&outline, false);
    }
    eprintln!("TIMING clip_to alone 14x: {:?}", start.elapsed());

    let start = Instant::now();
    for _ in 0..14 {
        let mut canvas_mut = test_canvas(710, 300, PREMULTIPLIED_LAST);
        canvas_mut.draw_bitmap(Rect::new(0.0, 0.0, 710.0, 300.0), &bitmap, &map);
    }
    eprintln!("TIMING draw_bitmap (fast) alone 14x: {:?}", start.elapsed());

    let start = Instant::now();
    for _ in 0..14 {
        let mut canvas_mut = test_canvas(710, 300, PREMULTIPLIED_LAST);
        canvas_mut.draw_bitmap_paint(Rect::new(0.0, 0.0, 710.0, 300.0), &bitmap, &source, &map);
    }
    eprintln!("TIMING draw_bitmap_paint (general) alone 14x: {:?}", start.elapsed());
}

/// Benchmarks a SpellCraft card snapshot (2x backing, frame, art, and flipped texture copy).
#[own_test(ignore)]
fn timing_card_snapshot() {
    let corner = |x: usize, y: usize, w: usize, h: usize| {
        let (edge_x, edge_y) = (x.min(w - 1 - x), y.min(h - 1 - y));
        if edge_x + edge_y < 6 {
            0
        } else if edge_x + edge_y < 9 {
            128
        } else {
            255
        }
    };
    let frame = card_picture(320, 400, PREMULTIPLIED_FIRST | ORDER_32_LITTLE, &|x, y| {
        corner(x, y, 320, 400)
    });
    let art = card_picture(270, 296, NONE_SKIP_LAST, &|_, _| 255);
    let rounds = 20;
    let (mut backing, mut frames, mut arts, mut copies) =
        (Duration::ZERO, Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let mut total = Duration::ZERO;
    for _ in 0..rounds {
        let mut canvas_mut = test_canvas(320, 400, PREMULTIPLIED_FIRST | ORDER_32_LITTLE);
        canvas_mut.state.ctm = Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: -2.0,
            tx: 0.0,
            ty: 400.0,
        };
        let began = Instant::now();
        canvas_mut.state.fill = [0.1, 0.05, 0.0, 0.6];
        canvas_mut.fill_rect(Rect::new(0.0, 0.0, 160.0, 200.0));
        canvas_mut.state.fill = [0.3, 0.2, 0.1, 0.5];
        canvas_mut.fill_rect(Rect::new(8.0, 150.0, 144.0, 40.0));
        let after_backing = began.elapsed();
        canvas_mut.draw_bitmap(Rect::new(0.0, 0.0, 160.0, 200.0), &frame, &|across, down| {
            orient(0, across, 1.0 - down)
        });
        let after_frame = began.elapsed();
        canvas_mut.draw_bitmap(Rect::new(12.5, 20.0, 135.0, 148.0), &art, &|across, down| {
            orient(0, across, 1.0 - down)
        });
        let after_art = began.elapsed();
        let shot = Bitmap {
            width: 320,
            height: 400,
            bits_per_pixel: 32,
            bytes_per_row: canvas_mut.bytes_per_row,
            info: canvas_mut.info,
            space: Space::Rgb,
            data: canvas_mut.memory().to_vec(),
        };
        let mut texture = test_canvas(512, 512, PREMULTIPLIED_LAST);
        texture.state.ctm = Transform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: -1.0,
            tx: 0.0,
            ty: 512.0,
        };
        let before_copy = began.elapsed();
        texture.draw_image(Rect::new(0.0, 0.0, 320.0, 400.0), &shot);
        let done = began.elapsed();
        backing += after_backing;
        frames += after_frame - after_backing;
        arts += after_art - after_frame;
        copies += done - before_copy;
        total += after_art + (done - before_copy);
    }
    let millis = |duration: Duration| duration.as_secs_f64() * 1000.0 / rounds as f64;
    for four in [false, true] {
        FOUR_TAPS.with(|flag_cell| flag_cell.set(four));
        let source = frame.layout().unwrap();
        let mut spent = Duration::ZERO;
        for _ in 0..rounds {
            let mut canvas_mut = test_canvas(320, 400, PREMULTIPLIED_FIRST | ORDER_32_LITTLE);
            canvas_mut.state.ctm = Transform {
                a: 2.0,
                b: 0.0,
                c: 0.0,
                d: -2.0,
                tx: 0.0,
                ty: 400.0,
            };
            let began = Instant::now();
            canvas_mut.draw_bitmap_fast_on(
                Rect::new(0.0, 0.0, 160.0, 200.0),
                &frame,
                &source,
                &|across, down| orient(0, across, 1.0 - down),
                1,
            );
            spent += began.elapsed();
        }
        FOUR_TAPS.with(|flag_cell| flag_cell.set(false));
        eprintln!(
            "TIMING frame on one core, {} picture pixels read: {:.2} ms",
            if four { "four" } else { "one" },
            millis(spent)
        );
    }
    eprintln!(
        "TIMING card snapshot per cast picture: fills {:.2} ms, frame {:.2} ms, art {:.2} ms, texture copy {:.2} ms, all {:.2} ms",
        millis(backing),
        millis(frames),
        millis(arts),
        millis(copies),
        millis(total)
    );
}
