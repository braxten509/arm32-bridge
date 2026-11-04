//! -[CALayer renderInContext:]: a layer and everything inside it drawn into
//! a context, in the layer's own space (the context's user space is the
//! layer's: a scrolled layer's bounds origin is not moved to 0, 0), as Core
//! Animation renders it.
//!
//! Drawn: background colours (round corners too), a layer's contents
//! picture (stretched over its bounds) or else its own -drawInContext:,
//! gradient layers, shape layers, picture views' images (stretchable ones
//! in nine parts; a button's parts are such views), label text, borders on
//! top, replicator copies; each layer placed by its position, anchor point,
//! bounds and transform and its superlayer's sublayerTransform, in its
//! superlayer's list order (zPosition only orders the screen), clipped
//! (round corners too) where it masks to its bounds. A layer that is see-
//! through or casts a shadow is drawn whole in a transparency layer, then
//! put down with its opacity and shadow. Not drawn here: masks (Apple
//! doesn't either).
//!
//! Kept pictures: a game may snapshot the same unchanged view again and
//! again (a card drawn into a texture on every spell). When the tree is
//! drawn into a canvas that is still all zero bytes, with a graphics state
//! that can be matched, the result is kept (a few, least recently used out)
//! under the canvas's format and state and a print of everything the
//! drawing reads, layer by layer (`gather` / `gather_after` read it, the
//! drawing uses only what they read, `print_look` / `print_after` print all
//! of it). The same canvas and print again: the kept bytes are copied in
//! instead of drawing. A tree any of whose layers runs the game's own
//! drawing is never kept.

use super::*;
use crate::fw::layers::{self, Child};
use std::sync::{Arc, Mutex};

pub fn render_layer(context: Id, layer: Id) {
    if layer == 0 || canvas("-[CALayer renderInContext:]", context).is_none() {
        return;
    }
    // Core Animation lays the tree out first: a view never shown (a card
    // made just for its picture) adds its parts in -layoutSubviews.
    let view = layers::view_of(layer);
    if view != 0 {
        runtime::send(view, "layoutIfNeeded", &[]);
        crate::fw::uikit::display_tree(view);
    }
    let began = std::time::Instant::now();
    let (cpu_began, waited_before) = (thread_cpu(), crate::fw::workers::WAITED.with(|w| w.get()));
    let plan = keep_plan(context, layer);
    let how = if matches!(&plan, Ok((key, print)) if take_kept(context, key, print)) {
        "kept picture used".to_string()
    } else {
        context_save_gstate(context);
        draw_layer(context, layer, 0);
        context_restore_gstate(context);
        match plan {
            Ok((key, print)) => keep(context, layer, key, print),
            Err(why) => format!("drawn, not kept: {why}"),
        }
    };
    // IOS_DRAW_LOG=1: what each snapshot drew and how long it took.
    if draw_log() {
        let class = { let rt = lock(); rt.class_name(rt.class_of(if view != 0 { view } else { layer })) };
        let size = canvas("-[CALayer renderInContext:]", context).map(|c| (c.width, c.height));
        let waited = crate::fw::workers::WAITED.with(|w| w.get()) - waited_before;
        crate::log!(
            "snapshot of {class} {:?} into {size:?} in {:.1} ms ({:.1} ms working here, {:.1} ms waiting for other cores; {how})",
            layers::bounds(layer),
            began.elapsed().as_secs_f64() * 1000.0,
            (thread_cpu() - cpu_began).as_secs_f64() * 1000.0,
            waited.as_secs_f64() * 1000.0
        );
    }
}

// ----- kept pictures -----

/// The most pictures kept, and the most bytes they (and the pictures their
/// prints hold) may take; a bigger one alone isn't kept.
const MOST_KEPT: usize = 8;
const MOST_KEPT_BYTES: usize = 48 << 20;
const MOST_ONE_KEPT_BYTES: usize = 16 << 20;

/// What a drawing read, as words (floats by their bits), and the pictures
/// it names by address: held while the print lives, so no other picture
/// can come to have the same address (a picture's pixels never change).
#[derive(Default)]
struct Print {
    words: Vec<u64>,
    held: Vec<Arc<Bitmap>>,
}

impl Print {
    fn u(&mut self, value: u64) {
        self.words.push(value);
    }

    fn n(&mut self, value: usize) {
        self.u(value as u64);
    }

    fn i(&mut self, value: i64) {
        self.u(value as u64);
    }

    fn f(&mut self, value: f64) {
        self.u(value.to_bits());
    }

    fn b(&mut self, value: bool) {
        self.u(value as u64);
    }

