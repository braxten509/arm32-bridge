//! The fax compression of ITU T.4 and T.6 (`CCITTFaxDecode`), which scanned pages use.
//!
//! Used by `filters`. Uses nothing else.
//!
//! Main parts, in order: the code tables of the standard, `FaxSettings`, the bit reader, one row
//! in one and in two dimensions, and `decode_fax`.

/// The run codes of white, in order: runs 0 to 63, then every 64 up to 1728.
const WHITE: &str = "00110101 000111 0111 1000 1011 1100 1110 1111 10011 10100 00111 01000 001000 000011 110100 \
    110101 101010 101011 0100111 0001100 0001000 0010111 0000011 0000100 0101000 0101011 0010011 0100100 \
    0011000 00000010 00000011 00011010 00011011 00010010 00010011 00010100 00010101 00010110 00010111 \
    00101000 00101001 00101010 00101011 00101100 00101101 00000100 00000101 00001010 00001011 01010010 \
    01010011 01010100 01010101 00100100 00100101 01011000 01011001 01011010 01011011 01001010 01001011 \
    00110010 00110011 00110100 11011 10010 010111 0110111 00110110 00110111 01100100 01100101 01101000 \
    01100111 011001100 011001101 011010010 011010011 011010100 011010101 011010110 011010111 011011000 \
    011011001 011011010 011011011 010011000 010011001 010011010 011000 010011011";
/// The run codes of black, in the same order.
const BLACK: &str = "0000110111 010 11 10 011 0011 0010 00011 000101 000100 0000100 0000101 0000111 00000100 \
    00000111 000011000 0000010111 0000011000 0000001000 00001100111 00001101000 00001101100 00000110111 \
    00000101000 00000010111 00000011000 000011001010 000011001011 000011001100 000011001101 000001101000 \
    000001101001 000001101010 000001101011 000011010010 000011010011 000011010100 000011010101 \
    000011010110 000011010111 000001101100 000001101101 000011011010 000011011011 000001010100 \
    000001010101 000001010110 000001010111 000001100100 000001100101 000001010010 000001010011 \
    000000100100 000000110111 000000111000 000000100111 000000101000 000001011000 000001011001 \
    000000101011 000000101100 000001011010 000001100110 000001100111 0000001111 000011001000 \
    000011001001 000001011011 000000110011 000000110100 000000110101 0000001101100 0000001101101 \
    0000001001010 0000001001011 0000001001100 0000001001101 0000001110010 0000001110011 0000001110100 \
    0000001110101 0000001110110 0000001110111 0000001010010 0000001010011 0000001010100 0000001010101 \
    0000001011010 0000001011011 0000001100100 0000001100101";
/// The codes both colors share, for runs from 1792 every 64.
const LONG: &str = "00000001000 00000001100 00000001101 000000010010 000000010011 000000010100 000000010101 \
    000000010110 000000010111 000000011100 000000011101 000000011110 000000011111";
/// The longest code of any table.
const LONGEST_CODE: u32 = 13;
/// Runs below this end a run; the others add to it.
const FIRST_MAKEUP: usize = 64;

pub(super) struct FaxSettings {
    /// Below zero two dimensions only, zero one only, above zero mixed.
    pub(super) kind: i64,
    pub(super) columns: usize,
    /// Zero when the data says where it ends.
    pub(super) rows: usize,
    pub(super) black_is_one: bool,
    pub(super) byte_aligned: bool,
}

struct Bits<'a> {
    bytes: &'a [u8],
    place: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> Option<u32> {
        let byte = self.bytes.get(self.place / 8)?;
        let bit = u32::from(byte >> (7 - self.place % 8) & 1);
        self.place += 1;
        Some(bit)
    }

    /// Skips an end-of-line mark (at least eleven zeros and a one), if one is next.
    fn end_of_line(&mut self) -> bool {
        let start = self.place;
        let mut zeros = 0;
        while let Some(bit) = self.bit() {
            if bit == 1 {
                if zeros >= 11 {
                    return true;
                }
                break;
            }
            zeros += 1;
        }
        self.place = start;
        false
    }
}

/// Codes by their length and value, each with the run it stands for.
struct Runs(Vec<(u32, u32, usize)>);

impl Runs {
    fn new(table: &str) -> Self {
        let run_at = |place: usize| match place {
            0..=63 => place,
            _ => (place - FIRST_MAKEUP + 1) * FIRST_MAKEUP,
        };
        let entry = |code: &str, run| (code.len() as u32, u32::from_str_radix(code, 2).unwrap_or(0), run);
        let own = table.split_whitespace().enumerate();
        let long = LONG.split_whitespace().enumerate();
        let own = own.map(|(place, code)| entry(code, run_at(place)));
        Self(
            own.chain(long.map(|(place, code)| entry(code, 1792 + place * 64)))
                .collect(),
        )
    }

