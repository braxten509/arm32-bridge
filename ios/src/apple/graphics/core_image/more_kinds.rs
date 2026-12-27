//! The larger half of the built-in Core Image filters: their names, inputs and first values.
//!
//! Used by `super::filter_list`, whose table goes on here; `super::more_filters` builds them.
//! The first values were read off Apple's filters.
//!
//! Main parts, in order: categories, shared inputs, helpers for one entry, the table `MORE`.

use super::filter_list::{FilterKind, Start, BLACK, COLOR_ADJUSTMENT, COLOR_EFFECT, IMAGE, WHITE};

const BLUR: &str = "CICategoryBlur";
const SHARPEN: &str = "CICategorySharpen";
const STYLIZE: &str = "CICategoryStylize";
const DISTORTION: &str = "CICategoryDistortionEffect";
const GEOMETRY: &str = "CICategoryGeometryAdjustment";
const COMPOSITE: &str = "CICategoryCompositeOperation";
const TRANSITION: &str = "CICategoryTransition";
const REDUCTION: &str = "CICategoryReduction";
const GENERATOR: &str = "CICategoryGenerator";
const GRADIENT: &str = "CICategoryGradient";
const TILE: &str = "CICategoryTileEffect";

type Input = (&'static str, Start);

const BACKGROUND: Input = ("inputBackgroundImage", Start::Image);
const TARGET: Input = ("inputTargetImage", Start::Image);
const MASK: Input = ("inputMaskImage", Start::Image);
const CENTER: Input = ("inputCenter", Start::Vector(&[150.0, 150.0]));
const FIRST_COLOR: Input = ("inputColor0", Start::Color(WHITE));
const SECOND_COLOR: Input = ("inputColor1", Start::Color(BLACK));
const STRIP: Input = ("inputExtent", Start::Vector(&[0.0, 0.0, 640.0, 80.0]));
const POWERS: Start = Start::Vector(&[0.0, 1.0, 0.0, 0.0]);

const fn number(key: &'static str, first: f64) -> Input {
    (key, Start::Number(first))
}

const fn vector(key: &'static str, first: &'static [f64]) -> Input {
    (key, Start::Vector(first))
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

const fn blend(name: &'static str, display: &'static str) -> FilterKind {
    kind(name, display, COMPOSITE, &[IMAGE, BACKGROUND])
}

const fn photo(name: &'static str, display: &'static str) -> FilterKind {
    kind(
        name,
        display,
        COLOR_EFFECT,
        &[IMAGE, ("inputExtrapolate", Start::Bool(false))],
    )
}

const fn reduction(name: &'static str, display: &'static str) -> FilterKind {
    kind(name, display, REDUCTION, &[IMAGE, STRIP])
}

/// The filters built here.
pub(super) static MORE: &[FilterKind] = &[
    kind(
        "CIPixellate",
        "Pixelate",
        STYLIZE,
        &[IMAGE, CENTER, number("inputScale", 8.0)],
    ),
    kind("CIDiscBlur", "Disc Blur", BLUR, &[IMAGE, number("inputRadius", 8.0)]),
    kind(
        "CIMotionBlur",
        "Motion Blur",
        BLUR,
        &[IMAGE, number("inputRadius", 20.0), number("inputAngle", 0.0)],
    ),
    kind(
        "CIZoomBlur",
        "Zoom Blur",
        BLUR,
        &[IMAGE, CENTER, number("inputAmount", 20.0)],
    ),
    kind("CIMedianFilter", "Median", BLUR, &[IMAGE]),
    kind(
        "CIMorphologyMaximum",
        "Morphology Maximum",
        BLUR,
        &[IMAGE, number("inputRadius", 0.0)],
    ),
    kind(
        "CIMorphologyMinimum",
        "Morphology Minimum",
        BLUR,
        &[IMAGE, number("inputRadius", 0.0)],
    ),
    kind(
        "CIMorphologyGradient",
        "Morphology Gradient",
        BLUR,
        &[IMAGE, number("inputRadius", 5.0)],
    ),
    kind(
        "CIMaskedVariableBlur",
        "Masked Variable Blur",
        BLUR,
        &[IMAGE, ("inputMask", Start::Image), number("inputRadius", 5.0)],
    ),
    kind(
        "CIVignette",
        "Vignette",
        COLOR_EFFECT,
        &[IMAGE, number("inputIntensity", 0.0), number("inputRadius", 1.0)],
    ),
    kind(
        "CIVignetteEffect",
        "Vignette Effect",
        COLOR_EFFECT,
        &[
            IMAGE,
            CENTER,
            number("inputRadius", 150.0),
            number("inputIntensity", 1.0),
            number("inputFalloff", 0.5),
        ],
    ),
    kind(
        "CIBloom",
        "Bloom",
        STYLIZE,
        &[IMAGE, number("inputRadius", 10.0), number("inputIntensity", 0.5)],
    ),
    kind(
        "CIGloom",
        "Gloom",
        STYLIZE,
        &[IMAGE, number("inputRadius", 10.0), number("inputIntensity", 0.5)],
    ),
    kind("CIEdges", "Edges", STYLIZE, &[IMAGE, number("inputIntensity", 1.0)]),
    kind(
        "CISharpenLuminance",
        "Sharpen Luminance",
        SHARPEN,
        &[IMAGE, number("inputSharpness", 0.4), number("inputRadius", 1.69)],
    ),
    kind(
        "CIUnsharpMask",
        "Unsharp Mask",
        SHARPEN,
        &[IMAGE, number("inputRadius", 2.5), number("inputIntensity", 0.5)],
    ),
    kind(
        "CIConvolution3X3",
        "3 by 3 Convolution",
        STYLIZE,
        &[
            IMAGE,
            vector("inputWeights", &[0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0]),
            number("inputBias", 0.0),
        ],
    ),
    kind(
        "CIConvolution5X5",
        "5 by 5 Convolution",
        STYLIZE,
        &[
            IMAGE,
            vector(
                "inputWeights",
                &[
                    0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                    0.0, 0.0, 0.0, 0.0, 0.0,
                ],
            ),
            number("inputBias", 0.0),
        ],
    ),
    kind(
        "CIVibrance",
        "Vibrance",
        COLOR_ADJUSTMENT,
        &[IMAGE, number("inputAmount", 0.0)],
    ),
    kind(
        "CITemperatureAndTint",
        "Temperature and Tint",
        COLOR_ADJUSTMENT,
        &[
            IMAGE,
            vector("inputNeutral", &[6500.0, 0.0]),
            vector("inputTargetNeutral", &[6500.0, 0.0]),
        ],
    ),
    kind(
        "CIToneCurve",
        "Tone Curve",
        COLOR_ADJUSTMENT,
        &[
            IMAGE,
            vector("inputPoint0", &[0.0, 0.0]),
            vector("inputPoint1", &[0.25, 0.25]),
            vector("inputPoint2", &[0.5, 0.5]),
            vector("inputPoint3", &[0.75, 0.75]),
            vector("inputPoint4", &[1.0, 1.0]),
            ("inputExtrapolate", Start::Bool(false)),
        ],
    ),
    kind(
        "CIColorPolynomial",
        "Color Polynomial",
        COLOR_ADJUSTMENT,
        &[
            IMAGE,
            ("inputRedCoefficients", POWERS),
            ("inputGreenCoefficients", POWERS),
            ("inputBlueCoefficients", POWERS),
            ("inputAlphaCoefficients", POWERS),
        ],
    ),
    kind(
        "CIColorCrossPolynomial",
        "Color Cross Polynomial",
        COLOR_EFFECT,
        &[
            IMAGE,
            vector(
                "inputRedCoefficients",
                &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            ),
            vector(
                "inputGreenCoefficients",
                &[0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            ),
            vector(
                "inputBlueCoefficients",
                &[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            ),
        ],
    ),
    kind(
        "CIColorThreshold",
        "Color Threshold",
        COLOR_ADJUSTMENT,
        &[IMAGE, number("inputThreshold", 0.5)],
    ),
    kind(
        "CIHighlightShadowAdjust",
        "Highlight and Shadow Adjust",
        STYLIZE,
        &[
            IMAGE,
            number("inputRadius", 0.0),
            number("inputShadowAmount", 0.0),
            number("inputHighlightAmount", 1.0),
        ],
    ),
    kind(
        "CIColorMap",
        "Color Map",
        COLOR_EFFECT,
        &[IMAGE, ("inputGradientImage", Start::Image)],
    ),
    photo("CIPhotoEffectMono", "Photo Effect Mono"),
    photo("CIPhotoEffectNoir", "Photo Effect Noir"),
    photo("CIPhotoEffectTonal", "Photo Effect Tonal"),
    photo("CIPhotoEffectChrome", "Photo Effect Chrome"),
    photo("CIPhotoEffectFade", "Photo Effect Fade"),
    photo("CIPhotoEffectInstant", "Photo Effect Instant"),
    photo("CIPhotoEffectProcess", "Photo Effect Process"),
    photo("CIPhotoEffectTransfer", "Photo Effect Transfer"),
    blend("CIColorBurnBlendMode", "Color Burn Blend Mode"),
    blend("CIColorDodgeBlendMode", "Color Dodge Blend Mode"),
    blend("CISoftLightBlendMode", "Soft Light Blend Mode"),
    blend("CIHardLightBlendMode", "Hard Light Blend Mode"),
    blend("CIExclusionBlendMode", "Exclusion Blend Mode"),
    blend("CIHueBlendMode", "Hue Blend Mode"),
    blend("CISaturationBlendMode", "Saturation Blend Mode"),
    blend("CIColorBlendMode", "Color Blend Mode"),
    blend("CILuminosityBlendMode", "Luminosity Blend Mode"),
    blend("CILinearDodgeBlendMode", "Linear Dodge Blend Mode"),
    blend("CILinearBurnBlendMode", "Linear Burn Blend Mode"),
    blend("CIPinLightBlendMode", "Pin Light Blend Mode"),
    blend("CISubtractBlendMode", "Subtract Blend Mode"),
    blend("CIDivideBlendMode", "Divide Blend Mode"),
    blend("CILinearLightBlendMode", "Linear Light Blend Mode"),
    blend("CIVividLightBlendMode", "Vivid Light Blend Mode"),
    kind(
        "CIBlendWithRedMask",
        "Blend With Red Mask",
        STYLIZE,
        &[IMAGE, BACKGROUND, MASK],
    ),
    kind(
        "CIBlendWithBlueMask",
        "Blend With Blue Mask",
        STYLIZE,
        &[IMAGE, BACKGROUND, MASK],
    ),
    kind(
        "CIDissolveTransition",
        "Dissolve",
        TRANSITION,
        &[IMAGE, TARGET, number("inputTime", 0.0)],
    ),
    kind(
        "CISwipeTransition",
        "Swipe",
        TRANSITION,
        &[
            IMAGE,
            TARGET,
            vector("inputExtent", &[0.0, 0.0, 300.0, 300.0]),
            ("inputColor", Start::Color(WHITE)),
            number("inputTime", 0.0),
            number("inputAngle", 0.0),
            number("inputWidth", 300.0),
            number("inputOpacity", 0.0),
        ],
    ),
    reduction("CIAreaAverage", "Area Average"),
    reduction("CIAreaMaximum", "Area Maximum"),
    reduction("CIAreaMinimum", "Area Minimum"),
    reduction("CIRowAverage", "Row Average"),
    reduction("CIColumnAverage", "Column Average"),
    kind(
        "CITwirlDistortion",
        "Twirl Distortion",
        DISTORTION,
        &[
            IMAGE,
            CENTER,
            number("inputRadius", 300.0),
            number("inputAngle", std::f64::consts::PI),
        ],
    ),
    kind(
        "CIBumpDistortion",
        "Bump Distortion",
        DISTORTION,
        &[IMAGE, CENTER, number("inputRadius", 300.0), number("inputScale", 0.5)],
    ),
    kind(
        "CIBumpDistortionLinear",
        "Bump Distortion Linear",
        DISTORTION,
        &[
            IMAGE,
            CENTER,
            number("inputRadius", 300.0),
            number("inputAngle", 0.0),
            number("inputScale", 0.5),
        ],
    ),
    kind(
        "CIPinchDistortion",
        "Pinch Distortion",
        DISTORTION,
        &[IMAGE, CENTER, number("inputRadius", 300.0), number("inputScale", 0.5)],
    ),
    kind(
        "CIHoleDistortion",
        "Hole Distortion",
        DISTORTION,
        &[IMAGE, CENTER, number("inputRadius", 150.0)],
    ),
    kind(
        "CIPerspectiveTransform",
        "Perspective Transform",
        GEOMETRY,
        &[
            IMAGE,
            vector("inputTopLeft", &[118.0, 484.0]),
            vector("inputTopRight", &[646.0, 507.0]),
            vector("inputBottomRight", &[548.0, 140.0]),
            vector("inputBottomLeft", &[155.0, 153.0]),
        ],
    ),
    kind(
        "CILanczosScaleTransform",
        "Lanczos Scale Transform",
        GEOMETRY,
        &[IMAGE, number("inputScale", 1.0), number("inputAspectRatio", 1.0)],
    ),
    kind(
        "CIBicubicScaleTransform",
        "Bicubic Scale Transform",
        GEOMETRY,
        &[
            IMAGE,
            number("inputScale", 1.0),
            number("inputAspectRatio", 1.0),
            number("inputB", 0.0),
            number("inputC", 0.75),
        ],
    ),
    kind(
        "CIStraightenFilter",
        "Straighten",
        GEOMETRY,
        &[IMAGE, number("inputAngle", 0.0)],
    ),
    kind(
        "CIAffineTile",
        "Affine Tile",
        TILE,
        &[IMAGE, ("inputTransform", Start::Transform)],
    ),
    kind(
        "CICheckerboardGenerator",
        "Checkerboard",
        GENERATOR,
        &[
            CENTER,
            FIRST_COLOR,
            SECOND_COLOR,
            number("inputWidth", 80.0),
            number("inputSharpness", 1.0),
        ],
    ),
    kind(
        "CIStripesGenerator",
        "Stripes",
        GENERATOR,
        &[
            CENTER,
            FIRST_COLOR,
            SECOND_COLOR,
            number("inputWidth", 80.0),
            number("inputSharpness", 1.0),
        ],
    ),
    kind("CIRandomGenerator", "Random Generator", GENERATOR, &[]),
    kind(
        "CIRoundedRectangleGenerator",
        "Rounded Rectangle Generator",
        GENERATOR,
        &[
            vector("inputExtent", &[0.0, 0.0, 100.0, 100.0]),
            number("inputRadius", 10.0),
            ("inputColor", Start::Color(WHITE)),
        ],
    ),
    kind(
        "CIGaussianGradient",
        "Gaussian Gradient",
        GRADIENT,
        &[
            CENTER,
            FIRST_COLOR,
            ("inputColor1", Start::Color([0.0; 4])),
            number("inputRadius", 300.0),
        ],
    ),
    kind(
        "CISmoothLinearGradient",
        "Smooth Linear Gradient",
        GRADIENT,
        &[
            vector("inputPoint0", &[0.0, 0.0]),
            vector("inputPoint1", &[200.0, 200.0]),
            FIRST_COLOR,
            SECOND_COLOR,
        ],
    ),
    kind(
        "CIQRCodeGenerator",
        "QRCode Generator",
        GENERATOR,
        &[
            ("inputMessage", Start::Data),
            ("inputCorrectionLevel", Start::Text("M")),
        ],
    ),
    kind(
        "CIAztecCodeGenerator",
        "Aztec Code Generator",
        GENERATOR,
        &[
            ("inputMessage", Start::Data),
            number("inputCorrectionLevel", 23.0),
            ("inputLayers", Start::OptionalNumber),
            ("inputCompactStyle", Start::OptionalNumber),
        ],
    ),
    kind(
        "CIPDF417BarcodeGenerator",
        "PDF417 Barcode Generator",
        GENERATOR,
        &[
            ("inputMessage", Start::Data),
            ("inputMinWidth", Start::OptionalNumber),
            ("inputMaxWidth", Start::OptionalNumber),
            ("inputMinHeight", Start::OptionalNumber),
            ("inputMaxHeight", Start::OptionalNumber),
            ("inputDataColumns", Start::OptionalNumber),
            ("inputRows", Start::OptionalNumber),
            ("inputPreferredAspectRatio", Start::OptionalNumber),
            ("inputCompactionMode", Start::OptionalNumber),
            ("inputCompactStyle", Start::OptionalNumber),
            ("inputCorrectionLevel", Start::OptionalNumber),
            ("inputAlwaysSpecifyCompaction", Start::OptionalNumber),
        ],
    ),
    kind(
        "CICode128BarcodeGenerator",
        "Code128 Barcode Generator",
        GENERATOR,
        &[
            ("inputMessage", Start::Data),
            number("inputQuietSpace", 10.0),
            number("inputBarcodeHeight", 32.0),
        ],
    ),
    kind(
        "CIBarcodeGenerator",
        "Barcode Generator",
        GENERATOR,
        &[("inputBarcodeDescriptor", Start::Object("CIBarcodeDescriptor"))],
    ),
];