    fn s(&mut self, text: &str) {
        self.n(text.len());
        for chunk in text.as_bytes().chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.u(u64::from_le_bytes(word));
        }
    }

    fn rgba(&mut self, c: [f64; 4]) {
        c.into_iter().for_each(|v| self.f(v));
    }

    fn some_rgba(&mut self, c: Option<[f64; 4]>) {
        self.b(c.is_some());
        if let Some(c) = c {
            self.rgba(c);
        }
    }

    fn point(&mut self, p: Point) {
        self.f(p.x);
        self.f(p.y);
    }

    fn rect(&mut self, r: Rect) {
        self.point(r.origin);
        self.f(r.size.width);
        self.f(r.size.height);
    }

    fn transform(&mut self, t: Transform) {
        let Transform { a, b, c, d, tx, ty } = t;
        [a, b, c, d, tx, ty].into_iter().for_each(|v| self.f(v));
    }

    fn bitmap(&mut self, bitmap: Option<&Arc<Bitmap>>) {
        self.u(bitmap.map_or(0, |b| Arc::as_ptr(b) as u64));
        self.held.extend(bitmap.cloned());
    }

    /// How much memory the pictures it holds take.
    fn held_bytes(&self) -> usize {
        self.held.iter().map(|b| b.data.len()).sum()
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

#[cfg(not(test))]
static SHELF: Mutex<Shelf> = Mutex::new(Shelf { kept: Vec::new(), clock: 0 });

#[cfg(test)]
thread_local! {
    /// Tests keep pictures per thread, so tests running side by side don't
    /// push each other's out.
    static SHELF: std::cell::RefCell<Shelf> = std::cell::RefCell::new(Shelf::default());
    /// Snapshots taken from a kept picture / kept, on this thread.
    static KEPT_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static KEPT_STORED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: draw the ordinary way, nothing looked up or kept.
    static KEEP_OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn with_shelf<R>(f: impl FnOnce(&mut Shelf) -> R) -> R {
    #[cfg(not(test))]
    return f(&mut SHELF.lock().unwrap_or_else(|e| e.into_inner()));
    #[cfg(test)]
    return SHELF.with(|shelf| f(&mut shelf.borrow_mut()));
}

/// The canvas's key and the tree's print when the result may be kept or
/// taken from a kept one; else why not.
fn keep_plan(context: Id, layer: Id) -> Result<(Vec<u64>, Print), String> {
    #[cfg(test)]
    if KEEP_OFF.with(|off| off.get()) {
        return Err("off".into());
    }
    let key = {
        let c = canvas("-[CALayer renderInContext:]", context).ok_or("no canvas")?;
        canvas_key(&c)?
    };
    let mut print = Print::default();
    print_tree(layer, 0, &mut print)?;
    Ok((key, print))
}

/// What drawing on the canvas depends on, besides the tree: its format and
/// its whole graphics state (all but the saved states, which the drawing
/// only pushes and pops); why not when drawing could depend on more, or
/// leave the canvas otherwise than a kept picture does: pixels already
/// there, a clip, an open transparency layer (or its kept coverage), or a
/// path being built (moved and moved back by transparency layers).
fn canvas_key(c: &Canvas) -> Result<Vec<u64>, &'static str> {
    let Canvas { width, height, bits_per_pixel, bytes_per_row, info, space, layout, data, owned: _, state, saved: _, path, layers, cover } = c;
    if data.is_null() {
        return Err("a closed canvas");
    }
    if !layers.is_empty() || cover.is_some() {
        return Err("inside a transparency layer");
    }
    // (Any point gives an area at least two pixels wide.)
    if c.outline_area(path, false) != Area::NONE {
        return Err("a path is being built");
    }
    let GraphicsState { ctm, fill, alpha, stroke, line_width, fill_space, stroke_space, blend_mode, clip, text_mode, shadow, line_cap, line_join, miter_limit, dash } = state;
    if clip.is_some() {
        return Err("a clip is set");
    }
    let bytes = unsafe { std::slice::from_raw_parts(*data, bytes_per_row * height) };
    if !bytes.chunks(4096).all(|chunk| chunk.iter().fold(0u8, |all, &b| all | b) == 0) {
        return Err("the canvas is drawn on");
    }
    let mut p = Print::default();
    for n in [*width, *height, *bits_per_pixel, *bytes_per_row, *info as usize] {
        p.n(n);
    }
    let mut space_of = |space: &Space| match space {
        Space::Rgb => p.u(1),
        Space::Gray => p.u(2),
        Space::None => p.u(3),
        // Palettes are kept for the run (`palette_ref`): never freed.
        Space::Indexed(palette) => {
            p.u(4);
            p.n(*palette as *const Palette as usize);
        }
    };
    space_of(space);
    space_of(fill_space);
    space_of(stroke_space);
    p.s(&format!("{layout:?}"));
    p.transform(*ctm);
    p.rgba(*fill);
    p.f(*alpha);
    p.rgba(*stroke);
    p.f(*line_width);
    p.i(*blend_mode as i64);
    p.i(*text_mode as i64);
    p.b(shadow.is_some());
    if let Some(Shadow { offset, blur, color }) = shadow {
        p.f(offset.0);
        p.f(offset.1);
        p.f(*blur);
        p.rgba(*color);
    }
    p.i(*line_cap as i64);
    p.i(*line_join as i64);
    p.f(*miter_limit);
    p.b(dash.is_some());
    if let Some(dash) = dash {
        p.f(dash.0);
        p.n(dash.1.len());
        dash.1.iter().for_each(|&v| p.f(v));
    }
    Ok(p.words)
}

/// Copies a kept picture of this canvas and tree into the canvas, if one is kept.
fn take_kept(context: Id, key: &[u64], print: &Print) -> bool {
    with_shelf(|shelf| {
        shelf.clock += 1;
        let clock = shelf.clock;
        let Some(found) = shelf.kept.iter_mut().find(|k| k.key == key && k.print.words == print.words) else { return false };
        let Some(mut c) = canvas("-[CALayer renderInContext:]", context) else { return false };
        let memory = c.memory();
        if memory.len() != found.bytes.len() {
            return false;
        }
        memory.copy_from_slice(&found.bytes);
        found.used = clock;
        #[cfg(test)]
        KEPT_HITS.with(|n| n.set(n.get() + 1));
        true
    })
}

/// Keeps what was just drawn (the log's words for what happened): only if
/// the tree still prints the same (nothing changed it while it was drawn).
fn keep(context: Id, layer: Id, key: Vec<u64>, print: Print) -> String {
    let mut again = Print::default();
    if print_tree(layer, 0, &mut again).is_err() || again.words != print.words {
        return "drawn, not kept: the tree changed while drawn".into();
    }
    let Some(bytes) = canvas("-[CALayer renderInContext:]", context).map(|mut c| c.memory().to_vec()) else { return "drawn, not kept: no canvas".into() };
    let mut kept = Kept { key, print, bytes, used: 0 };
    if kept.cost() > MOST_ONE_KEPT_BYTES {
        return format!("drawn, not kept: {} bytes is too big", kept.cost());
    }
    with_shelf(|shelf| {
        shelf.clock += 1;
        kept.used = shelf.clock;
        // (Another thread may have kept the same one meanwhile.)
        shelf.kept.retain(|k| !(k.key == kept.key && k.print.words == kept.print.words));
        shelf.kept.push(kept);
        while shelf.kept.len() > MOST_KEPT || shelf.kept.iter().map(Kept::cost).sum::<usize>() > MOST_KEPT_BYTES {
            let oldest = (0..shelf.kept.len()).min_by_key(|&i| shelf.kept[i].used).expect("one kept");
            shelf.kept.remove(oldest);
        }
    });
    #[cfg(test)]
    KEPT_STORED.with(|n| n.set(n.get() + 1));
    "drawn, kept".into()
}

/// Prints `layer` and what is inside it as `draw_layer` draws it (same
/// stops, same reads); why not when a layer runs the game's own drawing or
/// its print couldn't tell two different drawings apart.
fn print_tree(layer: Id, depth: usize, p: &mut Print) -> Result<(), String> {
    if depth > 64 {
        p.u(2);
        return Ok(());
    }
    let Some(look) = gather(layer) else {
        p.u(0);
        return Ok(());
    };
    p.u(1);
    print_look(&look, p)?;
    let after = gather_after(layer, look.bounds);
    print_after(&after, p)?;
    p.n(after.children.len());
    for &child in &after.children {
        p.transform(placement(child));
        print_tree(child, depth + 1, p)?;
    }
    Ok(())
}

/// Every field of `look` (named one by one, so a new field can't be missed).
fn print_look(look: &Look, p: &mut Print) -> Result<(), String> {
    let Look { opacity, bounds, corner_radius, border, shadow, masks, background, own } = look;
    p.f(*opacity);
    p.rect(*bounds);
    p.f(*corner_radius);
    p.b(border.is_some());
    if let Some((color, width)) = border {
        p.rgba(*color);
        p.f(*width);
    }
    p.b(shadow.is_some());
    if let Some((color, radius, (x, y))) = shadow {
        p.rgba(*color);
        p.f(*radius);
        p.f(*x);
        p.f(*y);
    }
    p.b(*masks);
    p.some_rgba(*background);
    match own {
        Own::Picture(bitmap) => {
            p.u(1);
            p.bitmap(bitmap.as_ref());
        }
        Own::Itself { game: true } => return Err("a layer draws itself in game code".into()),
        Own::Itself { game: false } => p.u(2),
    }
    Ok(())
}

/// Every field of `after`, the children's list only by its length (they
/// are printed one by one by `print_tree`).
fn print_after(after: &After, p: &mut Print) -> Result<(), String> {
    let After { gradient, shape, picture, label, copies, step, inner, children } = after;
    p.b(gradient.is_some());
    if let Some(GradientLook { stops, start, end }) = gradient {
        p.n(stops.len());
        for &(at, color) in stops {
            p.f(at);
            p.rgba(color);
        }
        p.point(*start);
        p.point(*end);
    }
    p.b(shape.is_some());
    if let Some(ShapeLook { path: _, figures, fill, stroke, style, even_odd }) = shape {
        // The path by its points (it may be changed in place). A closed
        // figure lists its start again at its end: an open one ending where
        // it began can't be told from it, and they fill and stroke apart.
        p.n(figures.len());
        for figure in figures {
            if figure.len() >= 2 && figure.first().map(|q| (q.x.to_bits(), q.y.to_bits())) == figure.last().map(|q| (q.x.to_bits(), q.y.to_bits())) {
                return Err("a shape's path can't be told apart".into());
            }
            p.n(figure.len());
            figure.iter().for_each(|&q| p.point(q));
        }
        p.some_rgba(*fill);
        p.some_rgba(*stroke);
        let StrokeStyle { width, cap, join, miter_limit, dash } = style;
        p.f(*width);
        p.i(*cap as i64);
        p.i(*join as i64);
        p.f(*miter_limit);
        p.b(dash.is_some());
        if let Some((phase, lengths)) = dash {
            p.f(*phase);
            p.n(lengths.len());
            lengths.iter().for_each(|&v| p.f(v));
        }
        p.b(*even_odd);
    }
    p.b(picture.is_some());
    if let Some((ShownImage { bitmap, orientation, caps, scale, tile }, rect)) = picture {
        p.bitmap(Some(bitmap));
        p.i(*orientation);
        p.b(caps.is_some());
        if let Some(caps) = caps {
            caps.iter().for_each(|&v| p.f(v));
        }
        p.f(*scale);
        p.b(*tile);
        p.rect(*rect);
    }
    p.b(label.is_some());
    if let Some((TextLook { text, font, color, shadow, alignment, line_break, lines, size, minimum_font_size }, rect)) = label {
        p.s(text);
        p.s(&font.0);
        p.f(font.1);
        p.rgba(*color);
        p.b(shadow.is_some());
        if let Some((color, (x, y))) = shadow {
            p.rgba(*color);
            p.f(*x);
            p.f(*y);
        }
        p.i(*alignment as i64);
        p.i(*line_break as i64);
        p.i(*lines as i64);
        p.f(size.0);
        p.f(size.1);
        p.b(minimum_font_size.is_some());
        if let Some(v) = minimum_font_size {
            p.f(*v);
        }
        p.rect(*rect);
    }
    p.n(*copies);
    p.transform(*step);
    p.transform(*inner);
    let _ = children;
    Ok(())
}

/// Whether drawing a layer with no contents runs code other than our own
/// CALayer -drawInContext:, which only asks a delegate that answers
/// -drawLayer:inContext: (none of ours does).
fn game_draws(layer: Id) -> bool {
    let sel = runtime::sel("drawInContext:");
    let calayer = runtime::class_named("CALayer");
    let default = if calayer == 0 { None } else { lock().lookup(calayer, sel) };
    let delegate = uikit::property_get(layer, "delegate").unwrap_or(0) as Id;
    match (runtime::imp_for(layer, sel), default) {
        (Some(imp), Some(default)) if imp == default && is_own_code(imp) => delegate != 0 && runtime::responds(delegate, "drawLayer:inContext:"),
        _ => true,
    }
}

/// Whether `imp` is our own Rust code: in our own program (not the game's
/// code, which our loader maps itself) and not the trampoline a 32-bit
/// game's methods go through.
fn is_own_code(imp: usize) -> bool {
    static LAST: Mutex<(usize, bool)> = Mutex::new((0, false));
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.0 == imp && imp != 0 {
        return last.1;
    }
    let base = |address: usize| {
        let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
        (unsafe { libc::dladdr(address as *const _, &mut info) } != 0).then_some(info.dli_fbase as usize).filter(|&b| b != 0)
    };
    let own = imp != crate::guest32::objc::mirror::trampoline_address() && base(imp).is_some() && base(imp) == base(render_layer as usize);
    *last = (imp, own);
    own
}

fn is_kind(object: Id, name: &str) -> bool {
    let class = runtime::class_named(name);
    let rt = lock();
    object != 0 && class != 0 && rt.is_subclass(rt.class_of(object), class)
}

/// The layers drawn inside `layer`, back to front: a view's subviews'
/// layers with the layers the game added among them, in their list's
/// order (-[CALayer _renderSublayersInContext:] doesn't sort by zPosition).
fn children(layer: Id) -> Vec<Id> {
    let mut list: Vec<Id> = layers::children(layer)
        .into_iter()
        .map(|child| match child {
            Child::View(view) => runtime::send(view, "layer", &[]),
            Child::Layer(layer) => layer,
        })
        .collect();
    list.retain(|&l| l != 0);
    list
}

/// The layer's sublayerTransform as a step in its own space: applied around
/// its anchor point, as Core Animation applies it to each sublayer.
fn sublayer_step(layer: Id, bounds: Rect) -> Transform {
    let anchor = layers::anchor(layer);
    let at = Transform { tx: bounds.origin.x + bounds.size.width * anchor.x, ty: bounds.origin.y + bounds.size.height * anchor.y, ..IDENTITY };
    let turn = layers::affine_of(layers::sublayer_transform(layer));
    geometry::concat(geometry::concat(geometry::invert(at).unwrap_or(IDENTITY), turn), at)
}

/// From the layer's own space to its parent's: bounds origin and anchor,
/// then its transform, then its position.
fn placement(layer: Id) -> Transform {
    let (bounds, anchor, position) = (layers::bounds(layer), layers::anchor(layer), layers::position(layer));
    let to_anchor = Transform { tx: -bounds.origin.x - bounds.size.width * anchor.x, ty: -bounds.origin.y - bounds.size.height * anchor.y, ..IDENTITY };
    let turn = layers::affine_of(layers::transform(layer));
    geometry::concat(geometry::concat(to_anchor, turn), Transform { tx: position.x, ty: position.y, ..IDENTITY })
}

/// What a layer shows of its own, read before it is drawn (None: hidden or
/// wholly see-through, so nothing of it or inside it is drawn). Drawing a
/// layer reads only this and `After` (and the context): what they leave out
/// can't change the picture, and the kept-picture print covers all of it.
struct Look {
    opacity: f64,
    bounds: Rect,
    corner_radius: f64,
    /// Colour (straight) and width.
    border: Option<([f64; 4], f64)>,
    /// Colour with the opacity in its alpha, blur radius, offset (its
    /// shadowPath isn't drawn).
    shadow: Option<([f64; 4], f64, (f64, f64))>,
    masks: bool,
    background: Option<[f64; 4]>,
    own: Own,
}

/// What a layer draws under its sublayers besides its background.
enum Own {
    /// Its contents picture's pixels (None: a picture without any).
    Picture(Option<Arc<Bitmap>>),
    /// No contents: it gets -drawInContext:; `game` when that runs any code
    /// but our own (which draws nothing unless a delegate does it).
    Itself { game: bool },
}

/// What is drawn over a layer's own picture, read after -drawInContext:
/// (as it always was): its gradient, shape, image view picture or label
/// text, then its sublayers (each copy one `step` further, all of them
/// placed through `inner`, its sublayerTransform).
struct After {
    gradient: Option<GradientLook>,
    shape: Option<ShapeLook>,
    picture: Option<(ShownImage, Rect)>,
    label: Option<(TextLook, Rect)>,
    copies: usize,
    step: Transform,
    inner: Transform,
    children: Vec<Id>,
}

/// Gradient stops sorted by where they sit, and the start and end points
/// in the layer's space.
struct GradientLook {
    stops: Vec<(f64, [f64; 4])>,
    start: Point,
    end: Point,
}

/// A shape layer's path (drawn from the path itself; `figures` are its
/// points, for the print), colours and line.
struct ShapeLook {
    path: Id,
    figures: Vec<Vec<Point>>,
    fill: Option<[f64; 4]>,
    stroke: Option<[f64; 4]>,
    style: StrokeStyle,
    even_odd: bool,
}

fn gather(layer: Id) -> Option<Look> {
    if layers::hidden(layer) {
        return None;
    }
    let opacity = layers::opacity(layer);
    if opacity <= 0.0 {
        return None;
    }
    // (The mask isn't drawn: Apple's renderInContext: doesn't either.)
    let layers::Looks { corner_radius, border, shadow, mask: _ } = layers::looks(layer);
    let contents = layers::contents(layer);
    Some(Look {
        opacity,
        bounds: layers::bounds(layer),
        corner_radius,
        border,
        shadow: shadow.map(|(color, radius, offset, _)| (color, radius, offset)),
        masks: layers::masks(layer),
        background: color_rgba(layers::background(layer)),
        own: if contents != 0 { Own::Picture(drawable(image_cg_or_self(contents))) } else { Own::Itself { game: game_draws(layer) } },
    })
}

fn gather_after(layer: Id, bounds: Rect) -> After {
    let gradient = if is_kind(layer, "CAGradientLayer") {
        let stops = layers::gradient_stops(layer);
        (!stops.is_empty()).then(|| {
            let (start, end) = layers::gradient_points(layer);
            let at = |p: Point| Point { x: bounds.origin.x + p.x * bounds.size.width, y: bounds.origin.y + p.y * bounds.size.height };
            let mut sorted: Vec<(f64, [f64; 4])> = stops.into_iter().map(|(c, l)| (l, c)).collect();
            sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
            GradientLook { stops: sorted, start: at(start), end: at(end) }
        })
    } else {
        None
    };
    let shape = if is_kind(layer, "CAShapeLayer") {
        let (path, fill, stroke, even_odd) = layers::shape_look(layer);
        let style = layers::shape_line(layer);
        (path != 0).then(|| ShapeLook { path, figures: path_points(path), fill: color_rgba(fill), stroke: color_rgba(stroke), style, even_odd })
    } else {
        None
    };
    let view = layers::view_of(layer);
    // A button's background, picture and title are its subviews (one of them
    // pressed or disabled drawn darker, by its draw mode).
    let picture = if view != 0 && is_kind(view, "UIImageView") {
        match uikit::image_view_drawn(view, uikit::image_view_shown(view)) {
            0 => None,
            picture => {
                let mode = uikit::property_get(view, "contentMode").unwrap_or(0) as i64;
                let size = uikit::image_points(picture);
                shown_image(picture).map(|shown| (shown, content_rect(bounds, (size.width, size.height), mode)))
            }
        }
    } else {
        None
    };
    // A label that draws itself drew its text into its contents.
    let label = if view != 0 && is_kind(view, "UILabel") && !uikit::draws_itself(view) {
        crate::fw::controls::label_look(view).map(|look| {
            let rect = Rect { origin: bounds.origin, size: Size { width: look.size.0, height: look.size.1 } };
            (look, rect)
        })
    } else {
        None
    };
    let (copies, step, _) = layers::replication(layer);
    // Each copy one step further, the step turning around the replicator's middle.
    let middle = Transform { tx: bounds.origin.x + bounds.size.width / 2.0, ty: bounds.origin.y + bounds.size.height / 2.0, ..IDENTITY };
    let step = geometry::concat(geometry::concat(geometry::invert(middle).unwrap_or(IDENTITY), layers::affine_of(step)), middle);
    After { gradient, shape, picture, label, copies, step, inner: sublayer_step(layer, bounds), children: children(layer) }
}

/// Draws `layer` in its own space (the context set up for it).
fn draw_layer(context: Id, layer: Id, depth: usize) {
    if depth > 64 {
        return;
    }
    let Some(look) = gather(layer) else { return };
    let (opacity, bounds) = (look.opacity, look.bounds);
    context_save_gstate(context);
    // See-through or shadowed: drawn whole on its own, then put down with
    // its opacity and shadow (one faded picture, its parts not showing
    // through each other). The shadow's offset is in the layer's space.
    let grouped = opacity < 1.0 || look.shadow.is_some();
    if grouped {
        let ctm = context_get_ctm(context);
        let scale = (ctm.a * ctm.d - ctm.b * ctm.c).abs().sqrt();
        let (offset, blur, color) = match look.shadow {
            // Core Animation asks Quartz for a blur of twice the radius (renderInContext: +0x36e).
            Some((color, radius, (x, y))) => ((ctm.a * x + ctm.c * y, ctm.b * x + ctm.d * y), 2.0 * radius * scale, Some(color)),
            None => ((0.0, 0.0), 0.0, None),
        };
        shapes::set_shadow_and_alpha_in(context, offset, blur, color, (opacity < 1.0).then_some(opacity));
        shapes::begin_layer_in(context);
    }
    // A layer that masks to its bounds cuts its own contents too, not just its sublayers.
    if look.masks {
        clip_to_round_rect_in(context, bounds, look.corner_radius);
    }
    draw_own(context, layer, &look);
    let after = gather_after(layer, bounds);
    draw_over(context, &after, bounds);
    for &child in &after.children {
        let mut offset = IDENTITY;
        for _ in 0..after.copies {
            context_save_gstate(context);
            context_concat_ctm(context, geometry::concat(geometry::concat(placement(child), offset), after.inner));
            draw_layer(context, child, depth + 1);
            context_restore_gstate(context);
            offset = geometry::concat(offset, after.step);
        }
    }
    // The border on top of everything inside, inside the edge.
    if let Some((color, width)) = look.border {
        if let Some(mut c) = canvas("-[CALayer renderInContext:]", context) {
            let to_device = c.to_device();
            let mut outline = shapes::Outline::default();
            outline.rounded_rect(bounds, look.corner_radius, &to_device);
            let inner = Rect::new(bounds.origin.x + width, bounds.origin.y + width, bounds.size.width - 2.0 * width, bounds.size.height - 2.0 * width);
            if inner.size.width > 0.0 && inner.size.height > 0.0 {
                outline.rounded_rect(inner, (look.corner_radius - width).max(0.0), &to_device);
            }
            let saved = c.state.fill;
            c.state.fill = color;
            c.fill_outline(&outline, true);
            c.state.fill = saved;
        }
    }
    if grouped {
        shapes::end_layer_in(context);
    }
    context_restore_gstate(context);
}

fn clip_to_round_rect_in(context: Id, rect: Rect, radius: f64) {
    if let Some(mut c) = canvas("-[CALayer renderInContext:]", context) {
        let mut outline = shapes::Outline::default();
        let to_device = c.to_device();
        outline.rounded_rect(rect, radius, &to_device);
        c.clip_to(&outline, false);
    }
}

/// What the layer itself shows under the rest: its background (corners
/// rounded by its corner radius), then its contents picture or its own
/// -drawInContext:.
fn draw_own(context: Id, layer: Id, look: &Look) {
    let (bounds, radius) = (look.bounds, look.corner_radius);
    if let Some(color) = look.background {
        if let Some(mut c) = canvas("-[CALayer renderInContext:]", context) {
            let saved = c.state.fill;
            c.state.fill = color;
            if radius > 0.0 {
                let mut outline = shapes::Outline::default();
                outline.rounded_rect(bounds, radius, &c.to_device());
                c.fill_outline(&outline, false);
            } else {
                c.fill_rect(bounds);
            }
            c.state.fill = saved;
        }
    }
    match &look.own {
        Own::Picture(Some(bitmap)) => {
            // Drawn upright in UIKit's space (y down).
            if let Some(mut c) = canvas("-[CALayer renderInContext:]", context) {
                c.draw_bitmap(bounds, bitmap, &|u, v| orient(0, u, 1.0 - v));
            }
        }
        Own::Picture(None) => {}
        Own::Itself { .. } => {
            // No backing picture: the layer draws itself straight into the
            // context (-drawInContext:, by default its delegate's -drawLayer:inContext:).
            context_save_gstate(context);
            runtime::send(layer, "drawInContext:", &[context]);
            context_restore_gstate(context);
        }
    }
}

/// What is drawn over a layer's own picture, under its sublayers.
fn draw_over(context: Id, after: &After, bounds: Rect) {
    if let Some(gradient) = &after.gradient {
        if let Some(mut c) = canvas("-[CALayer renderInContext:]", context) {
            let saved = c.state.clip.clone();
            let mut outline = shapes::Outline::default();
            let to_device = c.to_device();
            outline.rect(bounds, &to_device);
            c.clip_to(&outline, false);
            c.draw_linear_gradient(&Gradient { stops: gradient.stops.clone() }, gradient.start, gradient.end, 3);
            c.state.clip = saved;
        }
    }
    if let Some(shape) = &after.shape {
        if let Some(mut c) = canvas("-[CALayer renderInContext:]", context) {
            shapes::draw_path_on(&mut c, shape.path, shape.fill, shape.stroke.map(|s| (s, &shape.style)), shape.even_odd);
        }
    }
    // A UIImage drawn over its place as -drawInRect: draws it (stretchable
    // ones in nine parts).
    if let Some((shown, rect)) = &after.picture {
        if let Some(mut c) = canvas("-[CALayer renderInContext:]", context) {
            draw_shown(&mut c, shown, *rect);
        }
    }
    if let Some((look, rect)) = &after.label {
        draw_text_look("-[CALayer renderInContext:]", context, look, *rect);
    }
}

/// A layer's contents may be a CGImage, or (as some games set it) a UIImage.
fn image_cg_or_self(contents: Id) -> Id {
    if is_kind(contents, "UIImage") {
        image_cg(contents)
    } else {
        contents
    }
}

/// Where a picture of `size` lands in `bounds` for a UIViewContentMode (as
/// the phone's ContentMode.place): scale to fill (0) and redraw (3) stretch
/// it over the bounds, aspect fit (1) and fill (2) scale it keeping its
/// shape, the rest keep its own size at an edge or corner: 4 center, 5 top,
/// 6 bottom, 7 left, 8 right, 9 top left, 10 top right, 11 bottom left,
/// 12 bottom right.
pub(super) fn content_rect(bounds: Rect, size: (f64, f64), mode: i64) -> Rect {
    let (w, h) = (bounds.size.width, bounds.size.height);
    if mode == 0 || mode == 3 || size.0 <= 0.0 || size.1 <= 0.0 {
        return bounds;
    }
    let k = match mode {
        1 => (w / size.0).min(h / size.1),
        2 => (w / size.0).max(h / size.1),
        _ => 1.0,
    };
    let (sw, sh) = (size.0 * k, size.1 * k);
    let x = match mode {
        7 | 9 | 11 => 0.0,
        8 | 10 | 12 => w - sw,
        _ => (w - sw) / 2.0,
    };
    let y = match mode {
        5 | 9 | 10 => 0.0,
        6 | 11 | 12 => h - sh,
        _ => (h - sh) / 2.0,
    };
    Rect::new(bounds.origin.x + x, bounds.origin.y + y, sw, sh)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fw::layers::send_struct;

    fn setup() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(crate::run::setup);
    }

    fn view(class: &str, frame: Rect, rgba: Option<[f64; 4]>) -> Id {
        let view = runtime::send(runtime::class_named(class), "alloc", &[]);
        uikit::send_rect(view, "initWithFrame:", frame);
        if let Some(rgba) = rgba {
            runtime::send(view, "setBackgroundColor:", &[make_color(rgba)]);
        }
        view
    }

    fn plain_layer(class: &str, frame: Rect, rgba: Option<[f64; 4]>) -> Id {
        let layer = runtime::send(runtime::class_named(class), "layer", &[]);
        send_struct(layer, "setFrame:", frame);
        if let Some(rgba) = rgba {
            runtime::send(layer, "setBackgroundColor:", &[make_color(rgba)]);
        }
        layer
    }

    /// `layer` rendered into a new `width` x `height` UIKit context (white
    /// first when `white`): straight RGBA rows from the top.
    fn picture(layer: Id, width: f64, height: f64, white: bool) -> Vec<u8> {
        let context = test_begin_context(width, height);
        if white {
            test_fill(Rect::new(0.0, 0.0, width, height), [1.0, 1.0, 1.0, 1.0]);
        }
        runtime::send(layer, "renderInContext:", &[context]);
        test_end_context()
    }

    fn at(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
        pixels[(y * width + x) * 4..(y * width + x) * 4 + 4].try_into().unwrap()
    }

    fn near(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(b).all(|(&a, b)| a.abs_diff(b) <= 2)
    }

    /// A half see-through view is drawn as one flat picture faded as a
    /// whole (Core Animation's transparency layer), not part by part: its
    /// red part under its blue one doesn't show through.
    #[test]
    fn a_faded_view_fades_as_one_picture() {
        setup();
        let holder = view("UIView", Rect::new(0.0, 0.0, 4.0, 4.0), None);
        send_struct(holder, "setAlpha:", 0.5f64);
        for rgba in [[1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0]] {
            runtime::send(holder, "addSubview:", &[view("UIView", Rect::new(0.0, 0.0, 4.0, 4.0), Some(rgba))]);
        }
        let pixels = picture(runtime::send(holder, "layer", &[]), 4.0, 4.0, true);
        assert!(near(at(&pixels, 4, 1, 1), [128, 128, 255, 255]), "{:?}", at(&pixels, 4, 1, 1));
    }

    /// Sublayers are drawn in their list's order (zPosition only orders
    /// the screen), and the layer in its own space: a scrolled root's
    /// sublayer at y 10 lands at y 10.
    #[test]
    fn sublayers_draw_in_list_order_in_the_layers_own_space() {
        setup();
        let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 4.0, 4.0), None);
        let (red, blue) = (plain_layer("CALayer", Rect::new(0.0, 0.0, 4.0, 4.0), Some([1.0, 0.0, 0.0, 1.0])), plain_layer("CALayer", Rect::new(0.0, 0.0, 4.0, 4.0), Some([0.0, 0.0, 1.0, 1.0])));
        send_struct(red, "setZPosition:", 1.0f64);
        runtime::send(holder, "addSublayer:", &[red]);
        runtime::send(holder, "addSublayer:", &[blue]);
        assert_eq!(at(&picture(holder, 4.0, 4.0, false), 4, 1, 1), [0, 0, 255, 255], "the later sublayer is on top");
        let scrolled = view("UIView", Rect::new(0.0, 0.0, 10.0, 10.0), None);
        uikit::send_rect(scrolled, "setBounds:", Rect::new(0.0, 10.0, 10.0, 10.0));
        runtime::send(runtime::send(scrolled, "layer", &[]), "addSublayer:", &[plain_layer("CALayer", Rect::new(0.0, 10.0, 10.0, 10.0), Some([1.0, 0.0, 0.0, 1.0]))]);
        let pixels = picture(runtime::send(scrolled, "layer", &[]), 10.0, 20.0, false);
        let red_rows: Vec<usize> = (0..20).filter(|&y| at(&pixels, 10, 5, y) == [255, 0, 0, 255]).collect();
        assert_eq!(red_rows, (10..20).collect::<Vec<_>>());
    }

    /// A layer's shadow is drawn under it (offset in the layer's space,
    /// down on screen), and a superlayer's sublayerTransform moves what is
    /// inside it.
    #[test]
    fn shadows_and_sublayer_transforms_are_drawn() {
        setup();
        let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 12.0, 12.0), None);
        let caster = plain_layer("CALayer", Rect::new(2.0, 2.0, 4.0, 4.0), Some([0.0, 0.0, 1.0, 1.0]));
        runtime::send(caster, "setShadowColor:", &[make_color([1.0, 0.0, 0.0, 1.0])]);
        send_struct(caster, "setShadowOpacity:", 1.0f32);
        send_struct(caster, "setShadowRadius:", 0.0f64);
        send_struct(caster, "setShadowOffset:", Size { width: 5.0, height: 5.0 });
        runtime::send(holder, "addSublayer:", &[caster]);
        let pixels = picture(holder, 12.0, 12.0, false);
        assert_eq!(at(&pixels, 12, 3, 3), [0, 0, 255, 255], "the layer");
        assert_eq!(at(&pixels, 12, 8, 8), [255, 0, 0, 255], "its shadow, right and down");
        assert_eq!(at(&pixels, 12, 8, 3)[3], 0, "nothing else");
        let moved = plain_layer("CALayer", Rect::new(0.0, 0.0, 10.0, 10.0), None);
        runtime::send(moved, "addSublayer:", &[plain_layer("CALayer", Rect::new(0.0, 0.0, 5.0, 10.0), Some([1.0, 0.0, 0.0, 1.0]))]);
        send_struct(moved, "setSublayerTransform:", crate::fw::layers::affine_to_3d(Transform { tx: 5.0, ..IDENTITY }));
        let pixels = picture(moved, 10.0, 10.0, false);
        assert_eq!((at(&pixels, 10, 7, 5), at(&pixels, 10, 2, 5)[3]), ([255, 0, 0, 255], 0));
    }

    /// A layer's shadow is blurred as Core Animation asks Quartz to blur it:
    /// CGContextSetShadowWithColor with shadowRadius + shadowRadius (a
    /// Gaussian of deviation shadowRadius). Five points out from a radius-4
    /// shadow's edge, about a tenth of it still shows.
    #[test]
    fn shadows_blur_by_twice_their_radius() {
        setup();
        let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 44.0, 44.0), None);
        let caster = plain_layer("CALayer", Rect::new(12.0, 12.0, 20.0, 20.0), Some([0.0, 0.0, 1.0, 1.0]));
        runtime::send(caster, "setShadowColor:", &[make_color([1.0, 0.0, 0.0, 1.0])]);
        send_struct(caster, "setShadowOpacity:", 1.0f32);
        send_struct(caster, "setShadowRadius:", 4.0f64);
        send_struct(caster, "setShadowOffset:", Size { width: 0.0, height: 0.0 });
        runtime::send(holder, "addSublayer:", &[caster]);
        let pixels = picture(holder, 44.0, 44.0, false);
        let alpha = at(&pixels, 44, 7, 22)[3];
        assert!((15..=45).contains(&alpha), "alpha 5 points out: {alpha}");
    }

    /// A layer with no contents draws itself into the context through
    /// -drawInContext: (a CALayer subclass's own drawing).
    #[test]
    fn a_layer_without_contents_draws_in_the_context() {
        setup();
        extern "C" fn draw(_this: Id, _: Sel, context: Id) {
            context_set_rgb_fill_color(context, 0.0, 1.0, 0.0, 1.0);
            context_fill_rect(context, Rect::new(0.0, 0.0, 2.0, 2.0));
        }
        let class = crate::fw::object::define_class("G32SelfDrawnLayer", "CALayer", 8);
        crate::fw::object::methods(class, &[("drawInContext:", draw as usize)]);
        let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 4.0, 4.0), None);
        runtime::send(holder, "addSublayer:", &[plain_layer("G32SelfDrawnLayer", Rect::new(2.0, 2.0, 2.0, 2.0), None)]);
        let pixels = picture(holder, 4.0, 4.0, false);
        assert_eq!((at(&pixels, 4, 3, 3), at(&pixels, 4, 1, 1)[3]), ([0, 255, 0, 255], 0));
    }

    /// A button's background picture (its parts are subviews on Apple) and
    /// an image view's highlighted picture show in a picture of them.
    #[test]
    fn buttons_and_highlighted_image_views_show_their_pictures() {
        setup();
        let button = view("UIButton", Rect::new(0.0, 0.0, 20.0, 10.0), None);
        let red = test_solid_image(20.0, 10.0, [1.0, 0.0, 0.0, 1.0]);
        runtime::send(button, "setBackgroundImage:forState:", &[red, 0]);
        assert_eq!(at(&picture(runtime::send(button, "layer", &[]), 20.0, 10.0, false), 20, 10, 5), [255, 0, 0, 255]);
        let shown = view("UIImageView", Rect::new(0.0, 0.0, 4.0, 4.0), None);
        runtime::send(shown, "setImage:", &[test_solid_image(4.0, 4.0, [1.0, 0.0, 0.0, 1.0])]);
        runtime::send(shown, "setHighlightedImage:", &[test_solid_image(4.0, 4.0, [0.0, 0.0, 1.0, 1.0])]);
        runtime::send(shown, "setHighlighted:", &[1]);
        assert_eq!(runtime::send(shown, "isHighlighted", &[]) & 0xFF, 1);
        assert_eq!(at(&picture(runtime::send(shown, "layer", &[]), 4.0, 4.0, false), 4, 1, 1), [0, 0, 255, 255]);
    }

    // ----- kept snapshots -----

    fn hits() -> usize {
        KEPT_HITS.with(|n| n.get())
    }

    fn kept() -> usize {
        KEPT_STORED.with(|n| n.get())
    }

    /// `layer` rendered into a new blank `width` x `height` context, and
    /// whether a kept picture was used for it.
    fn snap(layer: Id, width: f64, height: f64) -> (Vec<u8>, bool) {
        let before = hits();
        let pixels = picture(layer, width, height, false);
        (pixels, hits() > before)
    }

    /// `layer` drawn the ordinary way (no kept pictures looked at or kept).
    fn fresh(layer: Id, width: f64, height: f64) -> Vec<u8> {
        KEEP_OFF.with(|off| off.set(true));
        let pixels = picture(layer, width, height, false);
        KEEP_OFF.with(|off| off.set(false));
        pixels
    }

    /// The same tree drawn again uses the kept picture; after `change` it is
    /// drawn anew, as drawing it fresh gives, and the change shows.
    fn change_is_seen(what: &str, layer: Id, (width, height): (f64, f64), change: impl FnOnce()) {
        let (first, _) = snap(layer, width, height);
        let (again, hit) = snap(layer, width, height);
        assert!(hit, "{what}: the same tree again uses its kept picture");
        assert_eq!(again, first, "{what}: the kept picture is the drawn one");
        change();
        let (after, hit) = snap(layer, width, height);
        assert!(!hit, "{what}: changed, so drawn anew");
        assert_eq!(after, fresh(layer, width, height), "{what}: as drawn fresh");
        assert_ne!(after, first, "{what}: the change shows");
        let (again, hit) = snap(layer, width, height);
        assert!(hit && again == after, "{what}: the new picture is kept in turn");
    }

    /// A CGImage `width` x `height` all `rgba` (one reference, the caller's).
    fn solid_cg(width: f64, height: f64, rgba: [f64; 4]) -> Id {
        test_begin_context(width, height);
        test_fill(Rect::new(0.0, 0.0, width, height), rgba);
        let picture = bitmap_context_create_image(current_context());
        graphics_end_image_context();
        picture
    }

    /// A holder layer with one coloured sublayer (both returned).
    fn holder_with(rgba: [f64; 4]) -> (Id, Id) {
        let holder = plain_layer("CALayer", Rect::new(0.0, 0.0, 8.0, 8.0), None);
        let inner = plain_layer("CALayer", Rect::new(1.0, 1.0, 4.0, 4.0), Some(rgba));
        runtime::send(holder, "addSublayer:", &[inner]);
        (holder, inner)
    }

    /// A card-like tree drawn twice: the second time is the kept picture,
    /// byte for byte what drawing it fresh gives.
    #[test]
    fn a_tree_drawn_again_uses_its_kept_picture() {
        setup();
        let card = view("UIView", Rect::new(0.0, 0.0, 40.0, 50.0), Some([0.2, 0.3, 0.4, 1.0]));
        let art = view("UIImageView", Rect::new(4.0, 4.0, 32.0, 20.0), None);
        runtime::send(art, "setImage:", &[test_solid_image(16.0, 10.0, [0.9, 0.1, 0.3, 1.0])]);
        runtime::send(card, "addSubview:", &[art]);
        let label = view("UILabel", Rect::new(2.0, 26.0, 36.0, 12.0), None);
        runtime::send(label, "setText:", &[crate::fw::string::make("Fire 3")]);
        runtime::send(card, "addSubview:", &[label]);
        let faded = view("UIView", Rect::new(6.0, 40.0, 20.0, 6.0), Some([1.0, 1.0, 0.0, 1.0]));
        send_struct(faded, "setAlpha:", 0.5f64);
        runtime::send(card, "addSubview:", &[faded]);
        let layer = runtime::send(card, "layer", &[]);
        runtime::send(layer, "setBorderColor:", &[make_color([0.0, 1.0, 0.0, 1.0])]);
        send_struct(layer, "setBorderWidth:", 1.5f64);
        send_struct(layer, "setCornerRadius:", 4.0f64);
        let (stored, used) = (kept(), hits());
        let (first, _) = snap(layer, 40.0, 50.0);
        assert_eq!(kept(), stored + 1, "a blank canvas's picture is kept");
        let (second, hit) = snap(layer, 40.0, 50.0);
        assert!(hit && hits() == used + 1, "the second time is the kept picture");
        assert_eq!(second, first);
        assert_eq!(second, fresh(layer, 40.0, 50.0), "byte for byte the fresh drawing");
        assert!(second.iter().any(|&b| b != 0));
    }

    /// Every input the drawing reads, changed between two pictures, makes
    /// the second one drawn anew.
    #[test]
    fn every_drawn_input_changed_is_drawn_anew() {
        setup();
        let size = (8.0, 8.0);
        let (holder, inner) = holder_with([0.11, 0.0, 0.0, 1.0]);
        change_is_seen("hidden", holder, size, || runtime::send(inner, "setHidden:", &[1]).into_unit());
        let (holder, inner) = holder_with([0.12, 0.0, 0.0, 1.0]);
        change_is_seen("opacity", holder, size, || send_struct(inner, "setOpacity:", 0.5f32));
        let (holder, inner) = holder_with([0.13, 0.0, 0.0, 1.0]);
        change_is_seen("background", holder, size, || runtime::send(inner, "setBackgroundColor:", &[make_color([0.0, 0.0, 1.0, 1.0])]).into_unit());
        let (holder, inner) = holder_with([0.14, 0.0, 0.0, 1.0]);
        change_is_seen("position", holder, size, || send_struct(inner, "setPosition:", Point { x: 5.0, y: 5.0 }));
        let (holder, inner) = holder_with([0.15, 0.0, 0.0, 1.0]);
        change_is_seen("bounds", holder, size, || send_struct(inner, "setBounds:", Rect::new(0.0, 0.0, 2.0, 2.0)));
        let (holder, inner) = holder_with([0.16, 0.0, 0.0, 1.0]);
        change_is_seen("transform", holder, size, || send_struct(inner, "setTransform:", crate::fw::layers::affine_to_3d(Transform { a: 0.5, ..IDENTITY })));
        let (holder, _) = holder_with([0.17, 0.0, 0.0, 1.0]);
        change_is_seen("sublayerTransform", holder, size, || send_struct(holder, "setSublayerTransform:", crate::fw::layers::affine_to_3d(Transform { tx: 2.0, ..IDENTITY })));
        let (holder, inner) = holder_with([0.18, 0.0, 0.0, 1.0]);
        change_is_seen("anchor", holder, size, || send_struct(inner, "setAnchorPoint:", Point { x: 0.0, y: 0.0 }));
        let (holder, inner) = holder_with([0.19, 0.0, 0.0, 1.0]);
        change_is_seen("corner radius", holder, size, || send_struct(inner, "setCornerRadius:", 2.0f64));
        let (holder, inner) = holder_with([0.20, 0.0, 0.0, 1.0]);
        change_is_seen("border", holder, size, || send_struct(inner, "setBorderWidth:", 1.0f64));
        let (holder, inner) = holder_with([0.21, 0.0, 0.0, 1.0]);
        change_is_seen("shadow", holder, size, || {
            send_struct(inner, "setShadowOpacity:", 1.0f32);
            send_struct(inner, "setShadowRadius:", 0.0f64);
            send_struct(inner, "setShadowOffset:", Size { width: 2.0, height: 2.0 });
        });
        let (holder, inner) = holder_with([0.22, 0.0, 0.0, 1.0]);
        let big = plain_layer("CALayer", Rect::new(2.0, 2.0, 6.0, 6.0), Some([0.0, 0.0, 1.0, 1.0]));
        runtime::send(inner, "addSublayer:", &[big]);
        change_is_seen("masksToBounds", holder, size, || runtime::send(inner, "setMasksToBounds:", &[1]).into_unit());
        let (holder, _) = holder_with([0.23, 0.0, 0.0, 1.0]);
        let added = plain_layer("CALayer", Rect::new(4.0, 4.0, 4.0, 4.0), Some([0.0, 1.0, 0.0, 1.0]));
        change_is_seen("sublayer added", holder, size, || runtime::send(holder, "addSublayer:", &[added]).into_unit());
        let (holder, inner) = holder_with([0.24, 0.0, 0.0, 1.0]);
        change_is_seen("sublayer removed", holder, size, || runtime::send(inner, "removeFromSuperlayer", &[]).into_unit());
        let (holder, inner) = holder_with([0.25, 0.0, 0.0, 1.0]);
        let other = plain_layer("CALayer", Rect::new(2.0, 2.0, 4.0, 4.0), Some([0.0, 1.0, 0.0, 1.0]));
        runtime::send(holder, "addSublayer:", &[other]);
        change_is_seen("sublayer order", holder, size, || runtime::send(holder, "addSublayer:", &[inner]).into_unit());
    }

    /// Pictures, text and shapes changed in place are drawn anew too, also
    /// when a freed picture's object is used again for a new one.
    #[test]
    fn changed_pictures_text_and_shapes_are_drawn_anew() {
        setup();
        let size = (8.0, 8.0);
        // Contents swapped for a new picture made after the old one was freed.
        let (holder, inner) = holder_with([0.31, 0.0, 0.0, 1.0]);
        let red = solid_cg(4.0, 4.0, [1.0, 0.0, 0.0, 1.0]);
        runtime::send(inner, "setContents:", &[red]);
        change_is_seen("contents", holder, size, || {
            runtime::send(inner, "setContents:", &[0]);
            counted::release(red);
            let blue = solid_cg(4.0, 4.0, [0.0, 0.0, 1.0, 1.0]);
            runtime::send(inner, "setContents:", &[blue]);
            counted::release(blue);
        });
        let shown = view("UIImageView", Rect::new(0.0, 0.0, 8.0, 8.0), None);
        runtime::send(shown, "setImage:", &[test_solid_image(4.0, 4.0, [0.32, 0.0, 0.0, 1.0])]);
        let layer = runtime::send(shown, "layer", &[]);
        change_is_seen("image view picture", layer, size, || runtime::send(shown, "setImage:", &[test_solid_image(4.0, 4.0, [0.0, 0.0, 1.0, 1.0])]).into_unit());
        runtime::send(shown, "setHighlightedImage:", &[test_solid_image(4.0, 4.0, [0.0, 1.0, 0.0, 1.0])]);
        change_is_seen("image view highlighted", layer, size, || runtime::send(shown, "setHighlighted:", &[1]).into_unit());
        change_is_seen("image view content mode", layer, size, || runtime::send(shown, "setContentMode:", &[4]).into_unit());
        let label = view("UILabel", Rect::new(0.0, 0.0, 30.0, 12.0), None);
        runtime::send(label, "setText:", &[crate::fw::string::make("Ab")]);
        let layer = runtime::send(label, "layer", &[]);
        change_is_seen("label text", layer, (30.0, 12.0), || runtime::send(label, "setText:", &[crate::fw::string::make("Cd")]).into_unit());
        change_is_seen("label colour", layer, (30.0, 12.0), || runtime::send(label, "setTextColor:", &[make_color([1.0, 0.0, 0.0, 1.0])]).into_unit());
        // A gradient's colours, and a shape layer's path changed in place.
        let gradient = plain_layer("CAGradientLayer", Rect::new(0.0, 0.0, 8.0, 8.0), None);
        let colors = |a: [f64; 4], b: [f64; 4]| crate::fw::collections::array_from(&[make_color(a), make_color(b)]);
        runtime::send(gradient, "setColors:", &[colors([0.33, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0])]);
        change_is_seen("gradient colours", gradient, size, || runtime::send(gradient, "setColors:", &[colors([0.0, 1.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0])]).into_unit());
        let shape = plain_layer("CAShapeLayer", Rect::new(0.0, 0.0, 8.0, 8.0), None);
        let path = new_path();
        path_move(path, Point { x: 0.0, y: 0.0 });
        path_line(path, Point { x: 8.0, y: 0.0 });
        path_line(path, Point { x: 0.0, y: 8.0 });
        runtime::send(shape, "setPath:", &[path]);
        runtime::send(shape, "setFillColor:", &[make_color([0.34, 0.0, 0.0, 1.0])]);
        change_is_seen("shape path", shape, size, || path_line(path, Point { x: 8.0, y: 8.0 }));
    }

    /// What can't be known from the tree (game drawing), a canvas already
    /// drawn on, and a differently placed canvas are not taken from kept
    /// pictures.
    #[test]
    fn game_drawing_and_drawn_on_canvases_are_never_kept() {
        setup();
        extern "C" fn draw(_this: Id, _: Sel, context: Id) {
            context_set_rgb_fill_color(context, 0.0, 0.41, 0.0, 1.0);
            context_fill_rect(context, Rect::new(0.0, 0.0, 2.0, 2.0));
        }
        let class = crate::fw::object::define_class("G32KeptSelfDrawnLayer", "CALayer", 8);
        crate::fw::object::methods(class, &[("drawInContext:", draw as usize)]);
        let (holder, _) = holder_with([0.41, 0.0, 0.0, 1.0]);
        runtime::send(holder, "addSublayer:", &[plain_layer("G32KeptSelfDrawnLayer", Rect::new(4.0, 4.0, 2.0, 2.0), None)]);
        let (stored, used) = (kept(), hits());
        snap(holder, 8.0, 8.0);
        let (pixels, hit) = snap(holder, 8.0, 8.0);
        assert!(!hit && kept() == stored && hits() == used, "game drawing: never kept");
        assert_eq!(at(&pixels, 8, 5, 5), [0, 105, 0, 255]);
        // A delegate that draws the layer itself.
        extern "C" fn draw_layer(_this: Id, _: Sel, _layer: Id, context: Id) {
            context_set_rgb_fill_color(context, 0.0, 0.42, 0.0, 1.0);
            context_fill_rect(context, Rect::new(0.0, 0.0, 2.0, 2.0));
        }
        let class = crate::fw::object::define_class("G32KeptLayerDrawer", "NSObject", 8);
        crate::fw::object::methods(class, &[("drawLayer:inContext:", draw_layer as usize)]);
        let drawer = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
        let (holder, inner) = holder_with([0.42, 0.0, 0.0, 1.0]);
        let drawn = plain_layer("CALayer", Rect::new(4.0, 4.0, 2.0, 2.0), None);
        runtime::send(drawn, "setDelegate:", &[drawer]);
        runtime::send(holder, "addSublayer:", &[drawn]);
        snap(holder, 8.0, 8.0);
        let (pixels, hit) = snap(holder, 8.0, 8.0);
        assert!(!hit && kept() == stored, "a drawing delegate: never kept");
        assert_eq!(at(&pixels, 8, 5, 5), [0, 107, 0, 255]);
        let _ = inner;
        // A canvas drawn on before.
        let (holder, _) = holder_with([0.43, 0.0, 0.0, 1.0]);
        picture(holder, 8.0, 8.0, true);
        picture(holder, 8.0, 8.0, true);
        assert!(kept() == stored && hits() == used, "a canvas drawn on: never kept");
        // The canvas moved (its CTM): drawn anew, then kept for that place.
        let moved = |holder: Id| {
            let context = test_begin_context(8.0, 8.0);
            context_translate_ctm(context, 2.0, 1.0);
            let before = hits();
            runtime::send(holder, "renderInContext:", &[context]);
            (test_end_context(), hits() > before)
        };
        let (plain, _) = snap(holder, 8.0, 8.0);
        let (shifted, hit) = moved(holder);
        assert!(!hit && shifted != plain, "another CTM: drawn anew");
        KEEP_OFF.with(|off| off.set(true));
        let (fresh_shifted, _) = moved(holder);
        KEEP_OFF.with(|off| off.set(false));
        assert_eq!(shifted, fresh_shifted);
        assert_eq!(moved(holder), (shifted, true), "kept for that CTM");
    }

    trait IntoUnit {
        fn into_unit(self);
    }

    impl IntoUnit for usize {
        fn into_unit(self) {}
    }
}

/// This thread's own CPU time so far (IOS_DRAW_LOG: work versus waiting).
fn thread_cpu() -> std::time::Duration {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    std::time::Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}
