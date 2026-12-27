//! Composed pictures for `AVPlayerItemVideoOutput` when its item has a video composition.
//!
//! Used by `super::video_output`.
//!
//! Uses the compositor session of `crate::apple::media::video_assets`.
//!
//! Main parts, in order: the kept compositors, whether a new picture is due, drawing one, and
//! letting a compositor go.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::media::video_assets::VideoCompositorSession;
use crate::apple_objects::runtime::Id;

/// Outputs keeping a compositor and its decoders at once.
const MAX_COMPOSERS: usize = 2;

struct Composer {
    item: Id,
    composition: Id,
    /// `None` while a picture is being drawn, so no lock is held over the game's compositor.
    session: Option<VideoCompositorSession>,
    frame_seconds: f64,
    last_frame: Option<i64>,
    last_used: u64,
    /// Which drawing may put a compositor back; another one, or a removed output, ends its turn.
    drawing: u64,
}

#[derive(Default)]
struct Composers {
    by_output: HashMap<Id, Composer>,
    uses: u64,
}

static COMPOSERS: Mutex<Option<Composers>> = Mutex::new(None);

fn composers() -> MutexGuard<'static, Option<Composers>> {
    COMPOSERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn frame_number(seconds: f64, frame_seconds: f64) -> i64 {
    (seconds / frame_seconds + 1e-6).floor() as i64
}

/// Whether the frame at `seconds` differs from the one this output was last given.
pub(super) fn has_new(output: Id, item: Id, composition: Id, seconds: f64) -> bool {
    let guard = composers();
    let Some(composer) = guard.as_ref().and_then(|table| table.by_output.get(&output)) else {
        return true;
    };
    composer.item != item
        || composer.composition != composition
        || composer.last_frame != Some(frame_number(seconds, composer.frame_seconds))
}

/// Draws the composed frame at `seconds` as a BGRA pixel buffer the caller lets go of; 0 when
/// it can't be drawn.
pub(super) fn copy(output: Id, item: Id, asset: Id, composition: Id, seconds: f64) -> Id {
    let (kept, drawing) = take(output, item, composition);
    let mut session = match kept {
        Some(session) => session,
        None => match VideoCompositorSession::new(asset, composition, false, true) {
            Ok(session) => session,
            Err(reason) => {
                crate::log!("AVPlayerItemVideoOutput: {reason}");
                return 0;
            }
        },
    };
    let frame_seconds = session.frame_duration_seconds();
    let picture = session.render_pixel_buffer(seconds).unwrap_or_else(|reason| {
        crate::log!("AVPlayerItemVideoOutput: {reason}");
        0
    });
    keep(
        output,
        Composer {
            item,
            composition,
            session: Some(session),
            frame_seconds,
            last_frame: (picture != 0).then(|| frame_number(seconds, frame_seconds)),
            last_used: drawing,
            drawing,
        },
    );
    picture
}

/// The kept compositor, if it is for this item and composition, and the number of this drawing.
fn take(output: Id, item: Id, composition: Id) -> (Option<VideoCompositorSession>, u64) {
    let (session, replaced, drawing) = {
        let mut guard = composers();
        let table = guard.get_or_insert_with(Composers::default);
        table.uses += 1;
        let drawing = table.uses;
        let fits = table
            .by_output
            .get(&output)
            .is_some_and(|composer| composer.item == item && composer.composition == composition);
        let replaced = if fits { None } else { table.by_output.remove(&output) };
        let composer = table.by_output.entry(output).or_insert(Composer {
            item,
            composition,
            session: None,
            frame_seconds: 1.0,
            last_frame: None,
            last_used: drawing,
            drawing,
        });
        composer.drawing = drawing;
        composer.last_used = drawing;
        (composer.session.take(), replaced, drawing)
    };
    drop(replaced);
    (session, drawing)
}

/// Puts a compositor back and closes the one used longest ago when there are too many.
fn keep(output: Id, composer: Composer) {
    let dropped = {
        let mut guard = composers();
        let table = guard.get_or_insert_with(Composers::default);
        let still_wanted = table
            .by_output
            .get(&output)
            .is_some_and(|kept| kept.drawing == composer.drawing);
        if still_wanted {
            let replaced = table.by_output.insert(output, composer);
            let oldest = (table.by_output.len() > MAX_COMPOSERS)
                .then(|| {
                    table
                        .by_output
                        .iter()
                        .min_by_key(|(_, composer)| composer.last_used)
                        .map(|(&output, _)| output)
                })
                .flatten();
            (replaced, oldest.and_then(|output| table.by_output.remove(&output)))
        } else {
            (Some(composer), None)
        }
    };
    drop(dropped);
}

/// Lets go of the compositor of an output that was removed.
pub(super) fn close(output: Id) {
    let removed = composers().as_mut().and_then(|table| table.by_output.remove(&output));
    drop(removed);
}
