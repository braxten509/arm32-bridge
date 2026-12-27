//! Exact 128-bit structural fingerprinting for group and label cache keys.
//!
//! Used by `compose::group` (keying composited layer groups) and `drawing::text` (keying label
//! looks without formatting every number as text). Uses geometry types, `pictures` scene structs,
//! and `text::TextLook`.
//!
//! Main parts, in order: seed constant, `Print` trait and `Both` dual hasher, primitive and
//! container `Print` implementations, struct `Print` macros, and `fingerprint()`.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hasher;
use std::sync::Arc;

use crate::apple::graphics::geometry::{Point, Rect, Size, Transform};
use crate::apple::graphics::layers::{Effects, Filter};
use crate::apple::graphics::pictures::{Corner, Group, Picture, Shadow};

use super::super::text::{Rich, TextLook};

/// Distinct starting byte mixed into the second 64-bit hash lane.
const SECOND_HASH_SEED: u8 = 0x5a;

/// Feeds everything a value holds to a hasher, floats by their bits (as
/// exact as their text, without the time it takes to write it). Structs
/// name every field, so a new field can't be left out.
pub(in crate::apple::graphics::drawing) trait Print {
    fn print(&self, hasher: &mut impl Hasher);
}

struct Both(DefaultHasher, DefaultHasher);

impl Hasher for Both {
    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
        self.1.write(bytes);
    }

    fn finish(&self) -> u64 {
        self.0.finish()
    }
}

impl Print for f64 {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_u64(self.to_bits());
    }
}

impl Print for bool {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_u8(*self as u8);
    }
}

impl Print for u8 {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_u8(*self);
    }
}

impl Print for f32 {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_u32(self.to_bits());
    }
}

impl Print for i32 {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_i32(*self);
    }
}

impl Print for Filter {
    fn print(&self, hasher: &mut impl Hasher) {
        match self {
            Filter::Blur(radius) => (0u8, *radius).print(hasher),
            Filter::Colors(table) => (1u8, *table).print(hasher),
            Filter::Material(material) => {
                (3u8, &material.greys).print(hasher);
                (material.strength, material.first).print(hasher);
            }
            Filter::Threshold(least, color) => (2u8, (*least, *color)).print(hasher),
        }
    }
}

impl Print for i64 {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_i64(*self);
    }
}

impl Print for isize {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_isize(*self);
    }
}

impl Print for String {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_usize(self.len());
        hasher.write(self.as_bytes());
    }
}

impl<T: Print + ?Sized> Print for &T {
    fn print(&self, hasher: &mut impl Hasher) {
        (**self).print(hasher);
    }
}

impl<T: Print> Print for Box<T> {
    fn print(&self, hasher: &mut impl Hasher) {
        (**self).print(hasher);
    }
}

impl<T: Print> Print for [T] {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_usize(self.len());
        self.iter().for_each(|item| item.print(hasher));
    }
}

impl<T: Print> Print for Vec<T> {
    fn print(&self, hasher: &mut impl Hasher) {
        self[..].print(hasher);
    }
}

impl<T: Print, const COUNT: usize> Print for [T; COUNT] {
    fn print(&self, hasher: &mut impl Hasher) {
        self[..].print(hasher);
    }
}

impl<T: Print> Print for Option<T> {
    fn print(&self, hasher: &mut impl Hasher) {
        match self {
            None => hasher.write_u8(0),
            Some(value) => {
                hasher.write_u8(1);
                value.print(hasher);
            }
        }
    }
}

macro_rules! print_tuple {
    ($($name:ident)+) => {
        impl<$($name: Print),+> Print for ($($name,)+) {
            #[allow(non_snake_case)]
            fn print(&self, hasher: &mut impl Hasher) {
                let ($($name,)+) = self;
                $($name.print(hasher);)+
            }
        }
    };
}

print_tuple!(First Second);
print_tuple!(First Second Third Fourth Fifth);

macro_rules! print_struct {
    ($kind:path { $($field:ident),+ }) => {
        impl Print for $kind {
            fn print(&self, hasher: &mut impl Hasher) {
                let $kind { $($field),+ } = self;
                $($field.print(hasher);)+
            }
        }
    };
}

print_struct!(Point { x, y });
print_struct!(Size { width, height });
print_struct!(Rect { origin, size });
print_struct!(Transform { a, b, c, d, tx, ty });
print_struct!(Corner { rect, radius });
print_struct!(Shadow {
    color,
    radius,
    offset,
    path
});
print_struct!(Group {
    place,
    perspective,
    bounds,
    clips,
    radius,
    square_corners,
    masked,
    shadow,
    opacity,
    effects
});
print_struct!(Effects { filters, behind, blend });
impl Print for Arc<Rich> {
    fn print(&self, hasher: &mut impl Hasher) {
        hasher.write_u64(self.stamp);
    }
}

print_struct!(TextLook {
    text,
    font,
    color,
    shadow,
    alignment,
    line_break,
    lines,
    size,
    minimum_font_size,
    rich
});
print_struct!(Picture {
    path,
    place,
    area,
    alpha,
    mode,
    size,
    text,
    clip,
    group,
    corner,
    perspective
});

/// 128 bits of a value's exact contents (numbers by their bits): two
/// differently started hashes of the same bytes.
pub(in crate::apple::graphics::drawing) fn fingerprint(value: &impl Print) -> u128 {
    let mut both = Both(Default::default(), Default::default());
    both.1.write_u8(SECOND_HASH_SEED);
    value.print(&mut both);
    (u128::from(both.0.finish()) << 64) | u128::from(both.1.finish())
}
