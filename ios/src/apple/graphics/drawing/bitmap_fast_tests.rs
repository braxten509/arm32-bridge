//! Unit tests comparing fast bitmap blitting and fast rectangle fills against the general paths.
//!
//! Used by `cargo test` inside `super` (`apple::graphics::drawing`). Checks whole-pixel copies,
//! integer fixed-point resampling, quarter-turned draws, and byte-table translucent fills.
//!
//! Uses `super` canvas/format helpers, `super::canvas_paint::FILL_BLENDS`, `super::drawing_tests`,
//! `super::shapes`, and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: shared `speckle` canvas helper, whole-pixel and fast-bitmap equivalence
//! tests, plain-fill equivalence tests, quarter-turn tests, and lookup-table blend count tests.

use super::canvas_paint::FILL_BLENDS;
use super::drawing_tests::test_canvas;
use super::*;
use crate::apple::graphics::geometry::{Rect, Transform};

/// Fills a canvas with deterministic valid premultiplied colors for blending comparisons.
pub(super) fn speckle(canvas_mut: &mut Canvas, seed: u32) {
    let (layout, bytes, rows) = (canvas_mut.layout, canvas_mut.layout.bytes, canvas_mut.height);
    let per_row = canvas_mut.bytes_per_row;
    let mut state = seed;
    for row in 0..rows {
        for x in 0..canvas_mut.width {
            state = state.wrapping_mul(1103515245).wrapping_add(12345);
            let alpha = [1.0f32, 0.0, 0.5, 0.25, 0.8][(state >> 16) as usize % 5];
            let color = [
                ((state >> 8) & 255) as f32 / 255.0 * alpha,
                ((state >> 3) & 255) as f32 / 255.0 * alpha,
                ((state >> 20) & 255) as f32 / 255.0 * alpha,
                alpha,
            ];
            let at = row * per_row + x * bytes;
            layout.write(&mut canvas_mut.memory()[at..at + bytes], color);
        }
    }
}

#[own_test]
fn pixel_exact_draws_and_clears_match_the_general_path() {
    // 7x5 picture containing opaque, clear, and semi-transparent premultiplied pixels.
    let data: Vec<u8> = (0..35u32)
        .flat_map(|i| {
            let alpha = [255u8, 0, 128, 37][i as usize % 4];
            [
                ((i * 53) % 256) as u8 & alpha,
                ((i * 31) % 256) as u8 & alpha,
                (i * 7) as u8 & alpha,
                alpha,
            ]
        })
        .collect();
    let picture = Bitmap {
        width: 7,
        height: 5,
        bits_per_pixel: 32,
        bytes_per_row: 28,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    };
    let start = |canvas_mut: &mut Canvas, flip: bool| {
        if flip {
            canvas_mut.state.ctm = Transform {
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: -1.0,
                tx: 0.0,
                ty: 6.0,
            };
        }
        canvas_mut.state.fill = [0.2, 0.6, 0.9, 0.7];
        canvas_mut.fill_rect(Rect::new(0.0, 0.0, 9.0, 6.0));
    };
    for (flip, info) in [
        (false, PREMULTIPLIED_LAST),
        (true, PREMULTIPLIED_FIRST | ORDER_32_LITTLE),
        (true, NONE_SKIP_LAST),
    ] {
        // Partly off-canvas rects exercise clipping on edges too.
        for at in [Rect::new(1.0, 0.0, 7.0, 5.0), Rect::new(4.0, 3.0, 7.0, 5.0)] {
            let (mut quick, mut general) = (test_canvas(9, 6, info), test_canvas(9, 6, info));
            start(&mut quick, flip);
            start(&mut general, flip);
            quick.draw_image(at, &picture);
            general.draw_bitmap(at, &picture, &|across, down| (across, down));
            let (quick_bytes, general_bytes) = (quick.memory().to_vec(), general.memory().to_vec());
            assert!(
                quick_bytes
                    .iter()
                    .zip(&general_bytes)
                    .all(|(left, right)| left.abs_diff(*right) <= 1),
                "draw flip={flip} info={info:#x} at {at:?}:\n{quick_bytes:?}\n{general_bytes:?}"
            );
            quick.clear_rect(Rect::new(2.0, 1.0, 3.0, 2.0));
            general.paint(Rect::new(2.0, 1.0, 3.0, 2.0), Blend::Clear, &|_, _| {
                [0.0, 0.0, 0.0, 1.0]
            });
            let (quick_bytes, general_bytes) = (quick.memory().to_vec(), general.memory().to_vec());
            assert!(
                quick_bytes
                    .iter()
                    .zip(&general_bytes)
                    .all(|(left, right)| left.abs_diff(*right) <= 1),
                "clear flip={flip} info={info:#x}"
            );
        }
    }
}

