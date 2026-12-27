//! Packing with LZVN, the small and quick method of Apple's archives (`AA_COMPRESSION_ALGORITHM` 0x900).
//!
//! Used by `super::compression_payloads`, which also unpacks: the `lzfse_rust` package reads LZVN streams
//! once they are wrapped as one of LZFSE's blocks. Uses nothing else.
//!
//! Main parts, in order: the operation codes, `pack`, and the helpers that write literals and matches.

/// The first byte of a long run of literals; alone in its high half it also starts short runs.
const LITERALS: u8 = 0xE0;
/// The first byte of a long repeat at the last distance; alone in its high half it also starts short repeats.
const REPEAT: u8 = 0xF0;
/// The low bits of a match that states its distance in two bytes.
const MATCH_WITH_DISTANCE: u8 = 0x07;
/// The end of a stream: this code and seven zero bytes.
const END_OF_STREAM: [u8; 8] = [0x06, 0, 0, 0, 0, 0, 0, 0];
/// The shortest match worth its three bytes.
const SHORTEST_MATCH: usize = 4;
/// The longest match the code that states a distance can hold.
const LONGEST_FIRST_MATCH: usize = 10;
/// The most one run or repeat code can hold.
const LONGEST_RUN: usize = 271;
/// Runs from this length take a second byte for their length.
const LONG_RUN: usize = 16;
/// Entries of the table of places seen, as a power of two.
const TABLE_BITS: u32 = 14;

/// Packs `bytes` into one LZVN stream.
pub(super) fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut packed = Vec::with_capacity(bytes.len() / 2 + END_OF_STREAM.len());
    let mut places = vec![usize::MAX; 1 << TABLE_BITS];
    let mut written = 0;
    let mut at = 0;
    while at + SHORTEST_MATCH <= bytes.len() {
        let slot = slot_of(&bytes[at..at + SHORTEST_MATCH]);
        let earlier = std::mem::replace(&mut places[slot], at);
        let matching = match_length(bytes, earlier, at);
        if matching < SHORTEST_MATCH {
            at += 1;
            continue;
        }
        write_literals(&mut packed, &bytes[written..at]);
        write_match(&mut packed, (at - earlier) as u16, matching);
        at += matching;
        written = at;
    }
    write_literals(&mut packed, &bytes[written..]);
    packed.extend_from_slice(&END_OF_STREAM);
    packed
}

/// The table entry for four bytes.
fn slot_of(start: &[u8]) -> usize {
    let mut word = [0u8; 4];
    word.copy_from_slice(start);
    (u32::from_le_bytes(word).wrapping_mul(0x9E37_79B1) >> (32 - TABLE_BITS)) as usize
}

/// How many bytes at `at` repeat those at `earlier`, when `earlier` is near enough to name.
fn match_length(bytes: &[u8], earlier: usize, at: usize) -> usize {
    if earlier >= at || at - earlier > usize::from(u16::MAX) {
        return 0;
    }
    bytes[at..]
        .iter()
        .zip(&bytes[earlier..])
        .take_while(|(left, right)| left == right)
        .count()
}

/// Writes bytes as they are.
fn write_literals(packed: &mut Vec<u8>, literals: &[u8]) {
    for run in literals.chunks(LONGEST_RUN) {
        if run.len() >= LONG_RUN {
            packed.extend_from_slice(&[LITERALS, (run.len() - LONG_RUN) as u8]);
        } else {
            packed.push(LITERALS | run.len() as u8);
        }
        packed.extend_from_slice(run);
    }
}

/// Writes a repeat of `length` bytes from `distance` back: the first few with the distance, the rest at it.
fn write_match(packed: &mut Vec<u8>, distance: u16, length: usize) {
    let first = length.min(LONGEST_FIRST_MATCH);
    packed.push((((first - 3) as u8) << 3) | MATCH_WITH_DISTANCE);
    packed.extend_from_slice(&distance.to_le_bytes());
    let mut rest = length - first;
    while rest > 0 {
        let run = rest.min(LONGEST_RUN);
        if run >= LONG_RUN {
            packed.extend_from_slice(&[REPEAT, (run - LONG_RUN) as u8]);
        } else {
            packed.push(REPEAT | run as u8);
        }
        rest -= run;
    }
}
