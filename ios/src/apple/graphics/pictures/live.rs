//! Phone-evaluated live animation scenes (`IOS_PHONE_ANIM=1`).
//!
//! While layers animate only by place, turn, and opacity, a list carries an immutable scene (views
//! with plain-data `LiveAnim` programs and pinned picture files) instead of baked frames.
//!
//! Used by `pictures::tick` (builds and stores scenes) and `loader::android` (`frame`, `release`
//! from the phone's refresh thread over JNI without touching game objects).
//!
//! Uses `super::{encode, resolve, transitions, types, walk}`, `crate::apple::core_data::run_loop`,
//! `crate::apple::graphics::{animation, drawing, geometry}`, `crate::apple_objects::runtime`, and
//! `crate::apple::screens::views`.
//!
//! Main parts, in order: `NotLive` and `Scene` types, scene eligibility/traversal helpers,
//! `Scene` building/checking/binary frame serialization, and the global live-scene table.

use crate::doors::graphics as doors;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

#[cfg(any(target_os = "android", feature = "own_tests"))]
use super::encode::seam_layer;
use super::resolve::{box_path, color_path, compose_groups, parts, resolve, resolve_each, CG_IMAGE_PREFIX};
use super::transitions::TRANSITIONS;
use super::types::{mark_picture, LiveAnim, Node, Picture, Proj, Sampling, Shown, LIVE_AT, MARKED, PHONE_ANIM};
#[cfg(any(target_os = "android", feature = "own_tests"))]
use super::types::{Corner, CUT_MARK, END_MARK, GROUP_MARK, MASK_MARK, TRANSITION_MARK, UNCUT_MARK};
use super::walk::{begin_gpu_walk, flatten_at, walk, with_still, StillPictures, FACING_VIEWER, STILL};
#[cfg(any(target_os = "android", feature = "own_tests"))]
use super::walk::{inner_step, own_place};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::animation;
use crate::apple::graphics::drawing;
#[cfg(any(target_os = "android", feature = "own_tests"))]
use crate::apple::graphics::drawing::TextLook;
#[cfg(any(target_os = "android", feature = "own_tests"))]
use crate::apple::graphics::geometry::Transform3D;
use crate::apple::graphics::geometry::{Point, Rect, Transform};
use crate::apple_objects::runtime;
#[cfg(any(target_os = "android", feature = "own_tests"))]
use crate::apple_objects::runtime::Id;

/// Scenes kept at most when no screen says what it put up (a PC run).
pub(super) const MOST_SCENES: usize = 8;

/// The scenes the phone may still draw (shown, or on their way: sent, being
/// read or decoded), by number, with their list's number once sent. Each
/// holds its files (`Scene::file_index`) until the phone lets it go.
static SCENES: Mutex<Vec<(u64, Option<u64>, Arc<Scene>)>> = Mutex::new(Vec::new());

/// What a scene can't hold: the game thread lists those frames itself.
pub(super) type NotLive = Cow<'static, str>;

/// Immutable animation scene evaluated directly on the phone's refresh thread.
pub(crate) struct Scene {
    /// The windows as built, each with the area it may draw in.
    windows: Vec<(Arc<Node>, Rect)>,
    /// The windows' turn on the screen (an old app's, `doors::window_turn`).
    turn: Option<Transform>,
    /// The files its pictures are drawn from (their numbers in a frame).
    pub(super) files: Vec<String>,
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    by_path: HashMap<String, u32>,
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    texts: Vec<(TextLook, u32)>,
    /// Its still layers drawn as one picture, as made when it was built.
    still: Arc<StillPictures>,
    /// When the last animation in it stops changing what shows (media time).
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    end: f64,
    /// The seam gauge's layer (`IOS_DRAW_LOG=1`): where it is goes with each frame.
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    card: Option<Id>,
}

impl Drop for Scene {
    fn drop(&mut self) {
        drawing::unpin_files(&self.files);
    }
}

