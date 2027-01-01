//! CoreVideo ITU-T H.273 color code-point mappings and `CVImageBufferCreateColorSpaceFromAttachments`.
//!
//! Maps integer code points to and from `kCVImageBufferYCbCrMatrix_*`,
//! `kCVImageBufferColorPrimaries_*`, and `kCVImageBufferTransferFunction_*` string constants, and
//! builds a matching `CGColorSpace` from a pixel buffer's attachment dictionary.
//!
//! Used by `super::register` and `super::core_video_tests`. Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::drawing::{color_space_from_profile, color_space_named}`,
//! `crate::apple::shared::counted`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: ITU-T H.273 tables, `register`, the six code-point lookup functions,
//! and `CVImageBufferCreateColorSpaceFromAttachments`.

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{color_space_from_profile, color_space_named};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// `(code_point, CoreVideo string value)` pairs for YCbCr matrices (ITU-T H.273 MatrixCoefficients).
const YCBCR_MATRICES: &[(i32, &str)] = &[
    (1, "ITU_R_709_2"),
    (6, "ITU_R_601_4"),
    (7, "SMPTE_240M_1995"),
    (9, "ITU_R_2020"),
];

/// `(code_point, CoreVideo string value)` pairs for color primaries (ITU-T H.273 ColourPrimaries).
const COLOR_PRIMARIES: &[(i32, &str)] = &[
    (1, "ITU_R_709_2"),
    (5, "EBU_3213"),
    (6, "SMPTE_C"),
    (9, "ITU_R_2020"),
    (11, "DCI_P3"),
    (12, "P3_D65"),
];

/// `(code_point, CoreVideo string value)` pairs for transfer functions (ITU-T H.273 TransferCharacteristics).
const TRANSFER_FUNCTIONS: &[(i32, &str)] = &[
    (1, "ITU_R_709_2"),
    (7, "SMPTE_240M_1995"),
    (8, "Linear"),
    (13, "IEC_sRGB"),
    (14, "ITU_R_2020"),
    (15, "ITU_R_2020"),
    (16, "SMPTE_ST_2084_PQ"),
    (18, "ITU_R_2100_HLG"),
];

/// Registers the six color code-point functions and `CVImageBufferCreateColorSpaceFromAttachments`.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        (
            "CVYCbCrMatrixGetStringForIntegerCodePoint",
            ycbcr_string_for_code as usize,
        ),
        (
            "CVYCbCrMatrixGetIntegerCodePointForString",
            ycbcr_code_for_string as usize,
        ),
        (
            "CVColorPrimariesGetStringForIntegerCodePoint",
            primaries_string_for_code as usize,
        ),
        (
            "CVColorPrimariesGetIntegerCodePointForString",
            primaries_code_for_string as usize,
        ),
        (
            "CVTransferFunctionGetStringForIntegerCodePoint",
            transfer_string_for_code as usize,
        ),
        (
            "CVTransferFunctionGetIntegerCodePointForString",
            transfer_code_for_string as usize,
        ),
        (
            "CVImageBufferCreateColorSpaceFromAttachments",
            create_color_space_from_attachments as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

fn cached_strings<'a>(cache: &'a OnceLock<Vec<(i32, Id)>>, table: &[(i32, &str)]) -> &'a [(i32, Id)] {
    cache.get_or_init(|| table.iter().map(|&(code, text)| (code, string::make(text))).collect())
}

fn string_for_code(cache: &OnceLock<Vec<(i32, Id)>>, table: &[(i32, &str)], code: i32) -> Id {
    cached_strings(cache, table)
        .iter()
        .find(|&&(known, _)| known == code)
        .map_or(0, |&(_, object)| object)
}

fn code_for_string(table: &[(i32, &str)], value: Id) -> i32 {
    if value == 0 {
        return 2;
    }
    let text = string::get(value);
    if text == "sRGB" {
        return 13;
    }
    table
        .iter()
        .find(|&&(_, known)| known == text)
        .map_or(2, |&(code, _)| code)
}

extern "C" fn ycbcr_string_for_code(code: i32) -> Id {
    static CACHE: OnceLock<Vec<(i32, Id)>> = OnceLock::new();
    string_for_code(&CACHE, YCBCR_MATRICES, code)
}

extern "C" fn ycbcr_code_for_string(value: Id) -> i32 {
    code_for_string(YCBCR_MATRICES, value)
}

extern "C" fn primaries_string_for_code(code: i32) -> Id {
    static CACHE: OnceLock<Vec<(i32, Id)>> = OnceLock::new();
    string_for_code(&CACHE, COLOR_PRIMARIES, code)
}

extern "C" fn primaries_code_for_string(value: Id) -> i32 {
    code_for_string(COLOR_PRIMARIES, value)
}

extern "C" fn transfer_string_for_code(code: i32) -> Id {
    static CACHE: OnceLock<Vec<(i32, Id)>> = OnceLock::new();
    string_for_code(&CACHE, TRANSFER_FUNCTIONS, code)
}

extern "C" fn transfer_code_for_string(value: Id) -> i32 {
    code_for_string(TRANSFER_FUNCTIONS, value)
}

fn attachment_string(attachments: Id, key: &str) -> Option<String> {
    let value = collections::dictionary_named(attachments, key);
    if value != 0 && string::is_string(value) {
        Some(string::get(value))
    } else {
        None
    }
}

/// Creates a retained `CGColorSpace` describing the color attachments on a `CVImageBuffer`.
extern "C" fn create_color_space_from_attachments(attachments: Id) -> Id {
    if attachments == 0 {
        return 0;
    }
    let icc_data = collections::dictionary_named(attachments, "CVImageBufferICCProfile");
    if icc_data != 0 {
        let from_icc = color_space_from_profile(icc_data);
        if from_icc != 0 {
            return from_icc;
        }
    }
    let primaries = attachment_string(attachments, "CVImageBufferColorPrimaries");
    let transfer = attachment_string(attachments, "CVImageBufferTransferFunction");
    if primaries.is_none() && transfer.is_none() {
        return 0;
    }
    let space_name = match (primaries.as_deref(), transfer.as_deref()) {
        (Some("ITU_R_2020"), Some("SMPTE_ST_2084_PQ")) => "kCGColorSpaceITUR_2100_PQ",
        (Some("ITU_R_2020"), Some("ITU_R_2100_HLG")) => "kCGColorSpaceITUR_2100_HLG",
        (Some("ITU_R_2020"), _) => "kCGColorSpaceITUR_2020",
        (Some("P3_D65"), Some("SMPTE_ST_2084_PQ")) => "kCGColorSpaceDisplayP3_PQ",
        (Some("P3_D65"), Some("ITU_R_2100_HLG")) => "kCGColorSpaceDisplayP3_HLG",
        (Some("P3_D65"), Some("Linear")) => "kCGColorSpaceLinearDisplayP3",
        (Some("P3_D65"), _) => "kCGColorSpaceDisplayP3",
        (Some("DCI_P3"), _) => "kCGColorSpaceDCIP3",
        (Some("ITU_R_709_2"), Some("Linear")) => "kCGColorSpaceLinearSRGB",
        (Some("ITU_R_709_2"), _) => "kCGColorSpaceITUR_709",
        (_, Some("Linear")) => "kCGColorSpaceLinearSRGB",
        _ => "kCGColorSpaceSRGB",
    };
    let space = color_space_named(space_name);
    if space != 0 {
        counted::retain(space)
    } else {
        0
    }
}
