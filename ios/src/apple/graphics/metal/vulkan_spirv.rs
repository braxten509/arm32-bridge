//! The little the chip side reads and changes in a shader's SPIR-V words.
//!
//! Used by `super::vulkan_pipelines`. The words come from `crate::apple::graphics::metal_shaders`.
//!
//! Main parts, in order: `bind_root_table`, which gives a stage its own root table binding,
//! `writes_built_in`, which tells whether a shader picks a layer or viewport itself, and
//! `reads_members`, which tells whether it reads some part of the root table.

const HEADER_WORDS: usize = 5;
const OPERATION_DECORATE: u32 = 71;
const OPERATION_MEMBER_DECORATE: u32 = 72;
const DECORATION_BUILT_IN: u32 = 11;
const DECORATION_BINDING: u32 = 33;
const DECORATION_DESCRIPTOR_SET: u32 = 34;
const DECORATION_OFFSET: u32 = 35;
const OPERATION_CONSTANT: u32 = 43;
const OPERATION_VARIABLE: u32 = 59;
const OPERATION_TYPE_POINTER: u32 = 32;
const OPERATION_ACCESS_CHAIN: u32 = 65;
const OPERATION_IN_BOUNDS_ACCESS_CHAIN: u32 = 66;

/// `BuiltIn Layer` and `BuiltIn ViewportIndex`.
pub(super) const BUILT_IN_LAYER: u32 = 9;
pub(super) const BUILT_IN_VIEWPORT: u32 = 10;

/// Where each instruction starts, with its operation and length in words.
fn instructions(words: &[u32]) -> impl Iterator<Item = (usize, u32, usize)> + '_ {
    let mut at = HEADER_WORDS;
    std::iter::from_fn(move || {
        let first = *words.get(at)?;
        let (operation, length) = (first & 0xFFFF, (first >> 16) as usize);
        let start = at;
        if length == 0 || start + length > words.len() {
            return None;
        }
        at += length;
        Some((start, operation, length))
    })
}

/// Puts the root table, set 0, at `binding`: vertex and compute shaders use 0, fragment shaders 1.
pub(super) fn bind_root_table(words: &mut [u32], binding: u32) {
    let targets: Vec<u32> = instructions(words)
        .filter(|&(at, operation, length)| {
            operation == OPERATION_DECORATE
                && length >= 4
                && words[at + 2] == DECORATION_DESCRIPTOR_SET
                && words[at + 3] == 0
        })
        .map(|(at, ..)| words[at + 1])
        .collect();
    let changes: Vec<usize> = instructions(words)
        .filter(|&(at, operation, length)| {
            operation == OPERATION_DECORATE
                && length >= 4
                && words[at + 2] == DECORATION_BINDING
                && targets.contains(&words[at + 1])
        })
        .map(|(at, ..)| at + 3)
        .collect();
    for at in changes {
        words[at] = binding;
    }
}

/// The word `place` words into the instruction at `at`, if it is that long.
fn operand(words: &[u32], at: usize, length: usize, place: usize) -> Option<u32> {
    (place < length).then(|| words[at + place])
}

/// Whether the shader reads any root table member lying at one of `offsets`.
pub(super) fn reads_members(words: &[u32], offsets: &[u32]) -> bool {
    let word = |at: usize, length: usize, place: usize| operand(words, at, length, place);
    // The root tables: the variables of set 0, what they point at, and those structures' members.
    let tables: Vec<u32> = instructions(words)
        .filter(|&(at, operation, length)| {
            operation == OPERATION_DECORATE
                && word(at, length, 2) == Some(DECORATION_DESCRIPTOR_SET)
                && word(at, length, 3) == Some(0)
        })
        .map(|(at, ..)| words[at + 1])
        .collect();
    let pointers: Vec<u32> = instructions(words)
        .filter(|&(at, operation, length)| {
            operation == OPERATION_VARIABLE && word(at, length, 2).is_some_and(|result| tables.contains(&result))
        })
        .map(|(at, ..)| words[at + 1])
        .collect();
    let structures: Vec<u32> = instructions(words)
        .filter(|&(at, operation, length)| {
            operation == OPERATION_TYPE_POINTER
                && length >= 4
                && word(at, length, 1).is_some_and(|result| pointers.contains(&result))
        })
        .map(|(at, ..)| words[at + 3])
        .collect();
    let members: Vec<u32> = instructions(words)
        .filter(|&(at, operation, length)| {
            operation == OPERATION_MEMBER_DECORATE
                && word(at, length, 1).is_some_and(|structure| structures.contains(&structure))
                && word(at, length, 3) == Some(DECORATION_OFFSET)
                && word(at, length, 4).is_some_and(|offset| offsets.contains(&offset))
        })
        .map(|(at, ..)| words[at + 2])
        .collect();
    let numbers: Vec<u32> = instructions(words)
        .filter(|&(at, operation, length)| {
            operation == OPERATION_CONSTANT && word(at, length, 3).is_some_and(|value| members.contains(&value))
        })
        .map(|(at, ..)| words[at + 2])
        .collect();
    instructions(words).any(|(at, operation, length)| {
        matches!(operation, OPERATION_ACCESS_CHAIN | OPERATION_IN_BOUNDS_ACCESS_CHAIN)
            && word(at, length, 3).is_some_and(|base| tables.contains(&base))
            && word(at, length, 4).is_some_and(|index| numbers.contains(&index))
    })
}

/// Whether some variable or block member of the shader is the built-in value `which`.
pub(super) fn writes_built_in(words: &[u32], which: u32) -> bool {
    instructions(words).any(|(at, operation, length)| {
        let from = match operation {
            OPERATION_DECORATE => at + 2,
            OPERATION_MEMBER_DECORATE => at + 3,
            _ => return false,
        };
        from + 1 < at + length && words[from] == DECORATION_BUILT_IN && words[from + 1] == which
    })
}
