//! Adobe Type 1 fonts (`FontFile`), as TeX and older programs put them in PDF files.
//!
//! Used by `fonts`. Uses `fonts` for the outline segments.
//!
//! Main parts, in order: `TypeOne` read from the font program, its decryption, and the
//! charstring interpreter with flex, hint replacement and accented letters.

use std::collections::HashMap;

use super::fonts::Segment;
use crate::apple::graphics::drawing::pdf::parser::find_subslice;

const EEXEC_KEY: u16 = 55665;
const CHARSTRING_KEY: u16 = 4330;
/// Subroutines call each other no deeper than this.
const MOST_CALLS: usize = 16;

pub(super) struct TypeOne {
    /// From glyph units to the em.
    pub(super) matrix: [f64; 6],
    /// Names of the codes the font encodes itself.
    pub(super) encoding: HashMap<u8, String>,
    pub(super) glyphs: HashMap<String, Vec<u8>>,
    subroutines: Vec<Vec<u8>>,
}

fn decrypt(data: &[u8], mut key: u16, skip: usize) -> Vec<u8> {
    let plain = data.iter().map(|&cipher| {
        let plain = cipher ^ (key >> 8) as u8;
        key = u16::from(cipher)
            .wrapping_add(key)
            .wrapping_mul(52845)
            .wrapping_add(22719);
        plain
    });
    let mut plain: Vec<u8> = plain.collect();
    plain.drain(..skip.min(plain.len()));
    plain
}

fn word<'a>(data: &'a [u8], cursor: &mut usize) -> Option<&'a str> {
    while data.get(*cursor).is_some_and(u8::is_ascii_whitespace) {
        *cursor += 1;
    }
    let start = *cursor;
    // A name's slash starts a new word.
    if data.get(*cursor) == Some(&b'/') {
        *cursor += 1;
    }
    let ends = |byte: &u8| byte.is_ascii_whitespace() || b"/[]{}()".contains(byte);
    while data.get(*cursor).is_some_and(|byte| !ends(byte)) {
        *cursor += 1;
    }
    if *cursor == start {
        *cursor += 1;
    }
    let text = data.get(start..(*cursor).min(data.len()))?;
    Some(std::str::from_utf8(text).unwrap_or(""))
}

/// The bytes after `count RD `, where `cursor` stands before the count.
fn binary<'a>(data: &'a [u8], cursor: &mut usize) -> Option<&'a [u8]> {
    let count: usize = word(data, cursor)?.parse().ok()?;
    word(data, cursor)?;
    let start = *cursor + 1;
    let bytes = data.get(start..start.checked_add(count)?)?;
    *cursor = start + count;
    Some(bytes)
}

impl TypeOne {
    pub(super) fn read(program: &[u8]) -> Option<Self> {
        let split = find_subslice(program, b"eexec")?;
        let clear = &program[..split];
        let mut secret = &program[split + 5..];
        while secret.first().is_some_and(u8::is_ascii_whitespace) {
            secret = &secret[1..];
        }
        // The encrypted part may be written in hexadecimal.
        let hex = secret.iter().take(4).all(u8::is_ascii_hexdigit);
        let unpacked: Vec<u8>;
        if hex {
            let digits: Vec<u8> = secret
                .iter()
                .filter_map(|&byte| (byte as char).to_digit(16))
                .map(|digit| digit as u8)
                .collect();
            unpacked = digits.chunks_exact(2).map(|pair| pair[0] << 4 | pair[1]).collect();
            secret = &unpacked;
        }
        let private = decrypt(secret, EEXEC_KEY, 4);

        let mut matrix = [0.001, 0.0, 0.0, 0.001, 0.0, 0.0];
        if let Some(place) = find_subslice(clear, b"/FontMatrix") {
            let mut cursor = place + 11;
            word(clear, &mut cursor);
            for number in &mut matrix {
                *number = word(clear, &mut cursor)?.parse().ok()?;
            }
        }
        let mut encoding = HashMap::new();
        if let Some(place) = find_subslice(clear, b"/Encoding") {
            let mut cursor = place + 9;
            while cursor < clear.len() {
                match word(clear, &mut cursor) {
                    Some("dup") => {
                        let code = word(clear, &mut cursor).and_then(|code| code.parse::<u8>().ok());
                        let name = word(clear, &mut cursor).and_then(|name| name.strip_prefix('/'));
                        if let (Some(code), Some(name)) = (code, name) {
                            encoding.insert(code, name.to_string());
                        }
                    }
                    Some("readonly" | "def") => break,
                    _ => {}
                }
            }
        }
        let skip = find_subslice(&private, b"/lenIV").and_then(|place| {
            let mut cursor = place + 6;
            word(&private, &mut cursor)?.parse::<usize>().ok()
        });
        let skip = skip.unwrap_or(4);

        let mut subroutines = Vec::new();
        if let Some(place) = find_subslice(&private, b"/Subrs") {
            let mut cursor = place + 6;
            let count: usize = word(&private, &mut cursor)?.parse().ok()?;
            subroutines = vec![Vec::new(); count.min(1 << 16)];
            let mut read = 0;
            while read < count && cursor < private.len() {
                if word(&private, &mut cursor) != Some("dup") {
                    continue;
                }
                let index: usize = word(&private, &mut cursor)?.parse().ok()?;
                let body = binary(&private, &mut cursor)?;
                if let Some(slot) = subroutines.get_mut(index) {
                    *slot = decrypt(body, CHARSTRING_KEY, skip);
                }
                read += 1;
            }
        }
        let mut glyphs = HashMap::new();
        let mut cursor = find_subslice(&private, b"/CharStrings")? + 12;
        while cursor < private.len() {
            let Some(token) = word(&private, &mut cursor) else {
                break;
            };
            if token == "end" && !glyphs.is_empty() {
                break;
            }
            let Some(name) = token.strip_prefix('/') else { continue };
            let Some(body) = binary(&private, &mut cursor) else {
                break;
            };
            glyphs.insert(name.to_string(), decrypt(body, CHARSTRING_KEY, skip));
        }
        Some(Self {
            matrix,
            encoding,
            glyphs,
            subroutines,
        })
    }

