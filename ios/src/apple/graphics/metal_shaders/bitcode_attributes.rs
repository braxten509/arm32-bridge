//! The alignments that LLVM's parameter attributes give the pointers of a call.
//!
//! Used by `bitcode` for the module's two attribute blocks and by `bitcode_functions` for memory
//! copies and fills, which state their alignment nowhere else. Uses `bitcode_reader`.
//!
//! Main parts, in order: `ParameterAlignments`, reading the blocks, then a copy's alignment.

use std::collections::HashMap;

use super::bitcode_reader::BitstreamBlock;

const LIST_BLOCK_ID: u32 = 9;
const GROUP_BLOCK_ID: u32 = 10;
/// A list of groups, and one group of attributes of one parameter.
const LIST_CODE: u64 = 2;
const GROUP_CODE: u64 = 3;
/// The kind number of `align`.
const ALIGNMENT_KIND: u64 = 1;

/// For each attribute list, the parameters it aligns (the first is 1) and to how many bytes.
pub(crate) type ParameterAlignments = Vec<Vec<(u64, u32)>>;

/// The alignments of every attribute list of a module, in the order calls number them.
pub(super) fn read_alignments(module_block: &BitstreamBlock) -> ParameterAlignments {
    let blocks = |wanted: u32| {
        let subblocks = module_block.subblocks.iter();
        subblocks.filter(move |block| block.block_id == wanted)
    };
    let mut groups: HashMap<u64, (u64, u32)> = HashMap::new();
    for record in blocks(GROUP_BLOCK_ID).flat_map(|block| &block.records) {
        if record.code != GROUP_CODE {
            continue;
        }
        if let [group, parameter, attributes @ ..] = record.operands.as_slice() {
            if let Some(alignment) = alignment_among(attributes) {
                groups.insert(*group, (*parameter, alignment));
            }
        }
    }
    let lists = blocks(LIST_BLOCK_ID).flat_map(|block| &block.records);
    lists
        .filter(|record| record.code == LIST_CODE)
        .map(|record| {
            let aligned = record.operands.iter().filter_map(|group| groups.get(group));
            aligned.copied().collect()
        })
        .collect()
}

/// The value of `align` in a group's attributes, each of which starts with how it is written.
fn alignment_among(mut attributes: &[u64]) -> Option<u32> {
    // A text ends with a zero.
    let past_text = |text: &[u64]| text.iter().position(|&letter| letter == 0).map(|end| end + 1);
    while let [form, rest @ ..] = attributes {
        attributes = match (form, rest) {
            (0 | 5, [_, rest @ ..]) => rest,
            (1, [kind, value, rest @ ..]) => {
                if *kind == ALIGNMENT_KIND {
                    return u32::try_from(*value).ok();
                }
                rest
            }
            (3, text) => text.get(past_text(text)?..)?,
            (4, text) => {
                let value = text.get(past_text(text)?..)?;
                value.get(past_text(value)?..)?
            }
            (6, [_, _, rest @ ..]) => rest,
            _ => return None,
        };
    }
    None
}

/// The bytes that every pointer of a copy or fill is aligned to; 1 when the call says nothing.
///
/// `attributes` is the call's own list number, which counts from 1.
pub(super) fn copy_alignment(lists: &ParameterAlignments, attributes: u64, callee_name: &str) -> u32 {
    let list = usize::try_from(attributes)
        .ok()
        .and_then(|number| lists.get(number.checked_sub(1)?));
    let of = |parameter: u64| {
        let found = list.and_then(|list| list.iter().find(|(known, _)| *known == parameter));
        found.map_or(1, |&(_, alignment)| alignment.max(1))
    };
    // A fill has one pointer, its first parameter; a copy has two.
    match callee_name.starts_with("llvm.memset") {
        true => of(1),
        false => of(1).min(of(2)),
    }
}
