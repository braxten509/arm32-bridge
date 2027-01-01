//! Least-recently-used snapshot cache for `-[CALayer renderInContext:]`.
//!
//! Used by `super::render_layer` to skip redrawing an unchanged layer tree when a game
//! snapshots the same view repeatedly into a fresh zeroed canvas with matching graphics state.
//!
//! Uses `super::gather` (so every input the drawer reads is covered by the fingerprint),
//! `crate::apple::graphics::geometry`, `crate::apple_objects::runtime::Id`, and `super::super`.
//!
//! Main parts, in order: cache budget constants, `Print` fingerprint builder, `Kept`/`Shelf`
//! cache storage, cache lookup and insert functions, and tree/look/after fingerprint builders.

use std::sync::Arc;
use std::sync::Mutex;

use super::super::{
    canvas, Area, Bitmap, Canvas, GraphicsState, Palette, Shadow, ShownImage, Space, StrokeStyle, TextLook,
};
use super::gather::{gather, gather_after, placement, After, GradientLook, Look, Own, ShapeLook};
use crate::apple::graphics::geometry::{Point, Rect, Transform};
use crate::apple_objects::runtime::Id;

/// Maximum number of kept layer snapshots held in the LRU shelf at once.
const MOST_KEPT: usize = 8;
/// Maximum total memory (bytes) held across all kept snapshots and their referenced bitmaps.
const MOST_KEPT_BYTES: usize = 48 << 20;
/// Largest single snapshot (bytes) eligible to be stored in the cache.
const MOST_ONE_KEPT_BYTES: usize = 16 << 20;
/// Maximum recursion depth matching `draw::draw_layer`.
const MAX_LAYER_DEPTH: usize = 64;

static SHELF: Mutex<Shelf> = Mutex::new(Shelf {
    kept: Vec::new(),
    clock: 0,
});

#[cfg(feature = "own_tests")]
thread_local! {
    /// Tests keep pictures per thread so parallel tests do not evict each other's entries.
    static SHELF_HERE: std::cell::RefCell<Shelf> = std::cell::RefCell::new(Shelf::default());
    /// Snapshots served from a kept picture on this thread.
    pub(super) static KEPT_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Snapshots newly stored in the shelf on this thread.
    pub(super) static KEPT_STORED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: draw the ordinary way with cache lookup and storage disabled.
    pub(super) static KEEP_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Fingerprint of everything a layer tree draw reads, plus references to its bitmaps.
///
/// Floats are recorded by their raw bit patterns and bitmaps by pointer address. Holding
/// each `Arc<Bitmap>` while the print lives prevents another bitmap from reusing that address.
#[derive(Default)]
pub(super) struct Print {
    words: Vec<u64>,
    held: Vec<Arc<Bitmap>>,
}

impl Print {
    fn word(&mut self, value: u64) {
        self.words.push(value);
    }

    fn count(&mut self, value: usize) {
        self.word(value as u64);
    }

    fn signed(&mut self, value: i64) {
        self.word(value as u64);
    }

    fn float(&mut self, value: f64) {
        self.word(value.to_bits());
    }

    fn flag(&mut self, value: bool) {
        self.word(value as u64);
    }

    fn text(&mut self, text: &str) {
        self.count(text.len());
        for chunk in text.as_bytes().chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.word(u64::from_le_bytes(word));
        }
    }

    fn rgba(&mut self, color: [f64; 4]) {
        color.into_iter().for_each(|channel| self.float(channel));
    }

    fn some_rgba(&mut self, color: Option<[f64; 4]>) {
        self.flag(color.is_some());
        if let Some(rgba) = color {
            self.rgba(rgba);
        }
    }

    fn point(&mut self, point: Point) {
        self.float(point.x);
        self.float(point.y);
    }

    fn rect(&mut self, rect: Rect) {
        self.point(rect.origin);
        self.float(rect.size.width);
        self.float(rect.size.height);
    }

    fn transform(&mut self, transform: Transform) {
        [
            transform.a,
            transform.b,
            transform.c,
            transform.d,
            transform.tx,
            transform.ty,
        ]
        .into_iter()
        .for_each(|entry| self.float(entry));
    }

    fn bitmap(&mut self, bitmap: Option<&Arc<Bitmap>>) {
        self.word(bitmap.map_or(0, |pixels| Arc::as_ptr(pixels) as u64));
        self.held.extend(bitmap.cloned());
    }

    /// Returns total pixel-buffer memory held by the bitmaps referenced in this print.
    fn held_bytes(&self) -> usize {
        self.held.iter().map(|pixels| pixels.data.len()).sum()
    }
}

