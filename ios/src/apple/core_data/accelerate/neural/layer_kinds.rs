//! What the BNNS layers beyond the first five share: the two passes and batch addressing.
//!
//! Used by `super::filters`, `super::gradients` and every layer file. Uses `super` for tensors.
//!
//! A batch is held as `inputs[entry][input]`, each a tensor's values with the first dimension fastest.
//!
//! Main parts, in order: `Gradients`, `Layer`, addressing batch entries, loading a batch, broadcasting
//! and `Taps`, the layer of every operation that only moves and mixes values.

use super::Shape;

/// What a backward pass gives: the input gradients, and those of weights and bias summed over the batch.
#[derive(Default)]
pub(super) struct Gradients {
    /// `inputs[entry][input]`, like the batch it came from.
    pub(super) inputs: Vec<Vec<Vec<f32>>>,
    pub(super) weights: Vec<f32>,
    pub(super) bias: Vec<f32>,
}

pub(super) trait Layer {
    /// One batch entry; `loaded` holds each input's values.
    fn forward(&self, loaded: &[Vec<f32>]) -> Option<Vec<f32>>;

    /// The gradients for a whole batch; `deltas[entry]` is the output gradient of that entry.
    fn backward(&self, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients>;
}

/// Bytes between batch entries: `stride` elements, or packed for 0.
pub(super) fn apart(shape: &Shape, stride: usize) -> usize {
    if stride == 0 {
        shape.span()
    } else {
        stride * shape.numbers.kind.size()
    }
}

/// Reads `batch` entries of a program's buffer.
pub(super) unsafe fn load_batch(shape: &Shape, data: *const u8, stride: usize, batch: usize) -> Vec<Vec<f32>> {
    (0..batch)
        .map(|entry| shape.load(data.add(entry * apart(shape, stride))))
        .collect()
}

/// Writes entries back the same way; a null buffer asks for nothing.
pub(super) unsafe fn store_batch(shape: &Shape, data: *mut u8, stride: usize, values: &[Vec<f32>]) {
    if data.is_null() {
        return;
    }
    for (entry, values) in values.iter().enumerate() {
        shape.store(data.add(entry * apart(shape, stride)), values);
    }
}

/// An input gradient for a layer with one input: each entry's gradient wrapped as its only input.
pub(super) fn one_input(entries: Vec<Vec<f32>>) -> Gradients {
    Gradients {
        inputs: entries.into_iter().map(|entry| vec![entry]).collect(),
        ..Gradients::default()
    }
}

/// For each element of a tensor of `to` sizes, the element of a tensor of `from` sizes it reads, where
/// a length of 1 repeats. `None` when the sizes cannot be matched.
pub(super) fn broadcast(from: &[usize], to: &[usize]) -> Option<Vec<usize>> {
    let size = |sizes: &[usize], dimension: usize| sizes.get(dimension).copied().unwrap_or(1);
    let rank = from.len().max(to.len());
    let matched = (0..rank).all(|axis| size(from, axis) == 1 || size(from, axis) == size(to, axis));
    let count: usize = to.iter().product();
    matched.then(|| {
        (0..count)
            .map(|index| {
                let (mut rest, mut step, mut source) = (index, 1, 0);
                for dimension in 0..rank {
                    let coordinate = rest % size(to, dimension);
                    rest /= size(to, dimension);
                    if size(from, dimension) > 1 {
                        source += coordinate * step;
                    }
                    step *= size(from, dimension);
                }
                source
            })
            .collect()
    })
}

/// A linear layer given value by value: `out[target] = base[target] + weight * in[source]`, summed.
pub(super) struct Taps {
    /// The output before any tap: zeros, or the constant of a fill.
    pub(super) base: Vec<f32>,
    /// `(target, source, weight)`.
    pub(super) taps: Vec<(usize, usize, f32)>,
}

impl Layer for Taps {
    fn forward(&self, loaded: &[Vec<f32>]) -> Option<Vec<f32>> {
        let input = loaded.first()?;
        let mut made = self.base.clone();
        for &(target, source, weight) in &self.taps {
            made[target] += weight * *input.get(source)?;
        }
        Some(made)
    }

    fn backward(&self, inputs: &[Vec<Vec<f32>>], deltas: &[Vec<f32>]) -> Option<Gradients> {
        let mut made = Vec::with_capacity(inputs.len());
        for (entry, delta) in inputs.iter().zip(deltas) {
            let mut back = vec![0.0; entry.first()?.len()];
            for &(target, source, weight) in &self.taps {
                *back.get_mut(source)? += weight * delta[target];
            }
            made.push(back);
        }
        Some(one_input(made))
    }
}