/// Whole-pixel byte copying matches float blending across every 4-byte source/target layout pair.
#[own_test]
fn whole_pixel_byte_path_matches_the_float_path() {
    let source_infos = [
        PREMULTIPLIED_LAST,
        ALPHA_LAST,
        NONE_SKIP_LAST,
        PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
    ];
    let target_infos = [
        PREMULTIPLIED_LAST,
        PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
        NONE_SKIP_LAST,
        NONE_SKIP_FIRST | ORDER_32_LITTLE,
    ];
    for source_info in source_infos {
        for &target_info in &target_infos {
            let source = layout(Space::Rgb, 8, 32, source_info).unwrap();
            let mut data = vec![0u8; 5 * 4];
            for (i, &alpha_byte) in [0u8, 255, 128, 37, 255].iter().enumerate() {
                let (red, green, blue) = ((i * 53 % 256) as u8, (i * 31 % 256) as u8, (i * 7 % 256) as u8);
                let alpha = alpha_byte as f32 / 255.0;
                let color = [
                    red as f32 / 255.0 * alpha,
                    green as f32 / 255.0 * alpha,
                    blue as f32 / 255.0 * alpha,
                    alpha,
                ];
                source.write(&mut data[i * 4..i * 4 + 4], color);
            }
            let picture = Bitmap {
                width: 5,
                height: 1,
                bits_per_pixel: 32,
                bytes_per_row: 20,
                info: source_info,
                space: Space::Rgb,
                data,
            };
            let background = |canvas_mut: &mut Canvas| {
                canvas_mut.state.fill = [0.2, 0.6, 0.9, 0.7];
                canvas_mut.fill_rect(Rect::new(0.0, 0.0, 5.0, 1.0));
            };
            for painted in [true, false] {
                let (mut fast, mut float) = (test_canvas(5, 1, target_info), test_canvas(5, 1, target_info));
                if painted {
                    background(&mut fast);
                    background(&mut float);
                }
                fast.draw_whole_pixels(Rect::new(0.0, 0.0, 5.0, 1.0), &picture);
                float.draw_whole_pixels_loop(0, 5, 0, 1, &picture, &source, false);
                assert_eq!(
                    fast.memory().to_vec(),
                    float.memory().to_vec(),
                    "source {source_info:#x} destination {target_info:#x} painted {painted}"
                );
            }
        }
    }
}

#[own_test]
fn fast_bitmap_path_matches_the_general_path() {
    let source_infos = [PREMULTIPLIED_LAST, ALPHA_LAST, NONE_SKIP_LAST];
    let target_infos = [
        PREMULTIPLIED_LAST,
        PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
        NONE_SKIP_LAST,
    ];
    for &source_info in &source_infos {
        let source_layout = layout(Space::Rgb, 8, 32, source_info).unwrap();
        let mut data = vec![0u8; 5 * 3 * 4];
        for i in 0..15u32 {
            let alpha = [255u8, 0, 128, 37, 200][i as usize % 5] as f32 / 255.0;
            let color = [
                ((i * 53) % 256) as f32 / 255.0 * alpha,
                ((i * 31) % 256) as f32 / 255.0 * alpha,
                ((i * 17) % 256) as f32 / 255.0 * alpha,
                alpha,
            ];
            source_layout.write(&mut data[i as usize * 4..i as usize * 4 + 4], color);
        }
        let picture = Bitmap {
            width: 5,
            height: 3,
            bits_per_pixel: 32,
            bytes_per_row: 20,
            info: source_info,
            space: Space::Rgb,
            data,
        };
        let source = picture.layout().unwrap();
        for flip in [false, true] {
            for &target_info in &target_infos {
                let (mut fast, mut general) = (test_canvas(9, 7, target_info), test_canvas(9, 7, target_info));
                let setup = |canvas_mut: &mut Canvas| {
                    if flip {
                        canvas_mut.state.ctm = Transform {
                            a: 1.0,
                            b: 0.0,
                            c: 0.0,
                            d: -1.0,
                            tx: 0.0,
                            ty: 7.0,
                        };
                    }
                    canvas_mut.state.alpha = 0.7;
                    let mut outline = shapes::Outline::default();
                    outline.rect(Rect::new(1.0, 1.0, 6.0, 4.0), &canvas_mut.to_device());
                    canvas_mut.clip_to(&outline, false);
                };
                setup(&mut fast);
                setup(&mut general);
                fast.draw_bitmap(Rect::new(0.0, 0.0, 9.0, 7.0), &picture, &|across, down| {
                    (across, 1.0 - down)
                });
                general.draw_bitmap_paint(Rect::new(0.0, 0.0, 9.0, 7.0), &picture, &source, &|across, down| {
                    (across, 1.0 - down)
                });
                let (fast_bytes, general_bytes) = (fast.memory().to_vec(), general.memory().to_vec());
                assert!(
                    fast_bytes
                        .iter()
                        .zip(&general_bytes)
                        .all(|(left, right)| left.abs_diff(*right) <= 1),
                    "fast vs general src={source_info:#x} dst={target_info:#x} flip={flip}:\n{fast_bytes:?}\n{general_bytes:?}"
                );
            }
        }
    }
}

