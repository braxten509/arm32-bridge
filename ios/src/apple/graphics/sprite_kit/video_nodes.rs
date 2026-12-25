//! `SKVideoNode`: a movie shown as part of a scene.
//!
//! Used by `sprite_kit::register`, `super::view` (once a frame), `super::pieces` (which draws the picture),
//! `super::node_query` and `super::state`. Uses `AVPlayer` and `AVPlayerItemVideoOutput` through messages,
//! `media::newest_video_frame`, `graphics::core_image::bitmap_of_buffer`, `shared::{object, counted}` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the kept movies, `step_videos`, `register`, makers, and settings.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::node::ensure_node;
use super::node_query::scene_of;
use super::state::CENTER_ANCHOR;
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::core_image::bitmap_of_buffer;
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::media::media::newest_video_frame;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::app_folder;

/// `kCVPixelFormatType_32BGRA`.
const BGRA: usize = 0x4247_5241;

#[derive(Clone)]
pub(super) struct Movie {
    /// Both held.
    player: Id,
    output: Id,
    /// `None` until the game sets it: then the movie's own size.
    size: Option<Size>,
    anchor_point: Point,
    pub(super) picture: Option<Arc<Bitmap>>,
}

impl Movie {
    fn shown_size(&self) -> Size {
        let own = self.picture.as_ref().map(|picture| Size {
            width: picture.width as f64,
            height: picture.height as f64,
        });
        self.size.or(own).unwrap_or_default()
    }

    /// Where the movie lies, in the node's points.
    pub(super) fn rect(&self) -> Rect {
        let Size { width, height } = self.shown_size();
        Rect::new(
            -width * self.anchor_point.x,
            -height * self.anchor_point.y,
            width,
            height,
        )
    }
}

static MOVIES: Mutex<Option<HashMap<Id, Movie>>> = Mutex::new(None);

pub(super) fn read_movie<Answer>(node: Id, ask: impl FnOnce(&Movie) -> Answer) -> Option<Answer> {
    let movies = MOVIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    movies.as_ref()?.get(&node).map(ask)
}

fn change(node: Id, work: impl FnOnce(&mut Movie)) {
    let mut movies = MOVIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(movie) = movies.as_mut().and_then(|movies| movies.get_mut(&node)) {
        work(movie);
    }
}

pub(super) fn forget_movie(node: Id) {
    let mut movies = MOVIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let gone = movies.as_mut().and_then(|movies| movies.remove(&node));
    drop(movies);
    if let Some(movie) = gone {
        let item = runtime::send(movie.player, "currentItem", &[]);
        if item != 0 && movie.output != 0 {
            runtime::send(item, "removeOutput:", &[movie.output]);
        }
        counted::release(movie.output);
        counted::release(movie.player);
    }
}

/// Takes the newest picture of each movie in `scene`.
pub(super) fn step_videos(scene: Id) {
    let outputs: Vec<(Id, Id)> = {
        let movies = MOVIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(movies) = movies.as_ref() else { return };
        movies.iter().map(|(node, movie)| (*node, movie.output)).collect()
    };
    for (node, output) in outputs {
        if scene_of(node) != scene {
            continue;
        }
        if let Some(buffer) = newest_video_frame(output) {
            let picture = bitmap_of_buffer(buffer).map(Arc::new);
            counted::release(buffer);
            if picture.is_some() {
                change(node, |movie| movie.picture = picture);
            }
        }
    }
}

pub(super) fn register() {
    let class = define_class("SKVideoNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("videoNodeWithFileNamed:", with_file as usize),
            ("videoNodeWithVideoFileNamed:", with_file as usize),
            ("videoNodeWithURL:", with_url as usize),
            ("videoNodeWithVideoURL:", with_url as usize),
            ("videoNodeWithAVPlayer:", with_player as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithFileNamed:", init_file as usize),
            ("initWithVideoFileNamed:", init_file as usize),
            ("initWithURL:", init_url as usize),
            ("initWithVideoURL:", init_url as usize),
            ("initWithAVPlayer:", init_player as usize),
            ("size", size as usize),
            ("setSize:", set_size as usize),
            ("anchorPoint", anchor_point as usize),
            ("setAnchorPoint:", set_anchor_point as usize),
            ("play", play as usize),
            ("pause", pause as usize),
        ],
    );
}

// ----- Makers -----

/// An output that hands out the pictures of whatever `player` plays.
fn output_for(player: Id) -> Id {
    let format = runtime::send(runtime::class_named("NSNumber"), "numberWithInt:", &[BGRA]);
    let settings = collections::dictionary_from(&[(counted::autorelease(string::make("PixelFormatType")), format)]);
    let output = runtime::send(runtime::class_named("AVPlayerItemVideoOutput"), "alloc", &[]);
    let output = runtime::send(output, "initWithPixelBufferAttributes:", &[settings]);
    counted::release(settings);
    let item = runtime::send(player, "currentItem", &[]);
    if item != 0 && output != 0 {
        runtime::send(item, "addOutput:", &[output]);
    }
    output
}

extern "C" fn init_player(this: Id, _: Sel, player: Id) -> Id {
    ensure_node(this);
    if player == 0 {
        return this;
    }
    let movie = Movie {
        player: counted::retain(player),
        output: output_for(player),
        size: None,
        anchor_point: CENTER_ANCHOR,
        picture: None,
    };
    forget_movie(this);
    let mut movies = MOVIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    movies.get_or_insert_with(HashMap::new).insert(this, movie);
    this
}

extern "C" fn init_url(this: Id, selector: Sel, url: Id) -> Id {
    let player = match url {
        0 => 0,
        url => runtime::send(runtime::class_named("AVPlayer"), "playerWithURL:", &[url]),
    };
    init_player(this, selector, player)
}

extern "C" fn init_file(this: Id, selector: Sel, name: Id) -> Id {
    let file = std::path::Path::new(&app_folder()).join(string::get(name));
    if !file.is_file() {
        crate::log!("SpriteKit: no movie file \"{}\"", file.display());
        return ensure_node(this);
    }
    let path = counted::autorelease(string::make(&file.to_string_lossy()));
    let url = runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[path]);
    init_url(this, selector, url)
}

fn new(class: Class) -> Id {
    counted::autorelease(runtime::alloc_instance(class))
}

extern "C" fn with_file(class: Class, selector: Sel, name: Id) -> Id {
    init_file(new(class), selector, name)
}

extern "C" fn with_url(class: Class, selector: Sel, url: Id) -> Id {
    init_url(new(class), selector, url)
}

extern "C" fn with_player(class: Class, selector: Sel, player: Id) -> Id {
    init_player(new(class), selector, player)
}

// ----- Settings -----

extern "C" fn size(this: Id, _: Sel) -> Size {
    read_movie(this, Movie::shown_size).unwrap_or_default()
}

extern "C" fn set_size(this: Id, _: Sel, size: Size) {
    change(this, |movie| movie.size = Some(size));
}

extern "C" fn anchor_point(this: Id, _: Sel) -> Point {
    read_movie(this, |movie| movie.anchor_point).unwrap_or(CENTER_ANCHOR)
}

extern "C" fn set_anchor_point(this: Id, _: Sel, anchor: Point) {
    change(this, |movie| movie.anchor_point = anchor);
}

fn tell_player(node: Id, message: &str) {
    if let Some(player) = read_movie(node, |movie| movie.player) {
        runtime::send(player, message, &[]);
    }
}

extern "C" fn play(this: Id, _: Sel) {
    tell_player(this, "play");
}

extern "C" fn pause(this: Id, _: Sel) {
    tell_player(this, "pause");
}
