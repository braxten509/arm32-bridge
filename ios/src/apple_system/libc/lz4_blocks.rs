//! LZ4 blocks, plain and with the marks Apple's compression library puts around them.
//!
//! Written from the public LZ4 block description. A block is a row of pieces: some bytes as they are,
//! then a stretch to copy from up to 64 KB back. Apple cuts data into blocks marked `bv41` (packed)
//! or `bv4-` (as it is), each with its sizes, and ends with `bv4$`.
//!
//! Used by `super::packing`. Uses nothing else of ours.
//!
//! Main parts, in order: marked blocks, unpacking a plain block, and packing one.

pub(super) const END: &[u8] = b"bv4$";
const PACKED: &[u8] = b"bv41";
const PLAIN: &[u8] = b"bv4-";
/// How much Apple puts into one marked block.
const BLOCK: usize = 1 << 16;
/// A copied stretch is at least this long.
const SHORTEST: usize = 4;
/// The last bytes of a block are never copied ones, and no copy starts close to the end.
const LAST_PLAIN: usize = 5;
const LAST_START: usize = 12;
const FARTHEST: usize = 65_535;
const TABLE_BITS: u32 = 14;
/// Spreads four bytes over the table (a prime near 2^32 divided by the golden ratio).
const SPREAD: u32 = 2_654_435_761;

// ----- Marked blocks -----

pub(super) fn pack_marked(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in bytes.chunks(BLOCK) {
        let packed = pack(part);
        let size = (part.len() as u32).to_le_bytes();
        if packed.len() < part.len() {
            out.extend_from_slice(PACKED);
            out.extend_from_slice(&size);
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&packed);
        } else {
            out.extend_from_slice(PLAIN);
            out.extend_from_slice(&size);
            out.extend_from_slice(part);
        }
    }
    out.extend_from_slice(END);
    out
}

/// Data cut off before its end mark counts as damaged, unless `most` was already reached.
pub(super) fn unpack_marked(mut bytes: &[u8], most: Option<usize>) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        if most.is_some_and(|most| out.len() >= most) {
            return Some(out);
        }
        let mark = take(&mut bytes, 4)?;
        if mark == END {
            return Some(out);
        }
        let size = number(&mut bytes)?;
        if mark == PLAIN {
            out.extend_from_slice(take(&mut bytes, size)?);
        } else if mark == PACKED {
            let packed = number(&mut bytes)?;
            let before = out.len();
            unpack(take(&mut bytes, packed)?, &mut out, None)?;
            if out.len() - before != size {
                return None;
            }
        } else {
            return None;
        }
    }
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Option<&'a [u8]> {
    let part = bytes.get(..count)?;
    *bytes = &bytes[count..];
    Some(part)
}

fn number(bytes: &mut &[u8]) -> Option<usize> {
    let part: [u8; 4] = take(bytes, 4)?.try_into().ok()?;
    Some(u32::from_le_bytes(part) as usize)
}

// ----- Unpacking -----

/// Adds what `bytes` hold to `out`, which stretches may be copied from; stops once `most` is there.
pub(super) fn unpack(mut bytes: &[u8], out: &mut Vec<u8>, most: Option<usize>) -> Option<()> {
    while !bytes.is_empty() {
        let head = take(&mut bytes, 1)?[0];
        let plain = longer(&mut bytes, usize::from(head >> 4))?;
        out.extend_from_slice(take(&mut bytes, plain)?);
        if bytes.is_empty() || most.is_some_and(|most| out.len() >= most) {
            break;
        }
        let back: [u8; 2] = take(&mut bytes, 2)?.try_into().ok()?;
        let back = usize::from(u16::from_le_bytes(back));
        let count = longer(&mut bytes, usize::from(head & 0xF))? + SHORTEST;
        let start = out.len().checked_sub(back).filter(|_| back != 0)?;
        // A stretch may run into what it makes itself, so it goes byte by byte.
        for at in start..start + count {
            out.push(out[at]);
        }
    }
    Some(())
}

/// A length of 15 goes on in the next bytes, as long as they are 255.
fn longer(bytes: &mut &[u8], first: usize) -> Option<usize> {
    let mut length = first;
    if first == 0xF {
        loop {
            let more = take(bytes, 1)?[0];
            length += usize::from(more);
            if more != u8::MAX {
                break;
            }
        }
    }
    Some(length)
}

// ----- Packing -----

/// Packs `bytes` into one plain block.
pub(super) fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() / 2 + 16);
    let mut seen = vec![0usize; 1 << TABLE_BITS];
    let word = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (mut at, mut kept) = (0, 0);
    while at + LAST_START < bytes.len() {
        let slot = (word(at).wrapping_mul(SPREAD) >> (u32::BITS - TABLE_BITS)) as usize;
        // Places are kept one higher, so that 0 means none.
        let earlier = std::mem::replace(&mut seen[slot], at + 1);
        let Some(start) = earlier
            .checked_sub(1)
            .filter(|&start| at - start <= FARTHEST && word(start) == word(at))
        else {
            at += 1;
            continue;
        };
        let most = bytes.len() - LAST_PLAIN - at;
        let count = (SHORTEST..most)
            .find(|&more| bytes[start + more] != bytes[at + more])
            .unwrap_or(most);
        piece(&mut out, &bytes[kept..at], Some((at - start, count)));
        at += count;
        kept = at;
    }
    piece(&mut out, &bytes[kept..], None);
    out
}

fn piece(out: &mut Vec<u8>, plain: &[u8], copy: Option<(usize, usize)>) {
    let more = copy.map_or(0, |(_, count)| count - SHORTEST);
    out.push((plain.len().min(0xF) << 4 | more.min(0xF)) as u8);
    rest_of(out, plain.len());
    out.extend_from_slice(plain);
    if let Some((back, _)) = copy {
        out.extend_from_slice(&(back as u16).to_le_bytes());
        rest_of(out, more);
    }
}

fn rest_of(out: &mut Vec<u8>, length: usize) {
    if length < 0xF {
        return;
    }
    let left = length - 0xF;
    out.extend(std::iter::repeat_n(u8::MAX, left / 255));
    out.push((left % 255) as u8);
}