impl Scene {
    /// The scene of `nodes` (the windows built for this list), on the game
    /// thread: every picture it may draw is made into a file now, hidden
    /// ones too (a card's face, shown at the turn's middle).
    pub(super) fn build(nodes: &[Arc<Node>]) -> Result<Scene, NotLive> {
        if !TRANSITIONS.with(|transitions| transitions.borrow().is_empty()) {
            return Err("a transition".into());
        }
        if let Some(why) = nodes.iter().find_map(|node| not_live(node, false)) {
            return Err(why);
        }
        let mut lives = Vec::new();
        nodes.iter().for_each(|node| live_nodes(node, &mut lives));
        if lives.is_empty() {
            return Err("nothing moves".into());
        }
        let (wide, high, _) = doors::screen_points();
        let windows = nodes
            .iter()
            .map(|node| {
                (
                    node.clone(),
                    Rect::new(
                        0.0,
                        0.0,
                        wide.max(node.frame.size.width),
                        high.max(node.frame.size.height),
                    ),
                )
            })
            .collect();
        let mut every = Vec::new();
        nodes.iter().for_each(|node| every_picture(node, &mut every));
        let (made, waiting) = drawing::noting_unready(|| resolve_each(every.clone()));
        if waiting {
            return Err("pictures still being made".into());
        }
        let mut scene = Scene {
            windows,
            turn: doors::window_turn(),
            files: Vec::new(),
            // (Held from `keep` until the phone lets the scene go.)
            #[cfg(any(target_os = "android", feature = "own_tests"))]
            by_path: HashMap::new(),
            #[cfg(any(target_os = "android", feature = "own_tests"))]
            texts: Vec::new(),
            still: Arc::new(HashMap::new()),
            #[cfg(any(target_os = "android", feature = "own_tests"))]
            end: lives.iter().map(|live| live.end()).fold(f64::NEG_INFINITY, f64::max),
            #[cfg(any(target_os = "android", feature = "own_tests"))]
            card: drawing::draw_log()
                .then(|| seam_layer(run_loop::animation_time()))
                .flatten(),
        };
        for (asked, made) in every.into_iter().zip(made) {
            let Some(made) = made else { continue };
            let index = scene.file_index(&made.path);
            #[cfg(any(target_os = "android", feature = "own_tests"))]
            match asked.text {
                Some(look) => scene.texts.push((look, index)),
                None => {
                    scene.by_path.insert(asked.path, index);
                }
            }
            #[cfg(not(any(target_os = "android", feature = "own_tests")))]
            let _ = (asked, index);
        }
        // The still layers drawn as one picture: walked once (any moment
        // shows them the same) and drawn as the list draws them.
        let mut keys = Vec::new();
        nodes.iter().for_each(|node| still_nodes(node, &mut keys));
        if !keys.is_empty() {
            STILL.with(|still| still.borrow_mut().record = Some((keys, Vec::new())));
            let _ = scene.pictures_at(run_loop::animation_time());
            let walked = STILL
                .with(|still| still.borrow_mut().record.take())
                .map_or(Vec::new(), |(_, walked)| walked);
            let mut still = HashMap::new();
            for (key, pictures) in walked {
                let (made, waiting) = drawing::noting_unready(|| compose_groups(resolve(pictures)));
                if waiting {
                    return Err("pictures still being made".into());
                }
                let made: Vec<Picture> = made
                    .into_iter()
                    .map(|picture| Picture { text: None, ..picture })
                    .collect();
                for picture in made
                    .iter()
                    .filter(|picture| !picture.path.is_empty() && !picture.path.starts_with('\u{1}'))
                {
                    let index = scene.file_index(&picture.path);
                    #[cfg(any(target_os = "android", feature = "own_tests"))]
                    scene.by_path.insert(picture.path.clone(), index);
                    #[cfg(not(any(target_os = "android", feature = "own_tests")))]
                    let _ = index;
                }
                if still.insert(key, made).is_some() {
                    return Err("a layer drawn as one picture in two places".into());
                }
            }
            scene.still = Arc::new(still);
        }
        Ok(scene)
    }

