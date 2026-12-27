//! The faces of the system's font: their names, traits and usage names, and the face that a wish for traits leads to.
//!
//! Used by `super::font_traits`, `screens::controls::{fonts, font_descriptor, dynamic_type}` and `core_text`.
//! Uses `super::letter_widths::plain_name` only.
//!
//! The rules are those an iPhone answers with: a light or medium font stays as thick when asked to be bold, the
//! regular one goes to semibold, and a bold one goes back to regular when bold is not asked for any more. Asked to
//! be condensed, only the regular and bold ones of a thickness follow the wish for bold.
//!
//! Main parts, in order: the traits, `Weight`, `Design` and `Width`, `SystemFace` from a name and as a name, its
//! traits, its letters' width, its usage name, and the faces that traits and designs lead to.

use super::letter_widths::plain_name;

/// The bits of `UIFontDescriptorSymbolicTraits` and `CTFontSymbolicTraits`.
pub(crate) const ITALIC_TRAIT: u32 = 1 << 0;
pub(crate) const BOLD_TRAIT: u32 = 1 << 1;
pub(crate) const EXPANDED_TRAIT: u32 = 1 << 5;
pub(crate) const CONDENSED_TRAIT: u32 = 1 << 6;
pub(crate) const MONOSPACE_TRAIT: u32 = 1 << 10;
pub(crate) const COLOR_GLYPHS_TRAIT: u32 = 1 << 13;
/// A font put together from several, as the system's rounded and evenly wide ones are.
pub(crate) const COMPOSITE_TRAIT: u32 = 1 << 14;
pub(crate) const TIGHT_LINES_TRAIT: u32 = 1 << 15;
pub(crate) const LOOSE_LINES_TRAIT: u32 = 1 << 16;
/// The upper four bits tell the kind of letters (serifs, scripts, symbols); no wish for traits changes them.
pub(crate) const CLASS_TRAITS: u32 = 0xF000_0000;

const OLD_PREFIX: &str = ".HelveticaNeueInterface-";
const ITALIC_END: &str = "Italic";

/// How thick the system's letters can be, thinnest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Weight {
    Ultralight,
    Thin,
    Light,
    Regular,
    Medium,
    Semibold,
    Bold,
    Heavy,
    Black,
}

const WEIGHTS: [(Weight, &str); 9] = [
    (Weight::Ultralight, "Ultralight"),
    (Weight::Thin, "Thin"),
    (Weight::Light, "Light"),
    (Weight::Regular, "Regular"),
    (Weight::Medium, "Medium"),
    (Weight::Semibold, "Semibold"),
    (Weight::Bold, "Bold"),
    (Weight::Heavy, "Heavy"),
    (Weight::Black, "Black"),
];

impl Weight {
    fn word(self) -> &'static str {
        WEIGHTS[self as usize].1
    }

    fn of_word(word: &str) -> Option<Weight> {
        let found = WEIGHTS.iter().find(|(_, own)| *own == word);
        found.map(|(weight, _)| *weight)
    }
}

/// The kinds of letters the system's font comes in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Design {
    Standard,
    /// New York.
    Serif,
    Rounded,
    /// The rounded letters of a text style's font.
    TextRounded,
    Monospaced,
    /// What the bold and slanted system fonts become when they are asked to be condensed.
    Compact,
}

const DESIGN_PREFIXES: [(Design, &str); 6] = [
    (Design::Standard, ".SFUI-"),
    (Design::Serif, ".NewYork-"),
    (Design::Rounded, ".AppleSystemUIFontRounded-"),
    (Design::TextRounded, ".SFUIRounded-"),
    (Design::Monospaced, ".AppleSystemUIFontMonospaced-"),
    (Design::Compact, ".SFCompact-"),
];

/// How wide the standard design's letters are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Width {
    Standard,
    /// What the condensed trait leads to.
    SemiCondensed,
    Condensed,
    Compressed,
    Expanded,
}

