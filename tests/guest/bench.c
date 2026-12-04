/* Speed test: one source built for 32-bit ARM and for native 64-bit, so the two times compare.
 *
 * The 32-bit build runs through the bridge; the 64-bit build runs directly.
 *
 * Built by tests/guest/build.sh as build/bench.so (32-bit), build/bench64 and build/bench-pc, the last two with
 * bench_main.c, which times one call. It uses only the C standard library.
 *
 * The one function is bench(): a hash and float loop over a small table, returning a checksum.
 */
static int table[1024];

int bench(int rounds) {
    unsigned hash = 2166136261u;
    float sum = 0.0f;
    for (int round = 0; round < rounds; round++) {
        for (int i = 0; i < 1024; i++) {
            hash = (hash ^ (unsigned)(i + round)) * 16777619u;
            table[i] = (table[i] + (int)(hash >> 7)) & 0xFFFF;
            sum += (float)(table[i] & 255) * 0.5f;
            if (sum > 1.0e6f) sum *= 0.25f;
        }
    }
    return (int)hash ^ (int)sum;
}
