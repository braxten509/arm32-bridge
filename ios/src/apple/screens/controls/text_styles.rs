//! The text styles of Dynamic Type: what each looks like at each text size, and its forms.
//!
//! Used by `super::{dynamic_type, font_descriptor}`. Uses `crate::apple::graphics::drawing` for the system's faces.
//!
//! A style's name may say more than the style: `UICTFontTextStyleShortEmphasizedBody` is Body in bold with closer
//! lines. Such a form is what a descriptor becomes when it is asked for other symbolic traits. Not every style has
//! every form, and a name of a form it lacks is no style's name.
//!
//! Main parts, in order: what a style may have, the style table, `StyleForm` from a name and as a name, its face,
//! traits and lines.

use crate::apple::graphics::drawing::{
    SystemFace, Weight, Width, BOLD_TRAIT, CONDENSED_TRAIT, ITALIC_TRAIT, LOOSE_LINES_TRAIT, TIGHT_LINES_TRAIT,
};

const PREFIX: &str = "UICTFontTextStyle";
/// All categories but "unspecified", which counts as `Large`.
pub(super) const TEXT_SIZE_COUNT: usize = 12;
/// Where `Large`, the usual text size, stands in the lists of a style.
pub(super) const USUAL_SIZE: usize = 3;
/// How many points lines lie closer in the short forms, and further apart in the tall ones.
pub(super) const LINE_STEP: f64 = 2.0;

type PerSize = [u8; TEXT_SIZE_COUNT];

/// Which names of slanted forms a style has; a font can be slanted without its style saying so.
#[derive(Clone, Copy, PartialEq)]
enum SlantedNames {
    Never,
    /// Not together with `Emphasized`.
    NotEmphasized,
    /// Not together with `Tall`.
    NotTall,
    Always,
}

/// Which names of forms with other room between lines a style has.
#[derive(Clone, Copy, PartialEq)]
enum LineNames {
    Never,
    Short,
    ShortAndTall,
}

/// The semicondensed form of a style that has one.
struct Condensed {
    weight: Weight,
    /// Letter sizes and line distances, where they are not those of the style.
    own: Option<(PerSize, PerSize)>,
}

/// What a text style looks like at each text size, from extra small to the largest accessibility one.
pub(super) struct TextStyle {
    /// The name without `UICTFontTextStyle`.
    word: &'static str,
    /// Letter sizes in points.
    sizes: PerSize,
    /// How far lines lie apart; fonts and lengths of a program's own grow as these do.
    pub(super) lines: PerSize,
    weight: Weight,
    emphasized_weight: Weight,
    slanted_names: SlantedNames,
    line_names: LineNames,
    condensed: Option<Condensed>,
}

/// What the styles of one kind share: their weights, the names of their forms and their condensed form.
struct Kind {
    weights: (Weight, Weight),
    slanted_names: SlantedNames,
    line_names: LineNames,
    condensed: Option<Condensed>,
}

const fn style(word: &'static str, kind: Kind, sizes: PerSize, lines: PerSize) -> TextStyle {
    TextStyle {
        word,
        sizes,
        lines,
        weight: kind.weights.0,
        emphasized_weight: kind.weights.1,
        slanted_names: kind.slanted_names,
        line_names: kind.line_names,
        condensed: kind.condensed,
    }
}

const fn kind(weights: (Weight, Weight), slanted_names: SlantedNames, line_names: LineNames) -> Kind {
    Kind {
        weights,
        slanted_names,
        line_names,
        condensed: None,
    }
}

const fn with_condensed(kind: Kind, condensed: Condensed) -> Kind {
    Kind {
        condensed: Some(condensed),
        ..kind
    }
}

const EXTRA_LARGE: (Weight, Weight) = (Weight::Bold, Weight::Black);
const TITLE: (Weight, Weight) = (Weight::Regular, Weight::Bold);
const TEXT: (Weight, Weight) = (Weight::Regular, Weight::Semibold);
const HEADLINE: (Weight, Weight) = (Weight::Semibold, Weight::Semibold);

