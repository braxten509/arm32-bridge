// Self-test for the bridge: one 32-bit ARM library whose checks exercise each part of it.
//
// The parts are the loader, the calling convention, the libc stand-ins, guest callbacks, setjmp, C++ exceptions,
// threads and atomics, the graphics and sound calls, NEON and the other instruction groups, and the pretend Java
// side. run_all() returns the failure count.
//
// Built by tests/guest/build.sh as build/selftest.so, together with libsecond.so and libslowinit.so, which it
// opens at run time. It is run on the PC or the phone with `arm32-bridge call selftest.so run_all` (see
// docs/debugging.md); src/wraps.rs has two test entries that this file defines.
//
// Main parts, in order: the constants and shared state, the instruction-group tests (each a macro that builds
// an ARM and a Thumb copy), the C library and thread checks, and run_all() at the end.
#include <SLES/OpenSLES.h>
#include <android/log.h>
#include <jni.h>
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>
#include <math.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <poll.h>
#include <arpa/inet.h>
#include <net/if.h>
#include <sys/ioctl.h>
#include <sys/uio.h>
#include <wchar.h>
#include <wctype.h>
#include <dirent.h>
#include <fnmatch.h>
#include <utime.h>
#include <sys/stat.h>
#include <sys/vfs.h>
#include <stdarg.h>
#include <malloc.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <linux/futex.h>
#include <pthread.h>
#include <sched.h>
#include <time.h>
#include <semaphore.h>
#include <setjmp.h>
#include <signal.h>
#include <ucontext.h>
#include <unistd.h>
#include <zlib.h>
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdexcept>
#include <string>
#include <vector>

// Broken Age's libpollen exports function pointers named after the GL functions it fetches.
extern "C" __attribute__((visibility("default"))) void *glGenVertexArraysOES = nullptr;

// C library functions called by their symbol names, so the bridge's handler runs
// (the NDK headers inline the character tests and may build in the string ones).
extern "C" {
int c_iscntrl(int) __asm__("iscntrl");
int c_isprint(int) __asm__("isprint");
int c_ispunct(int) __asm__("ispunct");
int c_islower(int) __asm__("islower");
int c_iswalpha(wint_t) __asm__("iswalpha");
int c_iswcntrl(wint_t) __asm__("iswcntrl");
int c_iswdigit(wint_t) __asm__("iswdigit");
int c_iswprint(wint_t) __asm__("iswprint");
int c_iswpunct(wint_t) __asm__("iswpunct");
int c_iswspace(wint_t) __asm__("iswspace");
int c_iswupper(wint_t) __asm__("iswupper");
int c_iswxdigit(wint_t) __asm__("iswxdigit");
wchar_t *c_wcsncpy(wchar_t *, const wchar_t *, size_t) __asm__("wcsncpy");
size_t c_strlcat(char *, const char *, size_t) __asm__("strlcat");
int c_fgetpos(FILE *, fpos_t *) __asm__("fgetpos");
int c_fsetpos(FILE *, const fpos_t *) __asm__("fsetpos");
long c_ftell(FILE *) __asm__("ftell");
int c_fseeko64(FILE *, off64_t, int) __asm__("fseeko64");
off64_t c_ftello64(FILE *) __asm__("ftello64");
}

static void *h_errno_address(void *) { return &h_errno; }

#define TAG "selftest"
static int failures = 0;
static void check(bool ok, const char *what) {
    __android_log_print(ok ? ANDROID_LOG_INFO : ANDROID_LOG_ERROR, TAG, "%s %s", ok ? "ok  " : "FAIL", what);
    if (!ok) failures++;
}

// A part the system running the test can't do (not the bridge): logged with the reason, not counted.
static void skip(const char *what, const char *reason) {
    __android_log_print(ANDROID_LOG_WARN, TAG, "skip %s: %s", what, reason);
}

// A C++ static constructor: runs from init_array during loading.
static std::string built_at_load = std::string("made") + " at load";
static int constructor_ran = 0;
__attribute__((constructor)) static void mark_constructor() { constructor_ran = 42; }

static int compare_ints(const void *a, const void *b) { return *(const int *)a - *(const int *)b; }
static int once_count = 0;
static void once_function() { once_count++; }
static jmp_buf jump;
static void jump_back() { longjmp(jump, 7); }
static pthread_mutex_t counter_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t counter_changed = PTHREAD_COND_INITIALIZER;
static int counter = 0;
static void *add_to_counter(void *amount) {
    for (int i = 0; i < 1000; i++) {
        pthread_mutex_lock(&counter_lock);
        counter += (int)(long)amount;
        pthread_cond_broadcast(&counter_changed);
        pthread_mutex_unlock(&counter_lock);
        if (i % 100 == 0) sched_yield();
    }
    return (void *)(long)((int)(long)amount * 10);
}
// Mono's way of pausing a thread: a pause signal whose handler answers on a
// semaphore, then waits in sigsuspend for the resume signal.
static sem_t paused_answer, release_worker;
static volatile int resumed_flag = 0, handler_thread_ok = 0, context_ok = 0, pauses = 0, frame_on_stack = 0;
static pthread_t worker_thread;
static void on_resume(int, siginfo_t *, void *) { resumed_flag = 1; }
static void on_pause(int signal, siginfo_t *info, void *context) {
    ucontext_t *uc = (ucontext_t *)context;
    handler_thread_ok = pthread_equal(pthread_self(), worker_thread);
    context_ok = info->si_signo == signal && uc->uc_mcontext.arm_sp != 0 && uc->uc_mcontext.arm_pc != 0;
    // As on Linux, the saved registers sit on this thread's stack between the
    // handler's frame and the interrupted stack pointer (Boehm GC scans there).
    volatile char here = 0;
    uintptr_t low = (uintptr_t)&here, high = uc->uc_mcontext.arm_sp;
    frame_on_stack = low < (uintptr_t)uc && (uintptr_t)uc < high && low < (uintptr_t)info && (uintptr_t)info < high;
    pauses++;
    sigset_t wait_mask;
    sigfillset(&wait_mask);
    sigdelset(&wait_mask, SIGXCPU);
    // Clear before answering: once answered, the resume signal can come at any moment.
    resumed_flag = 0;
    sem_post(&paused_answer);
    while (!resumed_flag) sigsuspend(&wait_mask);
    sem_post(&paused_answer);
}
static void *worker(void *) {
    sem_wait(&release_worker);
    return nullptr;
}
static volatile int handoff_flag;
static void *set_handoff_flag(void *) {
    handoff_flag = 1;
    return nullptr;
}
__attribute__((target("arm"), noinline)) static bool spin_arm(void) {
    for (long spins = 0; spins < 100000000 && !handoff_flag; spins++) __asm__ volatile("yield");
    return handoff_flag;
}
__attribute__((target("thumb"), noinline)) static bool spin_thumb(void) {
    for (long spins = 0; spins < 100000000 && !handoff_flag; spins++) __asm__ volatile("yield");
    return handoff_flag;
}
static bool spin_calling(void) {
    for (long spins = 0; spins < 3000000 && !handoff_flag; spins++) (void)getpid();
    return handoff_flag;
}
// A loop with no YIELD and no phone function: only the translator's time slicing frees the lock.
static bool spin_plain(void) {
    for (long spins = 0; spins < 400000000 && !handoff_flag; spins++) {
    }
    return handoff_flag;
}
static bool spin_until_other_thread_runs(bool (*spin)(void)) {
    pthread_t thread;
    handoff_flag = 0;
    if (pthread_create(&thread, nullptr, set_handoff_flag, nullptr) != 0) return false;
    bool seen = spin();
    pthread_join(thread, nullptr);
    return seen;
}

static volatile int ran_after_exit, exit_destructor_value;
static pthread_key_t exit_key;
static void on_exit_key(void *value) { exit_destructor_value = (int)(long)value; }
static int exit_inside_compare(const void *, const void *) {
    pthread_exit((void *)77);
    return 0;
}
static void *exits_from_nested_call(void *) {
    pthread_setspecific(exit_key, (void *)5);
    int numbers[3] = {3, 1, 2};
    qsort(numbers, 3, sizeof numbers[0], exit_inside_compare);
    ran_after_exit = 1;
    return (void *)1;
}
// Many short threads one after another: each finished thread's stack must be
// reused (the guest stack area only fits about 250 at once).
static void *note_ran(void *ran) {
    ++*(int *)ran;
    return __builtin_frame_address(0); // where this thread's stack is
}
static bool many_threads_reuse_stacks() {
    int ran = 0, places = 0;
    static uintptr_t seen[300];
    for (int i = 0; i < 300; i++) {
        pthread_t thread;
        void *stack;
        if (pthread_create(&thread, nullptr, note_ran, &ran) != 0 || pthread_join(thread, &stack) != 0 || !stack)
            return false;
        uintptr_t where = (uintptr_t)stack >> 20; // the thread's 1 MiB stack
        bool known = false;
        for (int j = 0; j < places; j++) known = known || seen[j] == where;
        if (!known) seen[places++] = where;
    }
    __android_log_print(ANDROID_LOG_INFO, TAG, "many threads: %d of 300 ran, on %d stacks", ran, places);
    // Without reuse every thread has its own stack; with it a few do (a joiner can
    // start the next thread just before the last one's stack is handed back).
    return ran == 300 && places < 150;
}
static bool thread_exits_with_value(void) {
    ran_after_exit = exit_destructor_value = 0;
    pthread_key_create(&exit_key, on_exit_key);
    pthread_t thread;
    if (pthread_create(&thread, nullptr, exits_from_nested_call, nullptr) != 0) return false;
    void *result = nullptr;
    pthread_join(thread, &result);
    return result == (void *)77 && !ran_after_exit && exit_destructor_value == 5;
}

static volatile int sleeper_started, sleeper_signalled;
static void on_sleeper_signal(int) { sleeper_signalled = 1; }
static void *long_sleeper(void *) {
    sleeper_started = 1;
    usleep(3000000);
    return nullptr;
}
static double seconds_now(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return now.tv_sec + now.tv_nsec / 1e9;
}
static bool signal_reaches_sleeping_thread(void) {
    struct sigaction action = {};
    action.sa_handler = on_sleeper_signal;
    sigaction(SIGUSR2, &action, nullptr);
    sleeper_started = sleeper_signalled = 0;
    pthread_t thread;
    if (pthread_create(&thread, nullptr, long_sleeper, nullptr) != 0) return false;
    while (!sleeper_started) usleep(1000);
    usleep(20000);
    double sent = seconds_now();
    pthread_kill(thread, SIGUSR2);
    while (!sleeper_signalled && seconds_now() - sent < 1.0) usleep(1000);
    bool quick = sleeper_signalled && seconds_now() - sent < 0.2;
    pthread_detach(thread);
    return quick;
}

