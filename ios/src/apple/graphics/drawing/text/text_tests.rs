//! Unit tests for UIKit string drawing, font fallback, label rendering, and text PNG caching.
//!
//! Used by `cargo test` via `text/mod.rs`. Exercises `NSString` `UIStringDrawing` selectors,
//! shadows and clip text modes, `TextLook` alignment/wrapping/shrinking, `TextFiles` eviction
//! and pinning, worker-pool parallelism, and 32-bit selector type encodings.
//!
//! Main parts, in order: imports and canvas size constants, string-drawing and label tests,
//! cache/parallelism/fallback tests, and test rendering helpers.

use std::cell::Cell;
use std::collections::HashSet;
use std::path::Path;
use std::sync::{Mutex, Once};

use ttf_parser::{Face, GlyphId};

use crate::apple::core_data::{string, workers};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::iphone_32bit::objects::selectors::FrameworkSelectors;
use crate::loader::run;

use super::super::{
    bitmap_context_create, context_scale_ctm, context_set_rgb_fill_color, context_translate_ctm, encode_png,
    graphics_pop_context, graphics_push_context, locked, pin_files, shapes, space_object, unpin_files, write_png_file,
    Canvas, Shadow, Space, LAST_LAYER, PREMULTIPLIED_LAST,
};
use super::fonts::{load_face_from_path, register_custom_font, unregister_custom_font};
use super::labels::{draw_in_parallel, draw_look, LookKey, TextFiles, TextLook};
use super::layout::{lay_out, Room, CENTER, TAIL_TRUNCATION};
use super::string_drawing::{draw as draw_string, selectors};
use super::styles::{Rich, Style};
use super::system_fonts::{system_loaded_face, REGULAR};

const CANVAS_WIDTH: usize = 64;
const CANVAS_HEIGHT: usize = 64;

#[own_test]
fn strings_draw_upright_aligned_and_wrapped_where_uikit_puts_them() {
    let all = Rect::new(0.0, 0.0, CANVAS_WIDTH as f64, CANVAS_HEIGHT as f64);
    // One line at the top, upright: a T's bar (its top painted row) is wider than its stem.
    let (size, painted) = draw("T", all, 0, 0);
    assert!(
        size.width > 5.0 && size.height >= 20.0 && size.height <= 30.0,
        "{}x{}",
        size.width,
        size.height
    );
    let used = rows(&painted);
    assert!(!used.is_empty(), "nothing drawn");
    assert!(
        *used.last().unwrap() < size.height as usize,
        "drawn below its line: rows {used:?}"
    );
    let count = |row: usize| painted[row].iter().filter(|&&lit| lit).count();
    assert!(
        count(used[0]) > count(*used.last().unwrap()) * 2,
        "T upside down? top {} bottom {}",
        count(used[0]),
        count(*used.last().unwrap())
    );
    assert!(columns(&painted)[0] <= 3, "left aligned starts at the left");
    // Centred and right aligned (UITextAlignmentCenter 1, Right 2).
    let (_, painted) = draw("i", all, 0, 1);
    let x = columns(&painted);
    let middle = (x[0] + x[x.len() - 1]) as f64 / 2.0;
    assert!((middle - CANVAS_WIDTH as f64 / 2.0).abs() <= 3.0, "centre {middle}");
    let (_, painted) = draw("i", all, 0, 2);
    let x = columns(&painted);
    assert!(
        x[x.len() - 1] >= CANVAS_WIDTH - 6 && x[0] > CANVAS_WIDTH / 2,
        "right aligned: columns {x:?}"
    );
    // Word wrap: two words too wide for one line make two lines, and
    // sizeWithFont:constrainedToSize:lineBreakMode: answers the same size.
    let (one, _) = draw("ab", all, 0, 0);
    let narrow = Rect::new(0.0, 0.0, one.width + 4.0, CANVAS_HEIGHT as f64);
    let (two, painted) = draw("ab ab", narrow, 0, 0);
    assert!(
        two.height >= one.height * 2.0 - 1.0,
        "one line {} two lines {}",
        one.height,
        two.height
    );
    assert!(*rows(&painted).last().unwrap() as f64 > one.height, "second line drawn");
    let selector = runtime::sel("sizeWithFont:constrainedToSize:lineBreakMode:");
    let text_object = string::make("ab ab");
    let imp = runtime::imp_for(text_object, selector).unwrap();
    let method: extern "C" fn(Id, Sel, Id, Size, isize) -> Size = unsafe { std::mem::transmute(imp) };
    let measured = method(text_object, selector, system_font(20.0), narrow.size, 0);
    assert_eq!((measured.width, measured.height), (two.width, two.height));
}

