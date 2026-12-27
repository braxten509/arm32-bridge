//! The grammar of words: `NSMorphology`, pronouns, terms of address, and the rules for changing words.
//!
//! Used by `super::register`. Uses `super::value_objects` for comparing, copying and saving.
//!
//! Main parts, in order: the values of each class, `register`, the grammar with its own pronouns,
//! the rules, the terms of address, and the names of the languages that have such rules.

use super::value_objects::{fill, make, register_values, Kind, Values};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_new};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const COCOA_DOMAIN: &str = "NSCocoaErrorDomain";
/// `NSKeyValueValidationError`.
const VALIDATION_ERROR: isize = 1024;
/// Languages whose words can follow a number, and the one with pronouns of one's own.
const CHANGING_LANGUAGES: [&str; 8] = ["en", "es", "fr", "de", "it", "pt", "hi", "ko"];
const PRONOUN_LANGUAGE: &str = "en";

const GRAMMAR: Values = &[
    ("grammaticalGender", Kind::Number),
    ("partOfSpeech", Kind::Number),
    ("number", Kind::Number),
    ("grammaticalCase", Kind::Number),
    ("determination", Kind::Number),
    ("grammaticalPerson", Kind::Number),
    ("pronounType", Kind::Number),
    ("definiteness", Kind::Number),
    ("customPronouns", Kind::Object),
];
const PRONOUN: Values = &[
    ("pronoun", Kind::Object),
    ("morphology", Kind::Object),
    ("dependentMorphology", Kind::Object),
];
const OWN_PRONOUN: Values = &[
    ("subjectForm", Kind::Object),
    ("objectForm", Kind::Object),
    ("possessiveForm", Kind::Object),
    ("possessiveAdjectiveForm", Kind::Object),
    ("reflexiveForm", Kind::Object),
];
/// `term` is neutral, feminine, masculine, the player, or a language's own pronouns.
const ADDRESS: Values = &[
    ("term", Kind::Number),
    ("languageIdentifier", Kind::Object),
    ("pronouns", Kind::Object),
];
const LANGUAGE_TERM: u64 = 4;

/// Registers the classes about words.
pub(super) fn register() {
    let grammar = define_class("NSMorphology", "NSObject", INSTANCE_SIZE);
    register_values(grammar, GRAMMAR);
    class_methods(grammar, &[("userMorphology", user_grammar as usize)]);
    methods(
        grammar,
        &[
            ("grammaticalGender", gender as usize),
            ("setGrammaticalGender:", set_gender as usize),
            ("partOfSpeech", part_of_speech as usize),
            ("setPartOfSpeech:", set_part_of_speech as usize),
            ("number", number as usize),
            ("setNumber:", set_number as usize),
            ("grammaticalCase", grammatical_case as usize),
            ("setGrammaticalCase:", set_grammatical_case as usize),
            ("determination", determination as usize),
            ("setDetermination:", set_determination as usize),
            ("grammaticalPerson", person as usize),
            ("setGrammaticalPerson:", set_person as usize),
            ("pronounType", pronoun_type as usize),
            ("setPronounType:", set_pronoun_type as usize),
            ("definiteness", definiteness as usize),
            ("setDefiniteness:", set_definiteness as usize),
            ("isUnspecified", is_unspecified as usize),
            ("customPronounForLanguage:", own_pronoun_for as usize),
            ("setCustomPronoun:forLanguage:error:", set_own_pronoun as usize),
        ],
    );
    let pronoun = define_class("NSMorphologyPronoun", "NSObject", INSTANCE_SIZE);
    register_values(pronoun, PRONOUN);
    methods(
        pronoun,
        &[
            ("initWithPronoun:morphology:dependentMorphology:", init_pronoun as usize),
            ("pronoun", pronoun_text as usize),
            ("morphology", grammar_of as usize),
            ("dependentMorphology", dependent_grammar as usize),
        ],
    );
    let own = define_class("NSMorphologyCustomPronoun", "NSObject", INSTANCE_SIZE);
    register_values(own, OWN_PRONOUN);
    class_methods(
        own,
        &[
            ("isSupportedForLanguage:", is_supported as usize),
            ("requiredKeysForLanguage:", required_keys as usize),
        ],
    );
    methods(
        own,
        &[
            ("subjectForm", subject_form as usize),
            ("setSubjectForm:", set_subject_form as usize),
            ("objectForm", object_form as usize),
            ("setObjectForm:", set_object_form as usize),
            ("possessiveForm", possessive_form as usize),
            ("setPossessiveForm:", set_possessive_form as usize),
            ("possessiveAdjectiveForm", possessive_adjective as usize),
            ("setPossessiveAdjectiveForm:", set_possessive_adjective as usize),
            ("reflexiveForm", reflexive_form as usize),
            ("setReflexiveForm:", set_reflexive_form as usize),
        ],
    );
    register_rules();
    register_address();
}

