# Plan: Remaining Work for Full Modern 64-Bit iOS Game Support

Written 2026-12-24 (local working plan; baseline `main` at `e2c1999`).

## Where We Stand Today (`e2c1999`)

Steps 1–5 of the modern 64-bit iOS roadmap are complete, reviewed, verified, and pushed to `origin/main` (`13,279` stand-in symbols, `2,950` checked files, `0` old files):

- **Loader & runtimes:** 64-bit Mach-O, chained fixups, multi-framework `Frameworks/` loading (`dlopen`/`dlsym`/`_dyld_*`), per-thread variables (`_tlv_bootstrap`), dual C++ runtimes (`libstdc++` + LLVM 19.1.7 `libc++` with `__cxa_demangle`), full ObjC runtime, `UIScene` / `UIWindowScene` / `UIApplicationSceneManifest` launch support (`ios/src/apple/screens/views/scenes.rs`), bundled-Swift startup hooks, and the 190-function Rust Swift 5 C-runtime ABI (`ios/src/apple_objects/swift_runtime/`).
- **Darwin/Mach:** Mach ports, `mach_msg`, Mach exception ports wired to `crash.rs`, ARM64 thread states/suspend, `mach_vm_*` / `vm_map` / `mach_make_memory_entry_64`, POSIX/BSD/CommonCrypto/SQLite/ICU/libxml2/Accelerate/bzip2.
- **Graphics & engines:** OpenGL ES 1/2/3, Metal (`.metallib` LLVM AIR + MSL → GLSL ES 3.00/3.10 compiler, Metal ObjC API, OpenGL ES 3 backend behind a clean `MetalBackend` trait, `CAMetalLayer`, live `MTKView`, `CVMetalTexture*`), `SpriteKit`, and `SceneKit`.
- **Media, input & scripting:** Real H.264/HEVC decoding in `VideoToolbox`, `AVAssetReader`, and `AVPlayerItemVideoOutput` (Android uses system `AMediaCodec` exclusively; `openh264` is scoped to non-Android PC test builds only), `OpenAL`/`AudioQueue`/`AudioToolbox`/`AVAudioPlayer`, `GameController`, `CoreHaptics`, and `JavaScriptCore` (QuickJS).

## Goal

Reach near-100% theoretical and practical compatibility for modern 64-bit iOS games (iOS 12–18 era: Unity, Unreal, Cocos2d-x, Godot, SpriteKit, SceneKit, C/C++/ObjC, and Swift), **and verify that every function, ObjC method, struct ABI, and shader behaves the way Apple's own iOS runtime behaves** using an Apple conformance oracle.

---

## Step 6: Apple Conformance Oracle (Differential Testing Against Apple)

**Why:** Implementing 13,000+ Apple APIs from documentation and headers alone inevitably leaves subtle mismatches (edge-case return values, `errno`, null handling, ARM64 HFA/indirect struct ABIs, ObjC memory/KVO/delegate ordering, Metal coordinate/blending/sampling conventions, and real LLVM AIR `.metallib` bitcode). We should never copy Apple's system binaries, **but we should use Apple's own runtime as a black-box test oracle** to prove our clean-room implementations match Apple bit-for-bit and pixel-for-pixel.

### How the Oracle Works
1. **Oracle host options (pick whichever is available):**
   - **Option A — macOS + Xcode iOS Simulator (recommended for automated sweeps):** Run our own small clean-room C / ObjC / Swift / Metal test programs on an Apple Silicon Mac or a GitHub Actions `macos-15` runner using `xcrun simctl` (iOS Simulator) AND compile real MSL shaders into genuine Apple `.metallib` binaries with `xcrun -sdk iphoneos metal` + `xcrun -sdk iphoneos metallib`.
   - **Option B — Real iPhone/iPad over USB (`devicectl` / `pymobiledevice3`):** Required for anything the Simulator differs on (real ARM64 Metal GPU behavior, `AMediaCodec` vs Apple hardware VideoToolbox output, real Mach exception signals, CoreHaptics/GameController edge cases).