struct Kept {
    key: Vec<u64>,
    print: Print,
    bytes: Vec<u8>,
    used: u64,
}

impl Kept {
    fn cost(&self) -> usize {
        self.bytes.len() + self.print.held_bytes() + 8 * (self.key.len() + self.print.words.len())
    }
}

#[derive(Default)]
struct Shelf {
    kept: Vec<Kept>,
    clock: u64,
}

/// Computes the canvas key and tree fingerprint when caching is allowed, or explains why not.
pub(super) fn keep_plan(context: Id, layer: Id) -> Result<(Vec<u64>, Print), String> {
    #[cfg(feature = "own_tests")]
    if KEEP_OFF.with(|off| off.get()) {
        return Err("off".into());
    }
    let key = {
        let canvas_guard = canvas("-[CALayer renderInContext:]", context).ok_or("no canvas")?;
        canvas_key(&canvas_guard)?
    };
    let mut print = Print::default();
    print_tree(layer, 0, &mut print)?;
    Ok((key, print))
}

/// Copies a kept snapshot matching `key` and `print` into `context`, returning whether one hit.
pub(super) fn take_kept(context: Id, key: &[u64], print: &Print) -> bool {
    with_shelf(|shelf| {
        shelf.clock += 1;
        let clock = shelf.clock;
        let Some(found) = shelf
            .kept
            .iter_mut()
            .find(|entry| entry.key == key && entry.print.words == print.words)
        else {
            return false;
        };
        let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) else {
            return false;
        };
        let memory = canvas_guard.memory();
        if memory.len() != found.bytes.len() {
            return false;
        }
        memory.copy_from_slice(&found.bytes);
        found.used = clock;
        #[cfg(feature = "own_tests")]
        KEPT_HITS.with(|hits_cell| hits_cell.set(hits_cell.get() + 1));
        true
    })
}

/// Stores the drawn canvas bytes if the tree did not mutate during drawing, returning log text.
pub(super) fn keep(context: Id, layer: Id, key: Vec<u64>, print: Print) -> String {
    let mut again = Print::default();
    if print_tree(layer, 0, &mut again).is_err() || again.words != print.words {
        return "drawn, not kept: the tree changed while drawn".into();
    }
    let Some(bytes) =
        canvas("-[CALayer renderInContext:]", context).map(|mut canvas_guard| canvas_guard.memory().to_vec())
    else {
        return "drawn, not kept: no canvas".into();
    };
    let mut kept = Kept {
        key,
        print,
        bytes,
        used: 0,
    };
    if kept.cost() > MOST_ONE_KEPT_BYTES {
        return format!("drawn, not kept: {} bytes is too big", kept.cost());
    }
    with_shelf(|shelf| {
        shelf.clock += 1;
        kept.used = shelf.clock;
        // Another thread may have kept the same snapshot meanwhile.
        shelf
            .kept
            .retain(|entry| !(entry.key == kept.key && entry.print.words == kept.print.words));
        shelf.kept.push(kept);
        while shelf.kept.len() > MOST_KEPT || shelf.kept.iter().map(Kept::cost).sum::<usize>() > MOST_KEPT_BYTES {
            let oldest = (0..shelf.kept.len())
                .min_by_key(|&i| shelf.kept[i].used)
                .expect("one kept");
            shelf.kept.remove(oldest);
        }
    });
    #[cfg(feature = "own_tests")]
    KEPT_STORED.with(|stored_cell| stored_cell.set(stored_cell.get() + 1));
    "drawn, kept".into()
}