/// How wide each width's letters are beside the standard ones, when regular and when bold: a line of text was
/// measured in all but the semicondensed, which stands halfway to the condensed.
const WIDTH_SHARES: [(Width, f64, f64); 4] = [
    (Width::SemiCondensed, 0.8955, 0.905),
    (Width::Condensed, 0.791, 0.8101),
    (Width::Compressed, 0.6686, 0.718),
    (Width::Expanded, 1.2797, 1.282),
];

const WIDTH_WORDS: [(Width, &str); 4] = [
    (Width::SemiCondensed, "SemiCondensed"),
    (Width::Condensed, "Condensed"),
    (Width::Compressed, "Compressed"),
    (Width::Expanded, "Expanded"),
];

/// One face of the system's font.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SystemFace {
    pub(crate) design: Design,
    pub(crate) width: Width,
    pub(crate) weight: Weight,
    pub(crate) italic: bool,
    /// A semibold that was asked for by its weight and not as the bold font: it goes by another usage name.
    pub(crate) demi: bool,
}

impl SystemFace {
    pub(crate) const REGULAR: SystemFace = SystemFace::standard(Weight::Regular);

    pub(crate) const fn standard(weight: Weight) -> SystemFace {
        SystemFace {
            design: Design::Standard,
            width: Width::Standard,
            weight,
            italic: false,
            demi: false,
        }
    }

    /// The face a font's name stands for, by today's or yesterday's names; None for other fonts.
    pub(crate) fn of_name(name: &str) -> Option<SystemFace> {
        let name = plain_name(name);
        if name == ".AppleSystemUIFont" {
            return Some(SystemFace::REGULAR);
        }
        if let Some(word) = name.strip_prefix(OLD_PREFIX) {
            return SystemFace::of_old_word(word);
        }
        let (design, style) = DESIGN_PREFIXES
            .iter()
            .find_map(|(design, prefix)| Some((*design, name.strip_prefix(prefix)?)))?;
        let (style, italic) = match style.strip_suffix(ITALIC_END) {
            Some(upright) => (upright, true),
            None => (style, false),
        };
        let (width, word) = WIDTH_WORDS
            .iter()
            .find_map(|(width, own)| Some((*width, style.strip_prefix(own)?)))
            .unwrap_or((Width::Standard, style));
        Some(SystemFace {
            design,
            width,
            weight: Weight::of_word(word)?,
            italic,
            demi: false,
        })
    }

    fn of_old_word(word: &str) -> Option<SystemFace> {
        let weight = match word {
            "UltraLight" => Weight::Ultralight,
            "MediumP4" => Weight::Semibold,
            ITALIC_END => Weight::Regular,
            other => Weight::of_word(other)?,
        };
        let italic = word == ITALIC_END;
        Some(SystemFace {
            italic,
            ..SystemFace::standard(weight)
        })
    }

    /// The name programs built with today's kits know the face by.
    pub(crate) fn name(self) -> String {
        let prefix = DESIGN_PREFIXES.iter().find(|(design, _)| *design == self.design);
        let width = WIDTH_WORDS.iter().find(|(width, _)| *width == self.width);
        format!(
            "{}{}{}{}",
            prefix.map_or(".SFUI-", |(_, prefix)| prefix),
            width.map_or("", |(_, word)| word),
            self.weight.word(),
            if self.italic { ITALIC_END } else { "" }
        )
    }

    /// The name programs built before iOS 13 know the face by. They have one slanted face, a regular one.
    pub(crate) fn old_name(self) -> String {
        if self.design != Design::Standard || self.width != Width::Standard {
            return self.name();
        }
        let word = match self.weight {
            weight if self.italic && weight < Weight::Semibold => ITALIC_END,
            Weight::Ultralight => "UltraLight",
            Weight::Semibold => "MediumP4",
            weight => weight.word(),
        };
        format!("{OLD_PREFIX}{word}")
    }

