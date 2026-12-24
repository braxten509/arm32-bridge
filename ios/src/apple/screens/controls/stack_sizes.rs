//! How a stack view shares its length out among its views: the five distributions.
//!
//! Used by `stack_view`. Uses nothing else; plain arithmetic.
//!
//! Main parts, in order: `Distribution`, `Piece`, `placed`, and private growing and shrinking.
//!
//! A piece without a size of its own (a plain view) gives way first when there is too much or too
//! little room; among the rest the lowest layout priority does, as on an iPhone.

/// `UIStackViewDistribution`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Distribution {
    Fill,
    FillEqually,
    FillProportionally,
    EqualSpacing,
    EqualCentering,
}

impl Distribution {
    pub(super) fn from_number(number: isize) -> Distribution {
        match number {
            1 => Distribution::FillEqually,
            2 => Distribution::FillProportionally,
            3 => Distribution::EqualSpacing,
            4 => Distribution::EqualCentering,
            _ => Distribution::Fill,
        }
    }
}

/// One view as the arithmetic sees it, along the stack's axis.
#[derive(Clone, Copy)]
pub(super) struct Piece {
    pub(super) natural: f64,
    /// Whether the view has a size of its own at all.
    pub(super) sized: bool,
    pub(super) hugging: f32,
    pub(super) compression: f32,
    /// The least room between this view and the next.
    pub(super) gap_after: f64,
}

/// The offset and length of every piece in a stack of length `length`.
pub(super) fn placed(distribution: Distribution, pieces: &[Piece], length: f64) -> Vec<(f64, f64)> {
    let count = pieces.len();
    if count == 0 {
        return Vec::new();
    }
    let gaps: f64 = pieces[..count - 1].iter().map(|piece| piece.gap_after).sum();
    let available = (length - gaps).max(0.0);
    let natural: f64 = pieces.iter().map(|piece| piece.natural).sum();
    let sizes: Vec<f64> = match distribution {
        Distribution::FillEqually => vec![available / count as f64; count],
        Distribution::FillProportionally if natural > 0.0 => {
            pieces.iter().map(|piece| piece.natural * available / natural).collect()
        }
        Distribution::FillProportionally => vec![available / count as f64; count],
        Distribution::EqualSpacing if count > 1 && natural <= available => {
            let gap = (length - natural) / (count - 1) as f64;
            return end_to_end(pieces.iter().map(|piece| (piece.natural, gap)));
        }
        Distribution::EqualCentering if count > 1 => match centred(pieces, length) {
            Some(spots) => return spots,
            None => filled(pieces, available),
        },
        _ => filled(pieces, available),
    };
    end_to_end(sizes.iter().zip(pieces).map(|(&size, piece)| (size, piece.gap_after)))
}

/// Pieces one after another, from (length, gap after) pairs.
fn end_to_end(pieces: impl Iterator<Item = (f64, f64)>) -> Vec<(f64, f64)> {
    let mut offset = 0.0;
    pieces
        .map(|(size, gap)| {
            let spot = (offset, size);
            offset += size + gap;
            spot
        })
        .collect()
}

/// Natural sizes with equally spaced middles, or `None` when they would crowd each other.
fn centred(pieces: &[Piece], length: f64) -> Option<Vec<(f64, f64)>> {
    let first = pieces.first()?.natural;
    let last = pieces.last()?.natural;
    let step = (length - (first + last) / 2.0) / (pieces.len() - 1) as f64;
    let fits = pieces
        .windows(2)
        .all(|pair| (pair[0].natural + pair[1].natural) / 2.0 + pair[0].gap_after <= step);
    fits.then(|| {
        pieces
            .iter()
            .enumerate()
            .map(|(index, piece)| {
                let middle = first / 2.0 + step * index as f64;
                (middle - piece.natural / 2.0, piece.natural)
            })
            .collect()
    })
}

/// Natural sizes, stretched or squeezed to add up to `available`.
fn filled(pieces: &[Piece], available: f64) -> Vec<f64> {
    let mut sizes: Vec<f64> = pieces.iter().map(|piece| piece.natural).collect();
    let spare = available - sizes.iter().sum::<f64>();
    if spare >= 0.0 {
        // One view takes all the extra room. A lone piece is that view whatever it is.
        let chosen = (0..pieces.len()).min_by(|&left, &right| {
            let order = |index: usize| (pieces[index].sized, pieces[index].hugging);
            order(left)
                .partial_cmp(&order(right))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        if let Some(chosen) = chosen {
            sizes[chosen] += spare;
        }
        return sizes;
    }
    let mut order: Vec<usize> = (0..pieces.len()).collect();
    order.sort_by(|&left, &right| {
        let rank = |index: usize| (pieces[index].sized, pieces[index].compression);
        rank(left)
            .partial_cmp(&rank(right))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut missing = -spare;
    for index in order {
        let taken = missing.min(sizes[index]);
        sizes[index] -= taken;
        missing -= taken;
    }
    sizes
}
