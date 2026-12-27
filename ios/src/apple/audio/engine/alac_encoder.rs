//! Writes Apple Lossless (ALAC) packets from floating-point samples.
//!
//! Used by `super::packet_encoders` when an `AVAudioConverter` turns plain samples into ALAC.
//! Follows the bitstream the project's ALAC decoder (`symphonia`) reads.
//!
//! Each packet predicts its samples from the four before, with weights that learn as they go,
//! and writes what the prediction missed in adaptive Golomb-Rice codes. A packet that would come
//! out larger than plain samples is written as plain samples.
//!
//! Main parts, in order: the codec's settings, `AlacEncoder`, prediction, the Golomb-Rice coder,
//! and the bit writer.

/// The three settings of the Golomb-Rice coder that every Apple encoder writes.
const HISTORY_MULTIPLIER: u32 = 40;
const HISTORY_START: u32 = 10;
const LARGEST_CODE_BITS: u32 = 14;
/// A field value of this many quarters leaves the history multiplier as it is.
const WHOLE_MULTIPLIER: u32 = 4;
const PREDICTOR_ORDER: usize = 4;
/// The predictor's weights are fractions of this many bits.
const PREDICTOR_SHIFT: u32 = 9;
/// A starting guess that follows a straight line through the last two samples.
const STARTING_WEIGHTS: [i32; PREDICTOR_ORDER] = [2 << PREDICTOR_SHIFT, -(1 << PREDICTOR_SHIFT), 0, 0];
/// More ones than this in a row mean "the number follows as it is".
const LONGEST_PREFIX: u32 = 9;
const ZERO_RUN_BITS: u32 = 16;
const LONGEST_ZERO_RUN: usize = 0xFFFF;
/// Below this history the coder writes how many zeros come next.
const QUIET_HISTORY: u32 = 128;
const HISTORY_LIMIT: u32 = 0xFFFF;
const COOKIE_LONGEST_RUN: u16 = 255;
const ELEMENT_SINGLE: u32 = 0;
const ELEMENT_PAIR: u32 = 1;
const ELEMENT_LOW_FREQUENCY: u32 = 3;
const ELEMENT_END: u32 = 7;
const MOST_CHANNELS: usize = 8;

/// The elements of one packet for each channel count: their tag and how many channels they hold.
const ELEMENTS: [&[(u32, usize)]; MOST_CHANNELS] = [
    &[(ELEMENT_SINGLE, 1)],
    &[(ELEMENT_PAIR, 2)],
    &[(ELEMENT_SINGLE, 1), (ELEMENT_PAIR, 2)],
    &[(ELEMENT_SINGLE, 1), (ELEMENT_PAIR, 2), (ELEMENT_SINGLE, 1)],
    &[(ELEMENT_SINGLE, 1), (ELEMENT_PAIR, 2), (ELEMENT_PAIR, 2)],
    &[
        (ELEMENT_SINGLE, 1),
        (ELEMENT_PAIR, 2),
        (ELEMENT_PAIR, 2),
        (ELEMENT_LOW_FREQUENCY, 1),
    ],
    &[
        (ELEMENT_SINGLE, 1),
        (ELEMENT_PAIR, 2),
        (ELEMENT_PAIR, 2),
        (ELEMENT_SINGLE, 1),
        (ELEMENT_LOW_FREQUENCY, 1),
    ],
    &[
        (ELEMENT_SINGLE, 1),
        (ELEMENT_PAIR, 2),
        (ELEMENT_PAIR, 2),
        (ELEMENT_PAIR, 2),
        (ELEMENT_LOW_FREQUENCY, 1),
    ],
];
/// Which sample channel each channel of the packet takes, so decoding puts it back.
const CHANNEL_ORDER: [[usize; MOST_CHANNELS]; MOST_CHANNELS] = [
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 1, 0, 0, 0, 0, 0, 0],
    [2, 0, 1, 0, 0, 0, 0, 0],
    [2, 0, 1, 3, 0, 0, 0, 0],
    [2, 0, 1, 3, 4, 0, 0, 0],
    [2, 0, 1, 4, 5, 3, 0, 0],
    [2, 0, 1, 5, 6, 4, 3, 0],
    [2, 4, 5, 0, 1, 6, 7, 3],
];

/// Turns blocks of interleaved samples into ALAC packets.
pub(super) struct AlacEncoder {
    rate: u32,
    pub(super) channels: usize,
    bit_depth: u32,
    pub(super) frame_length: usize,
}

impl AlacEncoder {
    /// `None` for more than eight channels or a depth Apple Lossless does not hold.
    pub(super) fn new(rate: u32, channels: usize, bit_depth: u32, frame_length: usize) -> Option<Self> {
        let sound = (1..=MOST_CHANNELS).contains(&channels) && matches!(bit_depth, 16 | 20 | 24 | 32);
        (sound && frame_length > 0).then_some(AlacEncoder {
            rate,
            channels,
            bit_depth,
            frame_length,
        })
    }

