//! A bzip2 block's Huffman code, built from the length of each symbol's code.
//!
//! Used by `super::decoder`. The codes are canonical: shorter codes come first, and codes of one
//! length go in symbol order (the bzip2 library's `BZ2_hbCreateDecodeTables`).
//!
//! Main parts, in order: `HuffmanCode`, its building, and `symbol`.

/// One more than the longest code a block may use.
const LENGTH_SLOTS: usize = 22;

pub(super) struct HuffmanCode {
    /// The length of the shortest code, where reading a symbol starts.
    pub(super) shortest: usize,
    /// For each length: the largest code value of that length.
    largest: [i32; LENGTH_SLOTS],
    /// For each length: what to take from a code value to reach its place in `order`.
    offset: [i32; LENGTH_SLOTS],
    /// The symbols, sorted by code length and then by number.
    order: Vec<u16>,
}

impl HuffmanCode {
    pub(super) fn new(lengths: &[u8]) -> HuffmanCode {
        let shortest = lengths.iter().copied().min().map_or(1, usize::from);
        let mut code = HuffmanCode {
            shortest,
            largest: [-1; LENGTH_SLOTS],
            offset: [0; LENGTH_SLOTS],
            order: Vec::with_capacity(lengths.len()),
        };
        let mut next_value = 0i32;
        for length in 1..LENGTH_SLOTS {
            let first_place = code.order.len() as i32;
            code.order.extend(
                (0..lengths.len())
                    .filter(|&symbol| usize::from(lengths[symbol]) == length)
                    .map(|symbol| symbol as u16),
            );
            let count = code.order.len() as i32 - first_place;
            code.offset[length] = next_value - first_place;
            next_value = next_value.saturating_add(count);
            code.largest[length] = next_value - 1;
            next_value = next_value.saturating_mul(2);
        }
        code
    }

    /// Nothing while `value` is longer than any code of `length` bits; then the symbol, if it is one.
    pub(super) fn symbol(&self, length: usize, value: i32) -> Option<Option<usize>> {
        if value > self.largest[length] {
            return None;
        }
        let place = usize::try_from(value - self.offset[length]).ok();
        Some(
            place
                .and_then(|place| self.order.get(place))
                .map(|&symbol| usize::from(symbol)),
        )
    }
}
