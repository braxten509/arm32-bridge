//! Rules written as a picture made of text: `H:|-[title]-8-[button(==80)]-|`.
//!
//! Used by `super::rules` for `constraintsWithVisualFormat:options:metrics:views:`. Uses
//! `super::{rules, holding}`, `super::super::helpers`, `crate::apple::core_data` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `from_format`, the parts of a format (`Amount`, `Condition`, `Part`),
//! `Reader`, which takes a format apart, and `Writer`, which makes the rules.

use super::holding::view_of;
use super::rules::*;
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The space iOS leaves between neighbours, in points.
const SYSTEM_SPACING: f64 = 8.0;
/// `NSLayoutFormatAlignmentMask`: one bit for each side, counted by the number of the side.
const ALIGN_SIDES: std::ops::RangeInclusive<isize> = LEFT..=FIRST_BASELINE;
/// `NSLayoutFormatDirectionLeftToRight` and `...RightToLeft`.
const LEFT_TO_RIGHT: usize = 1 << 16;
const RIGHT_TO_LEFT: usize = 2 << 16;

pub(super) extern "C" fn from_format(_: Class, _: Sel, format: Id, options: usize, metrics: Id, views: Id) -> Id {
    let text = string::get(format);
    let mut reader = Reader {
        text: text.chars().collect(),
        place: 0,
        metrics,
        views,
    };
    match reader.whole() {
        Ok((vertical, parts)) => collections::array_from(&Writer::new(vertical, options).write(&parts)),
        Err(complaint) => {
            let arrow = format!("{}^", " ".repeat(reader.place));
            collections::raise_named(
                "NSInvalidArgumentException",
                format!("Unable to parse constraint format: \n{complaint} \n{text} \n{arrow}"),
            );
            0
        }
    }
}

// ----- The parts of a format -----

/// A number, or the size of another view.
#[derive(Clone, Copy)]
struct Amount {
    view: Id,
    times: f64,
    more: f64,
}

/// "at least 20 with strength 500".
#[derive(Clone, Copy)]
struct Condition {
    relation: isize,
    amount: Amount,
    strength: f64,
}

enum Part {
    /// `|`
    Edge,
    /// `-`, or `-8-`; empty for the usual space.
    Space(Vec<Condition>),
    /// `[button(80)]`
    View(Id, Vec<Condition>),
}

struct Reader {
    text: Vec<char>,
    place: usize,
    metrics: Id,
    views: Id,
}

type Read<Value> = Result<Value, String>;

impl Reader {
    fn next(&self) -> Option<char> {
        self.text.get(self.place).copied()
    }

    /// Steps over `wanted` if it comes next.
    fn skip(&mut self, wanted: &str) -> bool {
        let length = wanted.chars().count();
        let is_next = self.text[self.place..].iter().take(length).copied().eq(wanted.chars());
        if is_next {
            self.place += length;
        }
        is_next
    }

    fn expect(&mut self, wanted: &str, complaint: &str) -> Read<()> {
        match self.skip(wanted) {
            true => Ok(()),
            false => Err(complaint.into()),
        }
    }

    fn whole(&mut self) -> Read<(bool, Vec<Part>)> {
        self.text.retain(|letter| !letter.is_whitespace());
        let vertical = self.skip("V:");
        if !vertical {
            self.skip("H:");
        }
        let mut parts = Vec::new();
        while let Some(letter) = self.next() {
            match letter {
                '|' => {
                    self.place += 1;
                    parts.push(Part::Edge);
                }
                '-' => parts.push(Part::Space(self.space()?)),
                '[' => parts.push(self.view()?),
                _ => return Err("Expected a view or a superview".into()),
            }
        }
        match parts.iter().any(|part| matches!(part, Part::View(..))) {
            true => Ok((vertical, parts)),
            false => Err("Expected a view".into()),
        }
    }

    fn space(&mut self) -> Read<Vec<Condition>> {
        self.place += 1;
        if matches!(self.next(), Some('[' | '|') | None) {
            return Ok(Vec::new());
        }
        let conditions = match self.next() {
            Some('(') => self.conditions()?,
            _ => vec![Condition {
                relation: 0,
                amount: self.amount()?,
                strength: MUST,
            }],
        };
        self.expect("-", "Expected a '-' after the space")?;
        Ok(conditions)
    }