    /// The 24 bytes a decoder needs first (`ALACSpecificConfig`).
    pub(super) fn cookie(&self) -> Vec<u8> {
        let mut cookie = (self.frame_length as u32).to_be_bytes().to_vec();
        cookie.extend([
            0,
            self.bit_depth as u8,
            HISTORY_MULTIPLIER as u8,
            HISTORY_START as u8,
            LARGEST_CODE_BITS as u8,
            self.channels as u8,
        ]);
        cookie.extend(COOKIE_LONGEST_RUN.to_be_bytes());
        cookie.extend((self.largest_packet() as u32).to_be_bytes());
        cookie.extend(0u32.to_be_bytes());
        cookie.extend(self.rate.to_be_bytes());
        cookie
    }

    /// No packet is larger than this.
    pub(super) fn largest_packet(&self) -> usize {
        let element_head_bytes = 8;
        self.frame_length * self.channels * self.bit_depth.div_ceil(8) as usize
            + self.channels * element_head_bytes
            + element_head_bytes
    }

    /// One packet of up to `frame_length` frames.
    pub(super) fn packet(&self, interleaved: &[f32]) -> Vec<u8> {
        let frames = (interleaved.len() / self.channels).min(self.frame_length);
        let scale = (1u64 << (self.bit_depth - 1)) as f64;
        let sample = |frame: usize, channel: usize| {
            let value = f64::from(interleaved[frame * self.channels + channel]);
            (value * scale).round().clamp(-scale, scale - 1.0) as i32
        };
        let mut bits = BitWriter::default();
        let mut next = 0;
        for (instance, &(tag, held)) in ELEMENTS[self.channels - 1].iter().enumerate() {
            let element: Vec<Vec<i32>> = (next..next + held)
                .map(|channel| {
                    let source = CHANNEL_ORDER[self.channels - 1][channel];
                    (0..frames).map(|frame| sample(frame, source)).collect()
                })
                .collect();
            next += held;
            bits.put(tag, 3);
            bits.put(instance as u32, 4);
            self.element(&element, &mut bits);
        }
        bits.put(ELEMENT_END, 3);
        bits.finish()
    }

    /// Writes one element's body, predicted or plain, whichever is shorter.
    fn element(&self, channels: &[Vec<i32>], bits: &mut BitWriter) {
        let frames = channels[0].len();
        let mut predicted = BitWriter::default();
        self.predicted(channels, &mut predicted);
        let plain_bits = frames * channels.len() * self.bit_depth as usize;
        // A decoder reads the predictor's first samples even when a block is shorter than that.
        if frames > PREDICTOR_ORDER && predicted.length() < plain_bits {
            self.element_head(frames, self.tail_bytes(), false, bits);
            bits.append(predicted);
            return;
        }
        self.element_head(frames, 0, true, bits);
        for frame in 0..frames {
            for channel in channels {
                bits.put(channel[frame] as u32, self.bit_depth);
            }
        }
    }

    fn element_head(&self, frames: usize, tail_bytes: u32, plain: bool, bits: &mut BitWriter) {
        let partial = frames != self.frame_length;
        bits.put(0, 12);
        bits.put(u32::from(partial), 1);
        bits.put(tail_bytes, 2);
        bits.put(u32::from(plain), 1);
        if partial {
            bits.put(frames as u32, 32);
        }
    }

    /// The low bytes that are stored as they are, so prediction works on 16 bits or less.
    fn tail_bytes(&self) -> u32 {
        match self.bit_depth {
            32 => 2,
            24 => 1,
            _ => 0,
        }
    }

    fn predicted(&self, channels: &[Vec<i32>], bits: &mut BitWriter) {
        let tail = self.tail_bytes() * 8;
        let predicted_bits = self.bit_depth - tail + u32::from(channels.len() > 1);
        // The two channels of a pair are kept as they are, not mixed.
        bits.put(0, 8);
        bits.put(0, 8);
        for _ in channels {
            bits.put(0, 4);
            bits.put(PREDICTOR_SHIFT, 4);
            bits.put(WHOLE_MULTIPLIER, 3);
            bits.put(PREDICTOR_ORDER as u32, 5);
            for weight in STARTING_WEIGHTS {
                bits.put(weight as u32, 16);
            }
        }
        if tail > 0 {
            for frame in 0..channels[0].len() {
                for channel in channels {
                    bits.put(channel[frame] as u32 & ((1 << tail) - 1), tail);
                }
            }
        }
        for channel in channels {
            let high: Vec<i32> = channel.iter().map(|&value| value >> tail).collect();
            write_residuals(&residuals(&high, predicted_bits), predicted_bits, bits);
        }
    }
}

