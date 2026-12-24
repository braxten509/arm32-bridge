#!/usr/bin/env bash
# Builds LLVM's libc++ (std::__1) for 64-bit iPhone games as ELF objects.
#
# Run by ios/build/cxx_newer.rs, which joins the objects with the older C++ runtime (ios/cxxrt), so
# both share one unwinder and one set of __cxa_* functions. Uses ios/guest32-cxx/fetch.sh (the same
# pinned, hash-checked LLVM sources), its darwin-include headers, and the PC's clang, llc and LLVM
# binary tools. README.md says why it is built this way.
#
# Usage: build.sh <output folder>. Environment: JOBS (parallel compiles, default all processors).
#
# It writes <output>/obj/*.o, <output>/imports.c (the calls the library makes into Apple's C
# library) and <output>/exports.txt (the names games may import).
#
# Main parts, in order: compiling every source as Apple arm64 code, renaming the C library calls to
# Game Bridge's stand-ins, holding back static constructors, and writing the two lists.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${1:?usage: build.sh <output folder>}
LLVM=$("$HERE/../guest32-cxx/fetch.sh")
JOBS=${JOBS:-$(nproc)}
WORK=$OUT/obj
rm -rf "$WORK"
mkdir -p "$WORK" "$OUT/include"

# libc++'s two generated headers.
cp "$HERE/config/__config_site" "$OUT/include/__config_site"
cp "$LLVM/libcxx/vendor/llvm/default_assertion_handler.in" "$OUT/include/__assertion_handler"

TARGET=arm64-apple-ios12.0
FRONT=(
    -target "$TARGET" -O2 -g0 -DNDEBUG -std=c++23 -nostdinc -nostdinc++ -fexceptions -frtti -funwind-tables
    -fno-stack-protector -fno-common -fno-sized-deallocation -fno-c++-static-destructors
    -fvisibility=hidden -fvisibility-inlines-hidden -fvisibility-global-new-delete=force-hidden
    -D_LIBCPP_DISABLE_VISIBILITY_ANNOTATIONS -D_LIBCXXABI_DISABLE_VISIBILITY_ANNOTATIONS
    -D_LIBCPP_BUILDING_LIBRARY -DLIBCXX_BUILDING_LIBCXXABI
    -isystem "$OUT/include" -isystem "$LLVM/libcxx/include" -isystem "$LLVM/libcxxabi/include"
    -isystem "$(clang -print-resource-dir)/include" -isystem "$HERE/../guest32-cxx/darwin-include"
    -I "$LLVM/libcxx/src" -I "$LLVM/libcxxabi/src" -w
)
# An arm64 Apple triple keeps Apple's argument passing (variadic arguments on the stack); "-elf"
# makes llc write objects the Linux and Android linkers take.
LLC=(-mtriple="$TARGET-elf" -relocation-model=pic -exception-model=dwarf -O2 -filetype=obj)

# compile <source> <object>
compile() {
    local source=$1 object=$2
    if ! clang "${FRONT[@]}" -emit-llvm -c "$source" -o "$object.bc" 2>"$object.log" ||
        ! llc "${LLC[@]}" "$object.bc" -o "$object" 2>>"$object.log"; then
        echo "FAILED: $source" >&2
        head -40 "$object.log" >&2
        return 1
    fi
    rm -f "$object.bc" "$object.log"
    echo "compiled ${source##*/}"
}

# Runs up to $JOBS compiles at once; any failure fails the build.
pending=0
failed=0
spawn() {
    if ((pending >= JOBS)); then
        wait -n || failed=1
        pending=$((pending - 1))
    fi
    compile "$@" &
    pending=$((pending + 1))
}