2. **Dual-target conformance suite (outside proprietary game assets; our own clean-room source):**
   - Compile each conformance test program for **Apple** (`arm64-apple-ios17.0-simulator` or `arm64-apple-ios17.0`) and for **Game Bridge** (`arm64-apple-ios17.0` running on `ios-run` / Android Pixel).
   - Each test writes a deterministic **JSON transcript** (return values, `errno`, strings, struct bytes, callback call order, exception/trap outcomes) and, for graphics tests, small deterministic **PNG frames** (e.g., `64x64` or `128x128`).
   - Commit or store Apple's **golden JSON transcripts + reference PNGs + Apple-compiled `.metallib` fixtures** (compiled from our own MSL shaders, zero proprietary content) so Linux PC runs can diff Game Bridge against Apple's exact behavior at any time without needing a Mac on every commit.
3. **Conformance categories to cover first:**
   - **Darwin C / POSIX / Mach ABI:** `errno` values (`apple_errno`), `pthread_once`, `pthread_sigmask`, `clock_gettime`, `mach_msg` headers/trailers/timeouts, `mach_vm_*`, `sysctl` keys, `CommonCrypto` padding/modes, `strtod`/`strtold`/`scanf`/`printf` edge cases, `__cxa_demangle`.
   - **Objective-C runtime & Foundation:** `NSString` (UTF-16/UTF-8, ranges, comparison/contains), `NSArray`/`NSDictionary`/`NSSet` (mutation, sorting, KVC, `NSKeyedArchiver`), `NSData`, `NSDate`/`NSCalendar`/`NSLocale`/`NSDateFormatter`, `NSNumber`/`NSDecimalNumber` (NaN/overflow/rounding), `NSUserDefaults` suites, `NSOperationQueue`/`NSThread`/GCD dispatch ordering, `NSRegularExpression`, `NSURL`/`NSURLComponents`.
   - **UIKit / CoreGraphics / CoreAnimation:** `CALayer` transforms/geometry/anchorPoint, `UIScene`/`UIWindowScene` launch notification order, `UIColor`/`UIImage`/`CGContext` pixel layout & premultiplied alpha, `UIFont`/`UIFontDescriptor`/`NSAttributedString`/`CoreText` line metrics.
   - **Metal + real Apple `.metallib` shaders:** Compile 30–50 targeted MSL shaders with Apple's real `xcrun metal` into `.metallib` (vertex/fragment, UBOs, SSBOs, textures 2D/cube/array/3D, mipmaps, samplers, depth/stencil, blend modes, culling/winding, scissor/viewport, `vertex_id`/`instance_id`/`baseInstance`, function constants, compute kernels) and pixel-diff Game Bridge's rendered PNGs against Apple's reference PNGs (thresholded per-channel tolerance for float rounding).
   - **Swift 5 ABI, JavaScriptCore, SpriteKit, SceneKit, VideoToolbox:** ARC/weak/unowned/casting/enum tags, JS↔ObjC bridging, `SKAction`/`SKPhysicsWorld` step snapshots, `SCNMatrix4`/lighting/projection frames, H.264 Annex-B/AVCC decode frame hashes.
4. **Check:** Automated `conformance-diff.py` compares every Game Bridge run against Apple's golden oracle and reports exact mismatches by API and pixel PSNR/max-delta.

### Status (2026-12-24)

Option A runs: our own test programs run on Apple's simulated iPhone (iOS 18.5) over SSH and on Game Bridge, and scripts
compare the answers. The programs, scripts and saved Apple answers live outside the repo, in
`~/dev/arm32-bridge-games/analysis/apple-oracle-2026-12-24/` (`both.sh` runs and compares, `compare_graphics.py` the pictures).

- About 7,600 answers cover text, numbers, collections, dates, time zones, links, files and file errors. Most agree;
  what is left is mainly by design (old-style `NSData` text for old apps, dictionary order) or other languages' dates.