// ---- guest threads running at the same time ----
static bool bridge_flag(const char *name) {
    int (*flag)(void) = (int (*)(void))dlsym(RTLD_DEFAULT, name);
    return flag && flag();
}
static const int RACE_THREADS = 4;
static int race_adds = 100000;
static volatile int race_gate;
static volatile unsigned race32;
static volatile unsigned long long race64;
static volatile int race_swp_lock;
static int race_swp;
static volatile int race_kuser;
static volatile long long race_kuser64;
static int race_locked;
static pthread_mutex_t race_lock = PTHREAD_MUTEX_INITIALIZER;
typedef int (*kuser_cmpxchg_fn)(int old_value, int new_value, volatile int *pointer);
typedef int (*kuser_cmpxchg64_fn)(const long long *old_value, const long long *new_value, volatile long long *pointer);
// A spinlock built on SWP (ARMv5 code still uses it; ARM mode only).
__attribute__((target("arm"), noinline)) static void swp_lock_add(void) {
    int old_value;
    do {
        __asm__ volatile(".arch armv6\n\tswp %0, %1, [%2]\n\t.arch armv7-a"
                         : "=&r"(old_value)
                         : "r"(1), "r"(&race_swp_lock)
                         : "memory");
    } while (old_value != 0);
    // ARMv6-style CP15 barriers, as code built for old CPUs still has them.
    __asm__ volatile("mcr p15, 0, %0, c7, c10, 5" ::"r"(0) : "memory");
    race_swp++;
    __asm__ volatile("mcr p15, 0, %0, c7, c10, 5" ::"r"(0) : "memory");
    race_swp_lock = 0;
}
// All three CP15 barriers (DSB, DMB, ISB) in one mode.
#define CP15_BARRIERS(mode)                                                                            \
    __attribute__((target(#mode), noinline)) static void cp15_barriers_##mode(void) {                  \
        __asm__ volatile("mcr p15, 0, %0, c7, c10, 4\n\tmcr p15, 0, %0, c7, c10, 5\n\t"               \
                         "mcr p15, 0, %0, c7, c5, 4" ::"r"(0)                                          \
                         : "memory");                                                                  \
    }
CP15_BARRIERS(arm)
CP15_BARRIERS(thumb)
#define RACE_ADDER(mode)                                                                               \
    __attribute__((target(#mode), noinline)) static void *race_adder_##mode(void *) {                  \
        kuser_cmpxchg_fn cmpxchg = (kuser_cmpxchg_fn)0xffff0fc0;                                       \
        kuser_cmpxchg64_fn cmpxchg64 = (kuser_cmpxchg64_fn)0xffff0f60;                                 \
        while (!race_gate) {                                                                           \
        }                                                                                              \
        for (int i = 0; i < race_adds; i++) {                                                          \
            __atomic_fetch_add(&race32, 1, __ATOMIC_RELAXED);                                          \
            __atomic_fetch_add(&race64, 1, __ATOMIC_RELAXED);                                          \
            int old_value;                                                                             \
            do old_value = race_kuser;                                                                 \
            while (cmpxchg(old_value, old_value + 1, &race_kuser) != 0);                               \
            long long old_wide, new_wide;                                                              \
            do {                                                                                       \
                old_wide = race_kuser64;                                                               \
                new_wide = old_wide + 1;                                                               \
            } while (cmpxchg64(&old_wide, &new_wide, &race_kuser64) != 0);                             \
            pthread_mutex_lock(&race_lock);                                                            \
            race_locked++;                                                                             \
            pthread_mutex_unlock(&race_lock);                                                          \
            swp_lock_add();                                                                            \
            cp15_barriers_##mode();                                                                    \
        }                                                                                              \
        return nullptr;                                                                                \
    }
RACE_ADDER(arm)
RACE_ADDER(thumb)
// Four threads (two ARM, two Thumb) add to shared counters at once; every total must be exact.
static bool shared_counters_exact(void) {
    race_gate = 0;
    race32 = 0;
    race64 = 0;
    race_swp_lock = race_swp = 0;
    race_kuser = 0;
    race_kuser64 = 0;
    race_locked = 0;
    pthread_t threads[RACE_THREADS];
    for (int i = 0; i < RACE_THREADS; i++)
        if (pthread_create(&threads[i], nullptr, i % 2 ? race_adder_thumb : race_adder_arm, nullptr) != 0) return false;
    race_gate = 1;
    for (int i = 0; i < RACE_THREADS; i++) pthread_join(threads[i], nullptr);
    const unsigned total = RACE_THREADS * race_adds;
    __android_log_print(ANDROID_LOG_INFO, TAG, "counters: %u %llu kuser %d %lld mutex %d swp %d (want %u)", race32,
                        race64, race_kuser, race_kuser64, race_locked, race_swp, total);
    return race32 == total && race64 == total && race_kuser == (int)total && race_kuser64 == (long long)total &&
           race_locked == (int)total && race_swp == (int)total;
}

// 8- and 16-bit atomics: a total that wraps could hide lost adds, so each round
// stays below 256 and is checked exactly, with untouched bytes on both sides.
static int small_rounds = 1000;
static const int SMALL_ADDS = 60;
static struct alignas(8) {
    unsigned char canary_first, value8, canary_second, canary_third;
    unsigned short value16, canary_fourth;
} small;
static volatile int small_round, small_done;
#define SMALL_ADDER(mode)                                                                              \
    __attribute__((target(#mode), noinline)) static void *small_adder_##mode(void *) {                 \
        for (int round = 1; round <= small_rounds; round++) {                                          \
            while (__atomic_load_n(&small_round, __ATOMIC_ACQUIRE) != round) sched_yield();            \
            for (int i = 0; i < SMALL_ADDS; i++) {                                                     \
                __atomic_fetch_add(&small.value8, 1, __ATOMIC_RELAXED);                                \
                __atomic_fetch_add(&small.value16, 1, __ATOMIC_RELAXED);                               \
            }                                                                                          \
            __atomic_fetch_add(&small_done, 1, __ATOMIC_RELEASE);                                      \
        }                                                                                              \
        return nullptr;                                                                                \
    }
SMALL_ADDER(arm)
SMALL_ADDER(thumb)
static bool small_counters_exact(void) {
    small_round = small_done = 0;
    pthread_t threads[RACE_THREADS];
    for (int i = 0; i < RACE_THREADS; i++)
        if (pthread_create(&threads[i], nullptr, i % 2 ? small_adder_thumb : small_adder_arm, nullptr) != 0) return false;
    int bad_rounds = 0;
    for (int round = 1; round <= small_rounds; round++) {
        small.canary_first = small.canary_second = small.canary_third = 0xA5;
        small.canary_fourth = 0x5AA5;
        small.value8 = 0;
        small.value16 = 0;
        __atomic_store_n(&small_done, 0, __ATOMIC_RELAXED);
        __atomic_store_n(&small_round, round, __ATOMIC_RELEASE);
        while (__atomic_load_n(&small_done, __ATOMIC_ACQUIRE) != RACE_THREADS) sched_yield();
        bool ok = small.value8 == RACE_THREADS * SMALL_ADDS && small.value16 == RACE_THREADS * SMALL_ADDS &&
                  small.canary_first == 0xA5 && small.canary_second == 0xA5 && small.canary_third == 0xA5 && small.canary_fourth == 0x5AA5;
        if (!ok && bad_rounds++ < 3)
            __android_log_print(ANDROID_LOG_INFO, TAG, "small counters round %d: %d %d canaries %x %x %x %x", round,
                                small.value8, small.value16, small.canary_first, small.canary_second, small.canary_third, small.canary_fourth);
    }
    for (int i = 0; i < RACE_THREADS; i++) pthread_join(threads[i], nullptr);
    return bad_rounds == 0;
}

static volatile unsigned busy_sinks[4];
static double busy_began[4], busy_ended[4], busy_processor_seconds[4];
static double thread_processor_seconds(void) {
    struct timespec used = {0, 0};
    if (clock_gettime(CLOCK_THREAD_CPUTIME_ID, &used) != 0) return -1;
    return used.tv_sec + used.tv_nsec / 1e9;
}
static void *busy_work(void *slot) {
    long index = (long)slot;
    double began = seconds_now(), first = thread_processor_seconds();
    unsigned x = 1;
    for (int i = 0; i < 60000000; i++) x = x * 1103515245u + 12345u;
    busy_sinks[index] = x;
    double last = thread_processor_seconds();
    busy_ended[index] = seconds_now();
    busy_began[index] = began;
    busy_processor_seconds[index] = first < 0 || last < 0 ? -1 : last - first;
    return nullptr;
}
// Four busy threads run at the same time when together they use clearly more
// processor time than the clock time from the first one starting its loop to
// the last one ending it; taking turns, they could use at most as much. Clock
// time alone says little: the phone changes its cores' speed, native code too.
static bool busy_threads_overlap(void) {
    double most = 0;
    for (int run = 0; run < 3; run++) {
        pthread_t threads[4];
        long started = 0;
        while (started < 4 && pthread_create(&threads[started], nullptr, busy_work, (void *)started) == 0) started++;
        for (long i = 0; i < started; i++) pthread_join(threads[i], nullptr);
        if (started < 4) continue;
        double first = busy_began[0], last = busy_ended[0], used = 0;
        bool measured = true;
        for (int i = 0; i < 4; i++) {
            if (busy_began[i] < first) first = busy_began[i];
            if (busy_ended[i] > last) last = busy_ended[i];
            if (busy_processor_seconds[i] < 0) measured = false;
            used += busy_processor_seconds[i];
        }
        if (measured && last > first && used / (last - first) > most) most = used / (last - first);
    }
    __android_log_print(ANDROID_LOG_INFO, TAG, "busy threads: up to %.1f ran at once (best of 3)", most);
    return most > 1.5;
}

// Two threads open a library whose start-up code takes 200 ms; both must get
// it only once that code has finished (and the code may reopen its own library).
static int opened_ready[2];
static void *open_slow_library(void *slot) {
    void *library = dlopen("libslowinit.so", RTLD_NOW);
    int (*ready)(void) = library ? (int (*)(void))dlsym(library, "slowinit_ready") : nullptr;
    opened_ready[(long)slot] = ready ? ready() : -1;
    return nullptr;
}
static bool dlopen_waits_for_start_up(void) {
    pthread_t threads[2];
    for (long i = 0; i < 2; i++) pthread_create(&threads[i], nullptr, open_slow_library, (void *)i);
    for (int i = 0; i < 2; i++) pthread_join(threads[i], nullptr);
    __android_log_print(ANDROID_LOG_INFO, TAG, "slow start-up library: %d %d (want 2 2)", opened_ready[0], opened_ready[1]);
    return opened_ready[0] == 2 && opened_ready[1] == 2;
}

// Ping-pong between two threads; a lost wake-up shows up as a 5 s timeout.
static const int PING_ROUNDS = 20000;
static pthread_mutex_t ping_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t ping_changed = PTHREAD_COND_INITIALIZER;
static int ping_turn;
static volatile int ping_timeouts;
static sem_t ping_a, ping_b;
static void deadline_in(struct timespec *deadline, int seconds) {
    clock_gettime(CLOCK_REALTIME, deadline);
    deadline->tv_sec += seconds;
}
static void *ping_partner(void *) {
    for (int i = 0; i < PING_ROUNDS && !ping_timeouts; i++) {
        pthread_mutex_lock(&ping_lock);
        while (ping_turn != 1 && !ping_timeouts) {
            struct timespec deadline;
            deadline_in(&deadline, 5);
            if (pthread_cond_timedwait(&ping_changed, &ping_lock, &deadline) == ETIMEDOUT) ping_timeouts++;
        }
        ping_turn = 0;
        pthread_cond_signal(&ping_changed);
        pthread_mutex_unlock(&ping_lock);
    }
    for (int i = 0; i < PING_ROUNDS && !ping_timeouts; i++) {
        struct timespec deadline;
        deadline_in(&deadline, 5);
        if (sem_timedwait(&ping_a, &deadline) != 0) ping_timeouts++;
        sem_post(&ping_b);
    }
    return nullptr;
}
static bool ping_pong_without_lost_wakeups(void) {
    ping_turn = 0;
    ping_timeouts = 0;
    sem_init(&ping_a, 0, 0);
    sem_init(&ping_b, 0, 0);
    pthread_t partner;
    if (pthread_create(&partner, nullptr, ping_partner, nullptr) != 0) return false;
    for (int i = 0; i < PING_ROUNDS && !ping_timeouts; i++) {
        pthread_mutex_lock(&ping_lock);
        while (ping_turn != 0 && !ping_timeouts) {
            struct timespec deadline;
            deadline_in(&deadline, 5);
            if (pthread_cond_timedwait(&ping_changed, &ping_lock, &deadline) == ETIMEDOUT) ping_timeouts++;
        }
        ping_turn = 1;
        pthread_cond_signal(&ping_changed);
        pthread_mutex_unlock(&ping_lock);
    }
    for (int i = 0; i < PING_ROUNDS && !ping_timeouts; i++) {
        sem_post(&ping_a);
        struct timespec deadline;
        deadline_in(&deadline, 5);
        if (sem_timedwait(&ping_b, &deadline) != 0) ping_timeouts++;
    }
    pthread_join(partner, nullptr);
    return ping_timeouts == 0;
}

static pthread_once_t race_once = PTHREAD_ONCE_INIT;
static volatile int race_once_runs, race_once_finished, race_once_early;
static void race_once_init(void) {
    __atomic_fetch_add(&race_once_runs, 1, __ATOMIC_SEQ_CST);
    usleep(20000);
    __atomic_store_n(&race_once_finished, 1, __ATOMIC_SEQ_CST);
}
static void *race_once_caller(void *) {
    while (!race_gate) {
    }
    pthread_once(&race_once, race_once_init);
    if (race_once_runs != 1 || !__atomic_load_n(&race_once_finished, __ATOMIC_SEQ_CST)) race_once_early = 1;
    return nullptr;
}
// pthread_once called by four threads at once runs the function once; nobody returns before it ends.
static bool once_from_four_threads(void) {
    race_gate = 0;
    race_once_runs = race_once_finished = race_once_early = 0;
    pthread_t threads[RACE_THREADS];
    for (int i = 0; i < RACE_THREADS; i++)
        if (pthread_create(&threads[i], nullptr, race_once_caller, nullptr) != 0) return false;
    race_gate = 1;
    for (int i = 0; i < RACE_THREADS; i++) pthread_join(threads[i], nullptr);
    return race_once_runs == 1 && !race_once_early;
}

static volatile int spinner_running, spinner_signalled;
static void on_spinner_signal(int) { spinner_signalled = 1; }
static void *busy_spinner(void *) {
    spinner_running = 1;
    for (long spins = 0; spins < 2000000000 && !spinner_signalled; spins++) {
    }
    return nullptr;
}
// A signal reaches a thread busy in a loop that makes no calls.
static bool signal_reaches_spinning_thread(void) {
    struct sigaction action = {};
    action.sa_handler = on_spinner_signal;
    sigaction(SIGUSR2, &action, nullptr);
    spinner_running = spinner_signalled = 0;
    pthread_t thread;
    if (pthread_create(&thread, nullptr, busy_spinner, nullptr) != 0) return false;
    while (!spinner_running) usleep(1000);
    usleep(20000);
    double sent = seconds_now();
    pthread_kill(thread, SIGUSR2);
    pthread_join(thread, nullptr);
    return spinner_signalled && seconds_now() - sent < 0.5;
}

// ---- threads running at the same time: waits, code changes, signals ----

static long futex_call(volatile int *word, int op, int value, const struct timespec *timeout) {
    return syscall(SYS_futex, word, op, value, timeout, nullptr, 0);
}
static volatile int futex_word, futex_waiters_in;
static void *futex_waiter(void *) {
    __sync_fetch_and_add(&futex_waiters_in, 1);
    while (futex_word == 0) futex_call(&futex_word, FUTEX_WAIT, 0, nullptr);
    return nullptr;
}
static volatile int race_word, race_waits_done, race_woken;
static void *timed_futex_waiter(void *) {
    struct timespec brief = {0, 1000000};
    for (int i = 0; i < 1000; i++)
        if (futex_call(&race_word, FUTEX_WAIT, 0, &brief) == 0) race_woken++;
    race_waits_done = 1;
    return nullptr;
}
// Three sleepers: WAKE 2 reports 2, the next WAKE 2 reports 1. Then 1000
// timed waits race wakes: every wake that reports a sleeper woke one wait.
static bool futex_wake_counts(void) {
    futex_word = futex_waiters_in = 0;
    pthread_t threads[3];
    for (int i = 0; i < 3; i++)
        if (pthread_create(&threads[i], nullptr, futex_waiter, nullptr) != 0) return false;
    while (futex_waiters_in < 3) usleep(1000);
    // all three asleep (the checker runs every block twice: give it longer)
    usleep(bridge_flag("arm32_bridge_is_checking") ? 1000000 : 50000);
    futex_word = 1;
    long first = futex_call(&futex_word, FUTEX_WAKE, 2, nullptr);
    usleep(20000);
    long second = futex_call(&futex_word, FUTEX_WAKE, 2, nullptr);
    for (int i = 0; i < 3; i++) pthread_join(threads[i], nullptr);

    race_word = race_waits_done = race_woken = 0;
    pthread_t waiter;
    if (pthread_create(&waiter, nullptr, timed_futex_waiter, nullptr) != 0) return false;
    long wakes = 0;
    while (!race_waits_done) wakes += futex_call(&race_word, FUTEX_WAKE, 1, nullptr);
    pthread_join(waiter, nullptr);
    __android_log_print(ANDROID_LOG_INFO, TAG, "futex wakes: %ld then %ld (want 2 then 1); raced: %ld wakes, %d woken",
                        first, second, wakes, race_woken);
    return first == 2 && second == 1 && wakes == race_woken;
}

// Code in writable + executable memory, rewritten while other threads run it
// (two call it in a loop, one spins on a flag without calls, then calls it once).
typedef int (*made_function)(void);
static made_function made_code;
static volatile int made_stop, made_release, made_seen_new[2], made_spinner_got;
static void *call_made_code(void *slot) {
    while (!made_stop)
        if (made_code() == 2) made_seen_new[(long)slot] = 1;
    return nullptr;
}
static void *spin_then_call_made_code(void *) {
    while (!made_release) {
    }
    made_spinner_got = made_code();
    return nullptr;
}
static void write_made_code(unsigned *code, unsigned value) {
    code[0] = 0xE3A00000u | value; // mov r0, #value
    code[1] = 0xE12FFF1Eu;          // bx lr
    __builtin___clear_cache((char *)code, (char *)(code + 2));
}
static bool code_rewrite_across_threads(void) {
    unsigned *code = (unsigned *)mmap(nullptr, 4096, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (code == MAP_FAILED) return false;
    write_made_code(code, 1);
    made_code = (made_function)code;
    made_stop = made_release = made_spinner_got = 0;
    made_seen_new[0] = made_seen_new[1] = 0;
    bool first = made_code() == 1;
    pthread_t threads[3];
    for (long i = 0; i < 2; i++)
        if (pthread_create(&threads[i], nullptr, call_made_code, (void *)i) != 0) return false;
    if (pthread_create(&threads[2], nullptr, spin_then_call_made_code, nullptr) != 0) return false;
    usleep(30000);
    write_made_code(code, 2);
    double started = seconds_now();
    while (!(made_seen_new[0] && made_seen_new[1]) && seconds_now() - started < 2.0) usleep(1000);
    made_release = 1;
    made_stop = 1;
    for (int i = 0; i < 3; i++) pthread_join(threads[i], nullptr);
    bool seen = made_seen_new[0] && made_seen_new[1] && made_spinner_got == 2 && made_code() == 2;
    munmap(code, 4096);
    return first && seen;
}

// A JIT flushes code it rewrote with the very same bytes many times while
// other threads run it (nothing changed), then really changes it, then
// changes it back: every caller sees the code as last written.
static bool same_bytes_flushes_across_threads(void) {
    unsigned *code = (unsigned *)mmap(nullptr, 4096, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (code == MAP_FAILED) return false;
    write_made_code(code, 1);
    made_code = (made_function)code;
    made_stop = 0;
    made_seen_new[0] = made_seen_new[1] = 0;
    pthread_t threads[2];
    for (long i = 0; i < 2; i++)
        if (pthread_create(&threads[i], nullptr, call_made_code, (void *)i) != 0) return false;
    bool same = true;
    for (int i = 0; i < 200; i++) {
        write_made_code(code, 1);
        same = same && made_code() == 1;
        usleep(100);
    }
    same = same && !made_seen_new[0] && !made_seen_new[1];
    write_made_code(code, 2);
    double started = seconds_now();
    while (!(made_seen_new[0] && made_seen_new[1]) && seconds_now() - started < 2.0) usleep(1000);
    bool changed = made_seen_new[0] && made_seen_new[1] && made_code() == 2;
    made_stop = 1;
    for (int i = 0; i < 2; i++) pthread_join(threads[i], nullptr);
    write_made_code(code, 1);
    bool back = made_code() == 1;
    write_made_code(code, 1);
    back = back && made_code() == 1;
    munmap(code, 4096);
    if (!(same && changed && back)) __android_log_print(ANDROID_LOG_INFO, TAG, "same-bytes flushes: same %d, changed %d, back %d", same, changed, back);
    return same && changed && back;
}

// A JIT patches a literal right after a block's last instruction and flushes
// only those 4 bytes: the next run must see the new value (a constant, and a
// call target loaded straight into pc).
static int made_returns_one(void) { return 1; }
static int made_returns_two(void) { return 2; }
static bool patched_literals_seen_at(unsigned *code) {
    code[0] = 0xE59F0000u; // ldr r0, [pc, #0]  (the word at code + 8)
    code[1] = 0xE12FFF1Eu; // bx lr
    code[2] = 11;
    code[4] = 0xE51FF004u; // ldr pc, [pc, #-4]  (the word at code + 20)
    code[5] = (unsigned)(uintptr_t)made_returns_one;
    __builtin___clear_cache((char *)code, (char *)(code + 6));
    made_function constant = (made_function)code, call = (made_function)(code + 4);
    bool before = constant() == 11 && call() == 1;
    code[2] = 22;
    __builtin___clear_cache((char *)(code + 2), (char *)(code + 3));
    code[5] = (unsigned)(uintptr_t)made_returns_two;
    __builtin___clear_cache((char *)(code + 5), (char *)(code + 6));
    bool after = constant() == 22 && call() == 2;
    return before && after;
}
// Code made in a library's own writable data (.bss) is made code too.
static unsigned code_in_library_data[1024] __attribute__((aligned(4096)));
static bool patched_literals_seen(void) {
    unsigned *code = (unsigned *)mmap(nullptr, 4096, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (code == MAP_FAILED) return false;
    bool heap = patched_literals_seen_at(code);
    munmap(code, 4096);
    if (mprotect(code_in_library_data, sizeof code_in_library_data, PROT_READ | PROT_WRITE | PROT_EXEC) != 0) return false;
    bool data = patched_literals_seen_at(code_in_library_data);
    if (!heap || !data) __android_log_print(ANDROID_LOG_INFO, TAG, "patched literals: heap %d, library data %d", heap, data);
    return heap && data;
}

// A signal reaches a thread spinning inside a qsort comparator (game code
// called back from a phone function).
static volatile int comparator_spinning, comparator_signalled;
static void on_comparator_signal(int) { comparator_signalled = 1; }
static int spinning_comparator(const void *a, const void *b) {
    comparator_spinning = 1;
    for (long spins = 0; spins < 2000000000 && !comparator_signalled; spins++) {
    }
    return *(const int *)a - *(const int *)b;
}
static void *sort_with_spinning_comparator(void *) {
    int values[2] = {2, 1};
    qsort(values, 2, sizeof(int), spinning_comparator);
    return nullptr;
}
static bool signal_reaches_callback(void) {
    struct sigaction action = {};
    action.sa_handler = on_comparator_signal;
    sigaction(SIGUSR2, &action, nullptr);
    comparator_spinning = comparator_signalled = 0;
    pthread_t thread;
    if (pthread_create(&thread, nullptr, sort_with_spinning_comparator, nullptr) != 0) return false;
    while (!comparator_spinning) usleep(1000);
    usleep(20000);
    double sent = seconds_now();
    pthread_kill(thread, SIGUSR2);
    pthread_join(thread, nullptr);
    return comparator_signalled && seconds_now() - sent < 0.5;
}

// A handler reading thread-specific data while its thread keeps changing it.
static pthread_key_t tsd_key;
static volatile int tsd_stop, tsd_bad, tsd_handled, tsd_running;
static void on_tsd_signal(int) {
    long value = (long)pthread_getspecific(tsd_key);
    if ((value & 1) != 1) tsd_bad++;
    tsd_handled++;
}
static void *tsd_looper(void *) {
    pthread_setspecific(tsd_key, (void *)1); // valid before the first signal can come
    tsd_running = 1;
    for (long i = 0; !tsd_stop; i++) {
        long value = (i << 1) | 1;
        pthread_setspecific(tsd_key, (void *)value);
        if ((long)pthread_getspecific(tsd_key) != value) tsd_bad++;
    }
    return nullptr;
}
static bool handler_reads_thread_data(void) {
    struct sigaction action = {};
    action.sa_handler = on_tsd_signal;
    sigaction(SIGUSR2, &action, nullptr);
    if (pthread_key_create(&tsd_key, nullptr) != 0) return false;
    tsd_stop = tsd_bad = tsd_handled = tsd_running = 0;
    pthread_t thread;
    if (pthread_create(&thread, nullptr, tsd_looper, nullptr) != 0) return false;
    while (!tsd_running) usleep(1000);
    for (int i = 0; i < 200; i++) {
        pthread_kill(thread, SIGUSR2);
        usleep(500);
    }
    usleep(20000);
    tsd_stop = 1;
    pthread_join(thread, nullptr);
    pthread_key_delete(tsd_key);
    return tsd_bad == 0 && tsd_handled > 0;
}

// One thread makes short phone calls in a loop; 1000 signals sent one at a
// time each run their handler exactly once.
static volatile int calls_stop, calls_running, calls_handled;
static void on_calls_signal(int) { calls_handled++; }
static void *phone_call_looper(void *) {
    calls_running = 1;
    struct timespec now;
    while (!calls_stop) clock_gettime(CLOCK_MONOTONIC, &now);
    return nullptr;
}
static bool signals_during_phone_calls(void) {
    struct sigaction action = {};
    action.sa_handler = on_calls_signal;
    sigaction(SIGUSR2, &action, nullptr);
    calls_stop = calls_running = calls_handled = 0;
    pthread_t thread;
    if (pthread_create(&thread, nullptr, phone_call_looper, nullptr) != 0) return false;
    while (!calls_running) usleep(1000);
    bool in_time = true;
    for (int i = 0; i < 1000 && in_time; i++) {
        pthread_kill(thread, SIGUSR2);
        double sent = seconds_now();
        while (calls_handled < i + 1 && (in_time = seconds_now() - sent < 1.0)) {
        }
    }
    usleep(20000);
    calls_stop = 1;
    pthread_join(thread, nullptr);
    __android_log_print(ANDROID_LOG_INFO, TAG, "signals during phone calls: %d handled (want 1000)", calls_handled);
    return in_time && calls_handled == 1000;
}

// Signals reach a thread blocked in a phone function (read() on an empty
// pipe) while the read stays blocked, and the read finishes normally later.
static int blocked_pipe[2];
static volatile int blocked_reading, blocked_read_done, blocked_first, blocked_second;
static volatile long blocked_read_result;
static void on_blocked_first(int) { blocked_first++; }
static void on_blocked_second(int) { blocked_second++; }
static void *blocked_reader(void *) {
    char got[4] = {0};
    blocked_reading = 1;
    long result;
    do result = read(blocked_pipe[0], got, sizeof got);
    while (result < 0 && errno == EINTR);
    blocked_read_result = result == 4 && memcmp(got, "data", 4) == 0 ? 4 : -1;
    blocked_read_done = 1;
    return nullptr;
}
static bool signals_reach_blocked_read(void) {
    struct sigaction first = {}, second = {};
    first.sa_handler = on_blocked_first;
    second.sa_handler = on_blocked_second;
    sigaction(SIGUSR1, &first, nullptr);
    sigaction(SIGUSR2, &second, nullptr);
    if (pipe(blocked_pipe) != 0) return false;
    blocked_reading = blocked_read_done = blocked_first = blocked_second = 0;
    blocked_read_result = 0;
    pthread_t thread;
    if (pthread_create(&thread, nullptr, blocked_reader, nullptr) != 0) return false;
    while (!blocked_reading) usleep(1000);
    usleep(50000);
    double sent = seconds_now();
    pthread_kill(thread, SIGUSR1);
    pthread_kill(thread, SIGUSR2);
    while (!(blocked_first && blocked_second) && seconds_now() - sent < 1.0) usleep(1000);
    double took = seconds_now() - sent;
    bool still_blocked = !blocked_read_done;
    usleep(50000);
    bool once_each = blocked_first == 1 && blocked_second == 1;
    write(blocked_pipe[1], "data", 4);
    pthread_join(thread, nullptr);
    close(blocked_pipe[0]);
    close(blocked_pipe[1]);
    __android_log_print(ANDROID_LOG_INFO, TAG, "blocked read: handlers %d %d after %.0f ms, read still blocked %d, read %ld",
                        blocked_first, blocked_second, took * 1000, still_blocked, blocked_read_result);
    return once_each && took < 0.1 && still_blocked && blocked_read_result == 4;
}

// ---- GL state follows the GL context, not the thread ----

static EGLDisplay gl_display;
static EGLSurface gl_surface;
static EGLContext gl_first, gl_shared;
static GLuint gl_pack_buffer, gl_mapped_buffer;
static volatile int gl_pack_ok, gl_unmap_ok;

// Thread 2, first context: the pack buffer bound on thread 1 still counts,
// so the pointer is an offset in it.
static void *read_pixel_into_bound_buffer(void *) {
    eglMakeCurrent(gl_display, gl_surface, gl_surface, gl_first);
    // Offset 4, not 0: taken as a guest address instead, it would become a
    // large host address (no pixel), where offset 0 would become null.
    glReadPixels(0, 0, 1, 1, GL_RGBA, GL_UNSIGNED_BYTE, (void *)4);
    const unsigned char *pixel = (const unsigned char *)glMapBufferRange(GL_PIXEL_PACK_BUFFER, 4, 4, GL_MAP_READ_BIT);
    gl_pack_ok = pixel && pixel[0] == 255 && pixel[1] == 0 && pixel[2] == 0 && pixel[3] == 255;
    if (pixel) glUnmapBuffer(GL_PIXEL_PACK_BUFFER);
    eglMakeCurrent(gl_display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
    return nullptr;
}

// Thread 2, the sharing context: unmapping uploads what thread 1 wrote.
static void *unmap_from_shared_context(void *) {
    eglMakeCurrent(gl_display, gl_surface, gl_surface, gl_shared);
    glBindBuffer(GL_ARRAY_BUFFER, gl_mapped_buffer);
    bool unmapped = glUnmapBuffer(GL_ARRAY_BUFFER) == GL_TRUE;
    const unsigned char *data = (const unsigned char *)glMapBufferRange(GL_ARRAY_BUFFER, 0, 4, GL_MAP_READ_BIT);
    gl_unmap_ok = unmapped && data && data[0] == 0x11 && data[1] == 0x22 && data[2] == 0x33 && data[3] == 0x44;
    if (data) glUnmapBuffer(GL_ARRAY_BUFFER);
    eglMakeCurrent(gl_display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
    return nullptr;
}

// 1 = passed, 0 = failed, -1 = no GL context can be made here (not runnable).
static int gl_state_follows_context(void) {
    gl_display = eglGetDisplay(EGL_DEFAULT_DISPLAY);
    if (gl_display == EGL_NO_DISPLAY || !eglInitialize(gl_display, nullptr, nullptr)) return -1;
    const EGLint config_wanted[] = {EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT_KHR,
                                    EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8, EGL_NONE};
    EGLConfig config;
    EGLint found = 0;
    if (!eglChooseConfig(gl_display, config_wanted, &config, 1, &found) || found != 1) return -1;
    const EGLint surface_size[] = {EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE};
    const EGLint version[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
    gl_surface = eglCreatePbufferSurface(gl_display, config, surface_size);
    gl_first = eglCreateContext(gl_display, config, EGL_NO_CONTEXT, version);
    gl_shared = eglCreateContext(gl_display, config, gl_first, version);
    if (gl_surface == EGL_NO_SURFACE || gl_first == EGL_NO_CONTEXT || gl_shared == EGL_NO_CONTEXT) return -1;

    // Thread 1 (this one): red pixel, a pack buffer bound, and a buffer left mapped with data written.
    eglMakeCurrent(gl_display, gl_surface, gl_surface, gl_first);
    glClearColor(1, 0, 0, 1);
    glClear(GL_COLOR_BUFFER_BIT);
    glGenBuffers(1, &gl_pack_buffer);
    glBindBuffer(GL_PIXEL_PACK_BUFFER, gl_pack_buffer);
    glBufferData(GL_PIXEL_PACK_BUFFER, 64, nullptr, GL_STREAM_READ);
    glGenBuffers(1, &gl_mapped_buffer);
    glBindBuffer(GL_ARRAY_BUFFER, gl_mapped_buffer);
    glBufferData(GL_ARRAY_BUFFER, 16, nullptr, GL_DYNAMIC_DRAW);
    unsigned char *mapped = (unsigned char *)glMapBufferRange(GL_ARRAY_BUFFER, 0, 4, GL_MAP_WRITE_BIT);
    if (mapped) {
        mapped[0] = 0x11; mapped[1] = 0x22; mapped[2] = 0x33; mapped[3] = 0x44;
    }
    glFinish();
    eglMakeCurrent(gl_display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);

    gl_pack_ok = gl_unmap_ok = 0;
    pthread_t thread;
    if (pthread_create(&thread, nullptr, read_pixel_into_bound_buffer, nullptr) != 0) return 0;
    pthread_join(thread, nullptr);
    if (pthread_create(&thread, nullptr, unmap_from_shared_context, nullptr) != 0) return 0;
    pthread_join(thread, nullptr);

    eglMakeCurrent(gl_display, gl_surface, gl_surface, gl_first);
    glDeleteBuffers(1, &gl_pack_buffer);
    glDeleteBuffers(1, &gl_mapped_buffer);
    eglMakeCurrent(gl_display, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
    eglDestroyContext(gl_display, gl_shared);
    eglDestroyContext(gl_display, gl_first);
    eglDestroySurface(gl_display, gl_surface);
    __android_log_print(ANDROID_LOG_INFO, TAG, "gl state: pack binding on another thread %d, unmap from shared context %d",
                        gl_pack_ok, gl_unmap_ok);
    return mapped && gl_pack_ok && gl_unmap_ok ? 1 : 0;
}

#define MULTIPLY_TESTS(mode)                                                                         \
    __attribute__((target(#mode), noinline)) static unsigned long long umaal_##mode(unsigned lo, unsigned hi, unsigned n, unsigned m) { \
        __asm__ volatile("umaal %0, %1, %2, %3" : "+r"(lo), "+r"(hi) : "r"(n), "r"(m));                     \
        return (unsigned long long)hi << 32 | lo;                                                    \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static int smmul_##mode(int left, int right) {                 \
        int product;                                                                                       \
        __asm__ volatile("smmul %0, %1, %2" : "=r"(product) : "r"(left), "r"(right));                              \
        return product;                                                                                    \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static int smmulr_##mode(int left, int right) {                \
        int product;                                                                                       \
        __asm__ volatile("smmulr %0, %1, %2" : "=r"(product) : "r"(left), "r"(right));                             \
        return product;                                                                                    \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static int smmla_##mode(int left, int right, int addend) {         \
        int product;                                                                                       \
        __asm__ volatile("smmla %0, %1, %2, %3" : "=r"(product) : "r"(left), "r"(right), "r"(addend));                  \
        return product;                                                                                    \
    }                                                                                                \
    static bool multiplies_##mode(void) {                                                            \
        return umaal_##mode(0xFFFFFFFFu, 0xFFFFFFFFu, 0xFFFFFFFFu, 0xFFFFFFFFu) == 0xFFFFFFFFFFFFFFFFull && \
               umaal_##mode(5, 7, 0x10000, 0x10000) == 0x10000000Cull &&                             \
               smmul_##mode(0x40000000, 6) == 1 && smmul_##mode(-0x40000000, 6) == -2 &&            \
               smmulr_##mode(0x40000000, 6) == 2 && smmulr_##mode(0x20000000, 6) == 1 &&            \
               smmla_##mode(0x40000000, 6, 100) == 101 && smmla_##mode(-0x40000000, 6, 100) == 98; \
    }
MULTIPLY_TESTS(arm)
MULTIPLY_TESTS(thumb)

// Halfword multiplies; SMLA sets the sticky Q flag when the sum overflows.
#define HALFWORD_TESTS(mode)                                                                         \
    __attribute__((target(#mode), noinline)) static unsigned smlatb_##mode(int left, int right, int addend, int *result) { \
        unsigned flags;                                                                              \
        int product;                                                                                       \
        __asm__ volatile("msr APSR_nzcvq, %[zero]\n"                                                \
                         "smlatb %[product], %[left], %[right], %[addend]\n"                                           \
                         "mrs %[f], APSR\n"                                                          \
                         : [product] "=&r"(product), [f] "=&r"(flags)                                            \
                         : [left] "r"(left), [right] "r"(right), [addend] "r"(addend), [zero] "r"(0)                         \
                         : "cc");                                                                    \
        *result = product;                                                                                 \
        return (flags >> 27) & 1;                                                                    \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static int smulbt_##mode(int left, int right) {               \
        int product;                                                                                       \
        __asm__ volatile("smulbt %0, %1, %2" : "=r"(product) : "r"(left), "r"(right));                             \
        return product;                                                                                    \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static unsigned pack_##mode(unsigned left, unsigned right, unsigned *top) { \
        unsigned bottom_top, top_bottom;                                                             \
        __asm__ volatile("pkhbt %0, %2, %3, lsl #16\n"                                              \
                         "pkhtb %1, %2, %3, asr #16\n"                                              \
                         : "=&r"(bottom_top), "=&r"(top_bottom)                                      \
                         : "r"(left), "r"(right));                                                          \
        *top = top_bottom;                                                                           \
        return bottom_top;                                                                           \
    }                                                                                                \
    static bool halfword_multiplies_##mode(void) {                                                   \
        int small = 0, big = 0;                                                                      \
        bool quiet = smlatb_##mode(0x00050000, 3, 10, &small) == 0;                                  \
        bool sticky = smlatb_##mode(0x7FFF0000, 2, 0x7FFFFFFF, &big) == 1;                           \
        unsigned packed_top = 0;                                                                     \
        bool pack_ok = pack_##mode(0x1111AAAA, 0x8000BBBB, &packed_top) == 0xBBBBAAAA &&             \
                       packed_top == 0x11118000;                                                     \
        return quiet && small == 25 && sticky && big == (int)0x8000FFFD &&                           \
               smulbt_##mode(0x0000FFFE, 0x00070000) == -14 && pack_ok;                              \
    }
HALFWORD_TESTS(arm)
HALFWORD_TESTS(thumb)

// USAT / SSAT and the halfword-pair forms USAT16 / SSAT16: every width, LSL and
// ASR, edge values, the sticky Q flag (set only when a result saturated, never
// cleared) and NZCV left alone. Each function runs one instruction between
// msr APSR_nzcvq (the flags going in) and mrs APSR (the flags coming out).
typedef unsigned (*saturate_fn)(int x, unsigned flags_in, int *result);
struct SaturateCase {
    saturate_fn fn;
    int bits;
    bool is_signed, pairs, asr;
    int amount;
    const char *what;
};
static long long saturate_expected(long long value, int bits, bool is_signed, bool *saturated) {
    long long low = is_signed ? -(1LL << (bits - 1)) : 0;
    long long high = is_signed ? (1LL << (bits - 1)) - 1 : (1LL << bits) - 1;
    long long result = value < low ? low : value > high ? high : value;
    if (result != value) *saturated = true;
    return result;
}
static bool saturate_case_ok(const SaturateCase &s, int x, unsigned flags_in, const char *mode) {
    bool saturated = false;
    unsigned want;
    if (s.pairs) {
        long long low = saturate_expected((short)x, s.bits, s.is_signed, &saturated);
        long long high = saturate_expected((short)(x >> 16), s.bits, s.is_signed, &saturated);
        want = ((unsigned)low & 0xFFFF) | ((unsigned)high << 16);
    } else {
        int operand = s.asr ? x >> (s.amount < 32 ? s.amount : 31) : (int)((unsigned)x << s.amount);
        want = (unsigned)saturate_expected(operand, s.bits, s.is_signed, &saturated);
    }
    int got = 0;
    unsigned flags = s.fn(x, flags_in, &got) & 0xF8000000u;
    unsigned want_flags = flags_in | (saturated ? 0x08000000u : 0);
    if ((unsigned)got == want && flags == want_flags) return true;
    __android_log_print(ANDROID_LOG_ERROR, TAG, "%s %s of %#x, flags %#x: got %#x flags %#x, want %#x flags %#x", mode,
                        s.what, (unsigned)x, flags_in, (unsigned)got, flags, want, want_flags);
    return false;
}
static bool saturate_cases(const SaturateCase *cases, int count, const char *mode) {
    static const int inputs[] = {0, 1, -1, 2, -2, 3, 4, 7, 8, 15, 16, 127, 128, -128, -129, 255, 256, 0x7FFF, 0x8000,
                                 -0x8000, -0x8001, 0xFFFF, 0x10000, 0x00FF0100, (int)0xFF7FFF80, 0x01000080,
                                 (int)0x80017FFF, 0x3FFFFFFF, 0x40000000, -0x40000000, -0x40000001, 0x7FFFFFFE,
                                 0x7FFFFFFF, (int)0x80000000, (int)0x80000001};
    static const unsigned flag_inputs[] = {0, 0x50000000u, 0xA8000000u}; // none; Z V; N C Q
    const int fixed = sizeof inputs / sizeof *inputs;
    for (int case_index = 0; case_index < count; case_index++) {
        const SaturateCase &s = cases[case_index];
        // Just inside and outside the range (each half's range for the pair forms).
        long long low = s.is_signed ? -(1LL << (s.bits - 1)) : 0;
        long long high = s.is_signed ? (1LL << (s.bits - 1)) - 1 : (1LL << s.bits) - 1;
        long long edges[] = {low - 1, low, low + 1, high - 1, high, high + 1};
        int values[fixed + 36];
        int value_count = 0;
        for (int x : inputs) values[value_count++] = x;
        for (long long top : edges) {
            if (!s.pairs) {
                values[value_count++] = (int)top;
                continue;
            }
            for (long long bottom : edges) values[value_count++] = (int)(((unsigned)top << 16) | ((unsigned)bottom & 0xFFFF));
        }
        for (int i = 0; i < value_count; i++)
            for (unsigned flags_in : flag_inputs)
                if (!saturate_case_ok(s, values[i], flags_in, mode)) return false;
    }
    return true;
}
#define SATURATE_FN(mode, name, text)                                                                \
    __attribute__((target(#mode), noinline)) static unsigned name##_##mode(int x, unsigned flags_in, int *result) { \
        unsigned flags;                                                                              \
        int result_value;                                                                                       \
        __asm__ volatile("msr APSR_nzcvq, %[in]\n" text "\nmrs %[f], APSR\n"                        \
                         : [result_value] "=&r"(result_value), [f] "=&r"(flags)                                            \
                         : [x] "r"(x), [in] "r"(flags_in)                                            \
                         : "cc");                                                                    \
        *result = result_value;                                                                                 \
        return flags;                                                                                \
    }
#define SATURATE_WIDTHS_1_15(X, mode)                                                                \
    X(mode, 1) X(mode, 2) X(mode, 3) X(mode, 4) X(mode, 5) X(mode, 6) X(mode, 7) X(mode, 8) X(mode, 9) \
    X(mode, 10) X(mode, 11) X(mode, 12) X(mode, 13) X(mode, 14) X(mode, 15)
#define SATURATE_WIDTHS_16_31(X, mode)                                                               \
    X(mode, 16) X(mode, 17) X(mode, 18) X(mode, 19) X(mode, 20) X(mode, 21) X(mode, 22) X(mode, 23)  \
    X(mode, 24) X(mode, 25) X(mode, 26) X(mode, 27) X(mode, 28) X(mode, 29) X(mode, 30) X(mode, 31)
#define USAT_FN(mode, w) SATURATE_FN(mode, usat##w, "usat %[result_value], #" #w ", %[x]")
#define SSAT_FN(mode, w) SATURATE_FN(mode, ssat##w, "ssat %[result_value], #" #w ", %[x]")
#define USAT16_FN(mode, w) SATURATE_FN(mode, usat16_##w, "usat16 %[result_value], #" #w ", %[x]")
#define SSAT16_FN(mode, w) SATURATE_FN(mode, ssat16_##w, "ssat16 %[result_value], #" #w ", %[x]")
#define USAT_CASE(mode, w) {usat##w##_##mode, w, false, false, false, 0, "usat #" #w},
#define SSAT_CASE(mode, w) {ssat##w##_##mode, w, true, false, false, 0, "ssat #" #w},
#define USAT16_CASE(mode, w) {usat16_##w##_##mode, w, false, true, false, 0, "usat16 #" #w},
#define SSAT16_CASE(mode, w) {ssat16_##w##_##mode, w, true, true, false, 0, "ssat16 #" #w},

// A conditional USAT/SSAT (ARM condition, Thumb IT block) runs only when its condition holds.
__attribute__((target("arm"), noinline)) static unsigned saturate_conditional_arm(int x, unsigned flags_in, int *ne, int *eq) {
    unsigned flags;
    int ne_result = -7, eq_result = -7;
    __asm__ volatile("msr APSR_nzcvq, %[in]\n"
                     "usatne %[ne_result], #8, %[x]\n"
                     "ssateq %[eq_result], #8, %[x], asr #1\n"
                     "mrs %[f], APSR\n"
                     : [ne_result] "+&r"(ne_result), [eq_result] "+&r"(eq_result), [f] "=&r"(flags)
                     : [x] "r"(x), [in] "r"(flags_in)
                     : "cc");
    *ne = ne_result;
    *eq = eq_result;
    return flags;
}
__attribute__((target("thumb"), noinline)) static unsigned saturate_conditional_thumb(int x, unsigned flags_in, int *ne, int *eq) {
    unsigned flags;
    int ne_result = -7, eq_result = -7;
    __asm__ volatile("msr APSR_nzcvq, %[in]\n"
                     "ite ne\n"
                     "usatne %[ne_result], #8, %[x]\n"
                     "ssateq %[eq_result], #8, %[x], asr #1\n"
                     "mrs %[f], APSR\n"
                     : [ne_result] "+&r"(ne_result), [eq_result] "+&r"(eq_result), [f] "=&r"(flags)
                     : [x] "r"(x), [in] "r"(flags_in)
                     : "cc");
    *ne = ne_result;
    *eq = eq_result;
    return flags;
}
static bool saturate_conditionals(unsigned (*fn)(int, unsigned, int *, int *)) {
    int ne = 0, eq = 0;
    unsigned flags = fn(1000, 0, &ne, &eq) & 0xF8000000u; // Z clear: usatne saturates to 255
    bool z_clear = ne == 255 && eq == -7 && flags == 0x08000000u;
    flags = fn(1000, 0x40000000u, &ne, &eq) & 0xF8000000u; // Z set: ssateq saturates 500 to 127
    bool z_set = ne == -7 && eq == 127 && flags == 0x48000000u;
    flags = fn(100, 0, &ne, &eq) & 0xF8000000u; // in range: no Q
    bool in_range = ne == 100 && eq == -7 && flags == 0;
    return z_clear && z_set && in_range;
}

// ASR #32 exists only in ARM code (Thumb's ASR #0 is the halfword form).
SATURATE_FN(arm, usat_asr32, "usat %[result_value], #8, %[x], asr #32")
SATURATE_FN(arm, ssat_asr32, "ssat %[result_value], #2, %[x], asr #32")
static bool saturates_asr32_arm(void) {
    static const SaturateCase cases[] = {{usat_asr32_arm, 8, false, false, true, 32, "usat #8, asr #32"},
                                         {ssat_asr32_arm, 2, true, false, true, 32, "ssat #2, asr #32"}};
    return saturate_cases(cases, sizeof cases / sizeof *cases, "arm");
}

#define SATURATE_TESTS(mode)                                                                         \
    USAT_FN(mode, 0) SATURATE_WIDTHS_1_15(USAT_FN, mode) SATURATE_WIDTHS_16_31(USAT_FN, mode)        \
    SATURATE_WIDTHS_1_15(SSAT_FN, mode) SATURATE_WIDTHS_16_31(SSAT_FN, mode) SSAT_FN(mode, 32)       \
    USAT16_FN(mode, 0) SATURATE_WIDTHS_1_15(USAT16_FN, mode)                                         \
    SATURATE_WIDTHS_1_15(SSAT16_FN, mode) SSAT16_FN(mode, 16)                                        \
    SATURATE_FN(mode, usat_lsl1, "usat %[result_value], #8, %[x], lsl #1")                                     \
    SATURATE_FN(mode, usat_lsl16, "usat %[result_value], #0, %[x], lsl #16")                                   \
    SATURATE_FN(mode, usat_lsl31, "usat %[result_value], #31, %[x], lsl #31")                                  \
    SATURATE_FN(mode, usat_asr1, "usat %[result_value], #8, %[x], asr #1")                                     \
    SATURATE_FN(mode, usat_asr31, "usat %[result_value], #4, %[x], asr #31")                                   \
    SATURATE_FN(mode, ssat_lsl4, "ssat %[result_value], #16, %[x], lsl #4")                                    \
    SATURATE_FN(mode, ssat_lsl31, "ssat %[result_value], #32, %[x], lsl #31")                                  \
    SATURATE_FN(mode, ssat_asr8, "ssat %[result_value], #8, %[x], asr #8")                                     \
    SATURATE_FN(mode, ssat_asr31, "ssat %[result_value], #1, %[x], asr #31")                                   \
    /* Rd = Rn: usat r, #5, r then ssat r, #8, r, lsl #1 */                                          \
    __attribute__((target(#mode), noinline)) static int saturate_in_place_##mode(int x) {           \
        __asm__ volatile("usat %0, #5, %0\n"                                                        \
                         "sub %0, %0, #40\n"                                                        \
                         "ssat %0, #8, %0, lsl #1\n"                                                \
                         : "+r"(x)                                                                   \
                         :                                                                           \
                         : "cc");                                                                    \
        return x;                                                                                    \
    }                                                                                                \
    static bool saturates_##mode(void) {                                                             \
        static const SaturateCase cases[] = {                                                        \
            USAT_CASE(mode, 0) SATURATE_WIDTHS_1_15(USAT_CASE, mode) SATURATE_WIDTHS_16_31(USAT_CASE, mode) \
            SATURATE_WIDTHS_1_15(SSAT_CASE, mode) SATURATE_WIDTHS_16_31(SSAT_CASE, mode) SSAT_CASE(mode, 32) \
            USAT16_CASE(mode, 0) SATURATE_WIDTHS_1_15(USAT16_CASE, mode)                             \
            SATURATE_WIDTHS_1_15(SSAT16_CASE, mode) SSAT16_CASE(mode, 16)                            \
            {usat_lsl1_##mode, 8, false, false, false, 1, "usat #8, lsl #1"},                        \
            {usat_lsl16_##mode, 0, false, false, false, 16, "usat #0, lsl #16"},                     \
            {usat_lsl31_##mode, 31, false, false, false, 31, "usat #31, lsl #31"},                   \
            {usat_asr1_##mode, 8, false, false, true, 1, "usat #8, asr #1"},                         \
            {usat_asr31_##mode, 4, false, false, true, 31, "usat #4, asr #31"},                      \
            {ssat_lsl4_##mode, 16, true, false, false, 4, "ssat #16, lsl #4"},                       \
            {ssat_lsl31_##mode, 32, true, false, false, 31, "ssat #32, lsl #31"},                    \
            {ssat_asr8_##mode, 8, true, false, true, 8, "ssat #8, asr #8"},                          \
            {ssat_asr31_##mode, 1, true, false, true, 31, "ssat #1, asr #31"},                       \
        };                                                                                           \
        return saturate_cases(cases, sizeof cases / sizeof *cases, #mode) &&                         \
               saturate_conditionals(saturate_conditional_##mode) && saturate_in_place_##mode(100) == -18 && \
               saturate_in_place_##mode(-3) == -80;                                                  \
    }
SATURATE_TESTS(arm)
SATURATE_TESTS(thumb)

// What neon_permutes_* must produce from the bytes 0..31 (see the instructions there).
static void neon_permute_expected(unsigned char *want) {
    unsigned char *w = want;
    for (int i = 0; i < 16; i++) *w++ = (unsigned char)(4 + i);                       // vext.32 #1
    static const int rev[4] = {1, 0, 3, 2};                                              // vrev64.32
    for (int word = 0; word < 4; word++)
        for (int byte_index = 0; byte_index < 4; byte_index++) *w++ = (unsigned char)(rev[word] * 4 + byte_index);
    static const int trn[8] = {0, 4, 2, 6, 1, 5, 3, 7};                                  // vtrn.32
    for (int word = 0; word < 8; word++)
        for (int byte_index = 0; byte_index < 4; byte_index++) *w++ = (unsigned char)(trn[word] * 4 + byte_index);
    for (int half = 0; half < 8; half++) {                                               // vzip.16
        int from = (half % 2 == 0 ? 0 : 16) + (half / 2) * 2;
        w[half * 2] = (unsigned char)from;
        w[half * 2 + 1] = (unsigned char)(from + 1);
        int high = (half % 2 == 0 ? 8 : 24) + (half / 2) * 2;
        w[16 + half * 2] = (unsigned char)high;
        w[16 + half * 2 + 1] = (unsigned char)(high + 1);
    }
    w += 32;
    for (int i = 0; i < 8; i++) *w++ = (unsigned char)(2 * i);                           // vuzp.8 even
    for (int i = 0; i < 8; i++) *w++ = (unsigned char)(2 * i + 1);                       // vuzp.8 odd
    for (int i = 0; i < 4; i++) { *w++ = 14; *w++ = 15; }                                // vdup.16 d17[3]
    for (int i = 0; i < 4; i++) {                                                        // vneg.s16
        unsigned short value = (unsigned short)(0 - ((2 * i) | ((2 * i + 1) << 8)));
        *w++ = (unsigned char)value;
        *w++ = (unsigned char)(value >> 8);
    }
    for (int i = 0; i < 8; i++) *w++ = (unsigned char)(i == 3 || i == 7 ? i ^ 0x80 : i); // vneg.f32 (after vswp)
    for (int i = 0; i < 8; i++) *w++ = (unsigned char)~i;                                // vmvn (after vswp)
}

// NEON lanes, widening, conversions and immediates (the translator must match Unicorn).
#define NEON_TESTS(mode)                                                                             \
    __attribute__((target(#mode), noinline)) static void neon_lanes_##mode(unsigned a, unsigned b, const unsigned short *p, unsigned *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vmov.i32 d20, #0\n"                                                        \
                         "vmov.i32 d21, #0\n"                                                        \
                         "vmov.16 d20[0], %[a]\n"                                                    \
                         "vmov.16 d20[1], %[b]\n"                                                    \
                         "vld1.16 {d20[2]}, [%[p]]\n"                                                \
                         "add %[p], %[p], #2\n"                                                      \
                         "vld1.16 {d20[3]}, [%[p]]!\n"                                               \
                         "vmov.8 d21[5], %[a]\n"                                                     \
                         "vld1.8 {d21[1]}, [%[p]]\n"                                                 \
                         "vst1.32 {d20, d21}, [%[out]]\n"                                            \
                         : [p] "+r"(p)                                                               \
                         : [a] "r"(a), [b] "r"(b), [out] "r"(out)                                    \
                         : "d20", "d21", "memory");                                                  \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static void neon_to_core_##mode(unsigned lo, unsigned hi, int *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vmov d21, %[lo], %[hi]\n"                                                  \
                         "vmov.s16 %[lo], d21[1]\n"                                                  \
                         "str %[lo], [%[out]]\n"                                                     \
                         "vmov.u16 %[lo], d21[3]\n"                                                  \
                         "str %[lo], [%[out], #4]\n"                                                 \
                         "vmov.s8 %[lo], d21[2]\n"                                                   \
                         "str %[lo], [%[out], #8]\n"                                                 \
                         "vmov.u8 %[lo], d21[7]\n"                                                   \
                         "str %[lo], [%[out], #12]\n"                                                \
                         "vmov.32 %[lo], d21[1]\n"                                                   \
                         "str %[lo], [%[out], #16]\n"                                                \
                         : [lo] "+r"(lo)                                                             \
                         : [hi] "r"(hi), [out] "r"(out)                                              \
                         : "d21", "memory");                                                         \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static void neon_widen_##mode(const short *in, float *scaled, unsigned *wide) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.16 {d18}, [%[in]]\n"                                                  \
                         "vmovl.s16 q10, d18\n"                                                      \
                         "vmovl.u16 q11, d18\n"                                                      \
                         "vst1.32 {d22, d23}, [%[wide]]\n"                                           \
                         "vcvt.f32.s32 q10, q10\n"                                                   \
                         "vmov.i32 q8, #0x38000000\n"                                                \
                         "vmul.f32 q10, q10, q8\n"                                                   \
                         "vst1.32 {d20, d21}, [%[scaled]]\n"                                         \
                         :                                                                           \
                         : [in] "r"(in), [scaled] "r"(scaled), [wide] "r"(wide)                      \
                         : "d16", "d17", "d18", "d20", "d21", "d22", "d23", "memory");               \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static void neon_float_##mode(const float *in, unsigned *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.32 {d16, d17}, [%[in]]\n"                                             \
                         "vcvt.s32.f32 q9, q8\n"                                                     \
                         "vst1.32 {d18, d19}, [%[out]]!\n"                                           \
                         "vcvt.u32.f32 q9, q8\n"                                                     \
                         "vst1.32 {d18, d19}, [%[out]]!\n"                                           \
                         "vmov.f32 q10, #0.5\n"                                                      \
                         "vmax.f32 q11, q8, q10\n"                                                   \
                         "vst1.32 {d22, d23}, [%[out]]!\n"                                           \
                         "vmin.f32 d22, d16, d20\n"                                                  \
                         "vst1.32 {d22}, [%[out]]\n"                                                 \
                         : [out] "+r"(out)                                                           \
                         : [in] "r"(in)                                                              \
                         : "d16", "d17", "d18", "d19", "d20", "d21", "d22", "d23", "memory");        \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static void neon_immediates_##mode(const unsigned short *h, unsigned *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vmvn.i32 d24, #0xff00\n"                                                   \
                         "vbic.i32 d24, #0xff\n"                                                     \
                         "vmov.i64 d25, #0xff00ff0000ff00ff\n"                                       \
                         "vorr.i16 d25, #0x100\n"                                                    \
                         "vld1.16 {d26[]}, [%[h]]\n"                                                 \
                         "vshll.s16 q14, d26, #3\n"                                                  \
                         "vst1.32 {d24, d25}, [%[out]]!\n"                                           \
                         "vst1.32 {d26}, [%[out]]!\n"                                                \
                         "vst1.32 {d28, d29}, [%[out]]\n"                                            \
                         : [out] "+r"(out)                                                           \
                         : [h] "r"(h)                                                                \
                         : "d24", "d25", "d26", "d28", "d29", "memory");                             \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static void neon_permutes_##mode(const unsigned char *in, unsigned char *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.8 {d16, d17, d18, d19}, [%[in]]\n"                                    \
                         "vext.32 q10, q8, q9, #1\n"                                                 \
                         "vrev64.32 q11, q8\n"                                                       \
                         "vorr q12, q8, q8\n"                                                        \
                         "vorr q13, q9, q9\n"                                                        \
                         "vtrn.32 q12, q13\n"                                                        \
                         "vorr q14, q8, q8\n"                                                        \
                         "vorr q15, q9, q9\n"                                                        \
                         "vzip.16 q14, q15\n"                                                        \
                         "vst1.8 {d20, d21, d22, d23}, [%[out]]!\n"                                  \
                         "vst1.8 {d24, d25, d26, d27}, [%[out]]!\n"                                  \
                         "vst1.8 {d28, d29, d30, d31}, [%[out]]!\n"                                  \
                         "vorr d4, d16, d16\n"                                                       \
                         "vorr d5, d17, d17\n"                                                       \
                         "vuzp.8 d4, d5\n"                                                           \
                         "vdup.16 d6, d17[3]\n"                                                      \
                         "vneg.s16 d7, d16\n"                                                        \
                         "vmvn d2, d16\n"                                                            \
                         "vneg.f32 d3, d16\n"                                                        \
                         "vswp d2, d3\n"                                                             \
                         "vst1.8 {d4, d5, d6, d7}, [%[out]]!\n"                                      \
                         "vst1.8 {d2, d3}, [%[out]]\n"                                               \
                         : [out] "+r"(out)                                                           \
                         : [in] "r"(in)                                                              \
                         : "d2", "d3", "d4", "d5", "d6", "d7", "d16", "d17", "d18", "d19", "d20",   \
                           "d21", "d22", "d23", "d24", "d25", "d26", "d27", "d28", "d29", "d30",    \
                           "d31", "memory");                                                         \
    }                                                                                                \
    static bool neon_extras_##mode(void) {                                                           \
        static const unsigned short halves[3] = {0x1111, 0x2222, 0x3344};                            \
        unsigned lanes[4];                                                                           \
        neon_lanes_##mode(0x1234ABCD, 0x5678, halves, lanes);                                         \
        bool lanes_ok = lanes[0] == 0x5678ABCD && lanes[1] == 0x22221111 && lanes[2] == 0x4400 &&     \
                        lanes[3] == 0xCD00;                                                          \
        int core[5];                                                                                 \
        neon_to_core_##mode(0x9ABC8001, 0xF0E1D2C3, core);                                           \
        bool core_ok = core[0] == -25924 && core[1] == 61665 && core[2] == -68 && core[3] == 240 &&  \
                       (unsigned)core[4] == 0xF0E1D2C3;                                              \
        static const short in[4] = {-2, 3, 32767, -32768};                                           \
        float scaled[4];                                                                             \
        unsigned wide[4];                                                                            \
        neon_widen_##mode(in, scaled, wide);                                                          \
        bool widen_ok = wide[0] == 0xFFFE && wide[1] == 3 && wide[2] == 0x7FFF && wide[3] == 0x8000 && \
                        scaled[0] == -2 / 32768.0f && scaled[1] == 3 / 32768.0f &&                   \
                        scaled[2] == 32767 / 32768.0f && scaled[3] == -1.0f;                          \
        static const float floats[4] = {-1.5f, 2.7f, 3e9f, -0.0f};                                    \
        unsigned converted[14];                                                                      \
        neon_float_##mode(floats, converted);                                                         \
        const float half = 0.5f, low = -1.5f, mid = 2.7f, huge = 3e9f;                               \
        unsigned half_bits, low_bits, mid_bits, huge_bits;                                           \
        memcpy(&half_bits, &half, 4);                                                                \
        memcpy(&low_bits, &low, 4);                                                                  \
        memcpy(&mid_bits, &mid, 4);                                                                  \
        memcpy(&huge_bits, &huge, 4);                                                                \
        const unsigned want[14] = {(unsigned)-1, 2, 0x7FFFFFFF, 0, 0, 2, 3000000000u, 0,             \
                                   half_bits, mid_bits, huge_bits, half_bits, low_bits, half_bits};  \
        bool float_ok = memcmp(converted, want, sizeof want) == 0;                                   \
        static const unsigned short minus_five = 0xFFFB;                                             \
        unsigned imm[8];                                                                             \
        neon_immediates_##mode(&minus_five, imm);                                                     \
        bool imm_ok = imm[0] == 0xFFFF0000 && imm[1] == 0xFFFF0000 && imm[2] == 0x01FF01FF &&         \
                      imm[3] == 0xFF00FF00 && imm[4] == 0xFFFBFFFB && imm[5] == 0xFFFBFFFB &&          \
                      imm[6] == (unsigned)-40 && imm[7] == (unsigned)-40;                            \
        unsigned char block[32], permuted[160], permute_want[160];                                   \
        for (int i = 0; i < 32; i++) block[i] = (unsigned char)i;                                    \
        neon_permutes_##mode(block, permuted);                                                       \
        neon_permute_expected(permute_want);                                                         \
        bool permute_ok = memcmp(permuted, permute_want, sizeof permuted) == 0;                      \
        if (!permute_ok)                                                                             \
            for (int i = 0; i < 160; i++)                                                            \
                if (permuted[i] != permute_want[i]) {                                                \
                    __android_log_print(ANDROID_LOG_INFO, TAG, #mode " permute byte %d: %d want %d", i, permuted[i], permute_want[i]); \
                    break;                                                                           \
                }                                                                                    \
        imm_ok = imm_ok && permute_ok;                                                               \
        if (!(lanes_ok && core_ok && widen_ok && float_ok && imm_ok))                                \
            __android_log_print(ANDROID_LOG_INFO, TAG, #mode " neon: lanes %d core %d widen %d float %d imm %d", \
                                lanes_ok, core_ok, widen_ok, float_ok, imm_ok);                      \
        return lanes_ok && core_ok && widen_ok && float_ok && imm_ok;                                \
    }
NEON_TESTS(arm)
NEON_TESTS(thumb)

// 64-bit lanes in D registers: VSHL/VRSHL/VQSHL by register, VQADD/VQSUB, VADD/VSUB.
// ARM64 has no 2-lane-of-64 "vector" form on 64 bits, only the scalar one (Unicorn's
// back end used the reserved vector form and the phone stopped with SIGILL: AC Pirates).
#define NEON_D64_TESTS(mode)                                                                         \
    __attribute__((target(#mode), noinline)) static void neon_d64_##mode(const unsigned long long *in, unsigned long long *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.64 {d16, d17, d18, d19}, [%[in]]\n"                                   \
                         "vshl.u64 d20, d16, d18\n"                                                  \
                         "vshl.s64 d21, d16, d18\n"                                                  \
                         "vshl.u64 d22, d16, d19\n"                                                  \
                         "vrshl.s64 d23, d16, d18\n"                                                 \
                         "vqshl.u64 d24, d16, d19\n"                                                 \
                         "vqadd.s64 d25, d16, d16\n"                                                 \
                         "vqadd.u64 d26, d16, d16\n"                                                 \
                         "vqsub.s64 d27, d16, d17\n"                                                 \
                         "vadd.i64 d28, d16, d17\n"                                                  \
                         "vsub.i64 d29, d17, d16\n"                                                  \
                         "vst1.64 {d20, d21, d22, d23}, [%[out]]!\n"                                 \
                         "vst1.64 {d24, d25, d26, d27}, [%[out]]!\n"                                 \
                         "vst1.64 {d28, d29}, [%[out]]\n"                                            \
                         : [out] "+r"(out)                                                           \
                         : [in] "r"(in)                                                              \
                         : "d16", "d17", "d18", "d19", "d20", "d21", "d22", "d23", "d24", "d25",    \
                           "d26", "d27", "d28", "d29", "memory");                                    \
    }                                                                                                \
    static bool neon_d64_ok_##mode(void) {                                                           \
        static const unsigned long long in[4] = {0x8000000000000128ull, 0x7FFFFFFFFFFFFFF0ull,       \
                                                 (unsigned long long)-4, 8};                         \
        static const unsigned long long want[10] = {                                                 \
            0x0800000000000012ull, 0xF800000000000012ull, 0x0000000000012800ull, 0xF800000000000013ull, \
            0xFFFFFFFFFFFFFFFFull, 0x8000000000000000ull, 0xFFFFFFFFFFFFFFFFull, 0x8000000000000000ull, \
            0x0000000000000118ull, 0xFFFFFFFFFFFFFEC8ull};                                           \
        unsigned long long got[10];                                                                  \
        neon_d64_##mode(in, got);                                                                    \
        for (int i = 0; i < 10; i++)                                                                 \
            if (got[i] != want[i]) {                                                                 \
                __android_log_print(ANDROID_LOG_INFO, TAG, #mode " neon d64 result %d: %llx want %llx", i, got[i], want[i]); \
                return false;                                                                        \
            }                                                                                        \
        return true;                                                                                 \
    }
NEON_D64_TESTS(arm)
NEON_D64_TESTS(thumb)

// VCVT between float and fixed point (VFP, in place) and VSHLL by the whole element size
// (Assassin's Creed Pirates; the translator handed both to Unicorn).
#define FIXED_TESTS(mode)                                                                            \
    __attribute__((target(#mode), noinline)) static void vfp_fixed_##mode(const float *f, const double *dbl, unsigned i, unsigned h, unsigned *out) { \
        __asm__ volatile(".fpu neon-vfpv4\n"                                                         \
                         "vldr s0, [%[f]]\n"                                                         \
                         "vcvt.s32.f32 s0, s0, #16\n"                                                \
                         "vldr s1, [%[f], #4]\n"                                                     \
                         "vcvt.s32.f32 s1, s1, #1\n"                                                 \
                         "vldr s2, [%[f], #8]\n"                                                     \
                         "vcvt.u32.f32 s2, s2, #1\n"                                                 \
                         "vmov s3, %[i]\n"                                                           \
                         "vcvt.f32.s32 s3, s3, #16\n"                                                \
                         "vmov s4, %[h]\n"                                                           \
                         "vcvt.f32.s16 s4, s4, #8\n"                                                 \
                         "vmov s5, %[h]\n"                                                           \
                         "vcvt.f32.u16 s5, s5, #8\n"                                                 \
                         "vldr d3, [%[dbl]]\n"                                                       \
                         "vcvt.s32.f64 d3, d3, #4\n"                                                 \
                         "vmov d4, %[i], %[h]\n"                                                     \
                         "vcvt.f64.u32 d4, d4, #16\n"                                                \
                         "vldr s10, [%[f], #12]\n"                                                   \
                         "vcvt.u32.f32 s10, s10, #32\n"                                              \
                         "vstmia %[out], {s0-s10}\n"                                                 \
                         :                                                                           \
                         : [f] "r"(f), [dbl] "r"(dbl), [i] "r"(i), [h] "r"(h), [out] "r"(out)        \
                         : "d0", "d1", "d2", "d3", "d4", "d5", "memory");                            \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static void neon_shll_##mode(const unsigned char *in, unsigned char *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.8 {d16}, [%[in]]\n"                                                   \
                         "vshll.i8 q9, d16, #8\n"                                                    \
                         "vshll.i16 q10, d16, #16\n"                                                 \
                         "vshll.i32 q11, d16, #32\n"                                                 \
                         "vst1.8 {d18, d19, d20, d21}, [%[out]]!\n"                                  \
                         "vst1.8 {d22, d23}, [%[out]]\n"                                             \
                         : [out] "+r"(out)                                                           \
                         : [in] "r"(in)                                                              \
                         : "d16", "d18", "d19", "d20", "d21", "d22", "d23", "memory");               \
    }                                                                                                \
    static bool fixed_ok_##mode(void) {                                                              \
        static const float float_values[4] = {2.75f, -1.5f, 3e9f, 0.25f};                                       \
        static const double dbl[1] = {-2.5};                                                         \
        unsigned got[11];                                                                            \
        vfp_fixed_##mode(float_values, dbl, 0x00030000, 0xFFFF8000, got);                                       \
        static const unsigned want[11] = {180224, (unsigned)-3, 0xFFFFFFFF, 0x40400000, 0xC3000000,    \
                                          0x43000000, 0xFFFFFFD8, 0xFFFFFFFF, 0, 0x40080000, 0x40000000}; \
        for (int lane = 0; lane < 11; lane++)                                                                 \
            if (got[lane] != want[lane]) {                                                                 \
                __android_log_print(ANDROID_LOG_INFO, TAG, #mode " vcvt fixed %d: %x want %x", lane, got[lane], want[lane]); \
                return false;                                                                        \
            }                                                                                        \
        static const unsigned char in[8] = {0x81, 0x02, 0xFF, 0x40, 0x7F, 0x80, 0x01, 0xC3};        \
        unsigned char wide[48];                                                                      \
        neon_shll_##mode(in, wide);                                                                  \
        unsigned short h8[8];                                                                        \
        unsigned w16[4];                                                                             \
        unsigned long long d32[2];                                                                   \
        memcpy(h8, wide, 16);                                                                        \
        memcpy(w16, wide + 16, 16);                                                                  \
        memcpy(d32, wide + 32, 16);                                                                  \
        for (int lane = 0; lane < 8; lane++)                                                                  \
            if (h8[lane] != (unsigned short)(in[lane] << 8)) {                                             \
                __android_log_print(ANDROID_LOG_INFO, TAG, #mode " vshll.i8 lane %d: %x", lane, h8[lane]);  \
                return false;                                                                        \
            }                                                                                        \
        for (int lane = 0; lane < 4; lane++) {                                                                \
            unsigned short half = (unsigned short)(in[2 * lane] | in[2 * lane + 1] << 8);                  \
            if (w16[lane] != (unsigned)half << 16) {                                                    \
                __android_log_print(ANDROID_LOG_INFO, TAG, #mode " vshll.i16 lane %d: %x", lane, w16[lane]); \
                return false;                                                                        \
            }                                                                                        \
        }                                                                                            \
        for (int lane = 0; lane < 2; lane++) {                                                                \
            unsigned word;                                                                           \
            memcpy(&word, in + 4 * lane, 4);                                                            \
            if (d32[lane] != (unsigned long long)word << 32) {                                          \
                __android_log_print(ANDROID_LOG_INFO, TAG, #mode " vshll.i32 lane %d: %llx", lane, d32[lane]); \
                return false;                                                                        \
            }                                                                                        \
        }                                                                                            \
        return true;                                                                                 \
    }
FIXED_TESTS(arm)
FIXED_TESTS(thumb)

// Card Wars: LDREXD/STREX inside an IT block (Thumb), VMUL/VMLA/VMLS by a scalar (integer), and
// Mono's context restores, LDM of every register and LDM SP with SP and PC in the list (ARM).
__attribute__((target("thumb"), noinline)) static void exclusive_in_it(unsigned long long *p, unsigned *word, int take, unsigned *out) {
    __asm__ volatile("mov r2, #0\n"
                     "mov r3, #0\n"
                     "cmp %[take], #0\n"
                     "ite ne\n"
                     "ldrexdne r2, r3, [%[p]]\n"
                     "moveq r2, #5\n"
                     "clrex\n"
                     "str r2, [%[out]]\n"
                     "str r3, [%[out], #4]\n"
                     "1: ldrex r2, [%[word]]\n"
                     "add r2, r2, #1\n"
                     "mov r3, #1\n"
                     "cmp %[take], #0\n"
                     "it ne\n"
                     "strexne r3, r2, [%[word]]\n"
                     "cmp %[take], #0\n"
                     "it ne\n"
                     "cmpne r3, #0\n"
                     "bne 1b\n"
                     "clrex\n"
                     "str r3, [%[out], #8]\n"
                     :
                     : [p] "r"(p), [word] "r"(word), [take] "r"(take), [out] "r"(out)
                     : "r2", "r3", "cc", "memory");
}
#define SCALAR_TESTS(mode)                                                                           \
    __attribute__((target(#mode), noinline)) static void neon_int_scalar_##mode(const unsigned *in, unsigned *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.32 {d0, d1, d2, d3}, [%[in]]\n"                                       \
                         "vmov.i32 q3, #0\n"                                                         \
                         "vmul.i32 q10, q0, d3[1]\n"                                                 \
                         "vmov q11, q0\n"                                                            \
                         "vmla.i32 q11, q1, d0[0]\n"                                                 \
                         "vmov d24, d1\n"                                                            \
                         "vmls.i32 d24, d2, d3[0]\n"                                                 \
                         "vmov d25, d0\n"                                                            \
                         "vmla.i16 d25, d1, d7[3]\n"                                                 \
                         "vmul.i16 q13, q1, d6[1]\n"                                                 \
                         "vst1.32 {d20, d21, d22, d23}, [%[out]]!\n"                                 \
                         "vst1.32 {d24, d25, d26, d27}, [%[out]]\n"                                  \
                         : [out] "+r"(out)                                                           \
                         : [in] "r"(in)                                                              \
                         : "d0", "d1", "d2", "d3", "d6", "d7", "d20", "d21", "d22", "d23", "d24",   \
                           "d25", "d26", "d27", "memory");                                           \
    }
SCALAR_TESTS(arm)
SCALAR_TESTS(thumb)
// r0 = frame of r0-r15 values (r1 slot gets `out`, sp and pc slots are filled in), r1 = out.
extern "C" __attribute__((target("arm"), naked, noinline)) void ldm_every_register(unsigned *frame, unsigned *out) {
    __asm__ volatile("push {r4-r11, lr}\n"
                     "str sp, [r0, #52]\n"
                     "adr r2, 1f\n"
                     "str r2, [r0, #60]\n"
                     "str r1, [r0, #4]\n"
                     "mov r12, r0\n"
                     ".word 0xe89cffff\n" // ldm r12, {r0-r15}
                     "1: stm r1, {r0, r2-r12, lr}\n"
                     "pop {r4-r11, pc}\n");
}
// r0 = frame of r4-r11 values (sp and pc slots are filled in), r1 = out.
extern "C" __attribute__((target("arm"), naked, noinline)) void ldm_sp_and_pc(unsigned *frame, unsigned *out) {
    __asm__ volatile("push {r4-r11, lr}\n"
                     "str sp, [r0, #32]\n"
                     "adr r2, 2f\n"
                     "str r2, [r0, #36]\n"
                     "mov sp, r0\n"
                     ".word 0xe89daff0\n" // ldmia sp, {r4-r11, sp, pc}
                     "2: stm r1, {r4-r11}\n"
                     "pop {r4-r11, pc}\n");
}
// MSR APSR_nzcvq / APSR_g and MRS APSR (Puzzle Craft 2 saves and restores the flags around calls).
#define APSR_TESTS(mode)                                                                             \
    __attribute__((target(#mode), noinline)) static void apsr_round_trip_##mode(unsigned in, unsigned *out) { \
        __asm__ volatile("msr APSR_nzcvqg, %[in]\n"                                                  \
                         "mrs r2, APSR\n"                                                            \
                         "str r2, [%[out]]\n"                                                        \
                         "msr APSR_g, %[zero]\n"                                                     \
                         "mrs r2, APSR\n"                                                            \
                         "str r2, [%[out], #4]\n"                                                    \
                         "msr APSR_nzcvq, %[zero]\n"                                                 \
                         "mrs r2, APSR\n"                                                            \
                         "str r2, [%[out], #8]\n"                                                    \
                         "msr APSR_g, %[in]\n"                                                       \
                         "cmp %[in], %[in]\n"                                                        \
                         "mrs r2, APSR\n"                                                            \
                         "str r2, [%[out], #12]\n"                                                   \
                         :                                                                           \
                         : [in] "r"(in), [zero] "r"(0), [out] "r"(out)                               \
                         : "r2", "cc", "memory");                                                    \
    }
APSR_TESTS(arm)
APSR_TESTS(thumb)
static bool apsr_ok(void) {
    bool ok = true;
    for (int arm = 0; arm < 2; arm++) {
        unsigned got[4];
        if (arm) apsr_round_trip_arm(0xF80F0000, got); else apsr_round_trip_thumb(0xF80F0000, got);
        const unsigned flags = 0xF80F0000;
        ok &= (got[0] & flags) == 0xF80F0000 && (got[1] & flags) == 0xF8000000 && (got[2] & flags) == 0 &&
              (got[3] & flags) == 0x600F0000; // cmp equal: Z and C; GE back
        if (!ok) __android_log_print(ANDROID_LOG_INFO, TAG, "apsr (%s): %x %x %x %x", arm ? "arm" : "thumb", got[0], got[1], got[2], got[3]);
    }
    return ok;
}
// Angry Birds: VMULL/VMLAL/VMLSL/VQDMULL/VQDMULH by a scalar and VTBL/VTBX.
#define AB_TESTS(mode)                                                                               \
    __attribute__((target(#mode), noinline)) static void neon_long_scalar_##mode(const unsigned *in, unsigned long long *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.32 {d0, d1}, [%[in]]\n"                                               \
                         "vmull.u32 q8, d1, d0[1]\n"                                                 \
                         "vmov q9, q8\n"                                                             \
                         "vmlal.u32 q9, d0, d1[0]\n"                                                 \
                         "vmov q10, q8\n"                                                            \
                         "vmlsl.s32 q10, d0, d0[0]\n"                                                \
                         "vqdmull.s16 q11, d1, d0[3]\n"                                              \
                         "vqdmulh.s16 d24, d1, d0[2]\n"                                              \
                         "vst1.64 {d16, d17, d18, d19}, [%[out]]!\n"                                 \
                         "vst1.64 {d20, d21, d22, d23}, [%[out]]!\n"                                 \
                         "vst1.64 {d24}, [%[out]]\n"                                                 \
                         : [out] "+r"(out)                                                           \
                         : [in] "r"(in)                                                              \
                         : "d0", "d1", "d16", "d17", "d18", "d19", "d20", "d21", "d22", "d23", "d24", \
                           "memory");                                                                \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static void neon_table_##mode(const unsigned char *tab, const unsigned char *idx, unsigned char *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.8 {d0, d1, d2, d3}, [%[tab]]\n"                                       \
                         "vld1.8 {d4}, [%[idx]]\n"                                                   \
                         "vmov.i8 d5, #0xAA\n"                                                       \
                         "vtbl.8 d6, {d0}, d4\n"                                                     \
                         "vtbl.8 d7, {d0, d1}, d4\n"                                                 \
                         "vtbl.8 d16, {d1, d2, d3}, d4\n"                                            \
                         "vtbl.8 d17, {d0, d1, d2, d3}, d4\n"                                        \
                         "vmov d18, d5\n"                                                            \
                         "vtbx.8 d18, {d1}, d4\n"                                                    \
                         "vmov d19, d5\n"                                                            \
                         "vtbx.8 d19, {d1, d2, d3}, d4\n"                                            \
                         "vst1.8 {d6, d7}, [%[out]]!\n"                                              \
                         "vst1.8 {d16, d17, d18, d19}, [%[out]]\n"                                   \
                         : [out] "+r"(out)                                                           \
                         : [tab] "r"(tab), [idx] "r"(idx)                                            \
                         : "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "d16", "d17", "d18", "d19", \
                           "memory");                                                                \
    }
AB_TESTS(arm)
AB_TESTS(thumb)
static int sat32(long long value) { return value > 0x7FFFFFFFll ? 0x7FFFFFFF : value < -0x80000000ll ? (int)0x80000000 : (int)value; }
static short sat16(int value) { return value > 32767 ? 32767 : value < -32768 ? -32768 : (short)value; }
static bool angry_birds_extras(void) {
    static const unsigned in[4] = {0x9ABCDEF1, 0x8000F00D, 0xFFFFFFFF, 0x80008000};
    static const unsigned char idx[8] = {0, 7, 8, 15, 23, 24, 31, 200};
    unsigned char tab[32];
    for (int lane = 0; lane < 32; lane++) tab[lane] = (unsigned char)(0x40 + lane);
    unsigned long long w[9];
    w[0] = (unsigned long long)in[2] * in[1];
    w[1] = (unsigned long long)in[3] * in[1];
    w[2] = w[0] + (unsigned long long)in[0] * in[2];
    w[3] = w[1] + (unsigned long long)in[1] * in[2];
    w[4] = w[0] - (unsigned long long)((long long)(int)in[0] * (int)in[0]);
    w[5] = w[1] - (unsigned long long)((long long)(int)in[1] * (int)in[0]);
    short h[4] = {(short)in[2], (short)(in[2] >> 16), (short)in[3], (short)(in[3] >> 16)};
    short top = (short)(in[1] >> 16), low = (short)in[1];
    unsigned q[4];
    for (int lane = 0; lane < 4; lane++) q[lane] = (unsigned)sat32(2ll * h[lane] * top);
    memcpy(&w[6], q, 16);
    unsigned short m[4];
    for (int lane = 0; lane < 4; lane++) m[lane] = (unsigned short)sat16((int)((2ll * h[lane] * low) >> 16));
    memcpy(&w[8], m, 8);
    bool ok = true;
    for (int arm = 0; arm < 2; arm++) {
        unsigned long long got[9];
        if (arm) neon_long_scalar_arm(in, got); else neon_long_scalar_thumb(in, got);
        for (int lane = 0; lane < 9; lane++)
            if (got[lane] != w[lane]) {
                __android_log_print(ANDROID_LOG_INFO, TAG, "long by scalar (%s) %d: %llx want %llx", arm ? "arm" : "thumb", lane, got[lane], w[lane]);
                ok = false;
            }
        unsigned char t[48];
        if (arm) neon_table_arm(tab, idx, t); else neon_table_thumb(tab, idx, t);
        // (first table register, count, extend) for d6, d7, d16, d17, d18, d19.
        static const int forms[6][3] = {{0, 1, 0}, {0, 2, 0}, {1, 3, 0}, {0, 4, 0}, {1, 1, 1}, {1, 3, 1}};
        for (int form = 0; form < 6; form++)
            for (int lane = 0; lane < 8; lane++) {
                int first = forms[form][0], count = forms[form][1];
                unsigned char want = idx[lane] < 8 * count ? tab[8 * first + idx[lane]] : forms[form][2] ? 0xAA : 0;
                if (t[8 * form + lane] != want) {
                    __android_log_print(ANDROID_LOG_INFO, TAG, "vtbl (%s) form %d byte %d: %x want %x", arm ? "arm" : "thumb", form, lane, t[8 * form + lane], want);
                    ok = false;
                }
            }
    }
    return ok;
}
static bool card_wars_extras(void) {
    unsigned long long pair = 0x1122334455667788ull;
    unsigned word = 41, got[3];
    exclusive_in_it(&pair, &word, 1, got);
    bool taken = got[0] == 0x55667788 && got[1] == 0x11223344 && got[2] == 0 && word == 42;
    exclusive_in_it(&pair, &word, 0, got);
    bool skipped = got[0] == 5 && got[1] == 0 && got[2] == 1 && word == 42;
    unsigned in[8] = {3, 0xFFFFFFFF, 5, 0x00020001, 7, 11, 13, 1000};
    bool scalar = true;
    for (int arm = 0; arm < 2; arm++) {
        unsigned r[16];
        if (arm) neon_int_scalar_arm(in, r); else neon_int_scalar_thumb(in, r);
        // q0 = in[0..3], q1 = in[4..7]; d3[1] = 1000, d0[0] = 3, d3[0] = 13.
        for (int lane = 0; lane < 4; lane++) scalar &= r[lane] == in[lane] * 1000u;
        for (int lane = 0; lane < 4; lane++) scalar &= r[4 + lane] == in[lane] + in[4 + lane] * 3u;
        for (int lane = 0; lane < 2; lane++) scalar &= r[8 + lane] == in[2 + lane] - in[4 + lane] * 13u;
        // d6 and d7 are zero: the 16-bit forms add / give nothing.
        scalar &= r[10] == in[0] && r[11] == in[1] && r[12] == 0 && r[13] == 0 && r[14] == 0 && r[15] == 0;
        if (!scalar) __android_log_print(ANDROID_LOG_INFO, TAG, "integer by scalar (%s): %x %x %x %x %x", arm ? "arm" : "thumb", r[0], r[4], r[8], r[10], r[12]);
    }
    unsigned frame[16], out[13];
    for (int lane = 0; lane < 16; lane++) frame[lane] = 0x100 * (lane + 1);
    ldm_every_register(frame, out);
    bool every = out[0] == 0x100 && out[12] == 0xF00;
    for (int lane = 2; lane <= 12; lane++) every &= out[lane - 1] == 0x100u * (lane + 1);
    unsigned saved[10], rest[8];
    for (int lane = 0; lane < 8; lane++) saved[lane] = 0x40 + lane;
    ldm_sp_and_pc(saved, rest);
    bool sp_pc = true;
    for (int lane = 0; lane < 8; lane++) sp_pc &= rest[lane] == 0x40u + lane;
    if (!(taken && skipped && scalar && every && sp_pc))
        __android_log_print(ANDROID_LOG_INFO, TAG, "card wars extras: it-exclusive %d/%d scalar %d ldm-all %d ldm-sp %d", taken, skipped, scalar, every, sp_pc);
    return taken && skipped && scalar && every && sp_pc;
}

// Inputs d16-d21 for the shift and long/narrow tests (results worked out by hand per lane).
static const unsigned long long neon_shift_in[6] = {0x800000017FFFFFFFull, 0xFFFF000100F08000ull, 0x0123456789ABCDEFull,
                                                    0xFEDCBA9876543210ull, 0x807F01FF10203040ull, 0x3ull};
static const unsigned long long neon_shift_want[33] = {
    0xFFFFFFFF00000000ull, 0xFFFFFFFF00000000ull, // vshr.s32 q #31
    0x0FFF0000000F0800ull,                        // vshr.u16 d23 #4
    0xFFFF00000000FFFFull,                        // vshr.s16 #16
    0x89ABCDEF00000000ull,                        // vshl.i64 d25 #32
    0x00000002FFFFFFFEull, 0xFFFE000201E10000ull, // vshl.i32 q #1
    0x0222456789ABCE6Full,                        // vsra.u16 #8
    0xC000000140000000ull,                        // vrshr.s32 d23 #1
    0x0000000000000001ull,                        // vrshr.u64 #64
    0x0100000100000003ull,                        // vrsra.u8 #8
    0x0123456789ABCDEFull, 0xFEDCBA9876543210ull, // vsri.32 q #32 (unchanged)
    0xF0120456089A8CDEull,                        // vsri.16 d23 #4
    0x23456789ABCDEF10ull,                        // vsli.64 #8
    0x00F010F000000003ull,                        // vsli.8 d23 #4
    0x807F02FE2040607Full,                        // vqshl.s8 #1
    0x0000000201E00000ull,                        // vqshlu.s16 #1
    0xFFFFFFFFFFFFFFFFull,                        // vqshl.u64 d25 #1
    0x8091A2B544D5E6F7ull, 0xFF6D5D4D3C1A9908ull, // vrsra.s64 q #1
    0xFFFF00F080007FFFull,                        // vshrn.i32 #16
    0x0000018080008000ull,                        // vrshrn.i16 d23 #8
    0x80007FFF7FFF8000ull,                        // vqshrn.s32 #8
    0x00000000807F01FFull,                        // vqrshrn.u64 d23 #32
    0x000000000020FFFFull,                        // vqrshrun.s16 #4
    0x0000000001234567ull,                        // vqshrun.s64 d23 #32
    0xFF000FFFFF00FFFFull,                        // vqshrn.u16 #4
    0xC700000047000000ull, 0xBF7FFF0043708000ull, // vcvt.f32.s32 q #16
    0x000000000000F080ull,                        // vcvt.u32.f32 d25 #8
    0xFFFF000000010000ull, 0xFFFFFFFF000001E1ull, // vcvt.s32.f32 q #1
};
static const unsigned long long neon_long_want[34] = {
    0x01236367A1ABCDEFull, 0x7E5C39197654330Full, // vmlal.u8
    0xFEBA77B2814509CDull,                        // vaddhn.i16 d25
    0xFEDC7745812309ACull,                        // vraddhn.i32
    0x000000F0FFFF8003ull, 0xFFFFFFFF00000001ull, // vaddl.s16
    0x0133458789DBCE2Full, 0xFF5CBB177655330Full, // vaddw.u8
    0xFFFFFFFFF6543210ull, 0x000000007EDCBA9Aull, // vsubl.u32
    0x01134547897BCDAFull, 0xFF5CBA1976533211ull, // vsubw.s8
    0xFEDDBA9781234566ull,                        // vsubhn.i64 d23
    0xFFBB75B281450ACEull,                        // vrsubhn.i16
    0x001000200030003Dull, 0x0080007F00010001ull, // vabdl.s8
    0x8000756580004DEFull, 0xFFFF012400F13A97ull, // vabal.u16
    0x0000000000018000ull, 0x0000000000000000ull, // vmlsl.s16
    0xC4D5E6F7F6543211ull, 0xFF6E5D4C81234567ull, // vmull.s32
    0x0100040005001000ull, 0x4000155500015555ull, // vmull.p8
    0x006EEEC019080000ull, 0xFEDB01240000BA98ull, // vmull.u16 (odd d17, d19)
    0x80000002E2FC962Full, 0xFFFF000100F08000ull, // vmlal.s32
    0x0001C2007FFFFFFFull, 0x0000000200000002ull, // vqdmull.s16 (saturates)
    0x0123456A89ABCDE9ull, 0xFEDCBA9876543210ull, // vqdmlal.s32
    0x0123456789AECDEFull, 0xFEDCBA9876543210ull, // vqdmlsl.s16
};
// FPSCR.QC after each saturating instruction run alone (and after VSHR, which never sets it).
static const unsigned neon_qc_want[10] = {1, 1, 1, 1, 1, 0, 1, 0, 1, 0};

// Shifts by an immediate, three registers of different lengths and FPSCR.QC.
#define NEON_SHIFT_TESTS(mode)                                                                       \
    __attribute__((target(#mode), noinline)) static void neon_shifts_##mode(const unsigned long long *in, unsigned long long *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.64 {d16, d17, d18, d19}, [%[in]]!\n"                                  \
                         "vld1.64 {d20, d21}, [%[in]]\n"                                             \
                         "vshr.s32 q11, q8, #31\n"                                                   \
                         "vst1.64 {d22, d23}, [%[out]]!\n"                                           \
                         "vshr.u16 d23, d17, #4\n"                                                   \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vshr.s16 d22, d17, #16\n"                                                  \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vshl.i64 d25, d18, #32\n"                                                  \
                         "vst1.64 {d25}, [%[out]]!\n"                                                \
                         "vshl.i32 q12, q8, #1\n"                                                    \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vorr d22, d18, d18\n"                                                      \
                         "vsra.u16 d22, d17, #8\n"                                                   \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vrshr.s32 d23, d16, #1\n"                                                  \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vrshr.u64 d22, d19, #64\n"                                                 \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vorr d22, d21, d21\n"                                                      \
                         "vrsra.u8 d22, d20, #8\n"                                                   \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vorr q11, q9, q9\n"                                                        \
                         "vsri.32 q11, q8, #32\n"                                                    \
                         "vst1.64 {d22, d23}, [%[out]]!\n"                                           \
                         "vorr d23, d17, d17\n"                                                      \
                         "vsri.16 d23, d18, #4\n"                                                    \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vorr d22, d19, d19\n"                                                      \
                         "vsli.64 d22, d18, #8\n"                                                    \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vorr d23, d21, d21\n"                                                      \
                         "vsli.8 d23, d20, #4\n"                                                     \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vqshl.s8 d23, d20, #1\n"                                                   \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vqshlu.s16 d22, d17, #1\n"                                                 \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vqshl.u64 d25, d19, #1\n"                                                  \
                         "vst1.64 {d25}, [%[out]]!\n"                                                \
                         "vorr q12, q8, q8\n"                                                        \
                         "vrsra.s64 q12, q9, #1\n"                                                   \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vshrn.i32 d22, q8, #16\n"                                                  \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vrshrn.i16 d23, q8, #8\n"                                                  \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vqshrn.s32 d22, q9, #8\n"                                                  \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vqrshrn.u64 d23, q10, #32\n"                                               \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vqrshrun.s16 d22, q10, #4\n"                                               \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vqshrun.s64 d23, q9, #32\n"                                           \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vqshrn.u16 d22, q8, #4\n"                                                  \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vcvt.f32.s32 q11, q8, #16\n"                                               \
                         "vst1.64 {d22, d23}, [%[out]]!\n"                                           \
                         "vcvt.u32.f32 d25, d23, #8\n"                                               \
                         "vst1.64 {d25}, [%[out]]!\n"                                                \
                         "vcvt.s32.f32 q12, q11, #1\n"                                               \
                         "vst1.64 {d24, d25}, [%[out]]\n"                                            \
                         : [in] "+r"(in), [out] "+r"(out)                                            \
                         :                                                                           \
                         : "d16", "d17", "d18", "d19", "d20", "d21", "d22", "d23", "d24", "d25", "memory"); \
    }                                                                                                \
    __attribute__((target(#mode), noinline)) static void neon_long_##mode(const unsigned long long *in, unsigned long long *out) { \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vld1.64 {d16, d17, d18, d19}, [%[in]]!\n"                                  \
                         "vld1.64 {d20, d21}, [%[in]]\n"                                             \
                         "vorr q11, q9, q9\n"                                                        \
                         "vmlal.u8 q11, d20, d17\n"                                                  \
                         "vst1.64 {d22, d23}, [%[out]]!\n"                                           \
                         "vaddhn.i16 d25, q8, q9\n"                                                  \
                         "vst1.64 {d25}, [%[out]]!\n"                                                \
                         "vraddhn.i32 d24, q8, q9\n"                                                 \
                         "vst1.64 {d24}, [%[out]]!\n"                                                \
                         "vaddl.s16 q12, d17, d21\n"                                                 \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vaddw.u8 q13, q9, d20\n"                                                   \
                         "vst1.64 {d26, d27}, [%[out]]!\n"                                           \
                         "vsubl.u32 q13, d16, d18\n"                                                 \
                         "vst1.64 {d26, d27}, [%[out]]!\n"                                           \
                         "vsubw.s8 q12, q9, d20\n"                                                   \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vsubhn.i64 d23, q9, q8\n"                                                  \
                         "vst1.64 {d23}, [%[out]]!\n"                                                \
                         "vrsubhn.i16 d22, q9, q8\n"                                                 \
                         "vst1.64 {d22}, [%[out]]!\n"                                                \
                         "vabdl.s8 q12, d20, d21\n"                                                  \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vorr q13, q8, q8\n"                                                        \
                         "vabal.u16 q13, d17, d19\n"                                                 \
                         "vst1.64 {d26, d27}, [%[out]]!\n"                                           \
                         "vmov.i32 q12, #0\n"                                                        \
                         "vmlsl.s16 q12, d17, d21\n"                                                 \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vmull.s32 q13, d16, d18\n"                                                 \
                         "vst1.64 {d26, d27}, [%[out]]!\n"                                           \
                         "vmull.p8 q12, d20, d20\n"                                                  \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vmull.u16 q13, d17, d19\n"                                                 \
                         "vst1.64 {d26, d27}, [%[out]]!\n"                                           \
                         "vorr q12, q8, q8\n"                                                        \
                         "vmlal.s32 q12, d19, d21\n"                                                 \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vqdmull.s16 q12, d17, d17\n"                                               \
                         "vst1.64 {d24, d25}, [%[out]]!\n"                                           \
                         "vorr q13, q9, q9\n"                                                        \
                         "vqdmlal.s32 q13, d16, d21\n"                                               \
                         "vst1.64 {d26, d27}, [%[out]]!\n"                                           \
                         "vorr q12, q9, q9\n"                                                        \
                         "vqdmlsl.s16 q12, d17, d21\n"                                               \
                         "vst1.64 {d24, d25}, [%[out]]\n"                                            \
                         : [in] "+r"(in), [out] "+r"(out)                                            \
                         :                                                                           \
                         : "d16", "d17", "d18", "d19", "d20", "d21", "d22", "d23", "d24", "d25", "d26", \
                           "d27", "memory");                                                         \
    }                                                                                                \
    /* FPSCR cleared before each instruction, then read back; also the saturated VQDMLSL.S32. */    \
    __attribute__((target(#mode), noinline)) static void neon_qc_##mode(const unsigned long long *in, unsigned *flags, unsigned long long *out) { \
        unsigned saved, value;                                                                       \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vmrs %[saved], fpscr\n"                                                    \
                         "vld1.64 {d16, d17, d18, d19}, [%[in]]!\n"                                  \
                         "vld1.64 {d20, d21}, [%[in]]\n"                                             \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqshl.u64 d22, d19, #1\n"                                                  \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqshrn.s32 d22, q9, #8\n"                                                  \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqrshrun.s16 d22, q10, #4\n"                                               \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqdmull.s16 q11, d17, d17\n"                                               \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vorr q11, q8, q8\n"                                                        \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqdmlsl.s32 q11, d16, d16\n"                                               \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vst1.64 {d22, d23}, [%[out]]\n"                                            \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqrshrn.u64 d22, q10, #32\n"                                               \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqshlu.s16 d22, d17, #1\n"                                                 \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vorr q11, q9, q9\n"                                                        \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqdmlal.s32 q11, d16, d21\n"                                               \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vqshl.s8 d22, d20, #1\n"                                                   \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]], #4\n"                                            \
                         "vmsr fpscr, %[zero]\n"                                                     \
                         "vshr.s32 q11, q8, #31\n"                                                   \
                         "vmrs %[value], fpscr\n"                                                    \
                         "str %[value], [%[flags]]\n"                                                \
                         "vmsr fpscr, %[saved]\n"                                                    \
                         : [in] "+r"(in), [flags] "+r"(flags), [saved] "=&r"(saved), [value] "=&r"(value) \
                         : [out] "r"(out), [zero] "r"(0)                                             \
                         : "d16", "d17", "d18", "d19", "d20", "d21", "d22", "d23", "memory");        \
    }                                                                                                \
    static bool neon_shift_long_##mode(void) {                                                       \
        unsigned long long shifted[33], longs[34], saturated[2];                                     \
        unsigned flags[10];                                                                          \
        neon_shifts_##mode(neon_shift_in, shifted);                                                  \
        neon_long_##mode(neon_shift_in, longs);                                                      \
        neon_qc_##mode(neon_shift_in, flags, saturated);                                             \
        bool ok = true;                                                                              \
        for (int i = 0; i < 33; i++)                                                                 \
            if (shifted[i] != neon_shift_want[i]) {                                                  \
                __android_log_print(ANDROID_LOG_INFO, TAG, #mode " neon shift %d: %016llx want %016llx", i, shifted[i], neon_shift_want[i]); \
                ok = false;                                                                          \
            }                                                                                        \
        for (int i = 0; i < 34; i++)                                                                 \
            if (longs[i] != neon_long_want[i]) {                                                     \
                __android_log_print(ANDROID_LOG_INFO, TAG, #mode " neon long %d: %016llx want %016llx", i, longs[i], neon_long_want[i]); \
                ok = false;                                                                          \
            }                                                                                        \
        for (int i = 0; i < 10; i++)                                                                 \
            if (((flags[i] >> 27) & 1) != neon_qc_want[i]) {                                         \
                __android_log_print(ANDROID_LOG_INFO, TAG, #mode " neon QC %d: fpscr %08x", i, flags[i]); \
                ok = false;                                                                          \
            }                                                                                        \
        if (saturated[0] != 0x8000000000000000ull || saturated[1] != 0x8000000000000000ull) {        \
            __android_log_print(ANDROID_LOG_INFO, TAG, #mode " neon vqdmlsl.s32: %016llx %016llx", saturated[0], saturated[1]); \
            ok = false;                                                                              \
        }                                                                                            \
        return ok;                                                                                   \
    }
NEON_SHIFT_TESTS(arm)
NEON_SHIFT_TESTS(thumb)

// Runs many NEON instructions on mixed data; the self-test logs a checksum of the results so the
// translator (and ARM32_CHECK=all) can be compared with Unicorn (ARM32_ENGINE=unicorn).
#define NEON_COVERAGE(mode)                                                                         \
    __attribute__((target(#mode), noinline)) static unsigned neon_coverage_##mode(const unsigned char *in, const float *floats, \
                                                                              const unsigned char *data, unsigned seed, unsigned char *out) { \
        unsigned flags;                                                                             \
        __asm__ volatile(                                                                           \
                         ".fpu neon-vfpv4\n" \
                         "vld1.8 {d16, d17, d18, d19}, [%[in]]!\n" \
                         "vld1.8 {d20, d21}, [%[in]]!\n" \
                         "vld1.8 {d22, d23, d24, d25}, [%[floats]]\n" \
                         "vmov.i32 q0, #0\n" \
                         "vmov.i32 q1, #0\n" \
                         "vmov.i32 q2, #0\n" \
                         "vmov.i32 q3, #0\n" \
                         "vmsr fpscr, %[zero]\n" \
                         "vhadd.s8 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqadd.u16 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vrhadd.s32 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vhsub.u8 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqsub.s16 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcgt.s32 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcge.u8 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vshl.s16 q13, q8, q10\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqshl.u32 q13, q8, q10\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vrshl.s8 q13, q8, q10\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqrshl.s16 q13, q8, q10\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vmax.u16 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vmin.s8 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vabd.u32 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vaba.s16 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vtst.8 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vceq.i32 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vmla.i16 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vmls.i32 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vmul.i8 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vmul.p8 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqdmulh.s16 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqrdmulh.s32 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vfma.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vfms.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vabd.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vceq.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcge.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcgt.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vacge.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vacgt.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vrecps.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vrsqrts.f32 q13, q11, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vbsl q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vbit q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vbif q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorn q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vadd.i64 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqadd.s64 q13, q8, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vshl.s64 q13, q8, q10\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vpaddl.s8 q13, q8\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vpadal.u16 q13, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcls.s16 q13, q8\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vclz.i32 q13, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcnt.8 q13, q8\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqabs.s8 q13, q8\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vqneg.s32 q13, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcgt.s16 q13, q8, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcge.s8 q13, q9, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vceq.i32 q13, q8, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcle.s16 q13, q9, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vclt.s32 q13, q8, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcgt.f32 q13, q11, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcge.f32 q13, q12, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vceq.f32 q13, q11, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vcle.f32 q13, q12, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vclt.f32 q13, q11, #0\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vrecpe.f32 q13, q11\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vrsqrte.f32 q13, q12\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vrecpe.u32 q13, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vrsqrte.u32 q13, q8\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vpmax.s16 d26, d16, d19\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vpmin.u8 d26, d17, d18\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vpadd.i32 d26, d16, d17\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vpadd.f32 d26, d22, d25\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vpmax.f32 d26, d23, d24\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vpmin.f32 d26, d22, d23\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vmovn.i32 d26, q8\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vqmovn.s16 d26, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vqmovn.u32 d26, q8\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vqmovun.s32 d26, q9\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vaba.u8 d26, d17, d19\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vorr q13, q10, q10\n" \
                         "vcgt.f32 d26, d23, d25\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vdup.8 q13, %[seed]\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vdup.16 d27, %[seed]\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vdup.32 q13, %[seed]\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vld2.16 {d26, d27}, [%[data]]\n" \
                         "vst1.8 {d26, d27}, [%[out]]!\n" \
                         "vld2.8 {d0, d2}, [%[data]]\n" \
                         "vst1.8 {d0, d1, d2, d3}, [%[out]]!\n" \
                         "vld2.32 {d4, d5, d6, d7}, [%[data]]\n" \
                         "vst1.8 {d4, d5, d6, d7}, [%[out]]!\n" \
                         "vld3.16 {d1, d2, d3}, [%[data]]\n" \
                         "vst1.8 {d0, d1, d2, d3}, [%[out]]!\n" \
                         "vld3.8 {d0, d2, d4}, [%[data]]\n" \
                         "vst1.8 {d0, d1, d2, d3}, [%[out]]!\n" \
                         "vst1.8 {d4}, [%[out]]!\n" \
                         "vld4.32 {d3, d4, d5, d6}, [%[data]]\n" \
                         "vst1.8 {d3, d4, d5, d6}, [%[out]]!\n" \
                         "vld4.8 {d0, d2, d4, d6}, [%[data]]\n" \
                         "vst1.8 {d0, d1, d2, d3}, [%[out]]!\n" \
                         "vst1.8 {d4, d5, d6, d7}, [%[out]]!\n" \
                         "vst2.16 {d16, d17}, [%[out]]!\n" \
                         "vst3.8 {d17, d19, d21}, [%[out]]!\n" \
                         "vst4.32 {d16, d17, d18, d19}, [%[out]]!\n" \
                         "vst2.32 {d16, d17, d18, d19}, [%[out]]!\n" \
                         "vmrs %[flags], fpscr\n" \
                         "vmsr fpscr, %[zero]\n" \
                         : [in] "+r"(in), [out] "+r"(out), [flags] "=&r"(flags)                      \
                         : [floats] "r"(floats), [data] "r"(data), [seed] "r"(seed), [zero] "r"(0)   \
                         : "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "d16", "d17", "d18", "d19", \
                           "d20", "d21", "d22", "d23", "d24", "d25", "d26", "d27", "memory");        \
        return flags;                                                                               \
    }
NEON_COVERAGE(arm)
NEON_COVERAGE(thumb)

static unsigned char neon_coverage_out[4096], neon_coverage_previous[4096];
static unsigned neon_coverage_checksum(unsigned (*run)(const unsigned char *, const float *, const unsigned char *, unsigned, unsigned char *)) {
    static unsigned char in[48], data[64];
    unsigned char *out = neon_coverage_out;
    memcpy(neon_coverage_previous, neon_coverage_out, sizeof neon_coverage_out);
    static const float floats[8] = {1.5f, -2.25f, 0.0f, __builtin_inff(), 3e38f, 1e-40f, -0.1f, 7.0f};
    for (int i = 0; i < 48; i++) in[i] = (unsigned char)(i * 37 + 11) ^ (i & 8 ? 0x80 : 0);
    for (int i = 0; i < 64; i++) data[i] = (unsigned char)(i * 13 + 5);
    memset(out, 0, sizeof neon_coverage_out);
    unsigned flags = run(in, floats, data, 0x9ABCDEF5u, out);
    unsigned hash = 2166136261u ^ flags;
    for (unsigned i = 0; i < sizeof neon_coverage_out; i++) hash = (hash ^ out[i]) * 16777619u;
    return hash;
}

// A raw Linux system call (`svc 0`, number in r7), as Mono makes them.
#define SYSCALL_TESTS(mode)                                                                          \
    __attribute__((target(#mode), noinline)) static int raw_getpid_##mode(void) {                   \
        int result;                                                                                  \
        __asm__ volatile("push {r7}\n"                                                               \
                         "mov r7, #20\n"                                                             \
                         "svc #0\n"                                                                  \
                         "pop {r7}\n"                                                                \
                         "mov %0, r0\n"                                                              \
                         : "=r"(result)                                                              \
                         :                                                                           \
                         : "r0", "memory");                                                          \
        return result;                                                                               \
    }                                                                                                \
    /* A loop whose block ends in NEON mode and jumps back to VFP code: the VFP divide must */       \
    /* still use the guest's rounding mode (round toward zero here).                         */       \
    __attribute__((target(#mode), noinline)) static unsigned neon_then_vfp_##mode(void) {           \
        unsigned saved, mode_bits, result;                                                           \
        int count = 3;                                                                               \
        __asm__ volatile(".fpu neon\n"                                                               \
                         "vmrs %[saved], fpscr\n"                                                    \
                         "orr %[bits], %[saved], #0xC00000\n"                                        \
                         "vmsr fpscr, %[bits]\n"                                                     \
                         "vmov.f32 s12, #1.0\n"                                                      \
                         "vmov.f32 s13, #3.0\n"                                                      \
                         "vmov.i32 q8, #0\n"                                                         \
                         "1:\n"                                                                      \
                         "vdiv.f32 s14, s12, s13\n"                                                  \
                         "vmul.f32 q8, q8, q8\n"                                                     \
                         "subs %[count], %[count], #1\n"                                             \
                         "bne 1b\n"                                                                  \
                         "vmov %[result], s14\n"                                                     \
                         "vmsr fpscr, %[saved]\n"                                                    \
                         : [saved] "=&r"(saved), [bits] "=&r"(mode_bits), [result] "=&r"(result),    \
                           [count] "+r"(count)                                                       \
                         :                                                                           \
                         : "d6", "d7", "d16", "d17", "cc");                                          \
        return result;                                                                               \
    }
SYSCALL_TESTS(arm)
SYSCALL_TESTS(thumb)

// RSC (ARM only): imm - Rn - NOT(C).
__attribute__((target("arm"), noinline)) static bool reverse_subtract_with_carry(void) {
    int with_carry, without_carry, zero = 0, n = 30;
    __asm__ volatile("cmp %[z], #0\n"   // C = 1
                     "rsc %[a], %[n], #100\n"
                     "cmp %[z], #1\n"   // C = 0
                     "rsc %[b], %[n], #100\n"
                     : [a] "=&r"(with_carry), [b] "=&r"(without_carry)
                     : [n] "r"(n), [z] "r"(zero)
                     : "cc");
    return with_carry == 70 && without_carry == 69;
}

// STMDB sp!, {sp, lr}: the stored SP is the value before the push.
__attribute__((target("arm"), noinline)) static bool push_stack_pointer(void) {
    unsigned before, stored;
    __asm__ volatile("mov %[b], sp\n"
                     ".inst 0xe92d6000\n" // stmdb sp!, {sp, lr}
                     "ldr %[s], [sp]\n"
                     "add sp, sp, #8\n"
                     : [b] "=&r"(before), [s] "=&r"(stored)
                     :
                     : "memory");
    return before == stored;
}

// ARM code may store PC with STM (Mono's trampolines do): it reads as the STM + 8.
__attribute__((target("arm"), noinline)) static int stored_pc_offset(void) {
    int here, stored;
    __asm__ volatile("mov %[h], pc\n"
                     ".inst 0xe92d9000\n" // stmdb sp!, {r12, pc}
                     "ldr %[s], [sp, #4]\n"
                     "add sp, sp, #8\n"
                     : [h] "=&r"(here), [s] "=&r"(stored)
                     :
                     : "memory");
    return stored - here;
}

// MOVS with a shift amount in a register: an amount of 0 keeps the carry flag,
// any other amount sets it to the last bit shifted out (even if the result is 0).
__attribute__((target("arm"), noinline)) static unsigned shift_carry(unsigned value, unsigned amount) {
    unsigned carry;
    __asm__ volatile(
        "cmp %[one], #0\n"           // carry set
        "movs %[v], %[v], lsr %[a]\n"
        "mov %[c], #0\n"
        "movcs %[c], #1\n"
        : [v] "+r"(value), [c] "=&r"(carry)
        : [a] "r"(amount), [one] "r"(1)
        : "cc");
    return carry;
}
// Shifts by a register amount (its low byte) past the word size: LSL/LSR give 0,
// ASR fills with the sign bit, ROR wraps. Also LSR #32 and ASR #32 as immediates.
// Each runs with chosen flags going in: the S forms must set N, Z and C (C kept
// when the amount is 0) and keep V; the plain forms must keep all four.
#define SHIFT_FN(mode, name, text)                                                                           \
    __attribute__((target(#mode), noinline)) static unsigned name##_##mode(unsigned value, unsigned amount,   \
                                                                            unsigned *flags) {                \
        unsigned result, out;                                                                                \
        __asm__ volatile("msr APSR_nzcvq, %[f]\n" text "\nmrs %[o], APSR"                                   \
                         : [r] "=&r"(result), [o] "=&r"(out)                                                 \
                         : [v] "r"(value), [a] "r"(amount), [f] "r"(*flags)                                  \
                         : "cc");                                                                            \
        *flags = out & 0xF0000000u;                                                                          \
        return result;                                                                                       \
    }
SHIFT_FN(arm, shift_lsl, "mov %[r], %[v], lsl %[a]")
SHIFT_FN(arm, shift_lsr, "mov %[r], %[v], lsr %[a]")
SHIFT_FN(arm, shift_asr, "mov %[r], %[v], asr %[a]")
SHIFT_FN(arm, shift_ror, "mov %[r], %[v], ror %[a]")
SHIFT_FN(arm, shifts_lsl, "movs %[r], %[v], lsl %[a]")
SHIFT_FN(arm, shifts_lsr, "movs %[r], %[v], lsr %[a]")
SHIFT_FN(arm, shifts_asr, "movs %[r], %[v], asr %[a]")
SHIFT_FN(arm, shifts_ror, "movs %[r], %[v], ror %[a]")
SHIFT_FN(thumb, shift_lsl, "lsl.w %[r], %[v], %[a]")
SHIFT_FN(thumb, shift_lsr, "lsr.w %[r], %[v], %[a]")
SHIFT_FN(thumb, shift_asr, "asr.w %[r], %[v], %[a]")
SHIFT_FN(thumb, shift_ror, "ror.w %[r], %[v], %[a]")
SHIFT_FN(thumb, shifts_lsl, "lsls.w %[r], %[v], %[a]")
SHIFT_FN(thumb, shifts_lsr, "lsrs.w %[r], %[v], %[a]")
SHIFT_FN(thumb, shifts_asr, "asrs.w %[r], %[v], %[a]")
SHIFT_FN(thumb, shifts_ror, "rors.w %[r], %[v], %[a]")
SHIFT_FN(arm, lsr32, "mov %[r], %[v], lsr #32")
SHIFT_FN(arm, asr32, "mov %[r], %[v], asr #32")
SHIFT_FN(arm, lsrs32, "movs %[r], %[v], lsr #32")
SHIFT_FN(arm, asrs32, "movs %[r], %[v], asr #32")
SHIFT_FN(thumb, lsr32, "lsr.w %[r], %[v], #32")
SHIFT_FN(thumb, asr32, "asr.w %[r], %[v], #32")
SHIFT_FN(thumb, lsrs32, "lsrs.w %[r], %[v], #32")
SHIFT_FN(thumb, asrs32, "asrs.w %[r], %[v], #32")
// kind: 0 LSL, 1 LSR, 2 ASR, 3 ROR. Returns the result; *flags goes from the
// flags before to the flags after an S form.
static unsigned expected_shift(int kind, unsigned value, unsigned amount, unsigned *flags) {
    amount &= 0xFF;
    unsigned result, carry = *flags >> 29 & 1;
    switch (kind) {
    case 0: result = amount >= 32 ? 0 : value << amount; break;
    case 1: result = amount >= 32 ? 0 : value >> amount; break;
    case 2: result = (unsigned)((int)value >> (amount >= 32 ? 31 : amount)); break;
    default: result = amount & 31 ? value >> (amount & 31) | value << (32 - (amount & 31)) : value; break;
    }
    if (amount) {
        switch (kind) {
        case 0: carry = amount <= 32 ? value >> (32 - amount) & 1 : 0; break;
        case 1: carry = amount <= 32 ? value >> (amount - 1) & 1 : 0; break;
        case 2: carry = value >> (amount >= 32 ? 31 : amount - 1) & 1; break;
        default: carry = result >> 31; break;
        }
    }
    *flags = (result & 0x80000000u) | (result == 0) << 30 | carry << 29 | (*flags & 0x10000000u);
    return result;
}
static bool big_shifts_ok() {
    typedef unsigned (*Shift)(unsigned, unsigned, unsigned *);
    static const Shift plain[2][4] = {{shift_lsl_arm, shift_lsr_arm, shift_asr_arm, shift_ror_arm},
                                      {shift_lsl_thumb, shift_lsr_thumb, shift_asr_thumb, shift_ror_thumb}};
    static const Shift setting[2][4] = {{shifts_lsl_arm, shifts_lsr_arm, shifts_asr_arm, shifts_ror_arm},
                                        {shifts_lsl_thumb, shifts_lsr_thumb, shifts_asr_thumb, shifts_ror_thumb}};
    // by immediate #32: {plain, S} x {LSR, ASR}
    static const Shift by32[2][2][2] = {{{lsr32_arm, asr32_arm}, {lsrs32_arm, asrs32_arm}},
                                        {{lsr32_thumb, asr32_thumb}, {lsrs32_thumb, asrs32_thumb}}};
    static const unsigned values[] = {0x80000001u, 0x7FFFFFFFu, 0xDEADBEEFu, 1, 0, 0xFFFFFFFFu};
    static const unsigned flags_in[] = {0x10000000u, 0xE0000000u, 0x20000000u, 0x40000000u};
    auto same = [](Shift shift, int kind, bool sets, unsigned value, unsigned amount, unsigned in) {
        unsigned want_flags = in, got_flags = in;
        unsigned want = expected_shift(kind, value, amount, &want_flags);
        unsigned got = shift(value, amount, &got_flags);
        return got == want && got_flags == (sets ? want_flags : in);
    };
    for (int mode = 0; mode < 2; mode++)
        for (int kind = 0; kind < 4; kind++)
            for (unsigned value : values)
                for (unsigned in : flags_in) {
                    for (unsigned amount = 0; amount <= 259; amount++)
                        if (!same(plain[mode][kind], kind, false, value, amount, in) ||
                            !same(setting[mode][kind], kind, true, value, amount, in))
                            return false;
                    if (kind == 1 || kind == 2)
                        for (int sets = 0; sets < 2; sets++)
                            if (!same(by32[mode][sets][kind - 1], kind, sets, value, 32, in))
                                return false;
                }
    return true;
}
// LDRD/STRD at an 8-byte aligned address (Unicorn: one 64-bit access) and at one
// that is only 4-byte aligned (two 32-bit accesses): immediate offsets, pre- and
// post-index writeback, and a load whose first register is the base. The first
// register always gets the word at the lower address. `w` is 16-byte aligned,
// w[i] = 0xC0DE0000 + i on entry.
#define DUAL_FN(mode)                                                                                     \
    __attribute__((target(#mode), noinline)) static void dual_##mode(unsigned *w, unsigned *out) {         \
        __asm__ volatile("ldrd r2, r3, [%[w]]\n\tstr r2, [%[o]]\n\tstr r3, [%[o], #4]\n\t"                  \
                         "ldrd r2, r3, [%[w], #4]\n\tstr r2, [%[o], #8]\n\tstr r3, [%[o], #12]\n\t"         \
                         "mov r4, %[w]\n\tldrd r2, r3, [r4, #8]!\n\tstr r2, [%[o], #16]\n\tstr r3, [%[o], #20]\n\t" \
                         "ldrd r2, r3, [r4], #4\n\tstr r2, [%[o], #24]\n\tstr r3, [%[o], #28]\n\t"          \
                         "sub r4, r4, %[w]\n\tstr r4, [%[o], #32]\n\t"                                      \
                         "mov r2, %[w]\n\tldrd r2, r3, [r2, #20]\n\tstr r2, [%[o], #36]\n\tstr r3, [%[o], #40]\n\t" \
                         "mov r2, %[w]\n\tldrd r2, r3, [r2, #16]\n\tstr r2, [%[o], #44]\n\tstr r3, [%[o], #48]\n\t" \
                         "movw r2, #0x1111\n\tmovw r3, #0x2222\n\tstrd r2, r3, [%[w], #32]\n\t"             \
                         "movw r2, #0x3333\n\tmovw r3, #0x4444\n\tstrd r2, r3, [%[w], #44]\n\t"             \
                         "add r4, %[w], #52\n\tmovw r2, #0x5555\n\tmovw r3, #0x6666\n\tstrd r2, r3, [r4, #4]!\n\t" \
                         "add r4, r4, #12\n\tmovw r2, #0x7777\n\tmovw r3, #0x8888\n\tstrd r2, r3, [r4], #-4\n\t" \
                         "sub r4, r4, %[w]\n\tstr r4, [%[o], #52]"                                          \
                         :                                                                                  \
                         : [w] "r"(w), [o] "r"(out)                                                         \
                         : "r2", "r3", "r4", "memory");                                                     \
    }
DUAL_FN(arm)
DUAL_FN(thumb)
// ARM only: a register offset, with and without writeback.
__attribute__((target("arm"), noinline)) static void dual_register_arm(unsigned *w, unsigned *out) {
    __asm__ volatile("mov r5, #24\n\tldrd r2, r3, [%[w], r5]\n\tstr r2, [%[o]]\n\tstr r3, [%[o], #4]\n\t"
                     "mov r5, #12\n\tldrd r2, r3, [%[w], r5]\n\tstr r2, [%[o], #8]\n\tstr r3, [%[o], #12]\n\t"
                     "mov r4, %[w]\n\tmov r5, #8\n\tldrd r2, r3, [r4, r5]!\n\tstr r2, [%[o], #16]\n\tstr r3, [%[o], #20]\n\t"
                     "sub r4, r4, %[w]\n\tstr r4, [%[o], #24]\n\t"
                     "mov r5, #20\n\tmovw r2, #0x9999\n\tmovw r3, #0xAAAA\n\tstrd r2, r3, [%[w], r5]"
                     :
                     : [w] "r"(w), [o] "r"(out)
                     : "r2", "r3", "r4", "r5", "memory");
}
static bool dual_loads_stores_ok() {
    typedef void (*Dual)(unsigned *, unsigned *);
    static const Dual duals[] = {dual_arm, dual_thumb};
    alignas(16) unsigned w[20];
    for (Dual dual : duals) {
        unsigned out[14] = {};
        for (unsigned i = 0; i < 20; i++) w[i] = 0xC0DE0000u + i;
        dual(w, out);
        const unsigned b = 0xC0DE0000u;
        const unsigned want_out[14] = {b, b + 1, b + 1, b + 2, b + 2, b + 3, b + 2, b + 3, 12, b + 5, b + 6, b + 4, b + 5, 64};
        unsigned want_w[20];
        for (unsigned i = 0; i < 20; i++) want_w[i] = b + i;
        want_w[8] = 0x1111, want_w[9] = 0x2222, want_w[11] = 0x3333, want_w[12] = 0x4444;
        want_w[14] = 0x5555, want_w[15] = 0x6666, want_w[17] = 0x7777, want_w[18] = 0x8888;
        if (memcmp(out, want_out, sizeof out) != 0 || memcmp(w, want_w, sizeof w) != 0) return false;
    }
    unsigned out[7] = {};
    for (unsigned i = 0; i < 20; i++) w[i] = 0xC0DE0000u + i;
    dual_register_arm(w, out);
    const unsigned b = 0xC0DE0000u;
    const unsigned want_out[7] = {b + 6, b + 7, b + 3, b + 4, b + 2, b + 3, 8};
    return memcmp(out, want_out, sizeof out) == 0 && w[4] == b + 4 && w[5] == 0x9999 && w[6] == 0xAAAA && w[7] == b + 7;
}
// Library code made writable with mprotect, then patched and flushed: the new
// instruction and the new literal must both be seen (a read-only library
// segment may be translated with its literals folded in as constants).
__attribute__((target("arm"), naked, noinline, aligned(64))) static unsigned patched_library_code() {
    __asm__("ldr r0, 1f\n\t"
            "add r0, r0, #0\n\t"
            "bx lr\n\t"
            "1: .word 0x12345678");
}
static bool library_code_made_writable() {
    unsigned (*volatile call)() = patched_library_code;
    unsigned *code = (unsigned *)(void *)patched_library_code;
    if (code[1] != 0xE2800000u || code[3] != 0x12345678u || call() != 0x12345678u) return false;
    void *page = (void *)((uintptr_t)code & ~(uintptr_t)4095);
    if (mprotect(page, 8192, PROT_READ | PROT_WRITE | PROT_EXEC) != 0) return false;
    code[1] = 0xE2800001u; // add r0, r0, #1
    code[3] = 0x22222222u;
    __builtin___clear_cache((char *)code, (char *)(code + 4));
    bool ok = call() == 0x22222223u;
    code[1] = 0xE2800000u;
    code[3] = 0x12345678u;
    __builtin___clear_cache((char *)code, (char *)(code + 4));
    ok = ok && call() == 0x12345678u;
    mprotect(page, 8192, PROT_READ | PROT_EXEC);
    return ok;
}
static double take_mixed(int first_int, double double_value, int second_int, long long long_value, float float_value) { return first_int + double_value + second_int + (double)long_value + float_value; }

// Old bionic names that today's headers no longer declare.
extern "C" unsigned int __page_size;
extern "C" const char *const sys_siglist[];
extern "C" int pthread_cond_timedwait_monotonic_np(pthread_cond_t *, pthread_mutex_t *, const struct timespec *);
extern "C" int pthread_cond_timedwait_relative_np(pthread_cond_t *, pthread_mutex_t *, const struct timespec *);
extern "C" size_t dlmalloc_usable_size(const void *);
extern "C" int __isfinitef(float);
static volatile int spin_flag;
static void *set_spin_flag(void *) {
    spin_flag = 1;
    return nullptr;
}
static int wide_print(wchar_t *buffer, size_t count, const wchar_t *format, ...) {
    va_list list;
    va_start(list, format);
    int result = vswprintf(buffer, count, format, list);
    va_end(list);
    return result;
}
static int print_through_vprintf(const char *format, ...) {
    va_list list;
    va_start(list, format);
    int written = vprintf(format, list);
    va_end(list);
    return written;
}

// The bridge wraps these two (src/wraps.rs, its test entries): a caller gets
// 10 times what the function itself returns, in ARM and in Thumb code.
extern "C" __attribute__((noinline, target("arm"))) int bridge_wrap_test_arm(int start, int steps) {
    volatile int sum = start;
    for (int i = 0; i < steps; i++) sum = sum + 1;
    return sum;
}
extern "C" __attribute__((noinline, target("thumb"))) int bridge_wrap_test_thumb(int start, int steps) {
    volatile int sum = start;
    for (int i = 0; i < steps; i++) sum = sum + 1;
    return sum;
}

extern "C" int check_directory_walk();
extern "C" int check_filesystem_status();
extern "C" int check_event_delivery();
extern "C" int check_thread_signals_and_timers();
extern "C" int check_environment_time_and_process();
extern "C" int check_random_search_and_getopt();
extern "C" int check_socket_messages_and_addresses();
extern "C" int check_dns_codecs_and_tables();
extern "C" int check_system_properties_and_tables();

extern "C" int run_all() {
    check(check_directory_walk() == 0, "directory walks preserve parent entries and skip instructions");
    check(check_filesystem_status() == 0, "raw filesystem status respects the ARM buffer size");
    check(check_event_delivery() == 0, "epoll and eventfd preserve 64-bit values");
    check(check_thread_signals_and_timers() == 0, "threads, atomics, RT signals, and POSIX timers work");
    check(check_environment_time_and_process() == 0, "environment, 64-bit calendar time, and process info work");
    check(check_random_search_and_getopt() == 0, "random generators, search trees, and getopt_long_only work");
    check(check_socket_messages_and_addresses() == 0, "socket messages, SCM_RIGHTS, addresses, and nsdispatch work");
    check(check_dns_codecs_and_tables() == 0, "DNS compression, Base64, LOC, symbol tables, and query hooks work");
    check(check_system_properties_and_tables() == 0, "system properties, passwd/group, mount tables, and OpenSL queries work");
    check(constructor_ran == 42, "constructor ran at load");
    check(built_at_load == "made at load", "C++ static object built at load");
    check(bridge_wrap_test_arm(2, 3) == 50 && bridge_wrap_test_thumb(2, 3) == 50, "wrapped game functions (ARM, Thumb)");

    char *text = (char *)malloc(64);
    strcpy(text, "hello");
    strcat(text, " world");
    check(strlen(text) == 11 && strcmp(text, "hello world") == 0, "malloc + string functions");
    text = (char *)realloc(text, 4096);
    check(strncmp(text, "hello world", 11) == 0, "realloc keeps contents");
    free(text);
    {
        void *volatile twice = malloc(40);
        free(twice);
        free(twice);
        int on_stack = 0;
        void *volatile stack_address = &on_stack;
        free(stack_address);
        void *first = malloc(40), *second = malloc(40);
        check(first && second && first != second, "double free and stack free leave the heap intact");
        free(first);
        free(second);
    }

    char buffer[128];
    snprintf(buffer, sizeof buffer, "%d|%5s|%.2f|%lld|%x|%c|%u", -12, "ab", 3.14159, 1234567890123LL, 255, 'Z', 4000000000u);
    check(strcmp(buffer, "-12|   ab|3.14|1234567890123|ff|Z|4000000000") == 0, "snprintf with 32-bit argument sizes");

    {
        float x = 0, y = 0;
        int r[4] = {0};
        long long big = 0;
        double parsed_double = 0;
        char word[16] = "", rest[16] = "";
        unsigned char small = 0;
        int got = sscanf("12.5,-3.25", "%f,%f", &x, &y);
        got += sscanf("{1, 2, 30, 400}", "{%d,%d,%d,%d}", &r[0], &r[1], &r[2], &r[3]);
        got += sscanf("big=12345678901 0x1f 2.5e3 hello [a-b]", "big=%lld %hhx %lf %s %[^]]", &big, &small, &parsed_double, word, rest);
        check(got == 11 && x == 12.5f && y == -3.25f && r[0] == 1 && r[3] == 400 && big == 12345678901LL &&
                  small == 0x1f && parsed_double == 2500.0 && strcmp(word, "hello") == 0 && strcmp(rest, "[a-b") == 0 &&
                  sscanf("", "%d", &r[0]) == EOF && sscanf("abc", "%d", &r[0]) == 0,
              "sscanf with 32-bit sizes");
    }
    check(fabs(sin(1.0) - 0.8414709848) < 1e-9 && fabs(pow(2.0, 10.0) - 1024.0) < 1e-12, "double math (softfp pairs)");
    check(fabsf(sqrtf(2.0f) - 1.4142135f) < 1e-6f && fabsf(atan2f(1.0f, 1.0f) - 0.7853982f) < 1e-6f, "float math");
    volatile double (*mixed)(int, double, int, long long, float) = (volatile double (*)(int, double, int, long long, float))take_mixed;
    check(mixed(1, 2.5, 3, 10000000000LL, 0.5f) == 10000000007.0, "mixed int/double/long long/float arguments");

    int numbers[] = {5, 3, 9, 1, 7, 2, 8};
    qsort(numbers, 7, sizeof(int), compare_ints);
    check(numbers[0] == 1 && numbers[3] == 5 && numbers[6] == 9, "qsort calling back into 32-bit code");

    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, once_function);
    pthread_once(&once, once_function);
    check(once_count == 1, "pthread_once calls back exactly once");

    pthread_key_t key;
    pthread_key_create(&key, nullptr);
    pthread_setspecific(key, (void *)0x1234);
    check(pthread_getspecific(key) == (void *)0x1234, "thread-specific data");

    int jumped = setjmp(jump);
    if (jumped == 0) jump_back();
    check(jumped == 7, "setjmp / longjmp");

    bool caught = false;
    try {
        std::vector<int> values(3);
        (void)values.at(10);
    } catch (const std::out_of_range &) {
        caught = true;
    }
    check(caught, "C++ exception thrown and caught (unwinder)");

    FILE *file = fopen("/proc/self/status", "r");
    char line[256] = {0};
    check(file && fgets(line, sizeof line, file) && strncmp(line, "Name:", 5) == 0, "fopen + fgets");
    if (file) fclose(file);

    errno = 0;
    check(strtol("99999999999", nullptr, 10) == 2147483647L && errno == ERANGE, "strtol clamps to 32-bit long + errno");

    pthread_t threads[4];
    for (long i = 0; i < 4; i++) pthread_create(&threads[i], nullptr, add_to_counter, (void *)(i + 1));
    pthread_mutex_lock(&counter_lock);
    while (counter < 10000) pthread_cond_wait(&counter_changed, &counter_lock);
    pthread_mutex_unlock(&counter_lock);
    long results = 0;
    for (int i = 0; i < 4; i++) {
        void *result = nullptr;
        pthread_join(threads[i], &result);
        results += (long)result;
    }
    check(counter == 10000 && results == 100, "4 threads + mutex + condition variable + join");
    check(thread_exits_with_value(), "pthread_exit from a nested call returns its value to join");
    check(many_threads_reuse_stacks(), "300 threads one after another (finished threads' stacks are reused)");

    pthread_mutexattr_t attributes;
    pthread_mutexattr_init(&attributes);
    pthread_mutexattr_settype(&attributes, PTHREAD_MUTEX_RECURSIVE);
    pthread_mutex_t recursive;
    pthread_mutex_init(&recursive, &attributes);
    bool nested = pthread_mutex_lock(&recursive) == 0 && pthread_mutex_lock(&recursive) == 0 &&
                  pthread_mutex_unlock(&recursive) == 0 && pthread_mutex_unlock(&recursive) == 0 &&
                  pthread_mutex_trylock(&recursive) == 0;
    pthread_mutex_unlock(&recursive);
    check(nested, "recursive mutex");

    pthread_mutex_lock(&counter_lock);
    struct timespec deadline;
    clock_gettime(CLOCK_REALTIME, &deadline);
    deadline.tv_nsec += 20 * 1000 * 1000;
    if (deadline.tv_nsec >= 1000000000) { deadline.tv_sec++; deadline.tv_nsec -= 1000000000; }
    int waited = pthread_cond_timedwait(&counter_changed, &counter_lock, &deadline);
    pthread_mutex_unlock(&counter_lock);
    check(waited == ETIMEDOUT, "condition wait times out");

    {
        // The Linux kuser helpers old ARMv5 (armeabi) code calls at fixed addresses.
        typedef int (*cmpxchg_t)(int old_value, int new_value, volatile int *pointer);
        typedef int (*cmpxchg64_t)(const long long *old_value, const long long *new_value, volatile long long *pointer);
        typedef void *(*get_tls_t)();
        typedef void (*barrier_t)();
        volatile int word = 5;
        volatile long long wide = 1LL << 40;
        long long old_wide = 1LL << 40, new_wide = 3LL << 40, wrong = 7;
        bool ok = ((cmpxchg_t)0xffff0fc0)(5, 9, &word) == 0 && word == 9 && ((cmpxchg_t)0xffff0fc0)(5, 1, &word) != 0 &&
                  word == 9 && ((cmpxchg64_t)0xffff0f60)(&old_wide, &new_wide, &wide) == 0 && wide == new_wide &&
                  ((cmpxchg64_t)0xffff0f60)(&wrong, &old_wide, &wide) != 0 && wide == new_wide &&
                  *(volatile int *)0xffff0ffc >= 3;
        void *tls;
        __asm__ volatile("mrc p15, 0, %0, c13, c0, 3" : "=r"(tls));
        ((barrier_t)0xffff0fa0)();
        check(ok && ((get_tls_t)0xffff0fe0)() == tls, "kernel helpers (cmpxchg, cmpxchg64, barrier, get_tls)");
    }

    sem_t semaphore;
    sem_init(&semaphore, 0, 1);
    int semaphore_ok = sem_wait(&semaphore) == 0 && sem_trywait(&semaphore) == -1 && errno == EAGAIN &&
                       sem_post(&semaphore) == 0 && sem_trywait(&semaphore) == 0;
    sem_destroy(&semaphore);
    check(semaphore_ok, "semaphores");

    {
        struct sigaction action = {};
        action.sa_sigaction = on_pause;
        action.sa_flags = SA_SIGINFO | SA_RESTART;
        // As Mono does: everything blocked in the handler, so a resume that comes
        // before its sigsuspend waits for it (else the resume can be missed).
        sigfillset(&action.sa_mask);
        sigaction(SIGPWR, &action, nullptr);
        action.sa_sigaction = on_resume;
        sigaction(SIGXCPU, &action, nullptr);
        struct sigaction read_back = {};
        sigaction(SIGPWR, nullptr, &read_back);
        sem_init(&paused_answer, 0, 0);
        sem_init(&release_worker, 0, 0);
        pthread_create(&worker_thread, nullptr, worker, nullptr);
        sched_yield();
        // Pause the worker while it waits in sem_wait, then resume it.
        int sent = pthread_kill(worker_thread, SIGPWR);
        sem_wait(&paused_answer);
        int was_paused = pauses == 1 && !resumed_flag;
        pthread_kill(worker_thread, SIGXCPU);
        sem_wait(&paused_answer);
        // A blocked signal waits until it is unblocked.
        sigset_t pause_only;
        sigemptyset(&pause_only);
        sigaddset(&pause_only, SIGUSR1);
        static volatile int usr1 = 0;
        struct sigaction user = {};
        user.sa_handler = [](int) { usr1++; };
        sigaction(SIGUSR1, &user, nullptr);
        pthread_sigmask(SIG_BLOCK, &pause_only, nullptr);
        raise(SIGUSR1);
        int held = usr1 == 0;
        pthread_sigmask(SIG_UNBLOCK, &pause_only, nullptr);
        sem_post(&release_worker);
        pthread_join(worker_thread, nullptr);
        check(read_back.sa_sigaction == on_pause && sent == 0 && was_paused && handler_thread_ok && context_ok &&
                  pauses == 1 && held && usr1 == 1,
              "signals: pause and resume another thread (Mono's garbage collector), blocked signals wait");
        check(frame_on_stack, "signals: saved registers sit on the thread's own stack (where a garbage collector looks)");
    }

    check(shift_carry(5, 0) == 1 && shift_carry(1, 2) == 0 && shift_carry(2, 1) == 0 && shift_carry(1, 1) == 1 &&
              shift_carry(0x80000000u, 32) == 1 && shift_carry(1, 33) == 0,
          "carry from a shift by a register amount (0 keeps it)");
    check(big_shifts_ok(), "shifts by 32 or more (register amounts 0-259, LSR/ASR #32), result and flags, S and plain, ARM and Thumb");
    check(dual_loads_stores_ok(), "LDRD/STRD at 8- and 4-byte aligned addresses: offsets, writeback, base as first register, ARM and Thumb");
    check(library_code_made_writable(), "library code made writable (mprotect), patched and flushed: new instruction and new literal seen");

    char directory[512];
    check(getcwd(directory, sizeof directory) == directory && directory[0] == '/', "getcwd");

    {
        const char message[] = "zlib round trip zlib round trip zlib round trip";
        unsigned char packed[256], unpacked[256];
        uLongf packed_size = sizeof packed, unpacked_size = sizeof unpacked;
        bool ok = compress(packed, &packed_size, (const Bytef *)message, sizeof message) == Z_OK &&
                  uncompress(unpacked, &unpacked_size, packed, packed_size) == Z_OK &&
                  unpacked_size == sizeof message && memcmp(unpacked, message, sizeof message) == 0 &&
                  crc32(0, (const Bytef *)"123456789", 9) == 0xCBF43926;
        check(ok, "zlib compress / uncompress / crc32 (built-in 32-bit libz.so)");
    }

    {
        // Game code opening another of the game's libraries (libsecond.so, built next to this one).
        void *second = dlopen("libsecond.so", RTLD_NOW);
        typedef int (*value_fn)(void);
        typedef jint (*onload_fn)(JavaVM *, void *);
        value_fn value = second ? (value_fn)dlsym(second, "second_value") : nullptr;
        onload_fn onload = second ? (onload_fn)dlsym(second, "JNI_OnLoad") : nullptr;
        check(second && value && value() == 42, "dlopen loads a game library and runs its start-up code");
        check(onload && onload(nullptr, nullptr) == 0x7777, "dlsym on a library's handle finds that library's JNI_OnLoad");
        check(dlopen("libsecond.so", RTLD_NOW) == second, "dlopen of an open library returns the same handle");
        void *phone = dlopen("libGLESv2.so", RTLD_NOW);
        check(phone && dlsym(phone, "glClear"), "dlopen of a phone library still finds its functions");
    }

    {
        // Broken Age keeps a pointer variable named after the function it fetches into it.
        void *fetched = (void *)eglGetProcAddress("glGenVertexArraysOES");
        check(fetched && fetched != (void *)&glGenVertexArraysOES,
              "eglGetProcAddress gives the graphics function, not a game variable of the same name");
    }

    {
        // Sound engines (FMOD) look up OpenSL ES interface IDs by name while running.
        void *sles = dlopen("libOpenSLES.so", RTLD_NOW);
        const SLInterfaceID *engine = sles ? (const SLInterfaceID *)dlsym(sles, "SL_IID_ENGINE") : nullptr;
        check(engine && engine == &SL_IID_ENGINE && *engine && !dlsym(sles, "arm32_bridge_missing_name"),
              "dlsym finds OpenSL ES interface IDs (the same ones a linked import gets); unknown names stay missing");
    }

    {
        int (*volatile abs_import)(int) = abs;
        long (*volatile labs_import)(long) = labs;
        long long (*volatile llabs_import)(long long) = llabs;
        check(abs_import(-7) == 7 && labs_import(-8) == 8 && llabs_import(-5000000000LL) == 5000000000LL,
              "abs / labs / llabs");

        char cpuinfo[4096] = {0};
        FILE *file = fopen("/proc/cpuinfo", "r");
        size_t got = file ? fread(cpuinfo, 1, sizeof cpuinfo - 1, file) : 0;
        if (file) fclose(file);
        int fd = open("/proc/cpuinfo", O_RDONLY);
        char first[16] = {0};
        bool read_ok = fd >= 0 && read(fd, first, 9) == 9 && strcmp(first, "processor") == 0;
        if (fd >= 0) close(fd);
        check(got > 0 && strstr(cpuinfo, "CPU architecture: 7") && strstr(cpuinfo, " neon ") &&
                  strstr(cpuinfo, " vfpv3 ") && !strstr(cpuinfo, " aes") && read_ok,
              "/proc/cpuinfo describes a 32-bit ARM CPU with NEON");

        int sized = open("/proc/cpuinfo", O_RDONLY);
        char head[16] = {0};
        off64_t end = sized >= 0 ? lseek64(sized, 0, SEEK_END) : -1;
        bool large_files = end > 9 && pread64(sized, head, 9, 0) == 9 && strcmp(head, "processor") == 0 &&
                           lseek64(sized, 0, SEEK_CUR) == end;
        if (sized >= 0) close(sized);
        time_t noon = 43200;
        struct tm local = {};
        bool local_time = localtime_r(&noon, &local) == &local && local.tm_year == 70 && local.tm_mon == 0;
        check(large_files && local_time, "lseek64 / pread64 / localtime_r");
        check(spin_until_other_thread_runs(spin_arm) && spin_until_other_thread_runs(spin_thumb),
              "a thread spinning on YIELD lets the thread it waits for run");
        check(signal_reaches_sleeping_thread(), "a signal reaches a thread inside usleep at once");
        check(spin_until_other_thread_runs(spin_calling),
              "a thread looping over phone functions lets the thread it waits for run");
        {
            // Unicorn (the PC's engine) has no time slicing inside game code yet.
            int (*uses_translator)(void) = (int (*)(void))dlsym(RTLD_DEFAULT, "arm32_bridge_uses_translator");
            if (uses_translator && uses_translator())
                check(spin_until_other_thread_runs(spin_plain),
                      "a thread spinning without calls or YIELD lets the thread it waits for run");
        }
        check(multiplies_arm() && multiplies_thumb(), "UMAAL / SMMUL / SMMULR / SMMLA (ARM and Thumb)");
        check(halfword_multiplies_arm() && halfword_multiplies_thumb(), "SMLA<x><y> with Q flag / SMUL<x><y> / PKHBT / PKHTB (ARM and Thumb)");
        check(saturates_arm() && saturates_asr32_arm() && saturates_thumb(),
              "USAT / SSAT / USAT16 / SSAT16: every width, LSL / ASR, Q flag, conditional, Rd = Rn (ARM and Thumb)");
        check(neon_extras_arm() && neon_extras_thumb(), "NEON lanes, VMOVL/VSHLL, VCVT, VMAX/VMIN, immediates, permutes (ARM and Thumb)");
        check(angry_birds_extras(), "VMULL/VMLAL/VMLSL/VQDMULL/VQDMULH by a scalar, VTBL/VTBX with 1-4 registers (ARM and Thumb)");
        check(apsr_ok(), "MSR APSR_nzcvq / APSR_g and MRS APSR round trip (ARM and Thumb)");
        check(card_wars_extras(), "LDREXD/STREX in an IT block, VMUL/VMLA/VMLS.I16/I32 by a scalar, LDM of every register and of SP+PC (ARM)");
        check(fixed_ok_arm() && fixed_ok_thumb(),
              "VCVT float <-> fixed point (F32/F64, S32/U32/S16/U16) and VSHLL by the element size (ARM and Thumb)");
        check(neon_d64_ok_arm() && neon_d64_ok_thumb(),
              "NEON 64-bit lanes in D registers: VSHL/VRSHL/VQSHL by register, VQADD/VQSUB, VADD/VSUB (ARM and Thumb)");
        check(neon_shift_long_arm() && neon_shift_long_thumb(),
              "NEON shifts by immediate, narrowing shifts, VCVT fixed point, long/wide/narrow forms, FPSCR.QC (ARM and Thumb)");
        check(stored_pc_offset() == 4, "STM storing PC (ARM)");
        check(raw_getpid_arm() == getpid() && raw_getpid_thumb() == getpid(), "raw svc system call (ARM and Thumb)");
        {
            unsigned arm_sum = neon_coverage_checksum(neon_coverage_arm), thumb_sum = neon_coverage_checksum(neon_coverage_thumb);
            __android_log_print(ANDROID_LOG_INFO, TAG, "neon coverage checksum %08x", arm_sum);
            for (unsigned i = 0; i < sizeof neon_coverage_out; i++)
                if (neon_coverage_out[i] != neon_coverage_previous[i]) {
                    __android_log_print(ANDROID_LOG_INFO, TAG, "neon coverage: ARM and Thumb first differ at byte %u (result %u): %02x vs %02x",
                                        i, i / 16, neon_coverage_previous[i], neon_coverage_out[i]);
                    break;
                }
            check(arm_sum == thumb_sum, "NEON coverage: ARM and Thumb give the same results");
        }
        check(neon_then_vfp_arm() == 0x3EAAAAAA && neon_then_vfp_thumb() == 0x3EAAAAAA,
              "VFP rounding mode after a NEON block loops back (ARM and Thumb)");
        check(reverse_subtract_with_carry() && push_stack_pointer(), "RSC and STM {sp, lr} with sp! (ARM)");
    }

    {
        check(dlopen_waits_for_start_up(), "two threads opening a library both wait for its start-up code");
        check(ping_pong_without_lost_wakeups(), "mutex + condition and semaphore ping-pong without lost wake-ups");
        check(futex_wake_counts(), "futex wake counts: 3 sleepers, wake 2 then 2; timed waits racing wakes");
        check(handler_reads_thread_data(), "a signal handler reads thread-specific data its thread keeps changing");
        check(patched_literals_seen(), "made code (heap, library data): a literal patched after the block's end (constant, call target) is seen");
        if (bridge_flag("arm32_bridge_runs_in_parallel"))
            check(signals_reach_blocked_read(), "two signals reach a thread blocked in read() while it stays blocked");
        int gl = gl_state_follows_context();
        if (gl < 0)
            __android_log_print(ANDROID_LOG_INFO, TAG, "not runnable: GL state follows the context (no GL context here)");
        else
            check(gl == 1, "GL state follows the context: binding seen on another thread, unmap from a sharing context");
        // These have threads spin-wait without calls: Unicorn alone cannot
        // take the guest lock from a thread like that.
        if (bridge_flag("arm32_bridge_uses_translator")) {
            // every block runs twice, or every atomic runs in Unicorn: fewer rounds
            if (bridge_flag("arm32_bridge_is_checking") || bridge_flag("arm32_bridge_forces_fallbacks")) {
                race_adds = 2000;
                small_rounds = 50;
            }
            check(shared_counters_exact(), "four threads on shared counters: atomics (32/64-bit), kuser cmpxchg, mutex, SWP lock, CP15 barriers");
            check(small_counters_exact(), "four threads on 8- and 16-bit atomics, exact per round, neighbours untouched");
            check(once_from_four_threads(), "pthread_once from four threads at once runs once");
            check(code_rewrite_across_threads(), "code rewritten while other threads run it (calls and a spinning thread)");
            check(same_bytes_flushes_across_threads(), "code flushed unchanged while other threads run it, then changed and changed back");
            check(signals_during_phone_calls(), "1000 signals to a thread making phone calls, each handled once");
            check(signal_reaches_spinning_thread(), "a signal reaches a thread busy in a loop without calls");
            check(signal_reaches_callback(), "a signal reaches a thread spinning in a qsort callback");
            if (!bridge_flag("arm32_bridge_is_checking")) { // timing means nothing when every block runs twice
                bool overlap = busy_threads_overlap();
                if (bridge_flag("arm32_bridge_runs_in_parallel")) check(overlap, "four busy threads run at the same time");
            }
        }
    }

    {
        int pair[2] = {-1, -1};
        bool made = socketpair(AF_UNIX, SOCK_STREAM, 0, pair) == 0 && pair[0] > 2 && pair[1] > 2;
        char got[8] = {0};
        struct pollfd ready = {pair[1], POLLIN, 0};
        bool moved = made && send(pair[0], "ping", 4, 0) == 4 && poll(&ready, 1, 1000) == 1 &&
                     recv(pair[1], got, sizeof got, 0) == 4 && strcmp(got, "ping") == 0;
        // The receive timeout must work: recv on an empty socket gives up after it.
        struct timeval short_wait = {0, 200000};
        double before = seconds_now();
        bool timed_out = made && setsockopt(pair[1], SOL_SOCKET, SO_RCVTIMEO, &short_wait, sizeof short_wait) == 0 &&
                         recv(pair[1], got, sizeof got, 0) == -1 && (errno == EAGAIN || errno == EWOULDBLOCK);
        double took = seconds_now() - before;
        timed_out = timed_out && took >= 0.15 && took < 2.0;
        // And read back as set. qemu-user answers this getsockopt with no value (size 0);
        // only then is the read-back skipped (a real kernel always returns the value).
        struct timeval wait = {2, 500000}, back = {0, 0};
        socklen_t size = sizeof back;
        bool set = made && setsockopt(pair[1], SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait) == 0;
        bool read = set && getsockopt(pair[1], SOL_SOCKET, SO_RCVTIMEO, &back, &size) == 0;
        bool timeout = read && back.tv_sec == 2 && back.tv_usec == 500000 && size == sizeof back;
        if (read && size == 0) {
            skip("receive timeout read back", "this system's getsockopt(SO_RCVTIMEO) returns no value (size 0)");
            timeout = true;
        }
        if (made) { close(pair[0]); close(pair[1]); }
        check(moved && timed_out && set && timeout, "socketpair, send / poll / recv, receive timeout option");

        unsigned char binary[4] = {0};
        char text[INET_ADDRSTRLEN] = {0};
        bool addresses = inet_pton(AF_INET, "10.1.2.3", binary) == 1 && binary[0] == 10 && binary[3] == 3 &&
                         inet_ntop(AF_INET, binary, text, sizeof text) == text && strcmp(text, "10.1.2.3") == 0 &&
                         inet_addr("127.0.0.1") == htonl(0x7f000001);
        struct addrinfo hints = {}, *found = nullptr;
        hints.ai_family = AF_INET;
        hints.ai_socktype = SOCK_STREAM;
        hints.ai_flags = AI_NUMERICHOST;
        bool resolved = getaddrinfo("127.0.0.1", "80", &hints, &found) == 0 && found && found->ai_family == AF_INET &&
                        found->ai_addrlen == sizeof(struct sockaddr_in) &&
                        ((struct sockaddr_in *)found->ai_addr)->sin_port == htons(80) &&
                        ((struct sockaddr_in *)found->ai_addr)->sin_addr.s_addr == htonl(0x7f000001);
        if (found) freeaddrinfo(found);
        int tcp = socket(AF_INET, SOCK_STREAM, 0);
        struct sockaddr_in local = {};
        local.sin_family = AF_INET;
        local.sin_addr.s_addr = htonl(0x7f000001);
        socklen_t local_size = sizeof local;
        bool listening = tcp > 2 && bind(tcp, (struct sockaddr *)&local, sizeof local) == 0 && listen(tcp, 1) == 0 &&
                         getsockname(tcp, (struct sockaddr *)&local, &local_size) == 0 && local.sin_port != 0;
        if (tcp >= 0) close(tcp);
        check(addresses && resolved && listening, "inet_pton / inet_ntop / getaddrinfo / TCP socket bind + listen");
    }

    {
        // Functions Broken Age needs (2026-10-14).
        char joined[16] = "ab";
        strncat(joined, "cdef", 2);
        char transformed[8];
        size_t length = strxfrm(transformed, "xyz", sizeof transformed);
        volatile double twelve = 12.0;
        int exponent = 0;
        double fraction = frexp(twelve, &exponent);
        check(strcmp(joined, "abcd") == 0 && strcoll("a", "b") < 0 && length == 3 && strcmp(transformed, "xyz") == 0 &&
                  fraction == 0.75 && exponent == 4,
              "strncat / strcoll / strxfrm / frexp");
        wchar_t wide[] = L"Hello";
        wchar_t copy[8];
        wchar_t when[32];
        struct tm moment = {};
        moment.tm_year = 115;
        moment.tm_mon = 4;
        moment.tm_mday = 14;
        check(towlower(L'\u00c9') == L'\u00e9' && towupper(L'q') == L'Q' && iswctype(L'7', wctype("digit")) &&
                  !iswctype(L'x', wctype("upper")) && wctype("nonsense") == 0 && btowc('A') == L'A' &&
                  btowc(0xC3) == WEOF && wctob(L'z') == 'z' && wctob(L'\u00e9') == EOF && wmemchr(wide, L'l', 5) == wide + 2 &&
                  wmemcmp(wide, L"Help", 4) < 0 && wcscoll(L"a", L"a") == 0 && wcsxfrm(copy, wide, 8) == 5 &&
                  wcscmp(copy, wide) == 0 && wcsftime(when, 32, L"%Y-%m-%d", &moment) == 10 && wcscmp(when, L"2015-05-14") == 0,
              "wide character functions");
        FILE *scratch = tmpfile();
        bool wide_file = false;
        if (scratch) {
            setbuf(scratch, nullptr);
            putwc(L'\u00e9', scratch);
            putwc(L'x', scratch);
            rewind(scratch);
            wint_t first = getwc(scratch);
            ungetwc(first, scratch);
            wide_file = getwc(scratch) == L'\u00e9' && getwc(scratch) == L'x' && getwc(scratch) == WEOF;
            fclose(scratch);
        }
        char name[L_tmpnam];
        check(wide_file && tmpnam(name) == name && name[0] == '/', "tmpfile / setbuf / putwc / getwc / ungetwc / tmpnam");
        FILE *command = popen("echo hi", "r");
        char said[8] = "";
        if (command) {
            fgets(said, sizeof said, command);
        }
        check(command && strcmp(said, "hi\n") == 0 && pclose(command) == 0, "popen / pclose");
        int ends[2];
        int waiting = 0;
        char received[8] = "";
        struct iovec parts[2] = {{(void *)"wri", 3}, {(void *)"tev", 3}};
        bool written = pipe(ends) == 0 && writev(ends[1], parts, 2) == 6 && ioctl(ends[0], FIONREAD, &waiting) == 0 &&
                       waiting == 6 && read(ends[0], received, 6) == 6 && strcmp(received, "writev") == 0;
        close(ends[0]);
        close(ends[1]);
        check(written, "writev / ioctl FIONREAD");
        struct in_addr loopback;
        loopback.s_addr = htonl(0x7f000001);
        auto is_loopback = [](struct hostent *host) {
            return host && host->h_addrtype == AF_INET && host->h_length == 4 && host->h_addr_list[0] &&
                   ((struct in_addr *)host->h_addr_list[0])->s_addr == htonl(0x7f000001);
        };
        bool numeric = is_loopback(gethostbyname("127.0.0.1"));
        bool named = is_loopback(gethostbyname("localhost"));
        if (!named) {
            // Only skipped when the system itself can't resolve the name (no hosts file, no DNS).
            struct addrinfo hints = {}, *found = nullptr;
            hints.ai_family = AF_INET;
            int system = getaddrinfo("localhost", nullptr, &hints, &found);
            if (found) freeaddrinfo(found);
            if (system != 0) {
                skip("gethostbyname(\"localhost\")", "this system can't resolve localhost either (getaddrinfo fails)");
                named = true;
            }
        }
        check(strcmp(inet_ntoa(loopback), "127.0.0.1") == 0 && numeric && named, "inet_ntoa / gethostbyname");
        // What Broken Age does at start: list the network interfaces, then read each one's flags.
        int udp = socket(AF_INET, SOCK_DGRAM, 0);
        struct ifreq interfaces[10];
        struct ifconf list;
        list.ifc_len = sizeof interfaces;
        list.ifc_req = interfaces;
        bool listed = udp >= 0 && ioctl(udp, SIOCGIFCONF, &list) == 0 && list.ifc_len >= (int)sizeof(struct ifreq) &&
                      list.ifc_len % sizeof(struct ifreq) == 0 && interfaces[0].ifr_addr.sa_family == AF_INET;
        bool has_loopback = false;
        for (int i = 0; listed && i < list.ifc_len / (int)sizeof(struct ifreq); i++) {
            struct ifreq one = interfaces[i];
            if (ioctl(udp, SIOCGIFFLAGS, &one) == 0 && (one.ifr_flags & IFF_LOOPBACK) &&
                ((struct sockaddr_in *)&interfaces[i].ifr_addr)->sin_addr.s_addr == htonl(0x7f000001))
                has_loopback = true;
        }
        if (udp >= 0) close(udp);
        check(listed && has_loopback && ioctl(0, 0x1234, nullptr) == -1 && errno == ENOTTY,
              "ioctl SIOCGIFCONF / SIOCGIFFLAGS / unknown request");
    }

    {
        // Functions Angry Birds needs (2026-10-14).
        volatile float two_and_half = 2.5f, three_and_half = 3.5f;
        int copy = dup(1);
        check(lrintf(two_and_half) == 2 && lrintf(three_and_half) == 4 && copy > 2 && close(copy) == 0 &&
                  __page_size == (unsigned)getpagesize() && sys_siglist[SIGSEGV] && strlen(sys_siglist[SIGSEGV]) > 0 &&
                  print_through_vprintf("%s %d\n", "vprintf", 7) == 10,
              "lrintf / dup / __page_size / sys_siglist / vprintf");
        check(fnmatch("*.txt", "notes.txt", 0) == 0 && fnmatch("*.txt", "dir/notes.txt", FNM_PATHNAME) == FNM_NOMATCH &&
                  fnmatch("A*", "apple", FNM_CASEFOLD) == 0 && pathconf("/", _PC_NAME_MAX) == 255,
              "fnmatch / pathconf");
        DIR *directory = opendir("/proc/self");
        struct dirent entry, *result = nullptr;
        bool found_status = false;
        while (directory && readdir_r(directory, &entry, &result) == 0 && result) {
            if (result == &entry && strcmp(entry.d_name, "status") == 0) found_status = true;
        }
        if (directory) closedir(directory);
        struct statfs disk;
        check(found_status && statfs("/", &disk) == 0 && disk.f_bsize > 0 && disk.f_blocks > 0, "readdir_r / statfs");
        char name[L_tmpnam];
        tmpnam(name);
        FILE *made = fopen(name, "w");
        if (made) fclose(made);
        struct utimbuf times = {1000000, 2000000};
        struct stat after;
        check(made && utime(name, &times) == 0 && stat(name, &after) == 0 && after.st_mtime == 2000000 &&
                  after.st_atime == 1000000 && unlink(name) == 0,
              "utime");
        Dl_info info;
        check(dladdr((void *)run_all, &info) && strstr(info.dli_fname, "selftest") && info.dli_sname &&
                  strcmp(info.dli_sname, "run_all") == 0 && info.dli_saddr == (void *)run_all,
              "dladdr");
        char interface_name[IF_NAMESIZE] = "";
        unsigned loopback = if_nametoindex("lo");
        struct servent *web = getservbyport(htons(80), "tcp");
        check(loopback > 0 && if_indextoname(loopback, interface_name) == interface_name && strcmp(interface_name, "lo") == 0 &&
                  web && strcmp(web->s_name, "http") == 0 && web->s_port == htons(80) && strcmp(web->s_proto, "tcp") == 0,
              "if_nametoindex / if_indextoname / getservbyport");
        pthread_cond_t never = PTHREAD_COND_INITIALIZER;
        pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
        struct timespec deadline;
        clock_gettime(CLOCK_MONOTONIC, &deadline);
        deadline.tv_nsec += 20000000;
        if (deadline.tv_nsec >= 1000000000) {
            deadline.tv_sec++;
            deadline.tv_nsec -= 1000000000;
        }
        double before = seconds_now();
        pthread_mutex_lock(&lock);
        int waited = pthread_cond_timedwait_monotonic_np(&never, &lock, &deadline);
        pthread_mutex_unlock(&lock);
        check(waited == ETIMEDOUT && seconds_now() - before < 2.0, "pthread_cond_timedwait_monotonic_np");
    }

    {
        // Functions Assassin's Creed Pirates needs (2026-10-14).
        char text[64];
        wchar_t wide[32];
        snprintf(text, sizeof text, "%ls|%lc", L"wide", (wint_t)L'x');
        int printed = wide_print(wide, 32, L"%ls=%d %s", L"wide", 5, "narrow");
        bool too_small = wide_print(wide + 20, 4, L"%d", 123456) == -1;
        check(strcmp(text, "wide|x") == 0 && printed == 13 && wcscmp(wide, L"wide=5 narrow") == 0 && too_small,
              "printf %ls %lc / vswprintf");
        wchar_t decoded[8];
        check(mbstowcs(nullptr, "h\xc3\xa9llo", 0) == 5 && mbstowcs(decoded, "h\xc3\xa9llo", 8) == 5 && decoded[1] == 0xe9 &&
                  decoded[5] == 0 && atoll("123456789012") == 123456789012LL,
              "mbstowcs / atoll");
        void *block = malloc(10);
        struct mallinfo heap = mallinfo();
        check(block && malloc_usable_size(block) >= 10 && dlmalloc_usable_size(block) == malloc_usable_size(block) && heap.arena > 0,
              "malloc_usable_size / dlmalloc_usable_size / mallinfo");
        free(block);
        long page = sysconf(_SC_PAGESIZE);
        char *mapped = (char *)mmap(nullptr, page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        bool remapped = false;
        if (mapped != MAP_FAILED) {
            mapped[0] = 'm';
            mapped[page - 1] = 'z';
            char *grown = (char *)mremap(mapped, page, page * 3, MREMAP_MAYMOVE);
            remapped = grown != MAP_FAILED && grown[0] == 'm' && grown[page - 1] == 'z' && grown[page * 3 - 1] == 0 &&
                       mremap(grown, page * 3, page, 0) == grown && munmap(grown, page) == 0;
        }
        check(remapped, "mremap");
        struct sockaddr_in address = {};
        address.sin_family = AF_INET;
        address.sin_port = htons(80);
        address.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
        char host[64] = "", service[16] = "";
        int named = getnameinfo((struct sockaddr *)&address, sizeof address, host, sizeof host, service, sizeof service,
                                NI_NUMERICHOST | NI_NUMERICSERV);
        check(named == 0 && strcmp(host, "127.0.0.1") == 0 && strcmp(service, "80") == 0, "getnameinfo");
        // A real SIGPROF timer would end this test a second from now.
        struct itimerval profile = {{0, 0}, {1, 0}}, stopped = {{0, 0}, {0, 0}}, old;
        check(setitimer(ITIMER_PROF, &profile, nullptr) == 0 && setitimer(ITIMER_PROF, &stopped, &old) == 0 &&
                  old.it_value.tv_sec == 1 && setitimer(99, &stopped, nullptr) == -1,
              "setitimer");
        char name[L_tmpnam];
        tmpnam(name);
        int fd = open(name, O_CREAT | O_RDWR, 0644);
        struct timeval times[2] = {{3000000, 0}, {4000000, 0}};
        struct stat after;
        check(fd >= 0 && fchmod(fd, 0600) == 0 && fchown(fd, (uid_t)-1, (gid_t)-1) == 0 && utimes(name, times) == 0 &&
                  fstat(fd, &after) == 0 && (after.st_mode & 0777) == 0600 && after.st_mtime == 4000000 &&
                  after.st_atime == 3000000 && close(fd) == 0 && unlink(name) == 0,
              "fchmod / fchown / utimes");
        DIR *directory = opendir("/proc/self");
        int first = 0, second = 0;
        while (directory && readdir(directory)) first++;
        if (directory) {
            rewinddir(directory);
            while (readdir(directory)) second++;
            closedir(directory);
        }
        check(first > 2 && first == second, "rewinddir");
        const char *signal_name = strsignal(SIGSEGV);
        check(setenv("ARM32_SELFTEST", "yes", 1) == 0 && getenv("ARM32_SELFTEST") && strcmp(getenv("ARM32_SELFTEST"), "yes") == 0 &&
                  setenv("ARM32_SELFTEST", "no", 0) == 0 && strcmp(getenv("ARM32_SELFTEST"), "yes") == 0 && signal_name &&
                  strcmp(signal_name, sys_siglist[SIGSEGV]) == 0,
              "setenv / strsignal");
        sem_t semaphore;
        volatile float one = 1.0f, endless = INFINITY;
        check(sem_init(&semaphore, 0, 0) == 0 && sem_close(&semaphore) == 0 && __isfinitef(one) && !__isfinitef(endless),
              "sem_close / __isfinitef");
        pthread_cond_t never = PTHREAD_COND_INITIALIZER;
        pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
        struct timespec relative = {0, 20000000};
        double before = seconds_now();
        pthread_mutex_lock(&lock);
        int waited = pthread_cond_timedwait_relative_np(&never, &lock, &relative);
        pthread_mutex_unlock(&lock);
        double took = seconds_now() - before;
        check(waited == ETIMEDOUT && took >= 0.015 && took < 2.0, "pthread_cond_timedwait_relative_np");

        // Waiting for another thread in a plain loop, with no phone function
        // calls: the other thread must still get to run (Unicorn mode once froze here).
        pthread_t setter;
        spin_flag = 0;
        pthread_create(&setter, nullptr, set_spin_flag, nullptr);
        unsigned spins = 0;
        while (!spin_flag && spins < 2000000000u) spins++;
        check(spin_flag == 1, "spinning thread lets others run");
        pthread_join(setter, nullptr);
    }

    {
        // Functions Rule the Kingdom needs (2026-10-25). Called by symbol name:
        // the NDK headers would inline the character tests.
        check(c_iscntrl('\n') && !c_iscntrl('a') && c_isprint(' ') && !c_isprint('\t') && c_ispunct('!') && !c_ispunct('a') &&
                  !c_ispunct(' ') && c_islower('q') && !c_islower('Q') && !c_isprint(200),
              "iscntrl / isprint / ispunct / islower");
        check(c_iswalpha(L'é') && !c_iswalpha(L'3') && c_iswcntrl(L'\n') && c_iswdigit(L'7') && !c_iswdigit(L'x') &&
                  c_iswprint(L'é') && !c_iswprint(L'\n') && c_iswpunct(L'?') && !c_iswpunct(L'b') && c_iswspace(L'\t') &&
                  !c_iswspace(L'x') && c_iswupper(L'É') && !c_iswupper(L'e') && c_iswxdigit(L'F') && !c_iswxdigit(L'g'),
              "iswalpha / iswcntrl / iswdigit / iswprint / iswpunct / iswspace / iswupper / iswxdigit");
        wchar_t padded[6];
        wmemset(padded, L'#', 6);
        wchar_t cut[3];
        bool wide_copy = c_wcsncpy(padded, L"ab", 5) == padded && wcscmp(padded, L"ab") == 0 && padded[4] == 0 && padded[5] == L'#' &&
                         c_wcsncpy(cut, L"xyz", 3) == cut && cut[2] == L'z';
        char joined[8] = "abc";
        size_t full = c_strlcat(joined, "defgh", sizeof joined);
        char small[4] = "ab";
        size_t over = c_strlcat(small, "xyz", 2);
        check(wide_copy && full == 8 && strcmp(joined, "abcdefg") == 0 && over == 5 && strcmp(small, "ab") == 0, "wcsncpy / strlcat");
        FILE *scratch = tmpfile();
        bool positions = false;
        if (scratch) {
            fputs("hello world", scratch);
            fseek(scratch, 6, SEEK_SET);
            fpos_t mark;
            positions = c_fgetpos(scratch, &mark) == 0 && fgetc(scratch) == 'w' && fseek(scratch, 0, SEEK_SET) == 0 &&
                        c_fsetpos(scratch, &mark) == 0 && fgetc(scratch) == 'w' && ftell(scratch) == 7;
            fclose(scratch);
        }
        check(positions, "fgetpos / fsetpos");

        // Past 2 GB a 32-bit position doesn't fit: bionic's fgetpos stores ftello's -1 and
        // fails with EOVERFLOW, as does ftell. The 64-bit calls still see the position.
        FILE *large = tmpfile();
        bool overflow = false;
        if (large) {
            fpos_t mark = 123;
            const off64_t three_gb = 3LL << 30;
            bool beyond = c_fseeko64(large, three_gb, SEEK_SET) == 0 && c_ftello64(large) == three_gb;
            errno = 0;
            bool get_failed = c_fgetpos(large, &mark) == -1 && errno == EOVERFLOW && mark == (fpos_t)-1;
            errno = 0;
            bool tell_failed = c_ftell(large) == -1 && errno == EOVERFLOW;
            overflow = beyond && get_failed && tell_failed;
            fclose(large);
        }
        check(overflow, "fseeko64 / ftello64; fgetpos and ftell past 2 GB fail with EOVERFLOW like bionic");

        // h_errno: one per thread, set by a failed gethostbyname.
        pthread_t other;
        void *other_address = nullptr;
        bool own = pthread_create(&other, nullptr, h_errno_address, nullptr) == 0 && pthread_join(other, &other_address) == 0 &&
                   other_address && other_address != (void *)&h_errno;
        h_errno = 0;
        bool missing = gethostbyname("no-such-host.invalid") == nullptr;
        int reason = h_errno;
        check(own && missing && (reason == HOST_NOT_FOUND || reason == TRY_AGAIN || reason == NO_DATA),
              "__get_h_errno per thread, set by a failed gethostbyname");
    }

    {
        // Wide character classes as the phone's bionic has them (ICU4X): unassigned code points
        // aren't printable, format characters (Cf) are; only Pd/Ps/Pe/Pc/Po are punctuation;
        // digits are every decimal digit (Nd: U+0663 yes, superscript two U+00B2 no).
        if (bridge_flag("arm32_bridge_wide_classes_from_phone")) {
            check(!c_iswprint(0x0378) && c_iswprint(0x200B) && c_iswprint(0x00E9) && !c_iswprint(0xD800) &&
                      c_iswpunct(0x2014) && c_iswpunct(0x3001) && c_iswpunct(0x00BF) && !c_iswpunct(0x00AB) &&
                      !c_iswpunct(0x20AC) && !c_iswpunct(0x200B) && !c_iswpunct(0x0378) && c_iswdigit(0x0663) &&
                      !c_iswdigit(0x00B2),
                  "iswprint / iswpunct match bionic for unassigned, format, symbol and quote characters");
        } else {
            skip("iswprint / iswpunct bionic cases", "this build doesn't run on Android's C library (wide classes are approximated)");
        }
    }

    __android_log_print(ANDROID_LOG_INFO, TAG, "%d failures", failures);
    return failures;
}

static JavaVM *saved_vm;
extern "C" JNIEXPORT jint JNI_OnLoad(JavaVM *vm, void *) {
    saved_vm = vm;
    JNIEnv *env = nullptr;
    if (vm->GetEnv((void **)&env, JNI_VERSION_1_4) != JNI_OK) return -1;
    jclass helper = env->FindClass("org/cocos2dx/lib/Cocos2dxHelper");
    jmethodID method = env->GetStaticMethodID(helper, "getCurrentLanguage", "()Ljava/lang/String;");
    jstring language = (jstring)env->CallStaticObjectMethod(helper, method);
    const char *chars = env->GetStringUTFChars(language, nullptr);
    bool ok = strcmp(chars, "en") == 0;
    env->ReleaseStringUTFChars(language, chars);
    jstring made = env->NewStringUTF("round trip");
    const char *back = env->GetStringUTFChars(made, nullptr);
    ok = ok && strcmp(back, "round trip") == 0;
    return ok ? JNI_VERSION_1_4 : -2;
}
