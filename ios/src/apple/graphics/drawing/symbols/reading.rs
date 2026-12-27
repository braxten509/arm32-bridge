//! What an iPhone symbol's name says: `person.crop.circle.badge.plus`, `bell.slash.fill`, `12.square`.
//!
//! Used by `super` and `super::painting`. Uses `super::{forms, icons, marks}`.
//!
//! Apple's names are built from words, so the pictures are too: a thing, something small in or beside it, a shape
//! around it, a line through it and a badge at its corner.
//!
//! Main parts, in order: `Symbol` and its parts, `read`, what the first words name, and the words after them.

use super::forms::{part_of, Form, Part};
use super::icons::{is_word, named, Named, Stand};
use super::marks::{own_marks, Mark};

pub(super) enum Body {
    Marks(&'static [Mark]),
    Icon(&'static Named),
    Letters(String),
    /// A plain shape, maybe with only a part of it full.
    Area(Form, Option<Part>),
    /// How much of the moon is lit, and whether that is its right side.
    Moon(f64, bool),
    /// A dial whose needle has gone this part of the way.
    Dial(f64),
}

impl Body {
    fn has_full_shape(&self) -> bool {
        match self {
            Body::Icon(known) => matches!(known.stand, Stand::Drawn(icon) if !icon.filled.is_empty()),
            _ => true,
        }
    }
}

pub(super) struct Badge {
    pub(super) body: Option<Body>,
    pub(super) is_triangle: bool,
}

pub(super) struct Symbol {
    pub(super) body: Body,
    /// Small in the middle: the number in `10.arrow.trianglehead.clockwise`.
    pub(super) inside: Option<Body>,
    pub(super) around: Option<Form>,
    /// What an `and` adds in front, or an `on` puts behind.
    pub(super) beside: Option<(Body, bool)>,
    pub(super) badge: Option<Badge>,
    pub(super) is_filled: bool,
    pub(super) is_slashed: bool,
}

impl Symbol {
    fn of(body: Body) -> Symbol {
        Symbol {
            body,
            inside: None,
            around: None,
            beside: None,
            badge: None,
            is_filled: false,
            is_slashed: false,
        }
    }
}

/// Endings for the same symbol in another script or reading direction.
pub(super) const SCRIPTS: &[&str] = &[
    "ar", "bn", "el", "gu", "he", "hi", "ja", "km", "kn", "ko", "ml", "mni", "mr", "my", "or", "pa", "rtl", "ru",
    "sat", "si", "ta", "te", "th", "zh",
];

/// The symbol for a name, or nothing when it is no name of Apple's.
pub(super) fn read(name: &str) -> Option<Symbol> {
    let mut words: Vec<&str> = name.split('.').collect();
    if !words.iter().all(|word| is_word(word)) {
        return None;
    }
    if words.len() > 1 && words.last().is_some_and(|last| SCRIPTS.contains(last)) {
        words.pop();
    }
    let is_filled = words.contains(&"fill");
    words.retain(|word| *word != "fill");
    let whole = stands_for(&words.join("."));
    if let Some(body) = whole.filter(|body| !(is_filled && words.contains(&"slash")) || body.has_full_shape()) {
        return Some(Symbol {
            is_filled,
            ..Symbol::of(body)
        });
    }
    let is_badge = |word: &&str| ["badge", "trianglebadge"].contains(word);
    let cut = words.iter().skip(1).position(is_badge).map(|place| place + 1);
    let badge = cut.map(|cut| {
        let badge = words.split_off(cut);
        Badge {
            body: (badge.len() > 1)
                .then(|| found(&badge[1..]).map(|(body, _)| body))
                .flatten(),
            is_triangle: badge[0] == "trianglebadge",
        }
    });
    let mut symbol = with_slash(&words, is_filled)?;
    symbol.badge = badge;
    symbol.is_filled = is_filled;
    Some(symbol)
}

/// Many icons have a slash of their own, which leaves room around the line; few of these have a full shape.
fn with_slash(words: &[&str], is_filled: bool) -> Option<Symbol> {
    let Some(slash) = words.iter().skip(1).position(|word| *word == "slash") else {
        return described(words);
    };
    let (front, after) = words.split_at(slash + 2);
    let own = stands_for(&front.join("."));
    if let Some(body) = own.filter(|body| !is_filled || body.has_full_shape()) {
        let mut symbol = Symbol::of(body);
        add(&mut symbol, after);
        return Some(symbol);
    }
    let mut rest = words.to_vec();
    rest.remove(slash + 1);
    let mut symbol = described(&rest)?;
    symbol.is_slashed = true;
    Some(symbol)
}

// ----- What the first words name -----

fn stands_for(name: &str) -> Option<Body> {
    own_marks(name).map(Body::Marks).or_else(|| {
        let known = named(name)?;
        Some(match known.stand {
            Stand::Letters(text) => Body::Letters(text.to_string()),
            Stand::Drawn(_) => Body::Icon(known),
        })
    })
}

/// What the longest beginning of the words names, and how many words that takes.
fn found(words: &[&str]) -> Option<(Body, usize)> {
    let known = (1..=words.len())
        .rev()
        .find_map(|used| Some((stands_for(&words[..used].join("."))?, used)));
    // An icon for more than the first word says it better than a measured shape.
    if known.as_ref().is_none_or(|(_, used)| *used == 1) {
        if let Some(body) = measured(words) {
            return Some((body, words.len()));
        }
    }
    let first = *words.first()?;
    let form = || {
        let form = Form::named(first)?;
        let is_tall = words.get(1) == Some(&"portrait");
        Some((
            Body::Area(if is_tall { form.standing() } else { form }, None),
            1 + usize::from(is_tall),
        ))
    };
    // Numbers, single letters and key names such as `l1`; scripts are two letters as well.
    let letters = || {
        let is_key = words.get(1) == Some(&"button");
        let is_text = is_key || first.len() <= 2 || first.chars().all(|letter| letter.is_ascii_digit());
        is_text.then(|| (Body::Letters(first.to_uppercase()), 1))
    };
    known.or_else(form).or_else(letters)
}

/// Shapes with a full part, the moon's phases and dials: what no icon could stand for one by one.
fn measured(words: &[&str]) -> Option<Body> {
    let has = |word: &str| words.contains(&word);
    let first = *words.first()?;
    match first {
        "moonphase" => {
            let lit = [
                ("new", 0.0),
                ("crescent", 0.22),
                ("quarter", 0.5),
                ("gibbous", 0.78),
                ("full", 1.0),
            ];
            let (_, lit) = lit.into_iter().find(|(word, _)| has(word))?;
            Some(Body::Moon(lit, !(has("waning") || has("last"))))
        }
        "gauge" | "dial" => {
            let percent = |word: &&str| word.trim_end_matches("percent").parse::<f64>().ok();
            let steps = [
                ("min", 0.0),
                ("low", 0.2),
                ("medium", 0.5),
                ("high", 0.8),
                ("max", 1.0),
                ("needle", 0.67),
            ];
            let step = || steps.into_iter().find(|(word, _)| has(word)).map(|(_, step)| step);
            words
                .iter()
                .find_map(percent)
                .map(|part| part / 100.0)
                .or_else(step)
                .map(Body::Dial)
        }
        _ => {
            let last = || words.iter().rev().find_map(|word| Form::named(word));
            let form = if first == "inset" { last() } else { Form::named(first) }?;
            let form = if has("portrait") { form.standing() } else { form };
            let part = part_of(words)?;
            Some(Body::Area(form, Some(part)))
        }
    }
}

// ----- The words after them -----

/// What can hold a number or a coin's sign: `10.arrow.trianglehead.clockwise`, `eurosign.gauge.chart.…`.
const HOLDERS: &[&str] = &["arrow", "calendar", "gauge", "lane", "magnifyingglass"];
/// Game keys, brake lamps and coins: their letters stand in a circle.
const ROUND: &[&str] = &["brakesignal", "button", "joystick", "ring"];
const TURNING: &[&str] = &["gobackward", "goforward"];
/// A calendar page without a day on it, under a name of our own.
const EMPTY_PAGE: &str = "calendar.empty";

fn described(words: &[&str]) -> Option<Symbol> {
    let (body, used) = found(words)?;
    let rest = &words[used..];
    let mut symbol = Symbol::of(body);
    let Some(&next) = rest.first() else {
        return Some(symbol);
    };
    let is_sign = matches!(symbol.body, Body::Letters(_)) || words[0].ends_with("sign");
    if is_sign && ROUND.contains(&next) {
        symbol.around = Some(Form::Circle);
    } else if is_sign && next == "rectangle" {
        symbol.around = Some(Form::Rectangle);
    } else if is_sign && next == "bank" {
        symbol.beside = Some((symbol.body, false));
        symbol.body = found(rest)?.0;
    } else if is_sign && HOLDERS.contains(&next) {
        let page = (next == "calendar").then(|| stands_for(EMPTY_PAGE)).flatten();
        let (holder, taken) = page.map(|page| (page, 1)).or_else(|| found(rest))?;
        symbol.inside = Some(symbol.body);
        symbol.body = holder;
        add(&mut symbol, &rest[taken..]);
    } else if TURNING.contains(&words[0]) {
        symbol.inside = found(rest).map(|(body, _)| body);
    } else {
        add(&mut symbol, rest);
    }
    Some(symbol)
}

/// What more there is beside or around the thing itself. Words about its looks alone change nothing here.
fn add(symbol: &mut Symbol, rest: &[&str]) {
    let Some(first) = rest.first() else {
        return;
    };
    if ["and", "on"].contains(first) {
        symbol.beside = found(&rest[1..]).map(|(body, _)| (body, *first == "on"));
        return;
    }
    let shape = rest.iter().rev().find(|word| **word != "portrait");
    symbol.around = shape.and_then(|word| Form::named(word));
}
