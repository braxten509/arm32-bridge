//! YpCbCr video: the color matrices, pixel ranges and where each sample sits in every packing.
//!
//! Used by `super::{convert_ycbcr, core_video, converter}`. Uses `super::Buffer`.
//!
//! Luma and chroma are code values of the packing's bit depth; red, green and blue run from 0 to 1.
//!
//! Main parts, in order: the matrices and ranges, `Conversion` between colors, `Packing` with the place
//! of each sample, and reading and writing samples.

use super::Buffer;

/// Apple's `vImage_YpCbCrToARGBMatrix`: Yp, Cr into red, Cr into green, Cb into green, Cb into blue.
pub(super) type ToRgbMatrix = [f32; 5];
/// Apple's `vImage_ARGBToYpCbCrMatrix`: red, green, blue into Yp; red, green into Cb; the shared half;
/// green, blue into Cr.
pub(super) type FromRgbMatrix = [f32; 8];

pub(super) static TO_RGB_601: ToRgbMatrix = [1.0, 1.402, -0.714_136_3, -0.344_136_3, 1.772];
pub(super) static TO_RGB_709: ToRgbMatrix = [1.0, 1.5748, -0.468_124_3, -0.187_324_3, 1.8556];
pub(super) static FROM_RGB_601: FromRgbMatrix =
    [0.299, 0.587, 0.114, -0.168_736, -0.331_264, 0.5, -0.418_688, -0.081_312];
pub(super) static FROM_RGB_709: FromRgbMatrix = [
    0.2126, 0.7152, 0.0722, -0.114_572, -0.385_428, 0.5, -0.454_153, -0.045_847,
];

/// Apple's `vImage_YpCbCrPixelRange`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct PixelRange {
    pub(super) luma_bias: i32,
    pub(super) chroma_bias: i32,
    pub(super) luma_range_max: i32,
    pub(super) chroma_range_max: i32,
    pub(super) luma_max: i32,
    pub(super) luma_min: i32,
    pub(super) chroma_max: i32,
    pub(super) chroma_min: i32,
}

impl PixelRange {
    /// The same range for samples with more bits.
    pub(super) fn scaled(self, factor: i32) -> PixelRange {
        PixelRange {
            luma_bias: self.luma_bias * factor,
            chroma_bias: self.chroma_bias * factor,
            luma_range_max: self.luma_range_max * factor,
            chroma_range_max: self.chroma_range_max * factor,
            luma_max: self.luma_max * factor,
            luma_min: self.luma_min * factor,
            chroma_max: self.chroma_max * factor,
            chroma_min: self.chroma_min * factor,
        }
    }
}

/// The 8-bit range video uses: 16 to 235 and 16 to 240.
pub(super) const VIDEO_RANGE: PixelRange = PixelRange {
    luma_bias: 16,
    chroma_bias: 128,
    luma_range_max: 235,
    chroma_range_max: 240,
    luma_max: 235,
    luma_min: 16,
    chroma_max: 240,
    chroma_min: 16,
};

pub(super) const FULL_RANGE: PixelRange = PixelRange {
    luma_bias: 0,
    chroma_bias: 128,
    luma_range_max: 255,
    chroma_range_max: 255,
    luma_max: 255,
    luma_min: 0,
    chroma_max: 255,
    chroma_min: 0,
};

/// What `GenerateConversion` writes into the program's opaque 128 bytes.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Conversion {
    /// Either direction's matrix, padded with zeros.
    pub(super) matrix: [f32; 8],
    pub(super) range: PixelRange,
}

impl Conversion {
    pub(super) fn to_rgb_of(matrix: ToRgbMatrix, range: PixelRange) -> Conversion {
        let mut padded = [0.0; 8];
        padded[..5].copy_from_slice(&matrix);
        Conversion { matrix: padded, range }
    }

    pub(super) fn from_rgb_of(matrix: FromRgbMatrix, range: PixelRange) -> Conversion {
        Conversion { matrix, range }
    }

    fn luma_span(&self) -> f32 {
        (self.range.luma_range_max - self.range.luma_bias).max(1) as f32
    }

