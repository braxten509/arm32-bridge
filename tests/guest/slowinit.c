// A test library whose start-up code takes a while.
//
// A thread that opens it while another thread is still running that code must wait for it (dlopen). Built by
// tests/guest/build.sh as build/libslowinit.so and opened by selftest.cpp from two threads.
//
// Main parts, in order: the slow constructor (which also opens the library again from itself), then the
// functions the self-test reads.
#include <dlfcn.h>
#include <unistd.h>

static volatile int ready = 0;
static void *self = 0;
__attribute__((constructor)) static void start(void) {
    usleep(200 * 1000);
    // Opening itself again from its own start-up code must not wait forever.
    self = dlopen("libslowinit.so", RTLD_NOW);
    ready = 1;
}

// 1 once the start-up code above has finished, 2 if it could reopen itself too.
int slowinit_ready(void) { return ready + (self != 0); }