    pub(crate) fn symbolic_traits(self) -> u32 {
        let mut traits = 0;
        if self.weight >= Weight::Semibold {
            traits |= BOLD_TRAIT;
        }
        if self.italic {
            traits |= ITALIC_TRAIT;
        }
        traits |= match self.design {
            Design::Monospaced => MONOSPACE_TRAIT | COMPOSITE_TRAIT,
            Design::Rounded => COMPOSITE_TRAIT,
            _ => 0,
        };
        traits
            | match self.width {
                Width::Standard => 0,
                Width::Expanded => EXPANDED_TRAIT,
                Width::SemiCondensed | Width::Condensed | Width::Compressed => CONDENSED_TRAIT,
            }
    }

    /// How wide this face's letters are beside those of the standard width.
    pub(crate) fn width_share(self) -> f64 {
        let found = WIDTH_SHARES.iter().find(|(width, ..)| *width == self.width);
        found.map_or(1.0, |&(_, regular, bold)| {
            // Between regular and bold as thick as that says; the thinner and thicker ones as the nearer.
            let steps = f64::from(self.weight as u8) - f64::from(Weight::Regular as u8);
            let part = (steps / f64::from(Weight::Bold as u8 - Weight::Regular as u8)).clamp(0.0, 1.0);
            regular + (bold - regular) * part
        })
    }

    /// What a descriptor tells as this face's text style when it is of none; None where the iPhone tells none.
    pub(crate) fn usage_name(self) -> Option<String> {
        let slant = if self.italic { ITALIC_END } else { "" };
        let word = self.weight.word().replace("Ultralight", "UltraLight");
        Some(match (self.design, self.width) {
            (Design::Monospaced, _) => return None,
            (Design::Serif, _) => match self.weight {
                Weight::Regular if self.italic => "CTFontSystemUISerifItalic".to_string(),
                weight => format!("CTFontSystemUISerif{}{slant}", weight.word()),
            },
            (Design::Rounded | Design::TextRounded, _) => format!("CTFontSystemUIRounded{}", self.weight.word()),
            (Design::Compact, _) => {
                let strong = match (self.weight >= Weight::Semibold, self.italic) {
                    (false, false) => "Regular",
                    (false, true) => ITALIC_END,
                    (true, false) => "Bold",
                    (true, true) => "BoldItalic",
                };
                format!("CTFontSystemUIAlternate{strong}")
            }
            (Design::Standard, Width::SemiCondensed) => {
                format!("CTFontSystemUICondensed{}", word.replace("Semibold", "SemiBold"))
            }
            (Design::Standard, _) => match (self.weight, self.italic) {
                (Weight::Regular, false) => "CTFontRegularUsage".to_string(),
                (Weight::Regular, true) => "CTFontObliqueUsage".to_string(),
                (Weight::Semibold, _) if self.demi => format!("CTFontDemi{slant}Usage"),
                (Weight::Semibold, false) => "CTFontEmphasizedUsage".to_string(),
                (Weight::Semibold, true) => "CTFontEmphasizedObliqueUsage".to_string(),
                _ => format!("CTFont{word}{slant}Usage"),
            },
        })
    }

    /// The face a usage name such as `CTFontEmphasizedUsage` stands for.
    pub(crate) fn of_usage_name(usage: &str) -> Option<SystemFace> {
        let standard = SystemFace::standard;
        let slanted = |weight| SystemFace {
            italic: true,
            ..standard(weight)
        };
        match usage {
            "CTFontRegularUsage" => return Some(standard(Weight::Regular)),
            "CTFontObliqueUsage" => return Some(slanted(Weight::Regular)),
            "CTFontEmphasizedUsage" => return Some(standard(Weight::Semibold)),
            "CTFontEmphasizedObliqueUsage" => return Some(slanted(Weight::Semibold)),
            _ => {}
        }
        let word = usage.strip_prefix("CTFont")?.strip_suffix("Usage")?;
        let (word, italic) = match word.strip_suffix(ITALIC_END) {
            Some(upright) => (upright, true),
            None => (word, false),
        };
        let demi = word == "Demi";
        let weight = match word {
            "Demi" => Weight::Semibold,
            "UltraLight" => Weight::Ultralight,
            other => Weight::of_word(other)?,
        };
        Some(SystemFace {
            italic,
            demi,
            ..standard(weight)
        })
    }

