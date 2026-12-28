//! What the 64-bit side asks of the 32-bit translator, and its answers in a build without it.
//!
//! Used by `super::{run, report, crash}` and by the blocking waits of
//! `crate::apple::core_data::{operations, run_loop}`. Uses `arm32_bridge::{engine::runtime,
//! iphone_32bit, translator}` and `crate::iphone_32bit`.
//!
//! The phone app holds two builds of this engine (see `ios/Cargo.toml`): the one for 64-bit games has
//! no translator, so every call to it goes through here.
//!
//! Main parts, in order: the public functions of a build with the translator, the same ones for a build
//! without it, and unit tests.

pub(crate) use link::*;

#[cfg(feature = "games_32_bit")]
mod link {
    use arm32_bridge::engine::runtime;
    use arm32_bridge::iphone_32bit::MissingCall;

    /// Runs a blocking wait without holding the 32-bit guest lock in GIL mode (`ARM32_PARALLEL=0`).
    pub(crate) fn waiting<R>(wait: impl FnOnce() -> R) -> R {
        if !runtime::parallel() && runtime::gil_held() {
            runtime::without_gil(wait)
        } else {
            wait()
        }
    }

    /// Runs `program` on the translator if it is a 32-bit one; `None` leaves it to the 64-bit loader.
    pub(crate) fn run_32_bit(file: Vec<u8>, app_folder: &str, program: &str) -> Option<Result<(), String>> {
        if !crate::iphone_32bit::is_guest32_program(&file) {
            return None;
        }
        // The translator reads the program itself; this copy would stay for the whole game.
        drop(file);
        crate::log!("loading {program} (32-bit: runs on the translator)");
        Some(crate::iphone_32bit::run(app_folder, program))
    }

    /// The end-of-run lines about a 32-bit game; empty for a 64-bit one.
    pub(crate) fn summary() -> String {
        if crate::iphone_32bit::main_image().is_none() {
            return String::new();
        }
        let mut summary = format!("translator fallbacks: {}\n", arm32_bridge::translator::fallback_count());
        // A crash can stop a thread while it holds these lists, so they are read without waiting.
        match arm32_bridge::iphone_32bit::missing_lists_without_waiting() {
            Some((calls, library)) => summary += &missing_32_bit_summary(&calls, &library),
            None => summary += "32-bit missing functions reached: the list was busy when the game stopped\n",
        }
        summary
    }

    /// Logs the 32-bit guest registers and `r7` frame chain on a crashing thread when present.
    pub(crate) fn describe_guest_state() {
        let Some(registers) = runtime::guest_registers() else {
            return;
        };
        let text: Vec<String> = registers
            .iter()
            .enumerate()
            .map(|(index, value)| format!("r{index}={value:#x}"))
            .collect();
        crate::loader::report::line(&format!("  guest: {}", text.join(" ")));
        // Apple armv7 keeps r7 as frame pointer: [r7] = caller r7, [r7 + 4] = return address.
        let memory = runtime::mem();
        let (mut frame, mut returns) = (registers[7], Vec::new());
        for _ in 0..24 {
            if frame % 4 != 0 || frame < registers[13] || frame.wrapping_sub(registers[13]) > 0x10_0000 {
                break;
            }
            returns.push(format!("{:#x}", memory.read_u32(frame + 4)));
            let next = memory.read_u32(frame);
            if next <= frame {
                break;
            }
            frame = next;
        }
        crate::loader::report::line(&format!(
            "  guest call chain (r7): lr={:#x} <- {}",
            registers[14],
            returns.join(" <- ")
        ));
    }

    /// The 32-bit runner's missing functions the game called and C++ library imports nothing gave.
    ///
    /// Each call reads `name(count @ caller)`, where `caller` is the game's return address of the
    /// first call, so a crash report names the exact missing piece and where the game asked for it.
    fn missing_32_bit_summary(calls: &[MissingCall], library: &[String]) -> String {
        let mut summary = String::new();
        if !calls.is_empty() {
            summary += "32-bit missing functions reached (calls):";
            for call in calls {
                summary += &format!(" {}({} @ {:#010x})", call.name, call.count, call.caller);
            }
            summary += "\n";
        }
        if !library.is_empty() {
            summary += &format!("32-bit C++ library missing imports: {}\n", library.join(" "));
        }
        summary
    }

    #[cfg(feature = "own_tests")]
    mod tests {
        use super::*;

        /// The crash summary names every missing 32-bit call with its count and caller, in the form
        /// `tools/test_ipa_batch.py` reads.
        #[own_test]
        fn missing_32_bit_summary_keeps_every_call_and_count() {
            let call = |name: &str, count, caller| MissingCall {
                name: name.into(),
                registers: [0; 4],
                caller,
                count,
            };
            let calls = [call("CFStringFoo", 3, 0x1abcd), call("TiBar", 1, 0x10)];
            let summary = missing_32_bit_summary(&calls, &["_ZNSt3foo".to_string()]);
            assert!(summary.contains("CFStringFoo(3 @ 0x0001abcd)"), "{summary}");
            assert!(summary.contains("TiBar(1 @ 0x00000010)"), "{summary}");
            assert!(summary.contains("_ZNSt3foo"), "{summary}");
            assert_eq!(missing_32_bit_summary(&[], &[]), "", "nothing missing adds no lines");
        }
    }
}

#[cfg(not(feature = "games_32_bit"))]
mod link {
    /// The test switch that asks for a game's 32-bit part (`crate::iphone_32bit`).
    const PART_SETTING: &str = "IOS_ARCH";
    /// First bytes of a file that holds only 32-bit code, as they lie in it.
    const MAGIC_32_BIT: [u8; 4] = 0xFEED_FACE_u32.to_le_bytes();

    /// No translator: nothing to let go of while waiting.
    pub(crate) fn waiting<R>(wait: impl FnOnce() -> R) -> R {
        wait()
    }

    /// Refuses a 32-bit program with a clear reason; `None` leaves the rest to the 64-bit loader.
    pub(crate) fn run_32_bit(file: Vec<u8>, _app_folder: &str, _program: &str) -> Option<Result<(), String>> {
        let asked = std::env::var_os(PART_SETTING).is_some_and(|part| !part.is_empty());
        (asked || file.starts_with(&MAGIC_32_BIT))
            .then(|| Err("this is the engine for 64-bit games; 32-bit code needs the other one".into()))
    }

    pub(crate) fn summary() -> String {
        String::new()
    }

    pub(crate) fn describe_guest_state() {}
}
