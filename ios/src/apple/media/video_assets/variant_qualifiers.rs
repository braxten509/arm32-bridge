//! `AVAssetVariantQualifier`: predicate factories for HLS variant selection.
//!
//! Used by `super::variants` during registration so apps can construct variant qualifiers and
//! predicates for channel counts, sample rates, presentation dimensions, and spatial audio.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared::{counted, held, object}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `QualifierState`, `register`, qualifier factories, and predicate helpers.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

struct QualifierState {
    predicate: Id,
    variant: Id,
}

impl Drop for QualifierState {
    fn drop(&mut self) {
        counted::release(self.predicate);
        counted::release(self.variant);
    }
}

static QUALIFIERS: Kind<QualifierState> = Kind::new("AVAssetVariantQualifier");

/// Registers `AVAssetVariantQualifier` and its predicate factory methods.
pub(super) fn register() {
    QUALIFIERS.define();
    let qualifier = QUALIFIERS.class();
    class_methods(
        qualifier,
        &[
            ("assetVariantQualifierWithPredicate:", qualifier_with_predicate as usize),
            ("assetVariantQualifierWithVariant:", qualifier_with_variant as usize),
            (
                "predicateForChannelCount:mediaSelectionOption:operatorType:",
                predicate_channel_count_option as usize,
            ),
            (
                "predicateForChannelCount:operatorType:",
                predicate_channel_count as usize,
            ),
            (
                "predicateForBinauralAudio:mediaSelectionOption:",
                predicate_bool_flag_option as usize,
            ),
            ("predicateForBinauralAudio:", predicate_bool_flag as usize),
            (
                "predicateForImmersiveAudio:mediaSelectionOption:",
                predicate_bool_flag_option as usize,
            ),
            ("predicateForImmersiveAudio:", predicate_bool_flag as usize),
            (
                "predicateForDownmixAudio:mediaSelectionOption:",
                predicate_bool_flag_option as usize,
            ),
            ("predicateForDownmixAudio:", predicate_bool_flag as usize),
            (
                "predicateForAudioSampleRate:mediaSelectionOption:operatorType:",
                predicate_sample_rate_option as usize,
            ),
            (
                "predicateForAudioSampleRate:operatorType:",
                predicate_sample_rate as usize,
            ),
            ("predicateForPresentationWidth:operatorType:", predicate_width as usize),
            (
                "predicateForPresentationHeight:operatorType:",
                predicate_height as usize,
            ),
        ],
    );
    methods(qualifier, &[("copyWithZone:", qualifier_copy as usize)]);
}

extern "C" fn qualifier_with_predicate(_: Class, _: Sel, predicate: Id) -> Id {
    counted::autorelease(QUALIFIERS.make(QualifierState {
        predicate: counted::retain(predicate),
        variant: 0,
    }))
}

extern "C" fn qualifier_with_variant(_: Class, _: Sel, variant: Id) -> Id {
    counted::autorelease(QUALIFIERS.make(QualifierState {
        predicate: 0,
        variant: counted::retain(variant),
    }))
}

extern "C" fn qualifier_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

fn predicate_from_format(format_text: &str) -> Id {
    let text = counted::autorelease(string::make(format_text));
    runtime::send(runtime::class_named("NSPredicate"), "predicateWithFormat:", &[text])
}

extern "C" fn predicate_channel_count_option(_: Class, _: Sel, count: isize, _option: Id, operator: usize) -> Id {
    let symbol = operator_symbol(operator);
    predicate_from_format(&format!("channelCount {symbol} {count}"))
}

extern "C" fn predicate_channel_count(_: Class, _: Sel, count: isize, operator: usize) -> Id {
    let symbol = operator_symbol(operator);
    predicate_from_format(&format!("channelCount {symbol} {count}"))
}

extern "C" fn predicate_bool_flag_option(_: Class, _: Sel, enabled: bool, _option: Id) -> Id {
    predicate_from_format(if enabled { "TRUEPREDICATE" } else { "FALSEPREDICATE" })
}

extern "C" fn predicate_bool_flag(_: Class, _: Sel, enabled: bool) -> Id {
    predicate_from_format(if enabled { "TRUEPREDICATE" } else { "FALSEPREDICATE" })
}

extern "C" fn predicate_sample_rate_option(_: Class, _: Sel, rate: f64, _option: Id, operator: usize) -> Id {
    let symbol = operator_symbol(operator);
    predicate_from_format(&format!("audioSampleRate {symbol} {rate}"))
}

extern "C" fn predicate_sample_rate(_: Class, _: Sel, rate: f64, operator: usize) -> Id {
    let symbol = operator_symbol(operator);
    predicate_from_format(&format!("audioSampleRate {symbol} {rate}"))
}

extern "C" fn predicate_width(_: Class, _: Sel, width: f64, operator: usize) -> Id {
    let symbol = operator_symbol(operator);
    predicate_from_format(&format!("videoAttributes.presentationSize.width {symbol} {width}"))
}

extern "C" fn predicate_height(_: Class, _: Sel, height: f64, operator: usize) -> Id {
    let symbol = operator_symbol(operator);
    predicate_from_format(&format!("videoAttributes.presentationSize.height {symbol} {height}"))
}

fn operator_symbol(operator: usize) -> &'static str {
    match operator {
        0 => "<",
        1 => "<=",
        2 => ">",
        3 => ">=",
        5 => "!=",
        _ => "==",
    }
}