    /// Code values from the lowest to the highest chroma, -0.5 to 0.5.
    fn chroma_span(&self) -> f32 {
        2.0 * (self.range.chroma_range_max - self.range.chroma_bias).max(1) as f32
    }

    /// Red, green and blue (held to 0..1) of one video sample.
    #[inline(always)]
    pub(super) fn rgb(&self, [luma, blue_chroma, red_chroma]: [f32; 3]) -> [f32; 3] {
        let range = &self.range;
        let hold = |value: f32, low: i32, high: i32| value.clamp(low as f32, high.max(low) as f32);
        let luma = hold(luma, range.luma_min, range.luma_max);
        let luma = (luma - range.luma_bias as f32) / self.luma_span();
        let [blue_chroma, red_chroma] = [blue_chroma, red_chroma].map(|value| {
            (hold(value, range.chroma_min, range.chroma_max) - range.chroma_bias as f32) / self.chroma_span()
        });
        let [scale, red_red, red_green, blue_green, blue_blue, ..] = self.matrix;
        [
            scale * luma + red_red * red_chroma,
            scale * luma + red_green * red_chroma + blue_green * blue_chroma,
            scale * luma + blue_blue * blue_chroma,
        ]
        .map(|value| value.clamp(0.0, 1.0))
    }

    /// Luma and both chromas, as code values, of one color.
    #[inline(always)]
    pub(super) fn video(&self, [red, green, blue]: [f32; 3]) -> [f32; 3] {
        let [to_luma_red, to_luma_green, to_luma_blue, cb_red, cb_green, half, cr_green, cr_blue] = self.matrix;
        let luma = to_luma_red * red + to_luma_green * green + to_luma_blue * blue;
        let blue_chroma = cb_red * red + cb_green * green + half * blue;
        let red_chroma = half * red + cr_green * green + cr_blue * blue;
        let range = &self.range;
        let hold = |value: f32, low: i32, high: i32| value.clamp(low as f32, high.max(low) as f32);
        let chroma = |value: f32| {
            hold(
                value * self.chroma_span() + range.chroma_bias as f32,
                range.chroma_min,
                range.chroma_max,
            )
        };
        [
            hold(
                luma * self.luma_span() + range.luma_bias as f32,
                range.luma_min,
                range.luma_max,
            ),
            chroma(blue_chroma),
            chroma(red_chroma),
        ]
    }
}

/// How a video frame's samples are laid out in memory.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Packing {
    /// A luma plane and a plane of Cb, Cr pairs (`420v`, `420f`).
    Biplanar420,
    /// Three planes (`y420`, `f420`).
    Planar420,
    /// Cb Yp Cr Yp (`2vuy`).
    ChromaFirst422,
    /// Yp Cb Yp Cr (`yuvs`).
    LumaFirst422,
    /// `2vuy` with a separate alpha plane.
    ChromaFirstAlpha422,
    /// A Yp Cb Cr (`y408`).
    AlphaFirst444,
    /// Cr Yp Cb (`v308`).
    RedChromaFirst444,
    /// Cb Yp Cr A (`v408`).
    AlphaLast444,
    /// Three 10-bit samples in 32 bits (`v410`).
    Ten444,
    /// Six 10-bit pixels in sixteen bytes (`v210`).
    Ten422,
    /// 16-bit Cb Yp Cr Yp (`v216`).
    Sixteen422,
    /// 16-bit A Yp Cb Cr (`y416`).
    Sixteen444,
}

/// Which sample of a pixel or pixel pair.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Channel {
    Luma,
    BlueChroma,
    RedChroma,
    Alpha,
}

/// Where a sample sits: its plane, byte and row, and the bits it takes there.
struct Spot {
    plane: usize,
    byte: usize,
    row: usize,
    shift: u32,
    bits: u32,
}

impl Packing {
    /// How many pixels across and down share one chroma pair.
    pub(super) fn subsampling(self) -> (usize, usize) {
        match self {
            Packing::Biplanar420 | Packing::Planar420 => (2, 2),
            Packing::ChromaFirst422 | Packing::LumaFirst422 | Packing::ChromaFirstAlpha422 => (2, 1),
            Packing::Ten422 | Packing::Sixteen422 => (2, 1),
            _ => (1, 1),
        }
    }

