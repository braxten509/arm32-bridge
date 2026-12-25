//! What an `SKAction` becomes when it is played backwards.
//!
//! Used by `action` for `reversedAction`, also for the actions inside lists.
//!
//! Uses `super::{action, more_actions}`. The rules were read from Apple's answers.
//!
//! Main parts, in order: `ActionSpec::reversed`.

use super::action::{ActionKind, ActionSpec};

impl ActionSpec {
    /// Produces the reversed counterpart of this action following SpriteKit rules.
    ///
    /// Actions that go to a fixed value have no way back: the same time passes and nothing moves.
    pub(super) fn reversed(&self) -> Self {
        let mut duration = self.duration;
        let kind = match &self.kind {
            ActionKind::More(more) => {
                let (kind, time) = more.reversed(duration);
                duration = time;
                kind
            }
            ActionKind::MoveTo { .. }
            | ActionKind::MoveToX { .. }
            | ActionKind::MoveToY { .. }
            | ActionKind::RotateTo { .. }
            | ActionKind::ScaleTo { .. }
            | ActionKind::ScaleXTo { .. }
            | ActionKind::ScaleYTo { .. } => ActionKind::Wait { duration_range: 0.0 },
            ActionKind::Colorize {
                color,
                color_object,
                blend_factor,
            } => ActionKind::Colorize {
                color: *color,
                color_object: *color_object,
                blend_factor: 1.0 - blend_factor,
            },
            ActionKind::MoveBy { delta_x, delta_y } => ActionKind::MoveBy {
                delta_x: -delta_x,
                delta_y: -delta_y,
            },
            ActionKind::RotateBy { delta_angle } => ActionKind::RotateBy {
                delta_angle: -delta_angle,
            },
            ActionKind::ScaleBy { scale_x, scale_y } => ActionKind::ScaleBy {
                scale_x: if *scale_x != 0.0 { 1.0 / scale_x } else { 1.0 },
                scale_y: if *scale_y != 0.0 { 1.0 / scale_y } else { 1.0 },
            },
            ActionKind::FadeAlphaBy { delta_alpha } => ActionKind::FadeAlphaBy {
                delta_alpha: -delta_alpha,
            },
            // Fading in and out are each other's way back, at once; any other goal stays the same.
            ActionKind::FadeAlphaTo { target_alpha } => {
                duration = 0.0;
                ActionKind::FadeAlphaTo {
                    target_alpha: match *target_alpha {
                        0.0 => 1.0,
                        1.0 => 0.0,
                        other => other,
                    },
                }
            }
            ActionKind::SetHidden { hidden } => ActionKind::SetHidden { hidden: !hidden },
            ActionKind::AnimateTextures {
                textures,
                time_per_frame,
                resize,
                restore,
            } => {
                let mut reversed_textures = textures.clone();
                reversed_textures.reverse();
                ActionKind::AnimateTextures {
                    textures: reversed_textures,
                    time_per_frame: *time_per_frame,
                    resize: *resize,
                    restore: *restore,
                }
            }
            ActionKind::Sequence { actions } => ActionKind::Sequence {
                actions: actions.iter().rev().map(ActionSpec::reversed).collect(),
            },
            ActionKind::Group { actions } => ActionKind::Group {
                actions: actions.iter().map(ActionSpec::reversed).collect(),
            },
            ActionKind::Repeat { action, count } => ActionKind::Repeat {
                action: Box::new(action.reversed()),
                count: *count,
            },
            ActionKind::RunActionOnChild { action, child_name } => ActionKind::RunActionOnChild {
                action: Box::new(action.reversed()),
                child_name: child_name.clone(),
            },
            other => other.clone(),
        };
        ActionSpec {
            kind,
            duration,
            timing_mode: self.timing_mode,
            timing_function: self.timing_function.clone(),
            speed: self.speed,
        }
    }
}