    /// Logs whether this scene matches the game thread's sampled frames (`IOS_LIVE_CHECK=1`).
    ///
    /// Compares files, places to a hundredth of a point, and alpha to a thousandth across every
    /// frame in `sampling`. Still one-picture layers are shared on both sides so they match.
    pub(super) fn check(&self, nodes: &[Arc<Node>], sampling: Sampling) {
        let look = |pictures: Vec<Picture>| -> Vec<String> {
            pictures
                .into_iter()
                .map(|picture| {
                    let place = picture.place;
                    format!(
                        "{} {:.2} {:.2} {:.2} {:.2} {:.2} {:.2} {:.3}",
                        picture.path.split('\t').next().unwrap_or(""),
                        place.a,
                        place.b,
                        place.c,
                        place.d,
                        place.tx,
                        place.ty,
                        picture.alpha
                    )
                })
                .collect()
        };
        let mut differ = 0;
        for frame_index in 0..sampling.count {
            let listed = look(with_still(Some(self.still.clone()), || {
                nodes
                    .iter()
                    .flat_map(|window| flatten_at(window, frame_index))
                    .collect()
            }));
            let live = look(self.pictures_at(sampling.start + frame_index as f64 * sampling.step));
            if listed != live {
                differ += 1;
                if differ == 1 {
                    let at = listed
                        .iter()
                        .zip(&live)
                        .position(|(first, second)| first != second)
                        .unwrap_or(listed.len().min(live.len()));
                    crate::log!(
                        "pictures: live check: frame {frame_index} differs at picture {at} of {}/{}: listed {:?}, live {:?}",
                        listed.len(),
                        live.len(),
                        listed.get(at),
                        live.get(at)
                    );
                }
            }
        }
        crate::log!(
            "pictures: live check: {} of {} frames agree",
            sampling.count - differ,
            sampling.count
        );
    }

    /// Whether something in it still moves at media `time`.
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    pub(crate) fn moving(&self, time: f64) -> bool {
        time < self.end
    }

    /// The pictures at media `time` (any thread), as `walk` places them,
    /// with marks (cuts) between them.
    pub(super) fn pictures_at(&self, time: f64) -> Vec<Picture> {
        let before = (
            LIVE_AT.with(|at| at.replace(Some(time))),
            PHONE_ANIM.with(|setting| setting.replace(Some(true))),
            MARKED.with(|marked| marked.replace(Vec::new())),
        );
        let mut out = Vec::new();
        begin_gpu_walk();
        with_still(Some(self.still.clone()), || {
            for (node, area) in &self.windows {
                walk(
                    node,
                    0,
                    self.turn.map(|turn| (Proj::affine(turn), None)),
                    FACING_VIEWER,
                    1.0,
                    *area,
                    None,
                    &mut out,
                );
            }
        });
        LIVE_AT.with(|at| at.set(before.0));
        PHONE_ANIM.with(|setting| setting.set(before.1));
        MARKED.with(|marked| *marked.borrow_mut() = before.2);
        out
    }