    /// The outline and advance, in glyph units, of the glyph called `name`.
    ///
    /// `standard` names the letters that accented glyphs are built from.
    pub(super) fn outline(&self, name: &str, standard: &dyn Fn(u8) -> Option<String>) -> (Vec<Segment>, f64) {
        let mut pen = Pen::default();
        if let Some(code) = self.glyphs.get(name) {
            self.run(code, &mut pen, standard, 0);
        }
        (pen.segments, pen.width)
    }

    fn run(&self, code: &[u8], pen: &mut Pen, standard: &dyn Fn(u8) -> Option<String>, depth: usize) {
        if depth > MOST_CALLS {
            return;
        }
        let mut place = 0;
        while let Some(&byte) = code.get(place) {
            place += 1;
            if pen.done {
                return;
            }
            let next = |place: &mut usize| {
                let value = code.get(*place).copied().unwrap_or(0);
                *place += 1;
                i32::from(value)
            };
            match byte {
                32..=246 => pen.stack.push(f64::from(byte) - 139.0),
                247..=250 => {
                    let low = next(&mut place);
                    pen.stack.push(f64::from((i32::from(byte) - 247) * 256 + low + 108));
                }
                251..=254 => {
                    let low = next(&mut place);
                    pen.stack.push(f64::from(-(i32::from(byte) - 251) * 256 - low - 108));
                }
                255 => {
                    let value = (0..4).fold(0, |value, _| value << 8 | next(&mut place));
                    pen.stack.push(f64::from(value));
                }
                10 => {
                    let index = pen.stack.pop().unwrap_or(0.0) as usize;
                    if let Some(body) = self.subroutines.get(index) {
                        self.run(body, pen, standard, depth + 1);
                    }
                }
                11 => return,
                12 => match next(&mut place) {
                    6 => self.accented(pen, standard, depth),
                    other => pen.escaped(other),
                },
                _ => pen.command(byte),
            }
        }
    }

    /// `seac`: one letter with another, the accent, placed over it.
    fn accented(&self, pen: &mut Pen, standard: &dyn Fn(u8) -> Option<String>, depth: usize) {
        let [bearing, across, up, base, accent] = pen.take();
        for (code, offset) in [(base, (0.0, 0.0)), (accent, (across - bearing + pen.bearing, up))] {
            let Some(body) = standard(code as u8).and_then(|name| self.glyphs.get(&name)) else {
                continue;
            };
            let mut part = Pen::default();
            self.run(body, &mut part, standard, depth + 1);
            pen.segments
                .extend(part.segments.into_iter().map(|segment| segment.moved(offset)));
        }
        pen.done = true;
    }
}