    /// The face of this family that has the traits asked for, as `-fontDescriptorWithSymbolicTraits:` picks it.
    /// A wish for another width than the condensed leads back to the standard one.
    pub(crate) fn with_traits(self, traits: u32) -> SystemFace {
        let bold = traits & BOLD_TRAIT != 0;
        let italic = traits & ITALIC_TRAIT != 0;
        let made = if traits & MONOSPACE_TRAIT != 0 || self.design == Design::Monospaced {
            self.evenly_wide(bold, italic)
        } else if self.design == Design::Compact {
            self.compact(bold, italic)
        } else if self.design == Design::Standard && traits & CONDENSED_TRAIT != 0 {
            self.narrowed(bold, italic)
        } else {
            let weight = match (bold, self.weight) {
                (true, Weight::Regular) => Weight::Semibold,
                (false, strong) if strong >= Weight::Semibold => Weight::Regular,
                (_, own) => own,
            };
            SystemFace { weight, italic, ..self }.designed(self.design)
        };
        SystemFace {
            demi: self.demi && made.weight == Weight::Semibold && self.weight == Weight::Semibold,
            ..made
        }
    }

    /// This face in another design, as thick as the design has letters. Rounded letters do not lean.
    pub(crate) fn designed(self, design: Design) -> SystemFace {
        let weight = match design {
            Design::Serif => self.weight.max(Weight::Regular),
            Design::Monospaced => self.weight.clamp(Weight::Light, Weight::Heavy),
            _ => self.weight,
        };
        SystemFace {
            design,
            width: Width::Standard,
            weight,
            italic: self.italic && !matches!(design, Design::Rounded | Design::TextRounded),
            ..self
        }
    }

    /// The evenly wide face: no heavier than medium unless bold is asked for, and then semibold at least.
    fn evenly_wide(self, bold: bool, italic: bool) -> SystemFace {
        let weight = match self.design {
            _ if bold => self.weight.max(Weight::Semibold),
            Design::Monospaced if self.weight >= Weight::Semibold => Weight::Regular,
            Design::Monospaced => self.weight,
            _ => self.weight.min(Weight::Medium),
        };
        SystemFace { weight, italic, ..self }.designed(Design::Monospaced)
    }

    /// SF Compact has a regular and a bold face, each upright and slanted.
    fn compact(self, bold: bool, italic: bool) -> SystemFace {
        SystemFace {
            design: Design::Compact,
            width: Width::Standard,
            weight: if bold { Weight::Bold } else { Weight::Regular },
            italic,
            ..self
        }
    }

    /// The face of the standard design that is asked to be condensed. Its semicondensed letters do not lean, so a
    /// slant leads back to the standard width.
    fn narrowed(self, bold: bool, italic: bool) -> SystemFace {
        // The bold and slanted system fonts, not those asked for by a weight, turn into SF Compact.
        let is_emphasis =
            self.weight == Weight::Semibold && !self.demi || self.weight == Weight::Regular && self.italic;
        if self.width == Width::Standard && is_emphasis {
            return self.compact(bold, italic);
        }
        let weight = match self.weight {
            Weight::Regular | Weight::Bold if bold => Weight::Bold,
            Weight::Regular | Weight::Bold => Weight::Regular,
            own => own,
        };
        SystemFace {
            width: if italic { Width::Standard } else { Width::SemiCondensed },
            weight,
            italic: false,
            ..self
        }
    }
}