/// Fast solid rectangle fills produce byte-identical results to per-pixel painting.
#[own_test]
fn plain_colour_fills_match_the_pixel_by_pixel_way() {
    let transforms = [
        Transform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            tx: 0.0,
            ty: 0.0,
        },
        Transform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: -1.0,
            tx: 0.0,
            ty: 12.0,
        },
        Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: -2.0,
            tx: 0.5,
            ty: 11.75,
        },
    ];
    let rects = [
        Rect::new(0.0, 0.0, 16.0, 12.0),
        Rect::new(0.5, 1.25, 7.0, 4.5),
        Rect::new(-3.0, 2.0, 30.0, 3.3),
    ];
    let fills = [[0.2, 0.4, 0.9, 1.0], [0.0, 0.0, 0.0, 0.55], [1.0, 0.5, 0.25, 0.3]];
    for info in [
        PREMULTIPLIED_LAST,
        PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
        NONE_SKIP_FIRST | ORDER_32_LITTLE,
    ] {
        for (transform_index, ctm) in transforms.iter().enumerate() {
            for rect in rects {
                for fill in fills {
                    for alpha in [1.0, 0.6] {
                        let (mut quick, mut slow) = (test_canvas(16, 12, info), test_canvas(16, 12, info));
                        for target in [&mut quick, &mut slow] {
                            speckle(target, 7);
                            target.state.ctm = *ctm;
                            target.state.alpha = alpha;
                            target.state.fill = fill;
                        }
                        let color = premultiply(fill);
                        assert!(
                            quick.fill_rect_quickly(rect, color),
                            "{info:#x} transform {transform_index} takes the quick way"
                        );
                        slow.paint(rect, Blend::Over, &|_, _| color);
                        assert!(
                            quick.memory() == slow.memory(),
                            "{info:#x} transform {transform_index} {rect:?} {fill:?} alpha {alpha}"
                        );
                    }
                }
            }
        }
    }
}