#[derive(Default)]
struct Pen {
    stack: Vec<f64>,
    /// What `callothersubr` left for `pop`.
    results: Vec<f64>,
    segments: Vec<Segment>,
    at: (f64, f64),
    bearing: f64,
    width: f64,
    /// The points a flex has gathered so far.
    flex: Option<Vec<(f64, f64)>>,
    done: bool,
}

impl Pen {
    /// The first `COUNT` numbers of the stack, which is then empty.
    fn take<const COUNT: usize>(&mut self) -> [f64; COUNT] {
        let mut out = [0.0; COUNT];
        for (slot, value) in out.iter_mut().zip(self.stack.drain(..)) {
            *slot = value;
        }
        self.stack.clear();
        out
    }

    fn step(&self, across: f64, up: f64) -> (f64, f64) {
        (self.at.0 + across, self.at.1 + up)
    }

    fn move_by(&mut self, across: f64, up: f64) {
        self.at = self.step(across, up);
        // Inside a flex the moves only give points.
        if self.flex.is_none() {
            self.segments.push(Segment::Move(self.at));
        }
    }

    fn line_by(&mut self, across: f64, up: f64) {
        self.at = self.step(across, up);
        self.segments.push(Segment::Line(self.at));
    }

    fn curve_by(&mut self, [a, b, c, d, e, f]: [f64; 6]) {
        let first = self.step(a, b);
        let second = (first.0 + c, first.1 + d);
        self.at = (second.0 + e, second.1 + f);
        self.segments.push(Segment::Curve(first, second, self.at));
    }

    fn command(&mut self, byte: u8) {
        match byte {
            4 => {
                let [up] = self.take();
                self.move_by(0.0, up);
            }
            5 => {
                let [across, up] = self.take();
                self.line_by(across, up);
            }
            6 => {
                let [across] = self.take();
                self.line_by(across, 0.0);
            }
            7 => {
                let [up] = self.take();
                self.line_by(0.0, up);
            }
            8 => {
                let six = self.take();
                self.curve_by(six);
            }
            9 => {
                self.segments.push(Segment::Close);
                self.stack.clear();
            }
            13 => {
                let [bearing, width] = self.take();
                (self.bearing, self.width) = (bearing, width);
                self.at = (bearing, 0.0);
            }
            14 => self.done = true,
            21 => {
                let [across, up] = self.take();
                self.move_by(across, up);
            }
            22 => {
                let [across] = self.take();
                self.move_by(across, 0.0);
            }
            30 => {
                let [a, b, c, d] = self.take();
                self.curve_by([0.0, a, b, c, d, 0.0]);
            }
            31 => {
                let [a, b, c, d] = self.take();
                self.curve_by([a, 0.0, b, c, 0.0, d]);
            }
            _ => self.stack.clear(),
        }
    }

    /// The commands after the escape byte, but for `seac`.
    fn escaped(&mut self, byte: i32) {
        match byte {
            7 => {
                let [left, low, width, _] = self.take();
                (self.bearing, self.width) = (left, width);
                self.at = (left, low);
            }
            12 => {
                let (below, above) = (self.stack.pop().unwrap_or(1.0), self.stack.pop().unwrap_or(0.0));
                self.stack.push(if below == 0.0 { 0.0 } else { above / below });
            }
            16 => self.other_subroutine(),
            17 => self.stack.push(self.results.pop().unwrap_or(0.0)),
            33 => {
                let [x, y] = self.take();
                self.at = (x, y);
            }
            _ => self.stack.clear(),
        }
    }

    /// Flex (0 to 2) and hint replacement (3), the PostScript helpers every font has.
    fn other_subroutine(&mut self) {
        let number = self.stack.pop().unwrap_or(0.0) as i32;
        let count = self.stack.pop().unwrap_or(0.0).max(0.0) as usize;
        let arguments = self.stack.split_off(self.stack.len().saturating_sub(count));
        match number {
            1 => self.flex = Some(Vec::new()),
            2 => {
                let at = self.at;
                if let Some(points) = &mut self.flex {
                    points.push(at);
                }
            }
            0 => {
                if let Some(&[_, first_control, second_control, first_end, third_control, fourth_control, second_end]) =
                    self.flex.take().as_deref()
                {
                    self.segments
                        .push(Segment::Curve(first_control, second_control, first_end));
                    self.segments
                        .push(Segment::Curve(third_control, fourth_control, second_end));
                    self.at = second_end;
                }
                // Where it ended, for the `setcurrentpoint` that follows two `pop`s.
                self.results = arguments.iter().skip(1).rev().copied().collect();
            }
            _ => self.results = arguments.into_iter().rev().collect(),
        }
    }
}