    /// Encodes the frame at media `time` into little-endian bytes for the phone (any thread).
    ///
    /// Header: `i32` version 1, `i32` item count, `i32` moving flag, and four `f32` values for the
    /// seam-gauge card box (or `NaN`).
    ///
    /// Each item starts with a tag byte: `0` for a picture (`i32` file index, flags byte `1`
    /// rounded corner / `2` perspective, 16 `f32` list numbers, optional 6 corner floats, optional
    /// 3 perspective floats), `1` for a cut (8 corner floats), or `2` for uncut.
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    pub(crate) fn frame_bytes(&self, time: f64, out: &mut Vec<u8>) -> Result<(), NotLive> {
        out.clear();
        let pictures = self.pictures_at(time);
        let push_float = |out: &mut Vec<u8>, value: f64| out.extend_from_slice(&(value as f32).to_le_bytes());
        out.extend_from_slice(&1i32.to_le_bytes());
        out.extend_from_slice(&0i32.to_le_bytes());
        out.extend_from_slice(&(self.moving(time) as i32).to_le_bytes());
        let card = self.card.and_then(|layer| self.card_box(layer, time));
        for value in card.map_or([f64::NAN; 4], |rect| {
            [
                rect.origin.x,
                rect.origin.x + rect.size.width,
                rect.origin.y,
                rect.origin.y + rect.size.height,
            ]
        }) {
            push_float(out, value);
        }
        let mut count = 0i32;
        for picture in &pictures {
            if let Some(corners) = picture
                .path
                .strip_prefix(CUT_MARK)
                .filter(|rest| rest.starts_with('\t'))
            {
                let numbers: Vec<f64> = corners[1..].split('\t').filter_map(|part| part.parse().ok()).collect();
                if numbers.len() != 8 {
                    return Err("a cut without its corners".into());
                }
                out.push(1);
                numbers.iter().for_each(|&value| push_float(out, value));
            } else if picture.path == UNCUT_MARK {
                out.push(2);
            } else if [GROUP_MARK, MASK_MARK, END_MARK].contains(&picture.path.as_str())
                || picture.path.starts_with(TRANSITION_MARK)
            {
                return Err("a group or transition".into());
            } else {
                let Some(file) = self.file_of(picture) else { continue };
                out.push(0);
                out.extend_from_slice(&(file as i32).to_le_bytes());
                out.push(picture.corner.is_some() as u8 | (picture.perspective.is_some() as u8) << 1);
                let (place, clip) = (picture.place, picture.clip);
                for value in [
                    place.a,
                    place.b,
                    place.c,
                    place.d,
                    place.tx,
                    place.ty,
                    picture.area.0,
                    picture.area.1,
                    picture.alpha,
                    picture.mode as f64,
                    picture.size.0,
                    picture.size.1,
                    clip.origin.x,
                    clip.origin.y,
                    clip.size.width,
                    clip.size.height,
                ] {
                    push_float(out, value);
                }
                if let Some(Corner { rect, radius }) = picture.corner {
                    for value in [
                        rect.origin.x,
                        rect.origin.y,
                        rect.size.width,
                        rect.size.height,
                        radius.0,
                        radius.1,
                    ] {
                        push_float(out, value);
                    }
                }
                for value in picture.perspective.into_iter().flatten() {
                    push_float(out, value);
                }
            }
            count += 1;
        }
        out[4..8].copy_from_slice(&count.to_le_bytes());
        Ok(())
    }

    /// The number of `file` among the scene's files (added when new). A
    /// file is held from when it is added, so a file made later in the
    /// build can't push it out of a cache, until the scene goes (`Drop`,
    /// also when the build fails partway).
    fn file_index(&mut self, file: &str) -> u32 {
        match self.files.iter().position(|existing| existing == file) {
            Some(i) => i as u32,
            None => {
                drawing::pin_files(&[file.to_string()]);
                self.files.push(file.to_string());
                (self.files.len() - 1) as u32
            }
        }
    }

    /// The file a walked picture is drawn from (`None`: it can't be drawn).
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    fn file_of(&self, picture: &Picture) -> Option<u32> {
        match &picture.text {
            Some(look) => self.texts.iter().find(|(entry, _)| entry == look).map(|(_, i)| *i),
            None => self.by_path.get(&picture.path).copied(),
        }
    }

    /// The screen box of `layer`'s bounds at media `time` (`layer_box`).
    #[cfg(any(target_os = "android", feature = "own_tests"))]
    fn card_box(&self, layer: Id, time: f64) -> Option<Rect> {
        fn find(node: &Node, parent: Option<(Proj, Option<Transform3D>)>, layer: Id) -> Option<Rect> {
            let pose = node.pose(0);
            let own = own_place(node, &pose, parent);
            if node.layer == layer {
                return Some(own.screen_box(pose.bounds));
            }
            let inner = inner_step(node, &pose);
            node.children
                .iter()
                .find_map(|child| find(child, Some((own, inner)), layer))
        }
        let before = LIVE_AT.with(|at| at.replace(Some(time)));
        let found = self
            .windows
            .iter()
            .find_map(|(node, _)| find(node, self.turn.map(|turn| (Proj::affine(turn), None)), layer));
        LIVE_AT.with(|at| at.set(before));
        found
    }
}

