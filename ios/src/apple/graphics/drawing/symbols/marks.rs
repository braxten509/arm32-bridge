//! The drawings of our own behind symbol names that show most often: arrows, crosses, signs and player keys.
//!
//! Used by `super::reading` by name and `super::painting`, which draws them. Each lies in a square of side 1 with its
//! corner at the top left.
//!
//! Main parts, in order: `Mark`, and the drawings by name.

/// A piece of a drawing in a square of side 1, from the top left corner.
pub(super) enum Mark {
    Line(&'static [(f64, f64)]),
    /// An outline, full when the symbol's name asks for it or something is around it.
    Shape(&'static [(f64, f64)]),
    /// Middle, radius, and from where to where it goes, in turns from the right on, downward.
    Arc((f64, f64), f64, f64, f64),
    Dot((f64, f64), f64),
}

use Mark::{Arc, Dot, Line, Shape};

pub(super) const DRAWINGS: &[(&str, &[Mark])] = &[
    (
        "xmark",
        &[Line(&[(0.2, 0.2), (0.8, 0.8)]), Line(&[(0.8, 0.2), (0.2, 0.8)])],
    ),
    (
        "multiply",
        &[Line(&[(0.2, 0.2), (0.8, 0.8)]), Line(&[(0.8, 0.2), (0.2, 0.8)])],
    ),
    ("checkmark", &[Line(&[(0.17, 0.55), (0.4, 0.8), (0.83, 0.2)])]),
    (
        "plus",
        &[Line(&[(0.5, 0.15), (0.5, 0.85)]), Line(&[(0.15, 0.5), (0.85, 0.5)])],
    ),
    ("minus", &[Line(&[(0.15, 0.5), (0.85, 0.5)])]),
    ("chevron.left", &[Line(&[(0.65, 0.12), (0.3, 0.5), (0.65, 0.88)])]),
    ("chevron.backward", &[Line(&[(0.65, 0.12), (0.3, 0.5), (0.65, 0.88)])]),
    ("chevron.right", &[Line(&[(0.35, 0.12), (0.7, 0.5), (0.35, 0.88)])]),
    ("chevron.forward", &[Line(&[(0.35, 0.12), (0.7, 0.5), (0.35, 0.88)])]),
    ("chevron.up", &[Line(&[(0.12, 0.65), (0.5, 0.3), (0.88, 0.65)])]),
    ("chevron.down", &[Line(&[(0.12, 0.35), (0.5, 0.7), (0.88, 0.35)])]),
    (
        "arrow.left",
        &[
            Line(&[(0.9, 0.5), (0.12, 0.5)]),
            Line(&[(0.42, 0.18), (0.12, 0.5), (0.42, 0.82)]),
        ],
    ),
    (
        "arrow.backward",
        &[
            Line(&[(0.9, 0.5), (0.12, 0.5)]),
            Line(&[(0.42, 0.18), (0.12, 0.5), (0.42, 0.82)]),
        ],
    ),
    (
        "arrow.right",
        &[
            Line(&[(0.1, 0.5), (0.88, 0.5)]),
            Line(&[(0.58, 0.18), (0.88, 0.5), (0.58, 0.82)]),
        ],
    ),
    (
        "arrow.forward",
        &[
            Line(&[(0.1, 0.5), (0.88, 0.5)]),
            Line(&[(0.58, 0.18), (0.88, 0.5), (0.58, 0.82)]),
        ],
    ),
    (
        "arrow.up",
        &[
            Line(&[(0.5, 0.9), (0.5, 0.12)]),
            Line(&[(0.18, 0.42), (0.5, 0.12), (0.82, 0.42)]),
        ],
    ),
    (
        "arrow.down",
        &[
            Line(&[(0.5, 0.1), (0.5, 0.88)]),
            Line(&[(0.18, 0.58), (0.5, 0.88), (0.82, 0.58)]),
        ],
    ),
    (
        "square.and.arrow.up",
        &[
            Line(&[
                (0.35, 0.4),
                (0.18, 0.4),
                (0.18, 0.92),
                (0.82, 0.92),
                (0.82, 0.4),
                (0.65, 0.4),
            ]),
            Line(&[(0.5, 0.65), (0.5, 0.08)]),
            Line(&[(0.32, 0.25), (0.5, 0.08), (0.68, 0.25)]),
        ],
    ),
    ("play", &[Shape(&[(0.2, 0.1), (0.88, 0.5), (0.2, 0.9)])]),
    (
        "pause",
        &[
            Shape(&[(0.2, 0.12), (0.42, 0.12), (0.42, 0.88), (0.2, 0.88)]),
            Shape(&[(0.58, 0.12), (0.8, 0.12), (0.8, 0.88), (0.58, 0.88)]),
        ],
    ),
    (
        "stop",
        &[Shape(&[(0.15, 0.15), (0.85, 0.15), (0.85, 0.85), (0.15, 0.85)])],
    ),
    (
        "ellipsis",
        &[Dot((0.17, 0.5), 0.09), Dot((0.5, 0.5), 0.09), Dot((0.83, 0.5), 0.09)],
    ),
    (
        "line.3.horizontal",
        &[
            Line(&[(0.1, 0.25), (0.9, 0.25)]),
            Line(&[(0.1, 0.5), (0.9, 0.5)]),
            Line(&[(0.1, 0.75), (0.9, 0.75)]),
        ],
    ),
    (
        "line.horizontal.3",
        &[
            Line(&[(0.1, 0.25), (0.9, 0.25)]),
            Line(&[(0.1, 0.5), (0.9, 0.5)]),
            Line(&[(0.1, 0.75), (0.9, 0.75)]),
        ],
    ),
    (
        "info",
        &[
            Dot((0.48, 0.08), 0.09),
            Line(&[(0.34, 0.38), (0.52, 0.38), (0.52, 0.96)]),
            Line(&[(0.3, 0.96), (0.74, 0.96)]),
        ],
    ),
    (
        "exclamationmark",
        &[Line(&[(0.5, 0.12), (0.5, 0.6)]), Dot((0.5, 0.84), 0.07)],
    ),
    (
        "questionmark",
        &[
            Arc((0.5, 0.32), 0.2, 0.5, 1.15),
            Line(&[(0.62, 0.48), (0.5, 0.58), (0.5, 0.66)]),
            Dot((0.5, 0.86), 0.07),
        ],
    ),
    (
        "backward",
        &[
            Shape(&[(0.48, 0.22), (0.48, 0.78), (0.05, 0.5)]),
            Shape(&[(0.94, 0.22), (0.94, 0.78), (0.51, 0.5)]),
        ],
    ),
    (
        "forward",
        &[
            Shape(&[(0.06, 0.22), (0.06, 0.78), (0.49, 0.5)]),
            Shape(&[(0.52, 0.22), (0.52, 0.78), (0.95, 0.5)]),
        ],
    ),
    (
        "square.and.arrow.down",
        &[
            Line(&[
                (0.36, 0.36),
                (0.18, 0.36),
                (0.18, 0.96),
                (0.82, 0.96),
                (0.82, 0.36),
                (0.64, 0.36),
            ]),
            Line(&[(0.5, 0.04), (0.5, 0.66)]),
            Line(&[(0.32, 0.49), (0.5, 0.67), (0.68, 0.49)]),
        ],
    ),
];

pub(super) fn own_marks(name: &str) -> Option<&'static [Mark]> {
    DRAWINGS.iter().find(|known| known.0 == name).map(|known| known.1)
}