    pub(super) fn plane_count(self) -> usize {
        match self {
            Packing::Planar420 => 3,
            Packing::Biplanar420 | Packing::ChromaFirstAlpha422 => 2,
            _ => 1,
        }
    }

    pub(super) fn has_alpha(self) -> bool {
        matches!(
            self,
            Packing::ChromaFirstAlpha422 | Packing::AlphaFirst444 | Packing::AlphaLast444 | Packing::Sixteen444
        )
    }

    pub(super) fn depth(self) -> u32 {
        match self {
            Packing::Ten444 | Packing::Ten422 => 10,
            Packing::Sixteen422 | Packing::Sixteen444 => 16,
            _ => 8,
        }
    }

    /// The bytes a row of `width` luma pixels takes in `plane`, to check a buffer before using it.
    pub(super) fn row_length(self, plane: usize, width: usize) -> usize {
        let pairs = width.div_ceil(2);
        match self {
            Packing::Biplanar420 if plane == 1 => pairs * 2,
            Packing::Planar420 if plane > 0 => pairs,
            Packing::Biplanar420 | Packing::Planar420 => width,
            Packing::ChromaFirstAlpha422 if plane == 1 => width,
            Packing::ChromaFirst422 | Packing::LumaFirst422 | Packing::ChromaFirstAlpha422 => pairs * 4,
            Packing::AlphaFirst444 | Packing::AlphaLast444 | Packing::Ten444 => width * 4,
            Packing::RedChromaFirst444 => width * 3,
            Packing::Ten422 => width.div_ceil(6) * 16,
            Packing::Sixteen422 => pairs * 8,
            Packing::Sixteen444 => width * 8,
        }
    }

    /// The place of a sample. `x` and `y` count pixels for luma and alpha, chroma pairs for chroma.
    #[inline(always)]
    fn spot(self, channel: Channel, x: usize, y: usize) -> Spot {
        use Channel::{Alpha, BlueChroma, Luma, RedChroma};
        let at = |plane: usize, byte: usize| Spot {
            plane,
            byte,
            row: y,
            shift: 0,
            bits: self.depth(),
        };
        let pick = |luma: usize, blue: usize, red: usize, alpha: usize| match channel {
            Luma => luma,
            BlueChroma => blue,
            RedChroma => red,
            Alpha => alpha,
        };
        match self {
            Packing::Biplanar420 => match channel {
                Luma => at(0, x),
                _ => at(1, x * 2 + usize::from(channel == RedChroma)),
            },
            Packing::Planar420 => at(pick(0, 1, 2, 0), x),
            Packing::ChromaFirst422 => at(0, pick(x * 2 + 1, x * 4, x * 4 + 2, 0)),
            Packing::LumaFirst422 => at(0, pick(x * 2, x * 4 + 1, x * 4 + 3, 0)),
            Packing::ChromaFirstAlpha422 => match channel {
                Alpha => at(1, x),
                _ => at(0, pick(x * 2 + 1, x * 4, x * 4 + 2, 0)),
            },
            Packing::AlphaFirst444 => at(0, x * 4 + pick(1, 2, 3, 0)),
            Packing::RedChromaFirst444 => at(0, x * 3 + pick(1, 2, 0, 0)),
            Packing::AlphaLast444 => at(0, x * 4 + pick(1, 0, 2, 3)),
            Packing::Ten444 => Spot {
                shift: pick(12, 2, 22, 0) as u32,
                ..at(0, x * 4)
            },
            Packing::Ten422 => {
                // (word, bit) of each sample in a group of six pixels.
                const LUMA: [(usize, u32); 6] = [(0, 10), (1, 0), (1, 20), (2, 10), (3, 0), (3, 20)];
                const BLUE: [(usize, u32); 3] = [(0, 0), (1, 10), (2, 20)];
                const RED: [(usize, u32); 3] = [(0, 20), (2, 0), (3, 10)];
                let (group, (word, shift)) = match channel {
                    BlueChroma => (x / 3, BLUE[x % 3]),
                    RedChroma => (x / 3, RED[x % 3]),
                    _ => (x / 6, LUMA[x % 6]),
                };
                Spot {
                    shift,
                    ..at(0, group * 16 + word * 4)
                }
            }
            Packing::Sixteen422 => at(0, pick(x * 4 + 2, x * 8, x * 8 + 4, 0)),
            Packing::Sixteen444 => at(0, x * 8 + pick(2, 4, 6, 0)),
        }
    }