    fn view(&mut self) -> Read<Part> {
        self.place += 1;
        let start = self.place;
        let name = self.name();
        let view = self.object(self.views, &name);
        if view == 0 {
            self.place = start + name.chars().count();
            return Err(format!("{name} is not a key in the views dictionary."));
        }
        let conditions = match self.next() {
            Some('(') => self.conditions()?,
            _ => Vec::new(),
        };
        self.expect("]", "Expected a ']' after the view")?;
        Ok(Part::View(view, conditions))
    }

    fn conditions(&mut self) -> Read<Vec<Condition>> {
        self.place += 1;
        let mut list = Vec::new();
        loop {
            let relation = if self.skip(">=") {
                1
            } else if self.skip("<=") {
                -1
            } else {
                self.skip("==");
                0
            };
            let amount = self.amount()?;
            let strength = match self.skip("@") {
                true => self.amount()?.more,
                false => MUST,
            };
            list.push(Condition {
                relation,
                amount,
                strength,
            });
            if self.skip(")") {
                return Ok(list);
            }
            self.expect(",", "Expected a ',' or a ')'")?;
        }
    }

    /// A number, a metric's name, or a view's name, perhaps with `*2` and `+10` after it.
    fn amount(&mut self) -> Read<Amount> {
        let mut amount = Amount {
            view: 0,
            times: 1.0,
            more: 0.0,
        };
        let start = self.place;
        if matches!(self.next(), Some('0'..='9' | '.' | '-' | '+')) {
            amount.more = self.number()?;
        } else {
            let name = self.name();
            let metric = self.object(self.metrics, &name);
            if metric != 0 {
                amount.more = collections::number_as_f64(metric);
            } else {
                amount.view = self.object(self.views, &name);
                if amount.view == 0 {
                    self.place = start + name.chars().count();
                    return Err(format!("{name} is not a key in the metrics dictionary."));
                }
            }
        }
        if self.skip("*") {
            let factor = self.number()?;
            (amount.times, amount.more) = (factor, amount.more * factor);
        } else if self.skip("/") {
            let part = self.number()?;
            (amount.times, amount.more) = (1.0 / part, amount.more / part);
        }
        // After a view's name a sign goes on with the size; after a number it begins the next part.
        if amount.view != 0 && matches!(self.next(), Some('+' | '-')) {
            amount.more += self.number()?;
        }
        Ok(amount)
    }

    fn number(&mut self) -> Read<f64> {
        let start = self.place;
        if matches!(self.next(), Some('-' | '+')) {
            self.place += 1;
        }
        while matches!(self.next(), Some('0'..='9' | '.')) {
            self.place += 1;
        }
        let digits: String = self.text[start..self.place].iter().collect();
        digits.parse().map_err(|_| "Expected a number".to_string())
    }

    fn name(&mut self) -> String {
        let start = self.place;
        while self
            .next()
            .is_some_and(|letter| letter.is_alphanumeric() || letter == '_' || letter == '.')
        {
            self.place += 1;
        }
        self.text[start..self.place].iter().collect()
    }

    fn object(&self, dictionary: Id, name: &str) -> Id {
        match dictionary {
            0 => 0,
            _ => runtime::send(dictionary, "objectForKey:", &[string::make(name)]),
        }
    }
}

// ----- Making the rules -----

struct Writer {
    options: usize,
    /// The near side, the far side and the size in the format's direction.
    near: isize,
    far: isize,
    size: isize,
    /// Further along means further left.
    leftward: bool,
    rules: Vec<Id>,
}

impl Writer {
    fn new(vertical: bool, options: usize) -> Writer {
        let (near, far, size) = match (vertical, options & (LEFT_TO_RIGHT | RIGHT_TO_LEFT)) {
            (true, _) => (TOP, BOTTOM, HEIGHT),
            (false, LEFT_TO_RIGHT) => (LEFT, RIGHT, WIDTH),
            (false, RIGHT_TO_LEFT) => (RIGHT, LEFT, WIDTH),
            (false, _) => (LEADING, TRAILING, WIDTH),
        };
        Writer {
            options,
            near,
            far,
            size,
            leftward: near == RIGHT,
            rules: Vec::new(),
        }
    }