fn register_rules() {
    let rule = define_class("NSInflectionRule", "NSObject", INSTANCE_SIZE);
    register_values(rule, &[]);
    class_methods(
        rule,
        &[
            ("automaticRule", automatic_rule as usize),
            ("canInflectLanguage:", can_change_language as usize),
            ("canInflectPreferredLocalization", can_change_preferred as usize),
        ],
    );
    let explicit = define_class("NSInflectionRuleExplicit", "NSInflectionRule", INSTANCE_SIZE);
    register_values(explicit, &[("morphology", Kind::Object)]);
    methods(
        explicit,
        &[
            ("initWithMorphology:", init_rule as usize),
            ("morphology", grammar_of as usize),
        ],
    );
    let format = define_class("NSLocalizedNumberFormatRule", "NSObject", INSTANCE_SIZE);
    register_values(format, &[]);
    class_methods(format, &[("automatic", automatic_format as usize)]);
}

fn register_address() {
    let address = define_class("NSTermOfAddress", "NSObject", INSTANCE_SIZE);
    register_values(address, ADDRESS);
    class_methods(
        address,
        &[
            ("neutral", neutral as usize),
            ("feminine", feminine as usize),
            ("masculine", masculine as usize),
            ("currentUser", current_user as usize),
            (
                "localizedForLanguageIdentifier:withPronouns:",
                localized_address as usize,
            ),
        ],
    );
    methods(
        address,
        &[
            ("languageIdentifier", language_identifier as usize),
            ("pronouns", pronouns as usize),
        ],
    );
}

define_property!(gender, set_gender, "grammaticalGender", isize, 0);
define_property!(part_of_speech, set_part_of_speech, "partOfSpeech", isize, 0);
define_property!(number, set_number, "number", isize, 0);
define_property!(grammatical_case, set_grammatical_case, "grammaticalCase", isize, 0);
define_property!(determination, set_determination, "determination", isize, 0);
define_property!(person, set_person, "grammaticalPerson", isize, 0);
define_property!(pronoun_type, set_pronoun_type, "pronounType", isize, 0);
define_property!(definiteness, set_definiteness, "definiteness", isize, 0);
define_property!(subject_form, set_subject_form, "subjectForm", copy, 0);
define_property!(object_form, set_object_form, "objectForm", copy, 0);
define_property!(possessive_form, set_possessive_form, "possessiveForm", copy, 0);
define_property!(
    possessive_adjective,
    set_possessive_adjective,
    "possessiveAdjectiveForm",
    copy,
    0
);
define_property!(reflexive_form, set_reflexive_form, "reflexiveForm", copy, 0);

fn value(this: Id, name: &'static str) -> Id {
    property_get(this, name).unwrap_or(0) as Id
}

/// A language's code without its region.
fn code_of(language: Id) -> String {
    let name = string::get(language);
    name.split(['-', '_']).next().unwrap_or_default().to_ascii_lowercase()
}

extern "C" fn user_grammar(_: Class, _: Sel) -> Id {
    counted::autorelease(make("NSMorphology", &[]))
}

extern "C" fn is_unspecified(this: Id, _: Sel) -> bool {
    GRAMMAR.iter().all(|&(name, _)| value(this, name) == 0)
}

extern "C" fn own_pronoun_for(this: Id, _: Sel, language: Id) -> Id {
    collections::dictionary_get(value(this, "customPronouns"), language)
}