const EXTRA_LARGE_KIND: Kind = kind(EXTRA_LARGE, SlantedNames::Always, LineNames::Never);
/// The titles and texts whose forms were not all asked count as having those that Body has.
const TITLE_KIND: Kind = kind(TITLE, SlantedNames::Always, LineNames::ShortAndTall);
const TEXT_KIND: Kind = kind(TEXT, SlantedNames::Always, LineNames::ShortAndTall);
const SMALL_KIND: Kind = kind(TEXT, SlantedNames::NotEmphasized, LineNames::Short);
const LARGE_TITLE_KIND: Kind = kind(TITLE, SlantedNames::Never, LineNames::ShortAndTall);
/// The condensed first title has sizes of its own: measured at the smallest, the usual and the largest size, and
/// between those in the proportion of the title's own.
const TITLE_ONE_KIND: Kind = with_condensed(
    TITLE_KIND,
    Condensed {
        weight: Weight::Bold,
        own: Some((
            [37, 38, 39, 40, 41, 43, 44, 46, 50, 53, 56, 59],
            [37, 38, 39, 40, 41, 43, 44, 46, 50, 53, 56, 60],
        )),
    },
);
const HEADLINE_KIND: Kind = with_condensed(
    kind(HEADLINE, SlantedNames::NotTall, LineNames::ShortAndTall),
    Condensed {
        weight: Weight::Semibold,
        own: None,
    },
);
const BODY_KIND: Kind = with_condensed(
    TEXT_KIND,
    Condensed {
        weight: Weight::Regular,
        own: None,
    },
);

const TEXT_STYLES: [TextStyle; 13] = [
    style(
        "ExtraLargeTitle",
        EXTRA_LARGE_KIND,
        [33, 34, 35, 36, 38, 40, 42, 44, 46, 48, 50, 52],
        [39, 40, 41, 42, 44, 46, 48, 50, 52, 54, 56, 58],
    ),
    style(
        "ExtraLargeTitle2",
        EXTRA_LARGE_KIND,
        [25, 26, 27, 28, 30, 32, 34, 36, 38, 40, 42, 44],
        [31, 32, 33, 34, 36, 38, 40, 42, 44, 46, 48, 50],
    ),
    style(
        "Title0",
        LARGE_TITLE_KIND,
        [31, 32, 33, 34, 36, 38, 40, 44, 48, 52, 56, 60],
        [38, 39, 40, 41, 43, 46, 48, 52, 57, 61, 66, 70],
    ),
    style(
        "Title1",
        TITLE_ONE_KIND,
        [25, 26, 27, 28, 30, 32, 34, 38, 43, 48, 53, 58],
        [31, 32, 33, 34, 36, 38, 41, 46, 51, 57, 61, 68],
    ),
    style(
        "Title2",
        TITLE_KIND,
        [19, 20, 21, 22, 24, 26, 28, 34, 39, 44, 50, 56],
        [24, 25, 26, 28, 30, 32, 34, 41, 47, 52, 59, 66],
    ),
    style(
        "Title3",
        TEXT_KIND,
        [17, 18, 19, 20, 22, 24, 26, 31, 37, 43, 49, 55],
        [22, 23, 24, 25, 28, 30, 32, 38, 44, 51, 58, 65],
    ),
    style(
        "Headline",
        HEADLINE_KIND,
        [14, 15, 16, 17, 19, 21, 23, 28, 33, 40, 47, 53],
        [19, 20, 21, 22, 24, 26, 29, 34, 40, 48, 51, 62],
    ),
    style(
        "Body",
        BODY_KIND,
        [14, 15, 16, 17, 19, 21, 23, 28, 33, 40, 47, 53],
        [19, 20, 21, 22, 24, 26, 29, 34, 40, 48, 56, 62],
    ),
    style(
        "Callout",
        TEXT_KIND,
        [13, 14, 15, 16, 18, 20, 22, 26, 32, 38, 44, 51],
        [18, 19, 20, 21, 23, 25, 28, 32, 39, 46, 52, 60],
    ),
    style(
        "Subhead",
        SMALL_KIND,
        [12, 13, 14, 15, 17, 19, 21, 25, 30, 36, 42, 49],
        [16, 18, 19, 20, 22, 24, 26, 31, 36, 43, 50, 58],
    ),
    style(
        "Footnote",
        SMALL_KIND,
        [12, 12, 12, 13, 15, 17, 19, 23, 27, 33, 38, 44],
        [16, 16, 16, 18, 20, 22, 24, 29, 33, 40, 46, 52],
    ),
    style(
        "Caption1",
        TEXT_KIND,
        [11, 11, 11, 12, 14, 16, 18, 22, 26, 32, 37, 43],
        [13, 13, 13, 16, 19, 21, 23, 27, 32, 39, 44, 51],
    ),
    style(
        "Caption2",
        TEXT_KIND,
        [11, 11, 11, 11, 13, 15, 17, 20, 24, 29, 34, 40],
        [13, 13, 13, 13, 18, 20, 22, 25, 29, 35, 41, 48],
    ),
];
/// Where Body stands in the table; a style the table does not know counts as it.
const BODY_STYLE: usize = 7;

