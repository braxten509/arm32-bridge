//! The arithmetic behind GameplayKit's random sources.
//!
//! Used by `super::random_sources`. Uses `crate::apple_system` only for the phone's own randomness.
//!
//! Main parts, in order: `Generator` and its kinds, drawing numbers from it, saving and loading its state,
//! and the 64-bit Mersenne twister and ARC4 by their published descriptions.

/// Numbers the 64-bit Mersenne twister makes at a time.
const TWISTER_LENGTH: usize = 312;
/// How far ahead the twister mixes in another number.
const TWISTER_AHEAD: usize = 156;
/// Bits an ARC4 table is made of.
const TABLE_LENGTH: usize = 256;

/// A source of 32 random bits at a time.
#[derive(Clone, Default)]
pub(super) enum Generator {
    /// The phone's own, which can't be repeated.
    #[default]
    System,
    /// Each state follows from the one before by a multiplication and an addition.
    Linear(u64),
    Twister(Box<Twister>),
    Arc4(Box<Arc4>),
}

/// Matsumoto and Nishimura's MT19937-64.
#[derive(Clone)]
pub(super) struct Twister {
    state: [u64; TWISTER_LENGTH],
    used: usize,
}

/// The table and two places in it of an ARC4 stream.
#[derive(Clone)]
pub(super) struct Arc4 {
    table: [u8; TABLE_LENGTH],
    first: u8,
    second: u8,
}

impl Generator {
    /// The next 32 bits.
    pub(super) fn next(&mut self) -> u32 {
        match self {
            Generator::System => {
                let mut bytes = [0u8; 4];
                // SAFETY: the buffer is ours and as long as said. A failure leaves zeros.
                unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) };
                u32::from_le_bytes(bytes)
            }
            Generator::Linear(state) => {
                *state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (*state >> 32) as u32
            }
            Generator::Twister(twister) => (twister.next() >> 32) as u32,
            Generator::Arc4(stream) => u32::from_be_bytes([stream.next(), stream.next(), stream.next(), stream.next()]),
        }
    }

    /// The next number below `bound`, each as likely; 0 for a bound of 0.
    pub(super) fn below(&mut self, bound: u64) -> u64 {
        if bound <= 1 {
            return 0;
        }
        if bound > u32::MAX as u64 {
            let wide = (self.next() as u64) << 32 | self.next() as u64;
            return wide % bound;
        }
        let bound = bound as u32;
        // The lowest few numbers would come up once too often.
        let unfair = bound.wrapping_neg() % bound;
        loop {
            let number = self.next();
            if number >= unfair {
                return (number % bound) as u64;
            }
        }
    }

    /// The next number from 0 to 1.
    pub(super) fn uniform(&mut self) -> f32 {
        (self.next() as f64 / u32::MAX as f64) as f32
    }

    pub(super) fn twister(seed: u64) -> Self {
        Generator::Twister(Box::new(Twister::new(seed)))
    }

    pub(super) fn arc4(seed: &[u8]) -> Self {
        Generator::Arc4(Box::new(Arc4::new(seed)))
    }

    /// The state as bytes for an archive. The phone's own source has none.
    pub(super) fn bytes(&self) -> Vec<u8> {
        match self {
            Generator::System => Vec::new(),
            Generator::Linear(state) => state.to_le_bytes().to_vec(),
            Generator::Twister(twister) => twister
                .state
                .iter()
                .chain([&(twister.used as u64)])
                .flat_map(|word| word.to_le_bytes())
                .collect(),
            Generator::Arc4(stream) => [&stream.table[..], &[stream.first, stream.second]].concat(),
        }
    }

    /// The generator `bytes` was written from, told apart by its length.
    pub(super) fn from_bytes(bytes: &[u8]) -> Self {
        let words: Vec<u64> = bytes
            .chunks_exact(8)
            .map(|chunk| u64::from_le_bytes(chunk.try_into().unwrap()))
            .collect();
        match bytes.len() {
            8 => Generator::Linear(words[0]),
            length if length == TABLE_LENGTH + 2 => Generator::Arc4(Box::new(Arc4 {
                table: bytes[..TABLE_LENGTH].try_into().unwrap(),
                first: bytes[TABLE_LENGTH],
                second: bytes[TABLE_LENGTH + 1],
            })),
            length if length == (TWISTER_LENGTH + 1) * 8 => Generator::Twister(Box::new(Twister {
                state: words[..TWISTER_LENGTH].try_into().unwrap(),
                used: (words[TWISTER_LENGTH] as usize).min(TWISTER_LENGTH),
            })),
            _ => Generator::System,
        }
    }
}

impl Twister {
    fn new(seed: u64) -> Self {
        let mut state = [0u64; TWISTER_LENGTH];
        state[0] = seed;
        for index in 1..TWISTER_LENGTH {
            let before = state[index - 1];
            state[index] = 6_364_136_223_846_793_005u64
                .wrapping_mul(before ^ (before >> 62))
                .wrapping_add(index as u64);
        }
        Twister {
            state,
            used: TWISTER_LENGTH,
        }
    }

    fn next(&mut self) -> u64 {
        if self.used >= TWISTER_LENGTH {
            self.refill();
        }
        let mut number = self.state[self.used];
        self.used += 1;
        number ^= (number >> 29) & 0x5555_5555_5555_5555;
        number ^= (number << 17) & 0x71D6_7FFF_EDA6_0000;
        number ^= (number << 37) & 0xFFF7_EEE0_0000_0000;
        number ^ (number >> 43)
    }

    fn refill(&mut self) {
        const LOW_BITS: u64 = 0x7FFF_FFFF;
        for index in 0..TWISTER_LENGTH {
            let mixed = (self.state[index] & !LOW_BITS) | (self.state[(index + 1) % TWISTER_LENGTH] & LOW_BITS);
            let odd = if mixed & 1 == 1 { 0xB502_6F5A_A966_19E9 } else { 0 };
            self.state[index] = self.state[(index + TWISTER_AHEAD) % TWISTER_LENGTH] ^ (mixed >> 1) ^ odd;
        }
        self.used = 0;
    }
}

impl Arc4 {
    fn new(seed: &[u8]) -> Self {
        let mut table: [u8; TABLE_LENGTH] = std::array::from_fn(|index| index as u8);
        if !seed.is_empty() {
            let mut other = 0u8;
            for index in 0..TABLE_LENGTH {
                other = other.wrapping_add(table[index]).wrapping_add(seed[index % seed.len()]);
                table.swap(index, other as usize);
            }
        }
        Arc4 {
            table,
            first: 0,
            second: 0,
        }
    }

    fn next(&mut self) -> u8 {
        self.first = self.first.wrapping_add(1);
        self.second = self.second.wrapping_add(self.table[self.first as usize]);
        self.table.swap(self.first as usize, self.second as usize);
        let place = self.table[self.first as usize].wrapping_add(self.table[self.second as usize]);
        self.table[place as usize]
    }
}