- 244 graphics checks use a `.metallib` built by Apple's compiler from our own shaders. All agree but nine: flat values
  (Metal takes a triangle's first corner, OpenGL ES its last), a few rounding steps between chips, a math result Metal
  leaves open, and the simulator's own way of reading smaller mipmap levels.

UIKit, Core Animation, Swift, JavaScript, sprites and 3D scenes were compared too; the known differences are in
[ios-next-steps.md](ios-next-steps.md). Not covered yet: a real iPhone's graphics chip.

---

## Step 7: Real Metal Parity, Function Constants & Vulkan `MetalBackend`

**Why:** Step 3A + 3B currently execute Metal over OpenGL ES 3.2 and have only been exercised with synthetic MSL shaders. Real Unity/Unreal Metal games ship Apple-compiled `.metallib` bitcode and rely on Metal 2/3 features that OpenGL ES 3 either restricts or cannot express accurately.

### Step 7A: Shader Compiler Completeness (`ios/src/apple/graphics/metal_shaders/`)
- **Done 2026-12-24 on the OpenGL ES backend:** function constants, samplers written in shaders, depth comparison, gather,
  `threadgroup` memory and barriers, real group sizes, the last color drawn (`[[color(N)]]` inputs), several samples per
  pixel, per-target blending, first instance, depth-bias limit, and exact read-back of every plain pixel format.
- **Function constants (`newFunctionWithName:constantValues:error:`):** Specialize `[[function_constant(N)]]` values during AIR/MSL lowering (heavily used by Unity and Unreal for ubershader variants).
- **Real Apple `.metallib` AIR opcode coverage:** Run every `.metallib` compiled by Apple's `xcrun metal` in Step 6 (and from real Unity/Unreal IPAs in Step 11) through the AIR decoder and add any missing LLVM bitcode records, intrinsics (`air.sample_*`, `air.read_*`, `air.write_*`, `air.atomic_*`, `air.dfdx`/`air.dfdy`, `half` precision ops, texture-buffer/cube/array/3D intrinsics, struct-return stage outputs, depth-compare samplers, inline `constexpr sampler` filter/address state).
- **AIR → SPIR-V backend:** Add a direct SPIR-V emitter alongside the GLSL ES 3 emitter (reusing the same parsed AIR/MSL IR) so the Vulkan backend avoids GLSL ES 3.00 UBO layout/binding/precision compromises.

### Step 7B: Vulkan `MetalBackend` Implementation (`ios/src/apple/graphics/metal/vulkan_*.rs`)
- Implement the existing `MetalBackend` trait (`ios/src/apple/graphics/metal/backend.rs`) on **Vulkan 1.1+** (`dlopen("libvulkan.so")` on Android; Mesa RADV/Lavapipe on Linux PC), keeping the GLES 3 backend as an automatic fallback if Vulkan is unavailable.
- Close every remaining Step 3B limitation recorded in the Sonnet 5.6 review:
  - **Real compute shaders:** true `threadgroup` shared memory, workgroup barriers, and dispatch dimensions `> 65535` (no 1-thread-per-group approximation).
  - **MSAA resolve:** real multisample color/depth attachments and `MTLStoreActionMultisampleResolve`.
  - **Texture views & formats:** non-zero mip level and array slice offsets, compressed 3D and 2D-array textures (ETC2/ASTC/BC/PVRTC), and exact `getBytes` readback for 16-bit/32-bit float and integer pixel formats (not only 8-bit).
  - **Draw state fidelity:** `baseInstance` properly reflected in `instance_id`, depth-bias clamp (`VK_EXT_depth_bias_control` / `depthBiasClamp`), per-shader inline sampler filter/address states, and proper async command buffer completion scheduling.
  - **Metal 2/3 modern engine features:** argument buffers (`MTLArgumentEncoder` → Vulkan descriptor sets / buffer device address), indirect command buffers (`MTLIndirectCommandBuffer`), tessellation, and depth/stencil blits.
- **Check:** All Step 6 Apple-compiled `.metallib` visual conformance tests pass on both Linux (Lavapipe/RADV) and Android Pixel Vulkan with pixel diff within tolerance.

---

## Step 8: Open-Source Swift Standard Library (`swift-stdlib`) for iOS 12.2+ Swift Games

**Why:** Today we support bundled `libswift*.dylib` (Step 2A) and the 190 `swift_*` C-runtime ABI functions (Step 2B). However, pure-Swift apps targeting iOS 12.2+ dynamically import hundreds of mangled `$s...` symbols (`Swift.String`, `Swift.Array`, `Swift.Dictionary`, `Swift.Set`, `Codable`, `Swift.Task`, `Foundation` Swift overlays) from `/usr/lib/swift/libswiftCore.dylib` instead of bundling them.

### Approach (Clean-Room / Open-Source Only)
1. **Build open-source `swift-stdlib` (Apache-2.0) for ARM64 Darwin ABI:**
   - Just as `ios/guest32-cxx/` and our 64-bit `libc++` build compile upstream LLVM `libc++` with Apple's layouts and ABI mangling, build a pinned upstream release of open-source `swift` stdlib (`libswiftCore`, `libswift_Concurrency`, `libswift_StringProcessing`, `libswiftDarwin`, `libswiftDispatch`, `libswiftObjectiveC`, and `swift-foundation` core value types) targeting ARM64 Darwin calling conventions / `$s...` symbol names.
   - Link/load these cleanly into our two-level symbol loader (`ios/src/loader/binding.rs`) so:
     - Games that bundle `@rpath/libswiftCore.dylib` keep using their own bundled copy.
     - Games that import from `/usr/lib/swift/libswift*.dylib` resolve both `swift_*` runtime functions and `$s...` stdlib symbols seamlessly.
2. **Optional Apple-only Swift overlay stubs:**
   - Apple's proprietary `SwiftUI`, `StoreKit 2`, `CryptoKit`, and `os.Logger` Swift overlays are not open source. Provide clean-room Swift-ABI stubs for the small set of weak/non-critical symbols modern games import (e.g., `CryptoKit.SHA256`, `os.Logger`, `StoreKit.Transaction` empty async stream, `SwiftUI` host-view bridge stubs where needed), while clearly logging if an app relies on a full SwiftUI UI tree.
3. **Check:** Compile a real Swift 5 conformance test (strings, arrays, dictionaries, generics, protocols, `Codable` JSON, `async`/`await` tasks, Foundation `URL`/`Locale`/`Data` bridging) against the iOS SDK without bundled Swift dylibs, run on both Apple Simulator (oracle) and Game Bridge, and verify identical JSON output.

---

## Step 9: Modern Audio (`AVAudioEngine`) & Remaining Framework Polish

**Why:** Apple deprecated OpenAL in iOS 12, so newer games increasingly use `AVAudioEngine` for audio mixing and 3D positional sound, and several auxiliary iOS frameworks still need deeper behavior or cleaner degradation.

### Scope
- **`AVAudioEngine` DSP graph (`ios/src/apple/audio/engine/`):**
  - `AVAudioEngine`, `AVAudioNode`, `AVAudioMixerNode` (`mainMixerNode`), `AVAudioOutputNode`, `AVAudioPlayerNode` (`scheduleBuffer:...`, `scheduleFile:...`, `play`/`pause`/`stop`), `AVAudioEnvironmentNode` (3D listener/source positioning + distance attenuation), `AVAudioFormat`, `AVAudioPCMBuffer`, `AVAudioFile`, and basic `AVAudioUnitEffect` / `AVAudioUnitEQ` / `AVAudioUnitReverb` pass-through or software DSP mixed into our existing audio output stream.
- **CoreHaptics real Android feedback:**
  - Parse `CHHapticPattern` dictionaries and AHAP JSON (`CHHapticEngine.playPatternFromURL:/Data:`) and map transient/continuous intensity + sharpness events to Android `VibratorManager` / `VibrationEffect.createWaveform` (while staying 100% silent/no-op in headless PC runs).
- **Graceful modern framework coverage:**
  - `GameController` real Android `InputDevice` / gamepad axis & button mapping (`GCExtendedGamepad`, `GCMicroGamepad`, `GCKeyboard`, `GCMouse`) wired through JNI on Android.
  - `ARKit` (`ARSession`, `ARConfiguration.isSupported -> NO`), `CoreML` (`MLModel`), `Vision`, `CloudKit` (local offline store / clean unavailable error), `GameKit` (clean offline player/leaderboard/achievement responses), `AuthenticationServices` / `StoreKit` clean decline paths so modern SDKs never crash on unexpected `nil`s.
- **Pre-existing unit test cleanup (only with owner approval):**
  - Add the missing `TEST_LOCK` guard in `ios/src/apple/screens/controls/scroll_motion_tests.rs:82` (`flick_coasts_and_stops`) so 8× parallel test runs pass 100% reliably without racing `scroll_drag_tests`'s `stop_all_coasting()`.

---

## Step 10: Stand-in dyld image — done 2026-12-24

**What was really wrong:** this plan first said that ByteDance Pangle walks back from the address of an imported Apple
function. Its code shows otherwise. The constructor reads its own **return address** (its caller), walks back in 16 KB
pages to a `0xfeedfacf` header, and expects file type 7 (`MH_DYLINKER`): on an iPhone the caller of every start-up
function is dyld. Jump thunks for all system symbols, as first planned, would not have helped.

**What was built (`ios/src/loader/program_loader_image.rs`):**

- One 16 KB page with a valid arm64 dyld header (`__TEXT,__text`, `LC_ID_DYLINKER`, `LC_UUID`) and a small calling
  function of our own. Every start-up function and `main` are called through it.
- `dladdr` and crash reports know the page. As on an iPhone, `_dyld_image_count` does not list dyld.
- A missing method now logs the call chain that asked for it.

**Check:** Adventure City finishes all 417 start-up functions and `main`. The sample apps and Crowntakers are unchanged.

**Left out until a game needs it:** pretend files for the other Apple libraries (`libSystem`, `Foundation`, ...), with a
jump thunk per function. No game seen so far looks for them, and they would add a step to every system call.

---

## Step 11: Real Modern IPA Burn-Down & Pixel Hardware Validation

**Why:** Theory ends the moment real games hit the loader, shader compiler, ObjC runtime, and phone GPU. Testing 3–5 diverse real modern IPAs closes the final 5–10% that no synthetic test anticipates.

### Target Test Matrix (local only — kept strictly outside git)
1. **Adventure City** (Cocos2d-x + OpenGL ES + bundled Swift + heavy modern SDK stack) — title screen reached; going further needs its online server.
2. **1 modern Unity (IL2CPP + Metal) IPA** — exercises real Unity `.metallib` shaders, Mach exceptions, `CAMetalLayer`, multi-threaded rendering, and C++ `libc++`.
3. **1 modern Unreal Engine (Metal) IPA** — exercises complex `.metallib` AIR opcodes, function constants, UBO/SSBO layouts, compute/post-processing, and large multi-framework assets.
4. **1 modern SpriteKit or SceneKit IPA** — exercises `SKScene`/`SCNScene` live rendering, actions, physics, and `AVAudioEngine`.
5. **1 iOS 13+ pure-Swift IPA (no bundled `libswift*.dylib`)** — exercises Step 8 `swift-stdlib` + `UIScene` launch lifecycle.

### Adventure City — title screen reached 2026-12-24

On the PC the game starts all its bundled libraries, runs its scripts and draws its title and login screen. It then stops
at "The Internet connection appears to be offline": it is an online game and Game Bridge has no network by design.

What it needed, all of it general:

- **Objects that count themselves** (`shared/self_counted.rs`): Swift frees its objects by its own count, so our keeps
  and releases now call the class's own `-retain` and `-release`, as `objc_retain` does. Swift's base classes keep
  their compiled layout (`refCounts` at byte 8).
- **Foreign subclasses**: collections and strings ask a class with storage of its own through its basic methods.
- **Swift errors**: `NSError` methods ask for `domain`, `code` and `userInfo` by message, since Swift's own error
  class stores them in another order.
- **Separate notification centers**: each `NSNotificationCenter` has its own observers.
- **The phone's own settings** in `NSUserDefaults`: `AppleLanguages` and `AppleLocale`.
- **About 90 newer Apple methods**: block timers, secure archives, web session settings, layout anchors and others.

Limits: Auto Layout rules are only remembered, never worked out. Swift objects taken out of our collections are not
released, as with all other objects there.

### Hardware & Release Checks on Android Pixel
- Build Android APK (`aarch64-linux-android`, verified zero `openh264` in `cargo tree`).
- Verify on real Pixel hardware:
  - Vulkan & GLES 3 Metal rendering fidelity and frame pacing (no black frames, Y-flip bugs, or driver shader compile failures).
  - Live hardware `AMediaCodec` H.264 and HEVC cutscene playback in `VideoToolbox` / `AVAssetReader` / `AVPlayerItemVideoOutput`.
  - Real touch, Bluetooth/USB `GCController` gamepad input, `CoreHaptics` vibration, and `AVAudioEngine` audio output.
  - Regression re-check of existing 32-bit and 64-bit games (Crowntakers, Infinity Blade I/II/III, Spellcrafter, etc.).

---

## Recommended Execution Order

1. **Step 6 (Apple Conformance Oracle)** — build the harness + golden transcripts/Apple `.metallib` fixtures first so every subsequent step has ground truth.
2. **Step 10 (stand-in dyld image)** — done 2026-12-24.
3. **Step 7A + 7B (Real `.metallib` AIR + Function Constants + Vulkan `MetalBackend`)** — unlocks real Unity/Unreal Metal games and removes GLES 3 limits.
4. **Step 9 (`AVAudioEngine` + Android GameController/CoreHaptics wiring)** — completes modern game audio/input.
5. **Step 8 (Open-source `swift-stdlib` for ARM64 Darwin ABI)** — unlocks iOS 12.2+ pure-Swift games.
6. **Step 11 (Real modern IPA burn-down & Pixel hardware pass)** — runs continuously alongside Steps 7–10 as new test IPAs become available.

## Guardrails & Licensing Rules

- **Clean-room & open-source only:** Never copy, ship, or disassemble Apple proprietary system dylibs. Apple's Simulator / Xcode toolchain is used strictly as a black-box conformance oracle on our own clean-room test programs and MSL shaders.
- **No proprietary game files or binaries in git:** All `.ipa` files, extracted assets, and game logs stay in `~/dev/arm32-bridge-games`, `~/.cache/ipa-inspect`, and `~/.cache/ios-debug`.
- **Android codec licensing:** Android APKs use system `AMediaCodec` exclusively (`openh264` stays strictly under `cfg(not(target_os = "android"))` for local PC testing).
- **Two iPhone engines:** Unicorn is GPL version 2 only and Swift's libraries are Apache 2.0, so no shared program may hold both. The phone app has one engine for 64-bit games (Swift, no Unicorn, GPL version 3) and one for 32-bit games (Unicorn, no Swift, GPL version 2). `tools/build-app.sh` checks this, and `tools/collect_licenses.py` writes the app's licenses page.
- **Apple's constants:** `sdk_constants.tsv` comes from asking a running simulator (`tools/generate_ios_constants.py`), never from reading Apple's files.
- **Verification discipline:** Every chunk gets one independent review+fix pass, `tools/structure/check_structure.py ios` (including Android clippy `-D warnings`), conformance diff checks, and local commits before any push.
