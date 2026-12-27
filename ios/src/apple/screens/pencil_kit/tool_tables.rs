//! Objective-C class metadata table for PencilKit tools, picker items, tool picker, and canvas view.
//!
//! Used by `super::tools`. Uses `shared::described`.
//!
//! Main parts, in order: `CLASSES` table describing `PKInk`, `PKTool`, `PKInkingTool`,
//! `PKEraserTool`, `PKLassoTool`, `PKResponderState`, `PKToolPicker*`, and `PKCanvasView`.

use crate::apple::shared::described::{Answer, Described, Kind, BARE};

pub(super) const CLASSES: &[Described] = &[
    Described {
        name: "PKInk",
        properties: &[
            ("inkType", Kind::Text("com.apple.ink.pen")),
            ("color", Kind::Strong),
            ("requiredContentVersion", Kind::Whole(1)),
        ],
        of_object: &[("initWithInkType:color:", Answer::Fill(&["inkType", "color"]))],
        ..BARE
    },
    Described { name: "PKTool", ..BARE },
    Described {
        name: "PKInkingTool",
        parent: "PKTool",
        properties: &[
            ("ink", Kind::Strong),
            ("inkType", Kind::Text("com.apple.ink.pen")),
            ("color", Kind::Strong),
            ("width", Kind::Real(4.0)),
            ("azimuth", Kind::Real(0.0)),
            ("requiredContentVersion", Kind::Whole(1)),
        ],
        ..BARE
    },
    Described {
        name: "PKEraserTool",
        parent: "PKTool",
        properties: &[("eraserType", Kind::Whole(0)), ("width", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "PKLassoTool",
        parent: "PKTool",
        of_object: &[("init", Answer::Itself)],
        ..BARE
    },
    Described {
        name: "PKResponderState",
        properties: &[
            ("activeToolPicker", Kind::Strong),
            ("toolPickerVisibility", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "PKToolPickerItem",
        properties: &[("identifier", Kind::Copied), ("tool", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "PKToolPickerInkingItem",
        parent: "PKToolPickerItem",
        properties: &[("inkingTool", Kind::Strong), ("allowsColorSelection", Kind::Flag(true))],
        ..BARE
    },
    Described {
        name: "PKToolPickerEraserItem",
        parent: "PKToolPickerItem",
        properties: &[("eraserTool", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "PKToolPickerLassoItem",
        parent: "PKToolPickerItem",
        properties: &[("lassoTool", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "PKToolPickerRulerItem",
        parent: "PKToolPickerItem",
        of_object: &[("init", Answer::Itself)],
        ..BARE
    },
    Described {
        name: "PKToolPickerScribbleItem",
        parent: "PKToolPickerItem",
        of_object: &[("init", Answer::Itself)],
        ..BARE
    },
    Described {
        name: "PKToolPickerCustomItemConfiguration",
        properties: &[
            ("identifier", Kind::Copied),
            ("name", Kind::Copied),
            ("defaultColor", Kind::Strong),
            ("defaultWidth", Kind::Real(4.0)),
            ("widthVariants", Kind::Strong),
            ("allowsColorSelection", Kind::Flag(true)),
            ("toolAttributeControls", Kind::Whole(0)),
        ],
        of_object: &[
            ("initWithIdentifier:name:", Answer::Fill(&["identifier", "name"])),
            ("r", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PKToolPickerCustomItem",
        parent: "PKToolPickerItem",
        properties: &[
            ("configuration", Kind::Copied),
            ("color", Kind::Strong),
            ("width", Kind::Real(4.0)),
            ("allowsColorSelection", Kind::Flag(true)),
        ],
        of_object: &[
            ("initWithConfiguration:", Answer::Fill(&["configuration"])),
            ("reloadImage", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PKToolPicker",
        properties: &[
            ("delegate", Kind::Weak),
            ("accessoryItem", Kind::Strong),
            ("colorMaximumLinearExposure", Kind::Real(1.0)),
            ("colorUserInterfaceStyle", Kind::Whole(0)),
            ("overrideUserInterfaceStyle", Kind::Whole(0)),
            ("isRulerActive", Kind::Flag(false)),
            ("isVisible", Kind::Flag(false)),
            ("maximumSupportedContentVersion", Kind::Whole(2)),
            ("selectedTool", Kind::Strong),
            ("selectedToolItem", Kind::Strong),
            ("selectedToolItemIdentifier", Kind::Copied),
            ("showsDrawingPolicyControls", Kind::Flag(true)),
            ("stateAutosaveName", Kind::Copied),
            ("toolItems", Kind::Strong),
            ("defaultToolItems", Kind::Strong),
        ],
        of_class: &[("sharedToolPickerForWindow:", Answer::Shared)],
        ..BARE
    },
    Described {
        name: "PKCanvasView",
        parent: "UIScrollView",
        properties: &[
            ("delegate", Kind::Weak),
            ("drawing", Kind::Copied),
            ("tool", Kind::Copied),
            ("allowsFingerDrawing", Kind::Flag(true)),
            ("drawingPolicy", Kind::Whole(0)),
            ("isDrawingEnabled", Kind::Flag(true)),
            ("isRulerActive", Kind::Flag(false)),
            ("maximumSupportedContentVersion", Kind::Whole(2)),
            ("selectedStrokeIDs", Kind::Strong),
            ("drawingGestureRecognizer", Kind::Strong),
        ],
        ..BARE
    },
];
