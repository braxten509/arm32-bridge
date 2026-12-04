// The NDK's directory walker uses reallocarray, introduced after Android API 21.
// build.rs links this private implementation with the NDK's 32-bit directory code.
// It checks the size in guest words and uses the same allocator as the rest of the game.
#include <errno.h>
#include <stdlib.h>

void *reallocarray(void *memory, size_t count, size_t item_size) {
    size_t bytes;
    if (__builtin_mul_overflow(count, item_size, &bytes)) {
        errno = ENOMEM;
        return NULL;
    }
    return realloc(memory, bytes);
}