    fn rule(&mut self, ends: Ends, times: f64, more: f64, strength: f64) {
        let rule = make_rule(ends, times, more);
        if rule != 0 {
            set_strength(rule, strength);
            self.rules.push(rule);
        }
    }

    fn write(mut self, parts: &[Part]) -> Vec<Id> {
        let first = parts.iter().find_map(|part| match part {
            Part::View(view, _) => Some(*view),
            _ => None,
        });
        let around = match first {
            None | Some(0) => 0,
            // A guide stands in the view it belongs to.
            Some(guide) if view_of(guide) != guide => view_of(guide),
            Some(view) => runtime::send(view, "superview", &[]),
        };
        // What came before: an item with its side, and the space after it.
        let mut before: Option<(Id, isize)> = None;
        let mut space: Option<&Vec<Condition>> = None;
        let mut views = Vec::new();
        for part in parts {
            match part {
                Part::Space(conditions) => space = Some(conditions),
                Part::Edge if before.is_none() => before = Some((around, self.near)),
                Part::Edge => {
                    if let Some(last) = before {
                        self.edge(last, (around, self.far), space.take(), around);
                    }
                }
                Part::View(view, conditions) => {
                    if let Some(last) = before {
                        self.edge(last, (*view, self.near), space.take(), around);
                    }
                    for condition in conditions {
                        let Amount {
                            view: other,
                            times,
                            more,
                        } = condition.amount;
                        let ends = Ends {
                            first: (*view, self.size),
                            relation: condition.relation,
                            second: if other == 0 { (0, NONE) } else { (other, self.size) },
                        };
                        self.rule(ends, times, more, condition.strength);
                    }
                    before = Some((*view, self.far));
                    views.push(*view);
                }
            }
        }
        self.align(&views);
        self.rules
    }

    /// The rule between two neighbours, `later` being further along.
    fn edge(&mut self, earlier: (Id, isize), later: (Id, isize), space: Option<&Vec<Condition>>, around: Id) {
        let conditions = match space {
            None => vec![0.0],
            // The usual space at an edge is the margin of the view around.
            Some(list) if list.is_empty() && (earlier.0 == around || later.0 == around) => {
                let guide = runtime::send(around, "layoutMarginsGuide", &[]);
                let in_margins = |end: (Id, isize)| if end.0 == around { (guide, end.1) } else { end };
                let ends = Ends {
                    first: in_margins(later),
                    relation: 0,
                    second: in_margins(earlier),
                };
                return self.rule(ends, 1.0, 0.0, MUST);
            }
            Some(list) if list.is_empty() => vec![SYSTEM_SPACING],
            Some(list) => {
                for condition in list {
                    let (first, second) = self.right_one_first(earlier, later);
                    let ends = Ends {
                        first,
                        relation: condition.relation,
                        second,
                    };
                    self.rule(ends, 1.0, condition.amount.more, condition.strength);
                }
                return;
            }
        };
        for more in conditions {
            let (first, second) = self.right_one_first(earlier, later);
            let ends = Ends {
                first,
                relation: 0,
                second,
            };
            self.rule(ends, 1.0, more, MUST);
        }
    }

    /// Both ends of a gap, first the one with the larger number.
    fn right_one_first(&self, earlier: (Id, isize), later: (Id, isize)) -> ((Id, isize), (Id, isize)) {
        if self.leftward {
            (earlier, later)
        } else {
            (later, earlier)
        }
    }

    /// Lines the views up with each other on the sides the options name.
    fn align(&mut self, views: &[Id]) {
        for side in ALIGN_SIDES.filter(|&side| side != WIDTH && side != HEIGHT) {
            if self.options & (1 << side) == 0 {
                continue;
            }
            for pair in views.windows(2) {
                let ends = Ends {
                    first: (pair[0], side),
                    relation: 0,
                    second: (pair[1], side),
                };
                self.rule(ends, 1.0, 0.0, MUST);
            }
        }
    }
}