/// A text style and what its name says about it beside the style.
#[derive(Clone, Copy)]
pub(super) struct StyleForm {
    pub(super) style: &'static TextStyle,
    /// The `Short` form.
    pub(super) tight: bool,
    /// The `Tall` form.
    pub(super) loose: bool,
    emphasized: bool,
    italic: bool,
    condensed: bool,
}

impl StyleForm {
    pub(super) const BODY: StyleForm = StyleForm::plain(&TEXT_STYLES[BODY_STYLE]);

    const fn plain(style: &'static TextStyle) -> StyleForm {
        StyleForm {
            style,
            tight: false,
            loose: false,
            emphasized: false,
            italic: false,
            condensed: false,
        }
    }

    /// The form a name stands for; None when it is no text style's (`CTFontRegularUsage` and the like are none, nor
    /// is the name of a form that the style lacks).
    pub(super) fn of_name(name: &str) -> Option<StyleForm> {
        let mut rest = name.strip_prefix(PREFIX)?;
        let mut said = |word: &str| {
            let shorter = rest.strip_prefix(word);
            rest = shorter.unwrap_or(rest);
            shorter.is_some()
        };
        let tight = said("Short");
        let loose = !tight && said("Tall");
        let emphasized = said("Emphasized");
        let italic = said("Italic");
        let condensed = said("Condensed");
        let style = TEXT_STYLES.iter().find(|style| style.word == rest)?;
        let form = StyleForm {
            style,
            tight,
            loose,
            emphasized,
            italic,
            condensed,
        };
        let exists = if condensed {
            style.condensed.is_some() && !(tight || loose || emphasized || italic)
        } else {
            (!tight || style.line_names != LineNames::Never)
                && (!loose || style.line_names == LineNames::ShortAndTall)
                && (!italic || form.has_slanted_name())
        };
        exists.then_some(form)
    }

    /// Whether the style has a name for a slanted form like this one.
    fn has_slanted_name(self) -> bool {
        !self.condensed
            && match self.style.slanted_names {
                SlantedNames::Never => false,
                SlantedNames::NotEmphasized => !self.emphasized,
                SlantedNames::NotTall => !self.loose,
                SlantedNames::Always => true,
            }
    }

    /// The form's name. Not every form has one of its own: the iPhone leaves words out of some.
    pub(super) fn name(self) -> String {
        // The headline, which is emphasized as it is, leaves both words out of its tall slanted form.
        let is_tall_headline = self.style.slanted_names == SlantedNames::NotTall && self.loose && self.italic;
        let words = [
            (self.tight, "Short"),
            (self.loose, "Tall"),
            (self.emphasized && !is_tall_headline, "Emphasized"),
            (self.italic && self.has_slanted_name(), "Italic"),
            (self.condensed, "Condensed"),
        ];
        let said: String = words.iter().filter(|(is, _)| *is).map(|(_, word)| *word).collect();
        format!("{PREFIX}{said}{}", self.style.word)
    }