    /// Reads a sample's code value.
    #[inline(always)]
    pub(super) unsafe fn read(self, planes: &[Buffer; 3], channel: Channel, x: usize, y: usize) -> f32 {
        let spot = self.spot(channel, x, y);
        let start = planes[spot.plane].row(spot.row).add(spot.byte);
        match spot.bits {
            8 => f32::from(*start),
            10 => ((start.cast::<u32>().read_unaligned() >> spot.shift) & 0x3FF) as f32,
            _ => f32::from(start.cast::<u16>().read_unaligned()),
        }
    }

    #[inline(always)]
    pub(super) unsafe fn write(self, planes: &[Buffer; 3], channel: Channel, x: usize, y: usize, value: f32) {
        let spot = self.spot(channel, x, y);
        let start = planes[spot.plane].row(spot.row).add(spot.byte);
        match spot.bits {
            8 => *start = (value + 0.5) as u8,
            10 => {
                let word = start.cast::<u32>();
                let kept = word.read_unaligned() & !(0x3FF << spot.shift);
                word.write_unaligned(kept | ((value + 0.5) as u32).min(0x3FF) << spot.shift);
            }
            _ => start.cast::<u16>().write_unaligned((value + 0.5) as u16),
        }
    }
}

/// The color of one pixel, and its alpha where the packing carries one.
#[inline(always)]
pub(super) unsafe fn sample(
    packing: Packing,
    conversion: &Conversion,
    planes: &[Buffer; 3],
    x: usize,
    y: usize,
) -> ([f32; 3], Option<f32>) {
    let (across, down) = packing.subsampling();
    let video = [
        packing.read(planes, Channel::Luma, x, y),
        packing.read(planes, Channel::BlueChroma, x / across, y / down),
        packing.read(planes, Channel::RedChroma, x / across, y / down),
    ];
    let most = ((1u32 << packing.depth()) - 1) as f32;
    let alpha = packing
        .has_alpha()
        .then(|| packing.read(planes, Channel::Alpha, x, y) / most);
    (conversion.rgb(video), alpha)
}

/// Writes a whole frame from colors and alpha, averaging the chroma of pixels that share a sample.
pub(super) unsafe fn write_frame(
    packing: Packing,
    conversion: &Conversion,
    planes: &[Buffer; 3],
    (width, height): (usize, usize),
    pixel: impl Fn(usize, usize) -> ([f32; 3], f32),
) {
    let (across, down) = packing.subsampling();
    let most = ((1u32 << packing.depth()) - 1) as f32;
    for top in (0..height).step_by(down) {
        for left in (0..width).step_by(across) {
            let mut chroma = [0.0f32; 2];
            let mut count = 0.0;
            for y in top..(top + down).min(height) {
                for x in left..(left + across).min(width) {
                    let (color, alpha) = pixel(x, y);
                    let [luma, blue, red] = conversion.video(color);
                    packing.write(planes, Channel::Luma, x, y, luma);
                    if packing.has_alpha() {
                        packing.write(planes, Channel::Alpha, x, y, alpha.clamp(0.0, 1.0) * most);
                    }
                    (chroma[0], chroma[1], count) = (chroma[0] + blue, chroma[1] + red, count + 1.0);
                }
            }
            packing.write(
                planes,
                Channel::BlueChroma,
                left / across,
                top / down,
                chroma[0] / count,
            );
            packing.write(planes, Channel::RedChroma, left / across, top / down, chroma[1] / count);
        }
    }
}