/// A pronoun needs all its forms and a language that has them; the error names what is wrong.
extern "C" fn set_own_pronoun(this: Id, _: Sel, pronoun: Id, language: Id, error: *mut Id) -> bool {
    let missing = || OWN_PRONOUN.iter().find(|&&(name, _)| value(pronoun, name) == 0);
    let wrong = match pronoun {
        0 => None,
        _ if code_of(language) != PRONOUN_LANGUAGE => Some("self"),
        _ => missing().map(|&(name, _)| name),
    };
    if let Some(wrong) = wrong {
        if !error.is_null() {
            let text = format!("The value “{wrong}” is invalid.");
            unsafe { *error = extras::error_autoreleased(COCOA_DOMAIN, VALIDATION_ERROR, &text) };
        }
        return false;
    }
    let known = value(this, "customPronouns");
    let mut kept: Vec<(Id, Id)> = collections::dictionary_pairs(known)
        .into_iter()
        .filter(|&(key, _)| string::get(key) != string::get(language))
        .collect();
    if pronoun != 0 {
        kept.push((language, pronoun));
    }
    let kept = if kept.is_empty() {
        0
    } else {
        collections::dictionary_from(&kept)
    };
    property_set_new(this, "customPronouns", kept);
    true
}

extern "C" fn init_pronoun(this: Id, _: Sel, pronoun: Id, grammar: Id, dependent: Id) -> Id {
    fill(
        this,
        &[
            ("pronoun", Kind::Object, pronoun as u64),
            ("morphology", Kind::Object, grammar as u64),
            ("dependentMorphology", Kind::Object, dependent as u64),
        ],
    );
    this
}

extern "C" fn pronoun_text(this: Id, _: Sel) -> Id {
    value(this, "pronoun")
}

extern "C" fn grammar_of(this: Id, _: Sel) -> Id {
    value(this, "morphology")
}

extern "C" fn dependent_grammar(this: Id, _: Sel) -> Id {
    value(this, "dependentMorphology")
}

extern "C" fn is_supported(_: Class, _: Sel, language: Id) -> bool {
    code_of(language) == PRONOUN_LANGUAGE
}

extern "C" fn required_keys(class: Class, selector: Sel, language: Id) -> Id {
    let names = if is_supported(class, selector, language) {
        OWN_PRONOUN
    } else {
        &[]
    };
    collections::array_from(&names.iter().map(|(name, _)| string::hand_out(name)).collect::<Vec<_>>())
}

extern "C" fn automatic_rule(_: Class, _: Sel) -> Id {
    counted::autorelease(make("NSInflectionRule", &[]))
}

extern "C" fn init_rule(this: Id, _: Sel, grammar: Id) -> Id {
    fill(this, &[("morphology", Kind::Object, grammar as u64)]);
    this
}

extern "C" fn can_change_language(_: Class, _: Sel, language: Id) -> bool {
    CHANGING_LANGUAGES.contains(&code_of(language).as_str())
}

extern "C" fn can_change_preferred(class: Class, selector: Sel) -> bool {
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    let languages = collections::array_items(runtime::send(bundle, "preferredLocalizations", &[]));
    languages
        .first()
        .is_none_or(|&language| can_change_language(class, selector, language))
}

extern "C" fn automatic_format(_: Class, _: Sel) -> Id {
    counted::autorelease(make("NSLocalizedNumberFormatRule", &[]))
}

fn address(term: u64) -> Id {
    counted::autorelease(make("NSTermOfAddress", &[("term", Kind::Number, term)]))
}

extern "C" fn neutral(_: Class, _: Sel) -> Id {
    address(0)
}

extern "C" fn feminine(_: Class, _: Sel) -> Id {
    address(1)
}

extern "C" fn masculine(_: Class, _: Sel) -> Id {
    address(2)
}

extern "C" fn current_user(_: Class, _: Sel) -> Id {
    address(3)
}

extern "C" fn localized_address(_: Class, _: Sel, language: Id, pronouns: Id) -> Id {
    let values = [
        ("term", Kind::Number, LANGUAGE_TERM),
        ("languageIdentifier", Kind::Object, language as u64),
        ("pronouns", Kind::Object, pronouns as u64),
    ];
    counted::autorelease(make("NSTermOfAddress", &values))
}

extern "C" fn language_identifier(this: Id, _: Sel) -> Id {
    value(this, "languageIdentifier")
}

extern "C" fn pronouns(this: Id, _: Sel) -> Id {
    value(this, "pronouns")
}