/// Quarter-turned pictures and maps with sub-pixel rounding noise stay on the fast path.
#[own_test]
fn quarter_turned_pictures_take_the_quick_way() {
    let mut data = vec![0u8; 37 * 23 * 4];
    let mut state = 5u32;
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
    let turns = [
        Transform {
            a: 0.0,
            b: -2.0,
            c: 2.0,
            d: 0.0,
            tx: 3.5,
            ty: 46.25,
        },
        Transform {
            a: 0.0,
            b: 2.0,
            c: -2.0,
            d: 0.0,
            tx: 40.0,
            ty: 1.0,
        },
        Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: -2.0,
            tx: 3.0,
            ty: 48.0,
        },
        Transform {
            a: 2.0,
            b: 0.0,
            c: 0.0,
            d: -2.0,
            tx: 3.5,
            ty: 48.25,
        },
        Transform {
            a: 0.0,
            b: -2.0,
            c: 2.0,
            d: 0.0,
            tx: 3.0,
            ty: 46.0,
        },
    ];
    let plain = |across: f64, down: f64| (across, 1.0 - down);
    let noisy = |across: f64, down: f64| (across + 1e-9 * down, 1.0 - down + 1e-9 * across);
    let maps: [&dyn Fn(f64, f64) -> (f64, f64); 2] = [&plain, &noisy];
    for (i, ctm) in turns.iter().enumerate() {
        for (map_index, map) in maps.iter().enumerate() {
            let (mut fast, mut general) = (
                test_canvas(50, 50, PREMULTIPLIED_FIRST | ORDER_32_LITTLE),
                test_canvas(50, 50, PREMULTIPLIED_FIRST | ORDER_32_LITTLE),
            );
            for target in [&mut fast, &mut general] {
                speckle(target, 13);
                target.state.ctm = *ctm;
                target.state.alpha = 0.8;
                let mut outline = shapes::Outline::default();
                outline.rect(Rect::new(2.0, 3.0, 17.0, 12.0), &target.to_device());
                target.clip_to(&outline, false);
            }
            assert!(
                fast.draw_bitmap_fast_on(Rect::new(1.0, 2.0, 20.0, 15.0), &picture, &source, map, 2),
                "turn {i} map {map_index} takes the quick way"
            );
            general.draw_bitmap_paint(Rect::new(1.0, 2.0, 20.0, 15.0), &picture, &source, map);
            let (fast_bytes, general_bytes) = (fast.memory().to_vec(), general.memory().to_vec());
            let worst = fast_bytes
                .iter()
                .zip(&general_bytes)
                .map(|(left, right)| left.abs_diff(*right))
                .max()
                .unwrap();
            assert!(worst <= 2, "turn {i} map {map_index}: off by {worst}");
        }
    }
}

/// Translucent solid fills compute at most 256 byte-table blends and opaque fills compute one.
#[own_test]
fn see_through_fill_is_worked_out_once_per_byte_value() {
    for info in [
        PREMULTIPLIED_LAST,
        PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
        NONE_SKIP_FIRST | ORDER_32_LITTLE,
    ] {
        let mut canvas_mut = test_canvas(64, 64, info);
        speckle(&mut canvas_mut, 3);
        assert!(canvas_mut.fill_rect_quickly(Rect::new(0.0, 0.0, 64.0, 64.0), premultiply([0.2, 0.4, 0.6, 0.5])));
        let worked = FILL_BLENDS.with(|count_cell| count_cell.get());
        assert!(worked <= 256, "{info:#x}: {worked} blends for 4096 pixels");
        assert!(canvas_mut.fill_rect_quickly(Rect::new(0.0, 0.0, 64.0, 64.0), [0.1, 0.7, 0.3, 1.0]));
        let worked = FILL_BLENDS.with(|count_cell| count_cell.get());
        assert!(worked <= 1, "{info:#x}: {worked} colours worked out for an opaque fill");
    }
}

/// Painting a row at once gives exactly the pixels that painting them one by one gives.
#[own_test]
fn rows_are_painted_like_single_pixels() {
    let paint = |x: usize, y: usize| {
        let strength = [0.0f32, 0.3, 1.0, 1.0][(x / 3 + y) % 4];
        let color = [0.9 * strength, 0.4 * strength, 0.1 * strength, strength];
        (x % 7 != 5).then_some((color, [1.0f32, 0.5, 1.0][(x + y) % 3]))
    };
    for info in [
        PREMULTIPLIED_LAST,
        PREMULTIPLIED_FIRST | ORDER_32_LITTLE,
        NONE_SKIP_FIRST | ORDER_32_LITTLE,
    ] {
        for (is_clipped, mode) in [(false, 0), (true, 0), (true, shapes::BLEND_COPY)] {
            let mut canvases = [test_canvas(31, 19, info), test_canvas(31, 19, info)];
            for canvas_mut in &mut canvases {
                speckle(canvas_mut, 11);
                canvas_mut.state.blend_mode = mode;
                if is_clipped {
                    let mut outline = shapes::Outline::default();
                    outline.rect(Rect::new(3.0, 2.0, 22.0, 12.0), &|(x, y)| (x + 0.3 * y, y + 0.1 * x));
                    canvas_mut.clip_to(&outline, false);
                }
            }
            let [rows, singles] = &mut canvases;
            for y in 0..19 {
                rows.blend_row(y, 0..31, |x| paint(x, y));
                for x in 0..31 {
                    if let Some((color, cover)) = paint(x, y) {
                        singles.blend(x, y, color, cover, &canvas_state::Blend::Over);
                    }
                }
            }
            assert_eq!(
                rows.memory(),
                singles.memory(),
                "{info:#x}, clipped {is_clipped}, mode {mode}"
            );
        }
    }
}