/// The phone let scene `scene` go (no longer shown nor on its way): its
/// frames and files go.
pub fn release(scene: u64) {
    let gone: Vec<_> = {
        let mut kept = scenes();
        let (gone, rest) = std::mem::take(&mut *kept)
            .into_iter()
            .partition(|(id, _, _)| *id == scene);
        *kept = rest;
        gone
    };
    drop(gone);
}

/// The frame of scene `number` at media `time` (any thread, `Scene::frame_bytes`);
/// false when that scene is gone or can't draw it.
#[cfg(any(target_os = "android", feature = "own_tests"))]
pub fn frame(number: u64, time: f64, out: &mut Vec<u8>) -> bool {
    let Some(scene) = scenes()
        .iter()
        .find(|(id, _, _)| *id == number)
        .map(|(_, _, scene)| scene.clone())
    else {
        return false;
    };
    scene.frame_bytes(time, out).is_ok()
}

/// Keeps `scene` (and so its files) for the phone; answers its number.
/// `capped`: no screen will let it go (a PC run), so only the last
/// `MOST_SCENES` are kept.
pub(super) fn keep(scene: Scene, capped: bool) -> u64 {
    static NUMBER: AtomicU64 = AtomicU64::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    let mut kept = scenes();
    kept.push((number, None, Arc::new(scene)));
    let extra = if capped {
        kept.len().saturating_sub(MOST_SCENES)
    } else {
        0
    };
    let gone: Vec<_> = kept.drain(..extra).collect();
    drop(kept);
    // (Their files go once the last holder of each scene lets it go: `Drop`.)
    drop(gone);
    number
}

/// Scene `scene` went with list `list` (`None`: it wasn't sent, and goes).
pub(super) fn sent(scene: u64, list: Option<u64>) {
    match list {
        Some(list) => scenes()
            .iter_mut()
            .filter(|(id, _, _)| *id == scene)
            .for_each(|(_, list_id, _)| *list_id = Some(list)),
        None => release(scene),
    }
}

/// Reports why `node` cannot be evaluated as a phone-side live scene (`None` means it can).
///
/// The live evaluator only moves animated layers and their descendants (`moved` is true once an
/// ancestor or the node itself animates), so still layers keep fixed places and opacities.
///
/// Still GL/video views and still one-picture layers (mask, shadow, rounded clip, rasterized)
/// without inner animations are allowed and baked once during `Scene::build`; moving ones keep the
/// list baked on the game thread.
fn not_live(node: &Node, moved: bool) -> Option<NotLive> {
    let moved = moved || node.live.is_some();
    if node.changing || node.ticking {
        return Some("a view that changes by itself".into());
    }
    if (node.gl || node.video) && moved {
        return Some("a GL or video view that moves or fades".into());
    }
    if !node.picture_motion.is_empty() {
        return Some("a contents animation".into());
    }
    if let Some(kind) = one_picture(node) {
        let why = if moved {
            "that moves"
        } else if inside(node)
            .any(|child| child.live.is_some() || child.layer != 0 && animation::animating(child.layer))
        {
            "with an animation inside"
        } else if inside(node).any(|child| child.gl || child.video) {
            // (Its picture can't cut what is under a GL view in it.)
            "with a GL or video view inside"
        } else {
            ""
        };
        if !why.is_empty() {
            return Some(format!("a layer drawn as one picture {why}: {} ({kind})", class_of(node)).into());
        }
    }
    if node.layer != 0 && node.live.is_none() && animation::animating(node.layer) {
        return Some("an animation the phone can't run".into());
    }
    node.children
        .iter()
        .map(|child| &**child)
        .chain(node.mask.as_deref())
        .find_map(|child| not_live(child, moved))
}