    /// The next whole run: its makeup codes and the code that ends it.
    fn read(&self, bits: &mut Bits<'_>) -> Option<usize> {
        let mut total = 0;
        loop {
            let (mut length, mut code) = (0, 0);
            let run = loop {
                code = code << 1 | bits.bit()?;
                length += 1;
                let found = self.0.iter().find(|entry| entry.0 == length && entry.1 == code);
                if let Some(entry) = found {
                    break entry.2;
                }
                if length >= LONGEST_CODE {
                    return None;
                }
            };
            total += run;
            if run < FIRST_MAKEUP || total > 1 << 20 {
                return Some(total);
            }
        }
    }
}

/// What the next code of a two-dimensional row says.
enum Mode {
    Pass,
    Horizontal,
    /// The next change is this far from the one above.
    Vertical(isize),
}

fn mode(bits: &mut Bits<'_>) -> Option<Mode> {
    let mut zeros = 0;
    while bits.bit()? == 0 {
        zeros += 1;
        if zeros > 6 {
            return None;
        }
    }
    let side = |bits: &mut Bits<'_>, far: isize| Some(Mode::Vertical(if bits.bit()? == 1 { far } else { -far }));
    match zeros {
        0 => Some(Mode::Vertical(0)),
        1 => side(bits, 1),
        2 => Some(Mode::Horizontal),
        3 => Some(Mode::Pass),
        4 => side(bits, 2),
        5 => side(bits, 3),
        _ => None,
    }
}

/// A row as the places its color changes, from white.
fn flat_row(bits: &mut Bits<'_>, columns: usize, white: &Runs, black: &Runs) -> Option<Vec<usize>> {
    let mut changes = Vec::new();
    let mut place = 0;
    while place < columns {
        let table = if changes.len() % 2 == 0 { white } else { black };
        place += table.read(bits)?;
        changes.push(place.min(columns));
    }
    Some(changes)
}

/// A row coded against the changes of the row `above`.
fn shaped_row(bits: &mut Bits<'_>, above: &[usize], columns: usize, white: &Runs, black: &Runs) -> Option<Vec<usize>> {
    let mut changes: Vec<usize> = Vec::new();
    let (mut place, mut dark) = (-1isize, false);
    while place < columns as isize {
        // The first change above past here that leads to the other color.
        let mut first = usize::from(dark);
        while above.get(first).is_some_and(|&change| change as isize <= place) {
            first += 2;
        }
        let below = above.get(first).copied().unwrap_or(columns) as isize;
        match mode(bits)? {
            Mode::Pass => place = above.get(first + 1).copied().unwrap_or(columns) as isize,
            Mode::Horizontal => {
                let tables = if dark { [black, white] } else { [white, black] };
                let middle = place.max(0) as usize + tables[0].read(bits)?;
                let end = middle + tables[1].read(bits)?;
                changes.extend([middle.min(columns), end.min(columns)]);
                place = end as isize;
            }
            Mode::Vertical(offset) => {
                let next = (below + offset).clamp(place.max(0), columns as isize);
                changes.push(next as usize);
                place = next;
                dark = !dark;
            }
        }
        if changes.len() > 2 * columns + 2 {
            return None;
        }
    }
    Some(changes)
}

/// Rows of one bit a pixel, each starting on a whole byte.
pub(super) fn decode_fax(bytes: &[u8], settings: &FaxSettings) -> Vec<u8> {
    let (white, black) = (Runs::new(WHITE), Runs::new(BLACK));
    let columns = settings.columns;
    let stride = columns.div_ceil(8);
    let rows = if settings.rows > 0 { settings.rows } else { 1 << 16 };
    let mut bits = Bits { bytes, place: 0 };
    let mut above = Vec::new();
    let mut out = Vec::new();
    for _ in 0..rows {
        if settings.byte_aligned {
            bits.place = bits.place.next_multiple_of(8);
        }
        let marked = bits.end_of_line();
        // Two marks in a row end the data.
        if marked && bits.end_of_line() {
            break;
        }
        let flat = match settings.kind {
            0 => true,
            kind if kind < 0 => false,
            _ => bits.bit() == Some(1),
        };
        let row = if flat {
            flat_row(&mut bits, columns, &white, &black)
        } else {
            shaped_row(&mut bits, &above, columns, &white, &black)
        };
        let Some(row) = row else { break };
        let white_bit = !settings.black_is_one;
        let mut line = vec![if white_bit { 0xFFu8 } else { 0 }; stride];
        for run in row.chunks(2) {
            let end = run.get(1).copied().unwrap_or(columns);
            for column in run[0]..end.min(columns) {
                line[column / 8] ^= 0x80 >> (column % 8);
            }
        }
        out.extend_from_slice(&line);
        above = row;
    }
    out
}