fn with_shelf<ResultType>(action: impl FnOnce(&mut Shelf) -> ResultType) -> ResultType {
    #[cfg(feature = "own_tests")]
    if crate::own_tests::running() {
        return SHELF_HERE.with(|shelf| action(&mut shelf.borrow_mut()));
    }
    action(&mut SHELF.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

/// Fingerprints the canvas format and graphics state when it is blank and safe to cache.
///
/// Rejects closed canvases, open transparency layers, active paths, active clips, and any
/// canvas that already has non-zero pixel bytes written to it.
fn canvas_key(canvas_ref: &Canvas) -> Result<Vec<u64>, &'static str> {
    let Canvas {
        width,
        height,
        bits_per_component,
        bits_per_pixel,
        bytes_per_row,
        info,
        space,
        color_space: _,
        layout,
        data,
        owned: _,
        state,
        saved: _,
        path,
        text_matrix: _,
        layers,
        cover,
        tile: _,
    } = canvas_ref;
    if data.is_null() {
        return Err("a closed canvas");
    }
    if !layers.is_empty() || cover.is_some() {
        return Err("inside a transparency layer");
    }
    // Any point gives an area at least two pixels wide.
    if canvas_ref.outline_area(path, false) != Area::NONE {
        return Err("a path is being built");
    }
    let GraphicsState {
        ctm,
        fill,
        alpha,
        stroke,
        line_width,
        fill_space,
        stroke_space,
        blend_mode,
        clip,
        text_mode,
        shadow,
        line_cap,
        line_join,
        miter_limit,
        dash,
        tiles,
        pattern_phase,
        tint_spaces,
    } = state;
    if clip.is_some() {
        return Err("a clip is set");
    }
    // A pattern's tile is not printed.
    if tiles.iter().any(Option::is_some) {
        return Err("a pattern is set");
    }
    let bytes = unsafe { std::slice::from_raw_parts(*data, bytes_per_row * height) };
    if !bytes
        .chunks(4096)
        .all(|chunk| chunk.iter().fold(0u8, |all, &byte| all | byte) == 0)
    {
        return Err("the canvas is drawn on");
    }
    let mut print = Print::default();
    for metric in [
        *width,
        *height,
        *bits_per_component,
        *bits_per_pixel,
        *bytes_per_row,
        *info as usize,
    ] {
        print.count(metric);
    }
    let mut record_space = |color_space: &Space| match color_space {
        Space::Rgb => print.word(1),
        Space::Gray => print.word(2),
        Space::None => print.word(3),
        // Models are kept for the run too.
        Space::Managed(model) => {
            print.word(5);
            print.count(*model as *const _ as usize);
        }
        // Palettes are kept for the run (`palette_ref`): never freed.
        Space::Indexed(palette) => {
            print.word(4);
            print.count(*palette as *const Palette as usize);
        }
    };
    record_space(space);
    record_space(fill_space);
    record_space(stroke_space);
    record_space(&tint_spaces[0]);
    record_space(&tint_spaces[1]);
    print.text(&format!("{layout:?}"));
    print.transform(*ctm);
    print.rgba(*fill);
    print.float(*alpha);
    print.rgba(*stroke);
    print.float(*line_width);
    print.signed(*blend_mode as i64);
    print.signed(*text_mode as i64);
    print.flag(shadow.is_some());
    if let Some(Shadow { offset, blur, color }) = shadow {
        print.float(offset.0);
        print.float(offset.1);
        print.float(*blur);
        print.rgba(*color);
    }
    print.float(pattern_phase.width);
    print.float(pattern_phase.height);
    print.signed(*line_cap as i64);
    print.signed(*line_join as i64);
    print.float(*miter_limit);
    print.flag(dash.is_some());
    if let Some(dash) = dash {
        print.float(dash.0);
        print.count(dash.1.len());
        dash.1.iter().for_each(|&length| print.float(length));
    }
    Ok(print.words)
}

/// Fingerprints `layer` and its descendants in exact `draw_layer` traversal order.
///
/// Fails if any layer runs game-supplied drawing code or contains an ambiguous shape path.
fn print_tree(layer: Id, depth: usize, print: &mut Print) -> Result<(), String> {
    if depth > MAX_LAYER_DEPTH {
        print.word(2);
        return Ok(());
    }
    let Some(look) = gather(layer) else {
        print.word(0);
        return Ok(());
    };
    print.word(1);
    print_look(&look, print)?;
    let after = gather_after(layer, look.bounds);
    print_after(&after, print)?;
    print.count(after.children.len());
    for &child in &after.children {
        print.transform(placement(child));
        print_tree(child, depth + 1, print)?;
    }
    Ok(())
}

/// Records every field of `look` (destructured explicitly so no new field can be missed).
fn print_look(look: &Look, print: &mut Print) -> Result<(), String> {
    let Look {
        opacity,
        bounds,
        corner_radius,
        square_corners,
        border,
        shadow,
        masks,
        background,
        pattern,
        own,
    } = look;
    print.float(*pattern as f64);
    print.float(*opacity);
    print.rect(*bounds);
    print.float(*corner_radius);
    print.float(f64::from(*square_corners));
    print.flag(border.is_some());
    if let Some((color, width)) = border {
        print.rgba(*color);
        print.float(*width);
    }
    print.flag(shadow.is_some());
    if let Some((color, radius, (x, y))) = shadow {
        print.rgba(*color);
        print.float(*radius);
        print.float(*x);
        print.float(*y);
    }
    print.flag(*masks);
    print.some_rgba(*background);
    match own {
        Own::Picture(bitmap) => {
            print.word(1);
            print.bitmap(bitmap.as_ref());
        }
        Own::Stretched(bitmap, parts) => {
            print.word(3);
            print.bitmap(Some(bitmap));
            print.count(parts.len());
            for (into, from) in parts {
                for number in [into.origin.x, into.origin.y, into.size.width, into.size.height] {
                    print.float(number);
                }
                for &pixels in from {
                    print.count(pixels);
                }
            }
        }
        Own::Itself { game: true } => return Err("a layer draws itself in game code".into()),
        Own::Itself { game: false } => print.word(2),
    }
    Ok(())
}

/// Records every field of `after` except child details (visited individually by `print_tree`).
fn print_after(after: &After, print: &mut Print) -> Result<(), String> {
    let After {
        gradient,
        shape,
        picture,
        label,
        pieces,
        copies,
        step,
        inner,
        children,
    } = after;
    print.flag(gradient.is_some());
    if let Some(GradientLook { stops, start, end }) = gradient {
        print.count(stops.len());
        for &(at, color) in stops {
            print.float(at);
            print.rgba(color);
        }
        print.point(*start);
        print.point(*end);
    }
    print.flag(shape.is_some());
    if let Some(ShapeLook {
        path: _,
        figures,
        fill,
        stroke,
        style,
        even_odd,
    }) = shape
    {
        // The path by its points (it may be changed in place). A closed
        // figure lists its start again at its end: an open one ending where
        // it began cannot be told from it, and they fill and stroke apart.
        print.count(figures.len());
        for figure in figures {
            if figure.len() >= 2
                && figure.first().map(|point| (point.x.to_bits(), point.y.to_bits()))
                    == figure.last().map(|point| (point.x.to_bits(), point.y.to_bits()))
            {
                return Err("a shape's path can't be told apart".into());
            }
            print.count(figure.len());
            figure.iter().for_each(|&point| print.point(point));
        }
        print.some_rgba(*fill);
        print.some_rgba(*stroke);
        let StrokeStyle {
            width,
            cap,
            join,
            miter_limit,
            dash,
        } = style;
        print.float(*width);
        print.signed(*cap as i64);
        print.signed(*join as i64);
        print.float(*miter_limit);
        print.flag(dash.is_some());
        if let Some((phase, lengths)) = dash {
            print.float(*phase);
            print.count(lengths.len());
            lengths.iter().for_each(|&length| print.float(length));
        }
        print.flag(*even_odd);
    }
    print.flag(picture.is_some());
    if let Some((
        ShownImage {
            bitmap,
            orientation,
            caps,
            scale,
            tile,
        },
        rect,
    )) = picture
    {
        print.bitmap(Some(bitmap));
        print.signed(*orientation);
        print.flag(caps.is_some());
        if let Some(caps) = caps {
            caps.iter().for_each(|&inset| print.float(inset));
        }
        print.float(*scale);
        print.flag(*tile);
        print.rect(*rect);
    }
    print.flag(label.is_some());
    if let Some((
        TextLook {
            text,
            font,
            color,
            shadow,
            alignment,
            line_break,
            lines,
            size,
            minimum_font_size,
            rich,
        },
        rect,
    )) = label
    {
        print.text(text);
        print.text(&font.0);
        print.float(font.1);
        print.rgba(*color);
        print.flag(shadow.is_some());
        if let Some((color, (x, y))) = shadow {
            print.rgba(*color);
            print.float(*x);
            print.float(*y);
        }
        print.signed(*alignment as i64);
        print.signed(*line_break as i64);
        print.signed(*lines as i64);
        print.float(size.0);
        print.float(size.1);
        print.flag(minimum_font_size.is_some());
        if let Some(minimum) = minimum_font_size {
            print.float(*minimum);
        }
        print.flag(rich.is_some());
        if let Some(rich) = rich {
            print.count(rich.stamp as usize);
        }
        print.rect(*rect);
    }
    print.count(pieces.len());
    for piece in pieces {
        print.text(&format!("{piece:?}"));
    }
    print.count(*copies);
    print.transform(*step);
    print.transform(*inner);
    let _ = children;
    Ok(())
}
