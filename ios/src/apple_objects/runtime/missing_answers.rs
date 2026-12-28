//! What a method nobody has answers when a game goes on without it: zeros, and an error to a waiting block.
//!
//! Used by `runtime::diagnostics` (`stand_in`). Uses `crate::apple::media::javascript` to read a block's
//! types, `crate::apple::services::extras` for the error, `crate::apple_system::mach` for blocks, and the
//! main thread's `run_loop`.
//!
//! Main parts, in order: `stand_in`, the plain zeros, finding the block among the arguments, and calling it.
//!
//! A game that asks for something in the background waits for its block. Without a call it would wait
//! forever; with an error it goes on, as it must on an iPhone that refuses.

use crate::apple::core_data::run_loop;
use crate::apple::media::javascript::block_signature::{read_block_signature, ObjectClass, ValueKind};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

use super::{class_named, Id, Imp, Sel};

/// `NSFeatureUnsupportedError`.
const NOT_SUPPORTED: isize = 3328;
/// Registers that hold arguments, after the receiver and selector.
const ARGUMENT_REGISTERS: usize = 6;
const PAGE_BYTES: usize = 4096;
const LOWEST_ADDRESS: usize = 0x10000;
const BLOCK_CLASSES: [&str; 3] = ["__NSStackBlock__", "__NSMallocBlock__", "__NSGlobalBlock__"];

/// The code to run in place of a missing method.
pub(super) fn stand_in(selector: &str) -> Imp {
    if has_completion(selector) {
        answer_with_error as usize
    } else {
        zeros as usize
    }
}

/// Whether the last argument is a block called once the work is done. One that is only stored for later
/// (`set…`, `add…`) is not.
fn has_completion(selector: &str) -> bool {
    let last = selector.trim_end_matches(':').rsplit(':').next().unwrap_or_default();
    let ending = ["ompletion", "ompletionHandler", "ompletionBlock"];
    selector.ends_with(':')
        && ending.iter().any(|ending| last.ends_with(ending))
        && !["set", "add"].iter().any(|start| selector.starts_with(start))
}

/// Zero in every register a result can be in: whole numbers, objects, decimals and small structs.
#[unsafe(naked)]
unsafe extern "C" fn zeros() {
    std::arch::naked_asm!(
        "mov x0, #0",
        "mov x1, #0",
        "movi v0.2d, #0",
        "movi v1.2d, #0",
        "movi v2.2d, #0",
        "movi v3.2d, #0",
        "ret"
    );
}

#[allow(clippy::too_many_arguments)]
extern "C" fn answer_with_error(
    _this: Id,
    selector: Sel,
    first: usize,
    second: usize,
    third: usize,
    fourth: usize,
    fifth: usize,
    sixth: usize,
) -> usize {
    let count = super::lock().sel_name(selector).matches(':').count();
    let arguments = [first, second, third, fourth, fifth, sixth];
    // Decimals are in registers of their own, so the block may come earlier than its place in the name.
    let block = arguments[..count.min(ARGUMENT_REGISTERS)]
        .iter()
        .rev()
        .copied()
        .find(|&argument| is_block(argument));
    if let Some(block) = block {
        let copy = block_copy(block as *mut BlockHeader) as usize;
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            // SAFETY: the copy is a block of the game's, kept until here.
            unsafe { call_with_error(copy) };
            block_release(copy as *mut BlockHeader);
        })));
    }
    0
}

/// Whether an argument, which may be any number, is the address of a block.
fn is_block(argument: usize) -> bool {
    let size = std::mem::size_of::<BlockHeader>();
    if argument < LOWEST_ADDRESS || !argument.is_multiple_of(std::mem::align_of::<BlockHeader>()) {
        return false;
    }
    if ![argument, argument + size - 1].into_iter().all(is_mapped) {
        return false;
    }
    // SAFETY: the memory is there.
    let class = unsafe { (*(argument as *const BlockHeader)).isa };
    BLOCK_CLASSES.iter().any(|name| class_named(name) == class)
}

/// The system knows the page; asking for it to be written back changes nothing.
fn is_mapped(address: usize) -> bool {
    let page = address & !(PAGE_BYTES - 1);
    unsafe { libc::msync(page as *mut libc::c_void, 1, libc::MS_ASYNC) == 0 }
}

/// Calls a block with an error for each `NSError` it takes, and nil, zero or NO for everything else.
unsafe fn call_with_error(block: usize) {
    let parameters = read_block_signature(block).map_or(Vec::new(), |signature| signature.parameters);
    let is_error = |kind: &ValueKind| matches!(kind, ValueKind::Object(ObjectClass::Named(name)) if name == "NSError");
    let mut words = [0usize; 7];
    let mut error = 0;
    let in_words = |kind: &&ValueKind| !matches!(kind, ValueKind::Float | ValueKind::Double);
    for (word, kind) in words.iter_mut().zip(parameters.iter().filter(in_words)) {
        if is_error(kind) {
            if error == 0 {
                error =
                    extras::error_autoreleased("NSCocoaErrorDomain", NOT_SUPPORTED, "This feature is not supported.");
            }
            *word = error;
        }
    }
    type Invoke = extern "C" fn(usize, usize, usize, usize, usize, usize, usize, usize, f64, f64, f64, f64);
    let invoke: Invoke = std::mem::transmute((*(block as *const BlockHeader)).invoke);
    let [first, second, third, fourth, fifth, sixth, seventh] = words;
    invoke(
        block, first, second, third, fourth, fifth, sixth, seventh, 0.0, 0.0, 0.0, 0.0,
    );
    counted::release(error);
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::has_completion;

    /// A game would wait forever for a block that is taken for a stored one, and crash on the opposite.
    #[own_test]
    fn only_blocks_called_when_done_are_answered() {
        for waits in [
            "loadEntriesWithCompletionHandler:",
            "submitScore:context:player:leaderboardIDs:completionHandler:",
            "fetchThing:completion:",
        ] {
            assert!(has_completion(waits), "{waits}");
        }
        for stored in [
            "setCompletionHandler:",
            "addCompletionHandler:",
            "completionHandler",
            "completionHandler:queue:",
        ] {
            assert!(!has_completion(stored), "{stored}");
        }
    }
}