# Left out: what the older runtime already defines for both libraries (new.cpp, new_handler.cpp,
# new_helpers.cpp, stdexcept.cpp, typeinfo.cpp, exception.cpp; runtime/ and glue/ add the rest),
# C++20 waiting atomics and barriers (Apple's private __ulock calls), and std::print.
for source in "$LLVM"/libcxx/src/*.cpp "$LLVM"/libcxx/src/ryu/*.cpp "$HERE"/glue/*.cpp; do
    case ${source##*/} in
    new.cpp | new_handler.cpp | new_helpers.cpp | stdexcept.cpp | typeinfo.cpp | exception.cpp) continue ;;
    atomic.cpp | barrier.cpp | print.cpp) continue ;;
    esac
    name=${source##*/}
    spawn "$source" "$WORK/cxx_${name%.cpp}.o"
done
spawn "$LLVM/libcxxabi/src/cxa_demangle.cpp" "$WORK/cxxabi_cxa_demangle.o"
spawn "$LLVM/libcxxabi/src/abort_message.cpp" "$WORK/cxxabi_abort_message.o"
while ((pending > 0)); do
    wait -n || failed=1
    pending=$((pending - 1))
done
[ $failed = 0 ] || { echo "build.sh: some sources failed" >&2; exit 1; }

# ----- The calls into C -----

# Every C function the library calls must behave like Apple's, so each is renamed to
# gamebridge_apple_<name>, a jump to the stand-in the game's own call of <name> reaches.
# Bound directly instead: C++ and unwinder names (the older runtime's), compiler helpers, and the
# memory and byte-string functions, which are the same everywhere.
DIRECT='^(_Z|_Unwind_|DW\.ref|__dynamic_cast$|__gxx_personality_v0$'
DIRECT+='|__cxa_(allocate_exception|free_exception|throw|rethrow|begin_catch|end_catch|guard_|pure_virtual'
DIRECT+='|bad_cast|bad_typeid|current_exception_type|get_globals|increment_|decrement_|current_primary'
DIRECT+='|rethrow_primary|uncaught_exceptions|init_primary)'
DIRECT+='|__(u?divti3|u?modti3|multi3|floatun?tidf|floatun?tisf|fixuns[sd]fti|fix[sd]fti)$'
DIRECT+='|(memchr|memcmp|memcpy|memmove|memset|strchr|strcmp|strcpy|strlen|strncmp|strncpy|strrchr|strstr)$)'
# Data the library reads, with its size: copied from the stand-ins at startup.
declare -A DATA=([__stdinp]=8 [__stdoutp]=8 [__stderrp]=8 [_DefaultRuneLocale]=3208)

symbols() {
    llvm-nm --format=just-symbols "$@" "$WORK"/*.o | grep -v -e ':$' -e '^$' | LC_ALL=C sort -u
}
symbols --defined-only --extern-only >"$OUT/defined.txt"
symbols --undefined-only >"$OUT/undefined.txt"
LC_ALL=C comm -23 "$OUT/undefined.txt" "$OUT/defined.txt" | grep -v -E "$DIRECT" >"$OUT/imports.txt"

sed 's/.*/& gamebridge_apple_&/' "$OUT/imports.txt" >"$OUT/renames.txt"
for object in "$WORK"/*.o; do
    # Static constructors must wait until the stand-ins are registered: their sections become
    # plain data that gamebridge_apple_start() walks, lowest priority number first.
    renames=(--redefine-syms="$OUT/renames.txt")
    types=()
    while read -r section; do
        priority=${section#.init_array}
        priority=${priority#.}
        held=gamebridge_cxx_constructors.$(printf '%05d' "$((10#${priority:-65536}))")
        renames+=(--rename-section "$section=$held")
        types+=(--set-section-type "$held=1") # SHT_PROGBITS: not run by the dynamic loader
    done < <(llvm-objdump -h "$object" | awk '$2 ~ /^\.init_array/ { print $2 }')
    llvm-objcopy "${renames[@]}" "$object"
    [ ${#types[@]} = 0 ] || llvm-objcopy "${types[@]}" "$object"
done

# ----- imports.c: the jumps and the tables ios/src/loader/cxx_newer.rs fills -----
{
    echo '// Made by ios/libcxx64/build.sh.'
    echo '#define HIDDEN __attribute__((visibility("hidden")))'
    echo '#define SHOWN __attribute__((visibility("default")))'
    functions=0
    rows=''
    code=''
    while read -r name; do
        stand_in=gamebridge_apple_$name
        if [ -n "${DATA[$name]:-}" ]; then
            size=${DATA[$name]}
            echo "HIDDEN __attribute__((aligned(16))) unsigned char ${stand_in}[$size];"
            rows+="  {\"$name\", $stand_in, $size},"$'\n'
        else
            slot="gamebridge_apple_slots+$((functions * 8))"
            rows+="  {\"$name\", &gamebridge_apple_slots[$functions], 0},"$'\n'
            code+="__asm__(\".text\\n.p2align 2\\n.globl $stand_in\\n.hidden $stand_in\\n\""
            code+=" \".type $stand_in, %function\\n$stand_in:\\n\""
            code+=" \"adrp x16, $slot\\nldr x16, [x16, :lo12:$slot]\\nbr x16\\n\""
            code+=" \".size $stand_in, . - $stand_in\\n\");"$'\n'
            functions=$((functions + 1))
        fi
    done <"$OUT/imports.txt"
    echo "HIDDEN void *gamebridge_apple_slots[$functions];"
    printf '%s' "$code"
    echo 'struct gamebridge_apple_import { const char *name; void *slot; unsigned long data_size; };'
    echo 'SHOWN const struct gamebridge_apple_import gamebridge_apple_imports[] = {'
    printf '%s' "$rows"
    echo '  {0, 0, 0}'
    echo '};'
    echo 'extern HIDDEN void (*const gamebridge_cxx_constructors_start[])(void);'
    echo 'extern HIDDEN void (*const gamebridge_cxx_constructors_end[])(void);'
    echo 'SHOWN void gamebridge_apple_start(void) {'
    echo '  for (void (*const *each)(void) = gamebridge_cxx_constructors_start; each < gamebridge_cxx_constructors_end; each++)'
    echo '    (*each)();'
    echo '}'
} >"$OUT/imports.c"

# ----- exports.txt: every C++ name the objects define ("F" a function, "D" data) -----
llvm-nm --format=posix --defined-only --extern-only "$WORK"/*.o |
    awk '$1 ~ /^(_Z|__cxa_demangle$)/ { print ($2 ~ /^[TtWw]$/ ? "F" : "D"), $1 }' | LC_ALL=C sort -u -k2,2 >"$OUT/exports.txt"
echo "libc++: $(wc -l <"$OUT/exports.txt") names, $(wc -l <"$OUT/imports.txt") C library calls"