/// What the adaptive predictor misses, sample by sample, as the decoder will undo it.
fn residuals(samples: &[i32], predicted_bits: u32) -> Vec<i32> {
    let unused = 32 - predicted_bits;
    let clip = |value: i32| (value << unused) >> unused;
    let mut weights = STARTING_WEIGHTS;
    let mut out = Vec::with_capacity(samples.len());
    for (index, &value) in samples.iter().enumerate() {
        if index <= PREDICTOR_ORDER {
            let before = if index == 0 { 0 } else { samples[index - 1] };
            out.push(clip(value.wrapping_sub(before)));
            continue;
        }
        let base = samples[index - PREDICTOR_ORDER - 1];
        let past = &samples[index - PREDICTOR_ORDER..index];
        let sum = weights
            .iter()
            .rev()
            .zip(past)
            .map(|(&weight, &sample)| weight.wrapping_mul(sample - base))
            .fold(0i32, i32::wrapping_add);
        let guess = (sum + ((1 << PREDICTOR_SHIFT) >> 1)) >> PREDICTOR_SHIFT;
        let residual = clip(value.wrapping_sub(base).wrapping_sub(guess));
        out.push(residual);
        learn(&mut weights, past, base, residual);
    }
    out
}

/// Moves the weights towards what would have predicted better, exactly as the decoder does.
fn learn(weights: &mut [i32; PREDICTOR_ORDER], past: &[i32], base: i32, residual: i32) {
    if residual == 0 {
        return;
    }
    let direction = residual.signum();
    let mut left = residual;
    for (index, (weight, &sample)) in weights.iter_mut().rev().zip(past).enumerate() {
        let value = base - sample;
        let sign = value.signum() * direction;
        *weight -= sign;
        left -= (1 + index as i32) * ((sign * value) >> PREDICTOR_SHIFT);
        if left.signum() != direction {
            break;
        }
    }
}

/// Writes residuals in Golomb-Rice codes whose size follows how large the recent ones were.
fn write_residuals(values: &[i32], predicted_bits: u32, bits: &mut BitWriter) {
    let mut history = HISTORY_START;
    let mut after_run = 0u32;
    let mut index = 0;
    while index < values.len() {
        let value = values[index];
        let folded = ((value << 1) ^ (value >> 31)) as u32;
        let size = (31 - ((history >> 9) + 3).leading_zeros()).min(LARGEST_CODE_BITS);
        write_code(folded - after_run, size, predicted_bits, bits);
        if folded > HISTORY_LIMIT {
            history = HISTORY_LIMIT;
        } else {
            history -= (HISTORY_MULTIPLIER * history) >> 9;
            history += HISTORY_MULTIPLIER * folded;
        }
        after_run = 0;
        index += 1;
        if history < QUIET_HISTORY && index < values.len() {
            let size = history.leading_zeros() - 24 + ((history + 16) >> 6);
            let zeros = values[index..]
                .iter()
                .take(LONGEST_ZERO_RUN)
                .take_while(|&&value| value == 0)
                .count();
            write_code(zeros as u32, size.min(LARGEST_CODE_BITS), ZERO_RUN_BITS, bits);
            after_run = u32::from(zeros < LONGEST_ZERO_RUN);
            history = 0;
            index += zeros;
        }
    }
}

/// One number: how many times `2^size - 1` fits in it, then the rest.
fn write_code(value: u32, size: u32, plain_bits: u32, bits: &mut BitWriter) {
    let step = (1u32 << size) - 1;
    let prefix = value / step.max(1);
    if prefix >= LONGEST_PREFIX {
        bits.put((1 << LONGEST_PREFIX) - 1, LONGEST_PREFIX);
        bits.put(value, plain_bits);
        return;
    }
    // `prefix` ones and the zero that ends them.
    bits.put((1 << (prefix + 1)) - 2, prefix + 1);
    if size > 1 {
        match value % step {
            0 => bits.put(0, size - 1),
            rest => bits.put(rest + 1, size),
        }
    }
}

/// Collects bits, the first written in the highest place of the first byte.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    /// Bits used in the last byte; 0 when it is full or there is none.
    used: u32,
}

impl BitWriter {
    /// Writes the lowest `count` bits of `value`.
    fn put(&mut self, value: u32, count: u32) {
        for place in (0..count).rev() {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let bit = ((value >> place) & 1) as u8;
            if let Some(last) = self.bytes.last_mut() {
                *last |= bit << (7 - self.used);
            }
            self.used = (self.used + 1) % 8;
        }
    }

    fn length(&self) -> usize {
        match self.used {
            0 => self.bytes.len() * 8,
            used => (self.bytes.len() - 1) * 8 + used as usize,
        }
    }

    fn append(&mut self, other: BitWriter) {
        let mut left = other.length();
        for byte in other.bytes {
            let take = left.min(8) as u32;
            self.put(u32::from(byte) >> (8 - take), take);
            left -= take as usize;
        }
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}
