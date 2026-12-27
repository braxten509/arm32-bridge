//! Additional built-in Core Image filters: distortions, halftones, stylize, generators, and transitions.
//!
//! Used by `super::filter_list` (`all_kinds` and `build`) and implemented in `super::extra_filters`.
//! Uses `super::filter_list::{FilterKind, Start, BLACK, COLOR_EFFECT, IMAGE, WHITE}`.
//!
//! Main parts, in order: category constants, input shorthand helpers, and the `EXTRA` filter table.

use std::f64::consts::{FRAC_PI_2, PI};

use super::filter_list::{FilterKind, Start, COLOR_EFFECT, IMAGE, WHITE};

const BLUR: &str = "CICategoryBlur";
const DISTORTION: &str = "CICategoryDistortionEffect";
const GENERATOR: &str = "CICategoryGenerator";
const GEOMETRY: &str = "CICategoryGeometryAdjustment";
const HALFTONE: &str = "CICategoryHalftoneEffect";
const STYLIZE: &str = "CICategoryStylize";
const TILE: &str = "CICategoryTileEffect";
const TRANSITION: &str = "CICategoryTransition";

type Input = (&'static str, Start);

const CENTER: Input = ("inputCenter", Start::Vector(&[150.0, 150.0]));
const TARGET: Input = ("inputTargetImage", Start::Image);
const EXTENT: Input = ("inputExtent", Start::Vector(&[0.0, 0.0, 300.0, 300.0]));
const TOP_LEFT: Input = ("inputTopLeft", Start::Vector(&[118.0, 484.0]));
const TOP_RIGHT: Input = ("inputTopRight", Start::Vector(&[646.0, 507.0]));
const BOTTOM_RIGHT: Input = ("inputBottomRight", Start::Vector(&[548.0, 140.0]));
const BOTTOM_LEFT: Input = ("inputBottomLeft", Start::Vector(&[155.0, 153.0]));

const fn number(key: &'static str, first: f64) -> Input {
    (key, Start::Number(first))
}

const fn vector(key: &'static str, first: &'static [f64]) -> Input {
    (key, Start::Vector(first))
}

const fn flag(key: &'static str, first: bool) -> Input {
    (key, Start::Bool(first))
}

const fn color(key: &'static str, rgba: [f64; 4]) -> Input {
    (key, Start::Color(rgba))
}

const fn kind(
    name: &'static str,
    display: &'static str,
    category: &'static str,
    inputs: &'static [Input],
) -> FilterKind {
    FilterKind {
        name,
        display,
        category,
        inputs,
    }
}

/// Additional built-in Core Image filters registered alongside `FILTERS` and `MORE`.
pub(super) static EXTRA: &[FilterKind] = &[
    kind(
        "CIDocumentEnhancer",
        "Document Enhancer",
        COLOR_EFFECT,
        &[IMAGE, number("inputAmount", 1.0)],
    ),
    kind("CIThermal", "Thermal", COLOR_EFFECT, &[IMAGE]),
    kind("CIXRay", "X-Ray", COLOR_EFFECT, &[IMAGE]),
    kind(
        "CIDither",
        "Dither",
        COLOR_EFFECT,
        &[IMAGE, number("inputIntensity", 0.1)],
    ),
    kind(
        "CICircleSplashDistortion",
        "Circle Splash Distortion",
        DISTORTION,
        &[IMAGE, CENTER, number("inputRadius", 150.0)],
    ),
    kind(
        "CIVortexDistortion",
        "Vortex Distortion",
        DISTORTION,
        &[IMAGE, CENTER, number("inputRadius", 300.0), number("inputAngle", 56.55)],
    ),
    kind(
        "CILightTunnel",
        "Light Tunnel Distortion",
        DISTORTION,
        &[
            IMAGE,
            CENTER,
            number("inputRotation", 0.0),
            number("inputRadius", 100.0),
        ],
    ),
    kind(
        "CIDisplacementDistortion",
        "Displacement Distortion",
        DISTORTION,
        &[
            IMAGE,
            ("inputDisplacementImage", Start::Image),
            number("inputScale", 50.0),
        ],
    ),
    kind(
        "CIPerspectiveCorrection",
        "Perspective Correction",
        GEOMETRY,
        &[
            IMAGE,
            TOP_LEFT,
            TOP_RIGHT,
            BOTTOM_RIGHT,
            BOTTOM_LEFT,
            flag("inputCrop", true),
        ],
    ),
    kind(
        "CIPerspectiveTile",
        "Perspective Tile",
        TILE,
        &[IMAGE, TOP_LEFT, TOP_RIGHT, BOTTOM_RIGHT, BOTTOM_LEFT],
    ),
    kind(
        "CIKaleidoscope",
        "Kaleidoscope",
        TILE,
        &[IMAGE, number("inputCount", 6.0), CENTER, number("inputAngle", 0.0)],
    ),
    kind(
        "CIFourfoldTranslatedTile",
        "Fourfold Translated Tile",
        TILE,
        &[
            IMAGE,
            CENTER,
            number("inputAngle", 0.0),
            number("inputWidth", 100.0),
            number("inputAcuteAngle", FRAC_PI_2),
        ],
    ),
    kind(
        "CIFourfoldReflectedTile",
        "Fourfold Reflected Tile",
        TILE,
        &[
            IMAGE,
            CENTER,
            number("inputAngle", 0.0),
            number("inputWidth", 100.0),
            number("inputAcuteAngle", FRAC_PI_2),
        ],
    ),
    kind("CIEdgeWork", "Edge Work", STYLIZE, &[IMAGE, number("inputRadius", 3.0)]),
    kind(
        "CIHexagonalPixellate",
        "Hexagonal Pixelate",
        STYLIZE,
        &[IMAGE, CENTER, number("inputScale", 8.0)],
    ),
    kind(
        "CICrystallize",
        "Crystallize",
        STYLIZE,
        &[IMAGE, number("inputRadius", 20.0), CENTER],
    ),
    kind(
        "CIPointillize",
        "Pointillize",
        STYLIZE,
        &[IMAGE, number("inputRadius", 20.0), CENTER],
    ),
    kind("CIComicEffect", "Comic Effect", STYLIZE, &[IMAGE]),
    kind(
        "CIDotScreen",
        "Dot Screen",
        HALFTONE,
        &[
            IMAGE,
            CENTER,
            number("inputAngle", 0.0),
            number("inputWidth", 6.0),
            number("inputSharpness", 0.7),
        ],
    ),
    kind(
        "CILineScreen",
        "Line Screen",
        HALFTONE,
        &[
            IMAGE,
            CENTER,
            number("inputAngle", 0.0),
            number("inputWidth", 6.0),
            number("inputSharpness", 0.7),
        ],
    ),
    kind(
        "CICircularScreen",
        "Circular Screen",
        HALFTONE,
        &[IMAGE, CENTER, number("inputWidth", 6.0), number("inputSharpness", 0.7)],
    ),
    kind(
        "CINoiseReduction",
        "Noise Reduction",
        BLUR,
        &[IMAGE, number("inputNoiseLevel", 0.02), number("inputSharpness", 0.4)],
    ),
    kind(
        "CIDepthOfField",
        "Depth of Field",
        STYLIZE,
        &[
            IMAGE,
            vector("inputPoint0", &[0.0, 300.0]),
            vector("inputPoint1", &[300.0, 300.0]),
            number("inputSaturation", 1.5),
            number("inputUnsharpMaskRadius", 2.5),
            number("inputUnsharpMaskIntensity", 0.5),
            number("inputRadius", 6.0),
        ],
    ),
    kind(
        "CISpotLight",
        "Spot Light",
        STYLIZE,
        &[
            IMAGE,
            vector("inputLightPosition", &[400.0, 600.0, 150.0]),
            vector("inputLightPointsAt", &[200.0, 200.0, 0.0]),
            number("inputBrightness", 3.0),
            number("inputConcentration", 0.1),
            color("inputColor", WHITE),
        ],
    ),
    kind(
        "CISpotColor",
        "Spot Color",
        STYLIZE,
        &[
            IMAGE,
            color("inputCenterColor1", [0.0784, 0.0627, 0.0706, 1.0]),
            color("inputReplacementColor1", [0.4392, 0.1922, 0.1961, 1.0]),
            number("inputCloseness1", 0.22),
            number("inputContrast1", 0.98),
            color("inputCenterColor2", [0.5255, 0.3059, 0.3451, 1.0]),
            color("inputReplacementColor2", [0.9137, 0.5608, 0.5059, 1.0]),
            number("inputCloseness2", 0.15),
            number("inputContrast2", 0.98),
            color("inputCenterColor3", [0.9216, 0.4549, 0.3333, 1.0]),
            color("inputReplacementColor3", [0.9098, 0.7529, 0.6078, 1.0]),
            number("inputCloseness3", 0.5),
            number("inputContrast3", 0.99),
        ],
    ),
    kind(
        "CISunbeamsGenerator",
        "Sunbeams",
        GENERATOR,
        &[
            CENTER,
            color("inputColor", [1.0, 0.5, 0.0, 1.0]),
            number("inputSunRadius", 40.0),
            number("inputMaxStriationRadius", 2.58),
            number("inputStriationStrength", 0.5),
            number("inputStriationContrast", 1.375),
            number("inputTime", 0.0),
        ],
    ),
    kind(
        "CIStarShineGenerator",
        "Star Shine",
        GENERATOR,
        &[
            CENTER,
            color("inputColor", [1.0, 0.8, 0.6, 1.0]),
            number("inputRadius", 50.0),
            number("inputCrossScale", 15.0),
            number("inputCrossAngle", 0.6),
            number("inputCrossOpacity", -2.0),
            number("inputCrossWidth", 2.5),
            number("inputEpsilon", -2.0),
        ],
    ),
    kind(
        "CIQRCodeGenerator",
        "QR Code Generator",
        GENERATOR,
        &[
            ("inputMessage", Start::Data),
            ("inputCorrectionLevel", Start::Text("M")),
        ],
    ),
    kind(
        "CICode128BarcodeGenerator",
        "Code 128 Barcode Generator",
        GENERATOR,
        &[
            ("inputMessage", Start::Data),
            number("inputQuietSpace", 10.0),
            number("inputBarcodeHeight", 32.0),
        ],
    ),
    kind(
        "CIBarsSwipeTransition",
        "Bars Swipe Transition",
        TRANSITION,
        &[
            IMAGE,
            TARGET,
            number("inputAngle", PI),
            number("inputWidth", 30.0),
            number("inputBarOffset", 10.0),
            number("inputTime", 0.0),
        ],
    ),
    kind(
        "CIModTransition",
        "Mod",
        TRANSITION,
        &[
            IMAGE,
            TARGET,
            CENTER,
            number("inputTime", 0.0),
            number("inputAngle", 2.0),
            number("inputRadius", 150.0),
            number("inputCompression", 300.0),
        ],
    ),
    kind(
        "CIFlashTransition",
        "Flash",
        TRANSITION,
        &[
            IMAGE,
            TARGET,
            CENTER,
            EXTENT,
            color("inputColor", [1.0, 0.8, 0.6, 1.0]),
            number("inputTime", 0.0),
            number("inputMaxStriationRadius", 2.58),
            number("inputStriationStrength", 0.5),
            number("inputStriationContrast", 1.375),
            number("inputFadeThreshold", 0.85),
        ],
    ),
    kind(
        "CICopyMachineTransition",
        "Copy Machine",
        TRANSITION,
        &[
            IMAGE,
            TARGET,
            EXTENT,
            color("inputColor", [0.6, 1.0, 0.8, 1.0]),
            number("inputTime", 0.0),
            number("inputAngle", 0.0),
            number("inputWidth", 200.0),
            number("inputOpacity", 1.3),
        ],
    ),
    kind(
        "CIDisintegrateWithMaskTransition",
        "Disintegrate With Mask",
        TRANSITION,
        &[
            IMAGE,
            TARGET,
            ("inputMaskImage", Start::Image),
            number("inputTime", 0.0),
            number("inputShadowRadius", 8.0),
            number("inputShadowDensity", 0.65),
            vector("inputShadowOffset", &[0.0, -10.0]),
        ],
    ),
    kind(
        "CIPageCurlTransition",
        "Page Curl",
        TRANSITION,
        &[
            IMAGE,
            TARGET,
            ("inputBacksideImage", Start::Image),
            ("inputShadingImage", Start::Image),
            EXTENT,
            number("inputTime", 0.0),
            number("inputAngle", 0.0),
            number("inputRadius", 100.0),
        ],
    ),
    kind(
        "CIRippleTransition",
        "Ripple",
        TRANSITION,
        &[
            IMAGE,
            TARGET,
            ("inputShadingImage", Start::Image),
            CENTER,
            EXTENT,
            number("inputTime", 0.0),
            number("inputWidth", 100.0),
            number("inputScale", 50.0),
        ],
    ),
];