/// Text drawn into a context with a shadow casts it, as every Quartz
/// drawing does (CGContextSetShadow then -drawInRect:withFont:).
#[own_test]
fn strings_cast_the_contexts_shadow() {
    let all = Rect::new(0.0, 0.0, CANVAS_WIDTH as f64, CANVAS_HEIGHT as f64);
    let (_, plain) = draw("i", all, 0, 0);
    let shadow = Some(Shadow {
        offset: (10.0, 0.0),
        blur: 0.0,
        color: [0.0, 0.0, 1.0, 1.0],
    });
    let (_, shadowed) = render_with("i", all, |surface| surface.state.shadow = shadow);
    let (plain, shadowed) = (columns(&plain), columns(&shadowed));
    assert_eq!(
        shadowed.last(),
        Some(&(plain.last().unwrap() + 10)),
        "shadow 10 pixels right: {plain:?} {shadowed:?}"
    );
    // The shadow's drawing surface covers the letters, not the canvas.
    let layer = LAST_LAYER.with(|last| last.get());
    assert!(
        layer.pixels() < CANVAS_WIDTH * CANVAS_HEIGHT / 4,
        "a {layer:?} layer for one small letter"
    );
}

/// Text drawn with a clip mode and a shadow: the letters still clip the
/// context (not only the shadow's own drawing surface).
#[own_test]
fn shadowed_clip_text_clips_the_context() {
    let all = Rect::new(0.0, 0.0, CANVAS_WIDTH as f64, CANVAS_HEIGHT as f64);
    let shadow = Some(Shadow {
        offset: (2.0, 0.0),
        blur: 0.0,
        color: [0.0, 0.0, 1.0, 1.0],
    });
    let (_, after) = render_with_after("i", all, |surface| {
        surface.state.shadow = shadow;
        surface.state.text_mode = 4;
    });
    assert!(
        !after[CANVAS_HEIGHT - 1][CANVAS_WIDTH - 1],
        "a fill after clip text painted outside the letters"
    );
}

/// UILabel's text: in the middle of its bounds up and down, aligned
/// across, in its colour, its shadow under it at the offset; at the
/// screen's scale.
#[own_test]
fn labels_draw_their_text_centred_with_its_colour_and_shadow() {
    let mut centred = look("T", (64.0, 64.0));
    centred.alignment = CENTER;
    let (width, height, pixels) = drawn(&centred, 1.0);
    assert_eq!((width, height), (64, 64));
    let (left, top, right, bottom) = bounds(width, &pixels, |pixel| pixel[3] > 0).expect("text drawn");
    assert!(
        top >= 18 && bottom <= 46,
        "not in the middle up and down: rows {top}-{bottom}"
    );
    assert!(
        ((left + right) as f64 / 2.0 - 32.0).abs() <= 3.0,
        "not centred: columns {left}-{right}"
    );
    let solid = pixels.chunks(4).find(|pixel| pixel[3] == 255).expect("a solid pixel");
    assert_eq!(&solid[..3], &[255, 255, 255], "white text");
    // The shadow: red, 3 points right and down.
    centred.shadow = Some(([1.0, 0.0, 0.0, 1.0], (3.0, 3.0)));
    let (_, _, pixels) = drawn(&centred, 1.0);
    let white = bounds(width, &pixels, |pixel| pixel[3] == 255 && pixel[1] > 200).unwrap();
    let red = bounds(width, &pixels, |pixel| {
        pixel[3] == 255 && pixel[0] > 200 && pixel[1] < 50
    })
    .expect("shadow drawn");
    assert!(
        red.2.abs_diff(white.2 + 3) <= 1 && red.3.abs_diff(white.3 + 3) <= 1,
        "shadow {red:?} text {white:?}"
    );
    // Twice the pixels at scale 2.
    let (width, height, _) = drawn(&centred, 2.0);
    assert_eq!((width, height), (128, 128));
}

