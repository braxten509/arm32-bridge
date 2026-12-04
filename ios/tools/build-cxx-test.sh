#!/bin/bash
# Builds ios/cxxrt/test/throw_test, a small arm64 iPhone exception-unwinding test binary.
#
# Run manually when updating the checked-in test binary used by the C++ unwinder tests in
# ios/src/loader/cxx.rs. Uses the Android NDK's clang and ld64.lld plus ios/tools/patch-test-unwind.py.
#
# Imports are left for the loader to resolve by name (flat lookup). Its frames cover the three ways
# a function's unwind info is found:
#  - throw_test.cc: compact unwind info, LSDAs and the personality through the GOT, as Apple's
#    linker lays them out;
#  - throw_test_objc.mm: DWARF FDEs named by the compact table (a no-op remember/restore pair is
#    something compact unwind cannot describe);
#  - remembered_frame: an FDE and no compact entry at all, as code linked with -no_compact_unwind
#    (its entry is cleared after linking), behind a malformed FDE (broken_fde_frame's).
#
# Main parts, in order: toolchain setup, compiling throw_test.cc and throw_test_objc.mm, linking with
# ld64.lld, and patching unwind tables with patch-test-unwind.py.
set -e
TOOLCHAIN_BIN=${NDK:-$HOME/Android/Sdk/ndk/30.0.16248370}/toolchains/llvm/prebuilt/linux-x86_64/bin
TEST_FOLDER=$(cd "$(dirname "$0")/../cxxrt/test" && pwd)
WORK_FOLDER=$(mktemp -d -p "$TEST_FOLDER" .throw_test.XXXXXX)
trap 'rm -rf "$WORK_FOLDER"' EXIT
COMPILE_FLAGS=(--target=arm64-apple-ios9.0 -O1 -fexceptions -fcxx-exceptions -frtti -nostdinc++ -ffreestanding)
"$TOOLCHAIN_BIN/clang++" "${COMPILE_FLAGS[@]}" -c "$TEST_FOLDER/throw_test.cc" -o "$WORK_FOLDER/throw_test.o"
"$TOOLCHAIN_BIN/clang++" "${COMPILE_FLAGS[@]}" -fobjc-runtime=ios-9.0 -fobjc-exceptions -S "$TEST_FOLDER/throw_test_objc.mm" -o "$WORK_FOLDER/objc.s"
sed -i 's/^\(\s*\.cfi_startproc.*\)$/\1\n\t.cfi_remember_state\n\t.cfi_restore_state/' "$WORK_FOLDER/objc.s"
"$TOOLCHAIN_BIN/clang" --target=arm64-apple-ios9.0 -c "$WORK_FOLDER/objc.s" -o "$WORK_FOLDER/objc.o"
"$TOOLCHAIN_BIN/ld64.lld" -arch arm64 -platform_version ios 9.0 9.0 -undefined dynamic_lookup \
  -o "$TEST_FOLDER/throw_test" "$WORK_FOLDER/throw_test.o" "$WORK_FOLDER/objc.o"
python3 -I "$(dirname "$0")/patch-test-unwind.py" zero-compact "$TEST_FOLDER/throw_test" _remembered_frame
python3 -I "$(dirname "$0")/patch-test-unwind.py" break-fde "$TEST_FOLDER/throw_test" _broken_fde_frame
echo "built $TEST_FOLDER/throw_test"