/// What makes `node` a layer drawn as one picture (`walk` draws it into one,
/// or cuts it to its rounded corners), `None` when nothing does.
fn one_picture(node: &Node) -> Option<String> {
    let kinds = [
        (node.mask.is_some(), "mask"),
        (node.shadow.is_some(), "shadow"),
        (node.rasterized, "rasterized"),
        (!node.effects.is_empty() || node.mixes_inside(), "filters"),
        (node.clips && node.radius > 0.0, "rounded clip"),
    ];
    let kinds: Vec<&str> = kinds.iter().filter(|(is, _)| *is).map(|(_, kind)| *kind).collect();
    (!kinds.is_empty()).then(|| kinds.join(", "))
}

/// Every layer inside `node` (its mask's too), not `node` itself.
fn inside(node: &Node) -> impl Iterator<Item = &Node> {
    let mut left: Vec<&Node> = node
        .children
        .iter()
        .map(|child| &**child)
        .chain(node.mask.as_deref())
        .collect();
    std::iter::from_fn(move || {
        let next = left.pop()?;
        left.extend(next.children.iter().map(|child| &**child).chain(next.mask.as_deref()));
        Some(next)
    })
}

/// The class of the view or layer `node` was built from, for a log line.
fn class_of(node: &Node) -> String {
    if node.id == 0 {
        return "a replicator's copy".into();
    }
    let runtime = runtime::lock();
    runtime.class_name(runtime.class_of(node.id))
}

/// The still layers drawn as one picture in `node` (outermost only).
fn still_nodes(node: &Node, out: &mut Vec<usize>) {
    if one_picture(node).is_some() {
        out.push(node as *const Node as usize);
    } else {
        node.children.iter().for_each(|child| still_nodes(child, out));
    }
}

/// The animations of `node` and what is under it.
fn live_nodes(node: &Node, out: &mut Vec<Arc<LiveAnim>>) {
    out.extend(node.live.clone());
    node.children.iter().for_each(|child| live_nodes(child, out));
}

/// Every picture `node` and what is under it may draw, hidden ones too
/// (unplaced: only their files count): its background, contents and border
/// as `walk` names them. A still layer drawn as one picture is made apart.
fn every_picture(node: &Node, out: &mut Vec<Picture>) {
    if one_picture(node).is_some() {
        return;
    }
    let size = node.frame.size;
    let over_bounds = |path: String| Shown {
        path,
        mode: 0,
        size: (1.0, 1.0),
        rect: Rect {
            origin: Point::default(),
            size,
        },
        caps: None,
        tile: false,
        text: None,
        alpha: 1.0,
    };
    let background = node.background.filter(|color| color[3] > 0.0 && !node.gl).map(|color| {
        over_bounds(if node.radius > 0.0 {
            box_path(node, size, color, None)
        } else {
            color_path(color)
        })
    });
    let gpu_picture = node
        .gl_frame
        .as_ref()
        .map(|frame| over_bounds(format!("{CG_IMAGE_PREFIX}{:x}", frame.image_id())));
    let border = node
        .border
        .map(|border| over_bounds(box_path(node, size, [0.0; 4], Some(border))));
    for shown in background
        .iter()
        .chain(gpu_picture.iter())
        .chain(&node.pictures)
        .chain(border.iter())
    {
        for (path, _, _, _) in parts(shown) {
            if !out
                .iter()
                .any(|picture: &Picture| picture.path == path && picture.text == shown.text)
            {
                out.push(Picture {
                    path,
                    text: shown.text.clone(),
                    ..mark_picture(Rect::default())
                });
            }
        }
    }
    node.children.iter().for_each(|child| every_picture(child, out));
}

fn scenes() -> MutexGuard<'static, Vec<(u64, Option<u64>, Arc<Scene>)>> {
    SCENES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