/// Lines: one line is cut ("…"), any number wraps; a label that adjusts
/// its font to fit draws smaller instead of cutting.
#[own_test]
fn labels_wrap_cut_or_shrink_their_text() {
    let span = |look: &TextLook| {
        let (width, _, pixels) = drawn(look, 1.0);
        bounds(width, &pixels, |pixel| pixel[3] > 0)
            .map(|(_, top, _, bottom)| bottom - top)
            .unwrap()
    };
    let one = look("ab ab ab ab", (40.0, 100.0));
    let mut many = one.clone();
    many.lines = 0;
    assert!(
        span(&many) > span(&one) * 2,
        "wrapped: {} rows, one line {}",
        span(&many),
        span(&one)
    );
    let mut shrinking = look("WWWWWWWW", (40.0, 64.0));
    let cut = span(&shrinking);
    shrinking.minimum_font_size = Some(4.0);
    assert!(
        span(&shrinking) * 2 < cut,
        "shrunk to fit: {} rows, cut {cut}",
        span(&shrinking)
    );
}

/// Every look on screen keeps its file, however many there are, and is
/// drawn only once; files no longer shown go when there are too many.
#[own_test]
fn shown_text_keeps_its_picture_files() {
    let folder = std::env::temp_dir().join(format!("text-files-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let drawn = Cell::new(0);
    let make = |look: &TextLook, _: f64| {
        drawn.set(drawn.get() + 1);
        let file = folder.join(&look.text).to_string_lossy().into_owned();
        std::fs::write(&file, b"png").ok().map(|()| file)
    };
    let looks: Vec<TextLook> = (0..5)
        .map(|index| look(&format!("label {index}"), (10.0, 10.0)))
        .collect();
    let shown: Vec<&TextLook> = looks.iter().collect();
    let mut files = TextFiles::default();
    let first = files.files(&shown, 2.0, 4, make);
    assert!(
        first
            .iter()
            .all(|file| file.as_ref().is_some_and(|path| Path::new(path).exists())),
        "a shown label's file was deleted: {first:?}"
    );
    assert_eq!(
        files.files(&shown, 2.0, 4, make),
        first,
        "the same screen again uses the same files"
    );
    assert_eq!(drawn.get(), 5, "each label drawn once");
    // A new screen with one label: the old ones beyond 4 files go, oldest first.
    let other = look("other", (10.0, 10.0));
    files.files(&[&other], 2.0, 4, make);
    let kept: Vec<bool> = first
        .iter()
        .map(|file| Path::new(file.as_ref().unwrap()).exists())
        .collect();
    assert_eq!(kept, [false, false, true, true, true]);
    let _ = std::fs::remove_dir_all(&folder);
}

/// B3: files are found by their look (not a search through all of them),
/// and a file on the screen is never deleted however few are kept.
#[own_test]
fn text_file_is_found_by_its_look_and_kept_while_shown() {
    let folder = std::env::temp_dir().join(format!("text-files-b3-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let make = |look: &TextLook, _: f64| {
        let file = folder.join(&look.text).to_string_lossy().into_owned();
        std::fs::write(&file, b"png").ok().map(|()| file)
    };
    let looks: Vec<TextLook> = (0..3)
        .map(|index| look(&format!("shown {index}"), (10.0, 10.0)))
        .collect();
    let shown: Vec<&TextLook> = looks.iter().collect();
    let mut files = TextFiles::default();
    let first = files.files(&shown, 2.0, 0, make);
    assert!(
        files.made.contains_key(&LookKey::of(&looks[1], 2.0)),
        "kept by its look"
    );
    assert_eq!(files.files(&shown, 2.0, 0, make), first);
    assert!(
        first.iter().all(|file| Path::new(file.as_ref().unwrap()).exists()),
        "on the screen: never deleted"
    );
    assert!(
        !files.made.contains_key(&LookKey::of(&looks[1], 3.0)),
        "another scale is another file"
    );
    let _ = std::fs::remove_dir_all(&folder);
}

/// A file a live scene holds (pinned, `pictures::live`) stays on
/// disk when the cache lets its look go under pressure, until the last
/// scene holding it lets go; an unpinned one goes at once, as before.
#[own_test]
fn pinned_text_file_outlives_the_cache_until_let_go() {
    let folder = std::env::temp_dir().join(format!("text-files-pinned-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let make = |look: &TextLook, _: f64| {
        let file = folder.join(&look.text).to_string_lossy().into_owned();
        std::fs::write(&file, b"png").ok().map(|()| file)
    };
    let (held, plain, next) = (
        look("held", (10.0, 10.0)),
        look("plain", (10.0, 10.0)),
        look("next", (10.0, 10.0)),
    );
    let mut files = TextFiles::default();
    let held_file = files.files(&[&held], 2.0, 1, make).remove(0).unwrap();
    let plain_file = files.files(&[&plain], 2.0, 1, make).remove(0).unwrap();
    // Two scenes hold the first file (the cache let it go already: one look kept).
    let exists = |path: &str| Path::new(path).exists();
    assert!(!exists(&held_file), "unpinned, it went under pressure");
    let pinned = files.files(&[&held], 2.0, 1, make).remove(0).unwrap();
    pin_files(std::slice::from_ref(&pinned));
    pin_files(std::slice::from_ref(&pinned));
    files.files(&[&next], 2.0, 1, make);
    assert!(exists(&pinned), "pinned: kept while the cache lets it go");
    assert!(!exists(&plain_file), "the plain one went");
    unpin_files(std::slice::from_ref(&pinned));
    assert!(exists(&pinned), "one scene still holds it");
    unpin_files(std::slice::from_ref(&pinned));
    assert!(!exists(&pinned), "gone once the last holder let go");
    let _ = std::fs::remove_dir_all(&folder);
}

/// A label drawn once in the serial order and once by the parallel
/// worker threads comes out byte for byte the same.
#[own_test]
fn parallel_and_serial_text_pictures_match() {
    setup();
    let looks: Vec<TextLook> = (0..5)
        .map(|index| look(&format!("label {index}"), (48.0, 24.0)))
        .collect();
    // The first label is on the screen twice.
    let shown: Vec<&TextLook> = looks.iter().chain(&looks[..1]).collect();
    let mut serial = TextFiles::default();
    let serial_files = serial.files(&shown, 2.0, 256, label_png);
    let mut parallel = TextFiles::default();
    let parallel_files = parallel.files_parallel(&shown, 2.0, 256, &label_png);
    assert_eq!(serial_files.len(), parallel_files.len());
    for (serial_entry, parallel_entry) in serial_files.iter().zip(&parallel_files) {
        match (serial_entry, parallel_entry) {
            (Some(serial_path), Some(parallel_path)) => assert_eq!(
                std::fs::read(serial_path).unwrap(),
                std::fs::read(parallel_path).unwrap(),
                "the same label drew different pictures"
            ),
            _ => assert_eq!(serial_entry, parallel_entry, "serial and parallel presence differ"),
        }
    }
}

/// New labels are drawn on the kept drawing threads: a screen full of
/// new text (a fight opening) starts no threads of its own, which cost
/// more than the drawing and waited on the phone's slow cores.
#[own_test]
fn new_labels_start_no_threads() {
    let looks: Vec<TextLook> = (0..12)
        .map(|index| look(&format!("label {index}"), (48.0, 24.0)))
        .collect();
    let threads = Mutex::new(HashSet::new());
    let draw = |look: &TextLook, _: f64| {
        threads.lock().unwrap().insert(std::thread::current().id());
        Some(look.text.clone())
    };
    for _ in 0..20 {
        let drawn = draw_in_parallel(&looks, 2.0, &draw);
        assert_eq!(
            drawn,
            looks.iter().map(|item| Some(item.text.clone())).collect::<Vec<_>>()
        );
    }
    let used = threads.into_inner().unwrap().len();
    assert!(used <= workers::cores(), "{used} threads for 20 screens");
}

/// 32-bit games reach these methods only through a framework_selectors.tsv row.
#[own_test]
fn every_string_drawing_selector_has_32_bit_type_encoding() {
    let table = FrameworkSelectors::builtin();
    let missing: Vec<&str> = selectors()
        .iter()
        .map(|&(name, _)| name)
        .filter(|name| table.get(name).is_none())
        .collect();
    assert!(missing.is_empty(), "no framework_selectors.tsv row for {missing:?}");
}

/// A rect one line high wraps first and keeps the first wrapped line
/// (not the whole paragraph); text never paints outside the rect's width.
#[own_test]
fn rect_text_wraps_before_the_line_limit_and_stays_in_its_width() {
    let (one, _) = draw(
        "one",
        Rect::new(0.0, 0.0, CANVAS_WIDTH as f64, CANVAS_HEIGHT as f64),
        0,
        0,
    );
    let short = Rect::new(0.0, 0.0, one.width + 2.0, one.height);
    let (both, _) = draw("one two", short, 0, 0);
    // The space after "one" counts as far as the rect goes, as Apple's line boxes show.
    let fits = both.height == one.height && (one.width..=short.size.width).contains(&both.width);
    assert!(fits, "only \"one\" fits: {}x{}", both.width, both.height);
    // One letter is always drawn, even wider than the rect: cut at its edge.
    let (_, painted) = draw("W", Rect::new(0.0, 0.0, 6.0, CANVAS_HEIGHT as f64), 0, 0);
    let x = columns(&painted);
    assert!(
        !x.is_empty() && *x.last().unwrap() < 6,
        "painted past the rect: columns {x:?}"
    );
}

/// A letter the game's own font has no glyph for is measured with the
/// system font at the same point size, the way iOS draws it, not as the
/// game font's missing-glyph box.
#[own_test]
fn letter_the_game_font_lacks_is_measured_with_the_system_font() {
    let path = "/usr/share/tessdata/pdf.ttf";
    if !Path::new(path).is_file() {
        eprintln!("skipped: {path} (a nearly glyphless font) is not installed");
        return;
    }
    let loaded = load_face_from_path(path).expect("pdf.ttf parses as a font");
    let face = loaded.face;
    assert!(face.glyph_index('&').is_none(), "pdf.ttf unexpectedly has an &");
    let system = system_loaded_face(REGULAR).expect("a system font file").face;
    let share = |face: &Face, id: GlyphId| {
        20.0 * f64::from(face.glyph_hor_advance(id).unwrap_or(0)) / f64::from(face.units_per_em())
    };
    let expected = share(system, system.glyph_index('&').expect("the system font's &"));
    assert!(expected > 1.0, "the system font gives & no width");
    register_custom_font("glyphless", "glyphless", loaded);
    let style = Style {
        font: ("glyphless".into(), 20.0),
        ..Style::default()
    };
    let measured = lay_out(&Rich::plain("&", style), &Room::wide(f64::INFINITY)).width();
    unregister_custom_font("glyphless");
    let boxed = share(face, GlyphId(0));
    assert!(
        (measured - expected).abs() < 1e-2,
        "& measured {measured}, the system font's {expected} (the game font's box measures {boxed})"
    );
}

/// The clip text modes (4-7) add the glyphs to the context's clip;
/// mode 7 paints nothing itself.
#[own_test]
fn clip_text_modes_clip_to_the_glyphs() {
    let all = Rect::new(0.0, 0.0, CANVAS_WIDTH as f64, CANVAS_HEIGHT as f64);
    let fill_all = |surface: &mut Canvas| {
        let mut square = shapes::Outline::default();
        for point in [
            (0.0, 0.0),
            (CANVAS_WIDTH as f64, 0.0),
            (CANVAS_WIDTH as f64, CANVAS_HEIGHT as f64),
            (0.0, CANVAS_HEIGHT as f64),
        ] {
            square.line_to(point);
        }
        square.close();
        surface.fill_outline(&square, false);
    };
    let (_, text) = render("T", all, 0, 0, 7, |_| {});
    assert!(rows(&text).is_empty(), "mode 7 painted");
    let (_, filled) = render("T", all, 0, 0, 7, fill_all);
    let (_, drawn) = draw("T", all, 0, 0);
    let count = |grid: &[Vec<bool>]| grid.iter().flatten().filter(|&&lit| lit).count();
    assert!(
        count(&filled) > 0 && count(&filled) <= count(&drawn) + 8,
        "fill after mode 7: {} pixels, the T has {}",
        count(&filled),
        count(&drawn)
    );
    let (_, filled) = render("T", all, 0, 0, 4, fill_all);
    assert!(
        count(&filled) <= count(&drawn) + 8,
        "fill after mode 4: {} pixels",
        count(&filled)
    );
}

fn setup() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

fn system_font(size: f64) -> Id {
    let class = runtime::class_named("UIFont");
    let selector = runtime::sel("systemFontOfSize:");
    let imp = runtime::imp_for(class, selector).expect("+[UIFont systemFontOfSize:]");
    let method: extern "C" fn(Class, Sel, f64) -> Id = unsafe { std::mem::transmute(imp) };
    method(class, selector, size)
}

/// -[NSString drawInRect:withFont:lineBreakMode:alignment:] into a red-filling
/// 64x64 bitmap flipped the way cocos2d flips it before UIGraphicsPushContext.
/// Gives the size it answered and which pixels it painted (rows from the top in memory).
fn draw(text: &str, rect: Rect, mode: isize, align: isize) -> (Size, Vec<Vec<bool>>) {
    render(text, rect, mode, align, 0, |_| {})
}

/// The same with a CGTextDrawingMode, and `after` run on the context
/// before its pixels are read.
fn render(
    text: &str,
    rect: Rect,
    mode: isize,
    align: isize,
    text_mode: i32,
    after: impl FnOnce(&mut Canvas),
) -> (Size, Vec<Vec<bool>>) {
    setup();
    let context = bitmap_context_create(
        std::ptr::null_mut(),
        CANVAS_WIDTH,
        CANVAS_HEIGHT,
        8,
        0,
        space_object(Space::Rgb),
        PREMULTIPLIED_LAST,
    );
    context_translate_ctm(context, 0.0, CANVAS_HEIGHT as f64);
    context_scale_ctm(context, 1.0, -1.0);
    context_set_rgb_fill_color(context, 1.0, 0.0, 0.0, 1.0);
    locked(context).unwrap().state.text_mode = text_mode;
    graphics_push_context(context);
    let selector = runtime::sel("drawInRect:withFont:lineBreakMode:alignment:");
    let text_object = string::make(text);
    let imp =
        runtime::imp_for(text_object, selector).expect("NSString has no drawInRect:withFont:lineBreakMode:alignment:");
    let method: extern "C" fn(Id, Sel, Rect, Id, isize, isize) -> Size = unsafe { std::mem::transmute(imp) };
    let size = method(text_object, selector, rect, system_font(20.0), mode, align);
    graphics_pop_context();
    let mut surface = locked(context).unwrap();
    after(&mut surface);
    let (bytes_per_row, memory) = (surface.bytes_per_row, surface.memory().to_vec());
    let painted = (0..CANVAS_HEIGHT)
        .map(|row| {
            (0..CANVAS_WIDTH)
                .map(|x| memory[row * bytes_per_row + x * 4 + 3] > 0)
                .collect()
        })
        .collect();
    (size, painted)
}

fn rows(painted: &[Vec<bool>]) -> Vec<usize> {
    (0..CANVAS_HEIGHT)
        .filter(|&row| painted[row].iter().any(|&lit| lit))
        .collect()
}

fn columns(painted: &[Vec<bool>]) -> Vec<usize> {
    (0..CANVAS_WIDTH)
        .filter(|&x| painted.iter().any(|row| row[x]))
        .collect()
}

/// `render_with`, then the whole canvas filled (shadow off) before the
/// pixels are read.
fn render_with_after(text: &str, rect: Rect, before: impl FnOnce(&mut Canvas)) -> (Size, Vec<Vec<bool>>) {
    setup();
    let context = bitmap_context_create(
        std::ptr::null_mut(),
        CANVAS_WIDTH,
        CANVAS_HEIGHT,
        8,
        0,
        space_object(Space::Rgb),
        PREMULTIPLIED_LAST,
    );
    context_translate_ctm(context, 0.0, CANVAS_HEIGHT as f64);
    context_scale_ctm(context, 1.0, -1.0);
    context_set_rgb_fill_color(context, 1.0, 0.0, 0.0, 1.0);
    before(&mut locked(context).unwrap());
    graphics_push_context(context);
    let size = draw_string(string::make(text), rect, system_font(20.0), 0, 0, false);
    graphics_pop_context();
    let mut surface = locked(context).unwrap();
    surface.state.shadow = None;
    surface.fill_rect(Rect::new(0.0, 0.0, CANVAS_WIDTH as f64, CANVAS_HEIGHT as f64));
    let (bytes_per_row, memory) = (surface.bytes_per_row, surface.memory().to_vec());
    let painted = (0..CANVAS_HEIGHT)
        .map(|row| {
            (0..CANVAS_WIDTH)
                .map(|x| memory[row * bytes_per_row + x * 4 + 3] > 0)
                .collect()
        })
        .collect();
    (size, painted)
}

/// `draw` with `before` run on the context first.
fn render_with(text: &str, rect: Rect, before: impl FnOnce(&mut Canvas)) -> (Size, Vec<Vec<bool>>) {
    setup();
    let context = bitmap_context_create(
        std::ptr::null_mut(),
        CANVAS_WIDTH,
        CANVAS_HEIGHT,
        8,
        0,
        space_object(Space::Rgb),
        PREMULTIPLIED_LAST,
    );
    context_translate_ctm(context, 0.0, CANVAS_HEIGHT as f64);
    context_scale_ctm(context, 1.0, -1.0);
    context_set_rgb_fill_color(context, 1.0, 0.0, 0.0, 1.0);
    before(&mut locked(context).unwrap());
    graphics_push_context(context);
    let size = draw_string(string::make(text), rect, system_font(20.0), 0, 0, false);
    graphics_pop_context();
    let mut surface = locked(context).unwrap();
    let (bytes_per_row, memory) = (surface.bytes_per_row, surface.memory().to_vec());
    let painted = (0..CANVAS_HEIGHT)
        .map(|row| {
            (0..CANVAS_WIDTH)
                .map(|x| memory[row * bytes_per_row + x * 4 + 3] > 0)
                .collect()
        })
        .collect();
    (size, painted)
}

fn look(text: &str, size: (f64, f64)) -> TextLook {
    TextLook {
        text: text.into(),
        font: ("Helvetica".into(), 20.0),
        color: [1.0, 1.0, 1.0, 1.0],
        shadow: None,
        alignment: 0,
        line_break: TAIL_TRUNCATION,
        lines: 1,
        size,
        minimum_font_size: None,
        rich: None,
    }
}

/// Straight RGBA pixels of a look drawn at a scale.
fn drawn(look: &TextLook, scale: f64) -> (usize, usize, Vec<u8>) {
    setup();
    draw_look(look, scale).expect("drawn")
}

/// The painted pixels' bounds (left, top, right, bottom) for pixels `pick` chooses.
fn bounds(width: usize, pixels: &[u8], pick: impl Fn(&[u8]) -> bool) -> Option<(usize, usize, usize, usize)> {
    let found: Vec<(usize, usize)> = pixels
        .chunks(4)
        .enumerate()
        .filter(|(_, pixel)| pick(pixel))
        .map(|(i, _)| (i % width, i / width))
        .collect();
    let columns = found.iter().map(|point| point.0);
    let rows = found.iter().map(|point| point.1);
    Some((columns.clone().min()?, rows.clone().min()?, columns.max()?, rows.max()?))
}

/// The PNG file a label draws (the serial and parallel paths both use it).
fn label_png(look: &TextLook, scale: f64) -> Option<String> {
    draw_look(look, scale)
        .and_then(|(width, height, rgba)| encode_png(width, height, &rgba, true))
        .and_then(|bytes| write_png_file(&format!("text \"{}\"", look.text), &bytes))
}
