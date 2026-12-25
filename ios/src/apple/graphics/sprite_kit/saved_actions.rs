//! Actions as Apple's action editor saved them.
//!
//! Used by `sprite_kit::register`; `super::saved_files` finds actions by their names. Uses
//! `super::{action, more_actions, saved_files}` and `services::system::saved_entries`.
//!
//! What the entries mean was read from files that open projects publish. A kind that is not known waits as long
//! as it would have taken, so that what comes after it keeps its time.
//!
//! Main parts, in order: `register`, `make_action_of`, and the kinds with more than one meaning.

use super::action::{action_spec, make_action, ActionKind, ActionSpec};
use super::more_actions::MoreKind;
use super::saved_files::named_action;
use crate::apple::graphics::geometry::Point;
use crate::apple::services::system::saved_classes::make_saved;
use crate::apple::services::system::saved_entries::Saved;
use crate::apple_objects::runtime::Id;

/// The saved classes: how Apple calls the kinds of actions inside. The last one stands for all others.
const KINDS: [&str; 14] = [
    "SKMove",
    "SKScale",
    "SKRotate",
    "SKFade",
    "SKHide",
    "SKResize",
    "SKGroup",
    "SKSequence",
    "SKRepeat",
    "SKAnimate",
    "SKWait",
    "SKPlaySound",
    "SKReferencedAction",
    "SKAction",
];

pub(super) fn register() {
    make_saved(&KINDS, make_action_of);
}

fn make_action_of(coder: Id) -> Id {
    let saved = Saved::of(coder);
    let name = saved.class_name();
    let duration = saved.real("_duration", 0.0);
    let kind = match name.as_str() {
        "SKMove" => move_of(&saved),
        "SKScale" => scale_of(&saved),
        "SKRotate" => {
            let angle = saved.real("_rotZ", 0.0);
            match saved.flag("_isRelative", false) {
                true => ActionKind::RotateBy { delta_angle: angle },
                false => ActionKind::RotateTo {
                    target_angle: angle,
                    shortest_unit_arc: saved.flag("_isUnitArc", false),
                },
            }
        }
        "SKFade" => {
            let alpha = saved.real("_alphaTarget", 1.0);
            match saved.flag("_isRelative", false) {
                true => ActionKind::FadeAlphaBy { delta_alpha: alpha },
                false => ActionKind::FadeAlphaTo { target_alpha: alpha },
            }
        }
        "SKHide" => ActionKind::SetHidden {
            hidden: saved.flag("_hiddenValue", true),
        },
        "SKResize" => {
            let side = |used, key| saved.flag(used, true).then(|| saved.real(key, 0.0));
            ActionKind::More(MoreKind::Resize {
                sides: [side("_useW", "_sizeTarget.width"), side("_useH", "_sizeTarget.height")],
                added: saved.flag("_isRelative", false),
            })
        }
        "SKGroup" => ActionKind::Group {
            actions: specs_of(&saved, "_actions"),
        },
        "SKSequence" => ActionKind::Sequence {
            actions: specs_of(&saved, "_actions"),
        },
        "SKRepeat" => {
            let times = saved.whole("_timesToRepeat", 0).max(0) as usize;
            let endless = saved.flag("_forever", times == 0);
            match action_spec(saved.object("_repeatedAction")) {
                Some(action) => ActionKind::Repeat {
                    action: Box::new(action),
                    count: (!endless).then_some(times),
                },
                None => ActionKind::Wait { duration_range: 0.0 },
            }
        }
        "SKAnimate" => ActionKind::AnimateTextures {
            textures: saved.objects("_textures"),
            time_per_frame: saved.real("_timePerFrame", 0.0).max(0.0),
            resize: saved.flag("_resize", false),
            restore: saved.flag("_restore", false),
        },
        "SKWait" => ActionKind::Wait {
            duration_range: saved.real("_durationRange", 0.0),
        },
        "SKPlaySound" => ActionKind::PlaySound {
            file_name: saved.text("_fileName").unwrap_or_default(),
            wait_for_completion: saved.flag("_wait", true),
        },
        "SKReferencedAction" => {
            let name = saved.text("_referencedActionName").unwrap_or_default();
            return named_action(&name).map_or(0, make_action);
        }
        _ => {
            crate::log!("SpriteKit: a saved {name} is not known; it only waits");
            ActionKind::Wait { duration_range: 0.0 }
        }
    };
    let mut spec = ActionSpec::new(kind, duration);
    spec.timing_mode = saved.whole("_timingMode", 0) as isize;
    make_action(spec)
}

fn specs_of(saved: &Saved, key: &str) -> Vec<ActionSpec> {
    saved.objects(key).into_iter().filter_map(action_spec).collect()
}

fn move_of(saved: &Saved) -> ActionKind {
    let (x, y) = (saved.real("_posTarget.x", 0.0), saved.real("_posTarget.y", 0.0));
    let (across, up) = (saved.flag("_useX", true), saved.flag("_useY", true));
    match (saved.flag("_isRelative", false), across, up) {
        (_, false, false) => ActionKind::Wait { duration_range: 0.0 },
        (true, ..) => ActionKind::MoveBy {
            delta_x: if across { x } else { 0.0 },
            delta_y: if up { y } else { 0.0 },
        },
        (false, true, false) => ActionKind::MoveToX { target_x: x },
        (false, false, true) => ActionKind::MoveToY { target_y: y },
        (false, ..) => ActionKind::MoveTo { target: Point { x, y } },
    }
}

fn scale_of(saved: &Saved) -> ActionKind {
    if saved.flag("_isTargetSizeBased", false) {
        return ActionKind::More(MoreKind::ScaleToSize(saved.size("_targetSize").unwrap_or_default()));
    }
    let (x, y) = (saved.real("_scaleTargetX", 1.0), saved.real("_scaleTargetY", 1.0));
    let (across, up) = (saved.flag("_useX", true), saved.flag("_useY", true));
    match (saved.flag("_isRelative", false), across, up) {
        (_, false, false) => ActionKind::Wait { duration_range: 0.0 },
        (true, ..) => ActionKind::ScaleBy {
            scale_x: if across { x } else { 1.0 },
            scale_y: if up { y } else { 1.0 },
        },
        (false, true, false) => ActionKind::ScaleXTo { target_x: x },
        (false, false, true) => ActionKind::ScaleYTo { target_y: y },
        (false, ..) => ActionKind::ScaleTo {
            target_x: x,
            target_y: y,
        },
    }
}