    pub(super) fn face(self) -> SystemFace {
        if let Some(condensed) = self.style.condensed.as_ref().filter(|_| self.condensed) {
            return SystemFace {
                width: Width::SemiCondensed,
                ..SystemFace::standard(condensed.weight)
            };
        }
        let weight = if self.emphasized {
            self.style.emphasized_weight
        } else {
            self.style.weight
        };
        SystemFace {
            italic: self.italic,
            ..SystemFace::standard(weight)
        }
    }

    pub(super) fn symbolic_traits(self) -> u32 {
        self.traits_with_face(self.face())
    }

    /// The traits that a descriptor of this form tells when `face` is the face it names. The condensed forms do not
    /// call themselves condensed, and tell of a slant that their faces cannot have.
    pub(super) fn traits_with_face(self, face: SystemFace) -> u32 {
        let mut traits = face.symbolic_traits() & !CONDENSED_TRAIT;
        if self.italic && self.condensed {
            traits |= ITALIC_TRAIT;
        }
        if self.tight {
            traits |= TIGHT_LINES_TRAIT;
        }
        if self.loose {
            traits |= LOOSE_LINES_TRAIT;
        }
        traits
    }

    pub(super) fn is_condensed(self) -> bool {
        self.condensed
    }

    /// The same style in the form that has these symbolic traits, as far as it has one: a wish for a form it lacks
    /// is passed over, and wishes for both closer and wider lines cancel each other.
    pub(super) fn with_traits(self, traits: u32) -> StyleForm {
        let has = |one: u32| traits & one != 0;
        let condensed = has(CONDENSED_TRAIT) && self.style.condensed.is_some();
        let tight = has(TIGHT_LINES_TRAIT) && self.style.line_names != LineNames::Never && !condensed;
        let loose = has(LOOSE_LINES_TRAIT) && self.style.line_names == LineNames::ShortAndTall && !condensed;
        StyleForm {
            style: self.style,
            tight: tight && !loose,
            loose: loose && !tight,
            emphasized: has(BOLD_TRAIT) && !condensed,
            italic: has(ITALIC_TRAIT),
            condensed,
        }
    }

    /// The letter sizes and line distances of this form.
    fn listed(self) -> (&'static PerSize, &'static PerSize) {
        let condensed = self.style.condensed.as_ref().filter(|_| self.condensed);
        match condensed.and_then(|condensed| condensed.own.as_ref()) {
            Some((sizes, lines)) => (sizes, lines),
            None => (&self.style.sizes, &self.style.lines),
        }
    }

    /// The letter size at a place in the style's lists.
    pub(super) fn size(self, place: usize) -> f64 {
        f64::from(self.listed().0[place])
    }

    /// The place of the text size at which the form's letters are this big, the usual one first.
    pub(super) fn place_of_size(self, size: f64) -> Option<usize> {
        let mut places = std::iter::once(USUAL_SIZE).chain(0..TEXT_SIZE_COUNT);
        places.find(|&place| self.size(place) == size)
    }

    /// How far lines lie apart at a place in the style's lists, in points.
    pub(super) fn line_distance(self, place: usize) -> f64 {
        self.with_line_step(f64::from(self.listed().1[place]))
    }

    /// The same for a font made from a descriptor: there the black form of the extra large titles keeps the
    /// proportion of the usual size at every size.
    pub(super) fn converted_line_distance(self, place: usize) -> f64 {
        if !(self.emphasized && self.style.emphasized_weight == Weight::Black) {
            return self.line_distance(place);
        }
        let usual = f64::from(self.style.lines[USUAL_SIZE]) / f64::from(self.style.sizes[USUAL_SIZE]);
        self.with_line_step(self.size(place) * usual)
    }

    fn with_line_step(self, lines: f64) -> f64 {
        match (self.tight, self.loose) {
            (true, _) => lines - LINE_STEP,
            (false, true) => lines + LINE_STEP,
            _ => lines,
        }
    }
}
