// Exercise Android's 32-bit threads, signals, timers, process, time, random, search, and getopt calls.
// The guest self-test runs these checks through the normal loader to cover the Step 4 libc interfaces.
// Main parts, in order: external declarations, thread/signal/timer check, environment/time/process check,
// and random/search/getopt check.

#include <errno.h>
#include <getopt.h>
#include <pthread.h>
#include <search.h>
#include <signal.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/sysinfo.h>
#include <time.h>
#include <unistd.h>

extern "C" int __atomic_cmpxchg(int old_value, int new_value, volatile int *target);
extern "C" int __atomic_swap(int new_value, volatile int *target);
extern "C" int __atomic_inc(volatile int *target);
extern "C" int __atomic_dec(volatile int *target);
extern "C" int pthread_mutex_lock_timeout_np(pthread_mutex_t *mutex, unsigned milliseconds);
extern "C" int __rt_sigtimedwait(const uint64_t *set, siginfo_t *info, const struct timespec *timeout, size_t size);
extern "C" struct tm *gmtime64_r(const int64_t *seconds, struct tm *output);
extern "C" int64_t timegm64(const struct tm *broken_down);
extern "C" const char *const sys_signame[];
extern "C" int __isthreaded;
extern "C" const char *__progname;
extern "C" char **environ;
extern "C" int optreset;
extern "C" void tdestroy(void *root, void (*free_node)(void *));

struct MutexWorkerArgs {
    pthread_mutex_t *mutex;
    int timeout_status;
    int timedlock_status;
    int worker_tid;
};

static void *contend_mutex_worker(void *raw_argument) {
    auto *worker = static_cast<MutexWorkerArgs *>(raw_argument);
    worker->worker_tid = pthread_gettid_np(pthread_self());
    worker->timeout_status = pthread_mutex_lock_timeout_np(worker->mutex, 15);
    struct timespec expired = {0, 0};
    worker->timedlock_status = pthread_mutex_timedlock(worker->mutex, &expired);
    return nullptr;
}

static volatile int timer_callback_hits = 0;
static volatile int timer_callback_cookie = 0;

static void on_timer_thread(union sigval value) {
    timer_callback_cookie = value.sival_int;
    __atomic_inc(&timer_callback_hits);
}

static int compare_integers(const void *left, const void *right) {
    int first = *static_cast<const int *>(left);
    int second = *static_cast<const int *>(right);
    return (first > second) - (first < second);
}

static int walked_total = 0;

static void visit_tree_node(const void *node, VISIT order, int depth) {
    (void)depth;
    if (order == postorder || order == leaf) {
        const int *stored = *static_cast<const int *const *>(node);
        walked_total += *stored;
    }
}

static int freed_nodes = 0;

static void count_freed_node(void *item) {
    (void)item;
    freed_nodes += 1;
}

extern "C" int check_thread_signals_and_timers() {
    volatile int word = 10;
    bool valid = __atomic_cmpxchg(10, 20, &word) == 0 && word == 20 && __atomic_cmpxchg(10, 30, &word) == 1 &&
                 word == 20 && __atomic_swap(40, &word) == 20 && word == 40 && __atomic_inc(&word) == 40 &&
                 word == 41 && __atomic_dec(&word) == 41 && word == 40;

    pthread_mutexattr_t mutex_attributes;
    int shared_flag = -1;
    valid &= pthread_mutexattr_init(&mutex_attributes) == 0 &&
             pthread_mutexattr_setpshared(&mutex_attributes, PTHREAD_PROCESS_SHARED) == 0 &&
             pthread_mutexattr_getpshared(&mutex_attributes, &shared_flag) == 0 &&
             shared_flag == PTHREAD_PROCESS_SHARED;

    pthread_mutex_t mutex;
    valid &= pthread_mutex_init(&mutex, &mutex_attributes) == 0 && pthread_mutexattr_destroy(&mutex_attributes) == 0;
    valid &= pthread_mutex_lock(&mutex) == 0;

    MutexWorkerArgs worker = {&mutex, 0, 0, 0};
    pthread_t child = 0;
    valid &= pthread_create(&child, nullptr, contend_mutex_worker, &worker) == 0;
    int reported_tid = pthread_gettid_np(child);
    clockid_t child_clock = 0;
    valid &= pthread_getcpuclockid(child, &child_clock) == 0;
    valid &= pthread_join(child, nullptr) == 0;
    valid &= reported_tid > 0 && reported_tid == worker.worker_tid;
    valid &= worker.timeout_status == EBUSY && worker.timedlock_status == ETIMEDOUT;
    valid &= pthread_mutex_unlock(&mutex) == 0 && pthread_mutex_destroy(&mutex) == 0;

    pthread_rwlock_t rwlock;
    struct timespec past = {0, 0};
    valid &= pthread_rwlock_init(&rwlock, nullptr) == 0 && pthread_rwlock_timedwrlock(&rwlock, &past) == 0 &&
             pthread_rwlock_unlock(&rwlock) == 0 && pthread_rwlock_timedrdlock(&rwlock, &past) == 0 &&
             pthread_rwlock_unlock(&rwlock) == 0 && pthread_rwlock_destroy(&rwlock) == 0;

    // Reject non-timer clocks like CLOCK_MONOTONIC_RAW, then test SIGEV_SIGNAL + __rt_sigtimedwait.
    timer_t invalid_timer = nullptr;
    errno = 0;
    valid &= timer_create(CLOCK_MONOTONIC_RAW, nullptr, &invalid_timer) == -1 && errno != 0;

    sigset_t saved_mask;
    sigset_t timer_mask;
    sigemptyset(&timer_mask);
    sigaddset(&timer_mask, SIGALRM);
    valid &= pthread_sigmask(SIG_BLOCK, &timer_mask, &saved_mask) == 0;

    struct sigevent signal_event = {};
    signal_event.sigev_notify = SIGEV_SIGNAL;
    signal_event.sigev_signo = SIGALRM;
    signal_event.sigev_value.sival_int = 0x1357;
    timer_t signal_timer = nullptr;
    struct itimerspec arm = {};
    arm.it_value.tv_nsec = 10000000;
    valid &= timer_create(CLOCK_MONOTONIC, &signal_event, &signal_timer) == 0 &&
             timer_settime(signal_timer, 0, &arm, nullptr) == 0;

    uint64_t wait_bits = 1ULL << (SIGALRM - 1);
    siginfo_t received = {};
    struct timespec wait_limit = {2, 0};
    int got_signal = __rt_sigtimedwait(&wait_bits, &received, &wait_limit, sizeof(wait_bits));
    valid &= got_signal == SIGALRM && received.si_code == SI_TIMER && received.si_value.sival_int == 0x1357;
    valid &= timer_delete(signal_timer) == 0;
    valid &= pthread_sigmask(SIG_SETMASK, &saved_mask, nullptr) == 0;

    // Exercise SIGEV_THREAD with a caller-supplied stack.
    constexpr size_t stack_bytes = 65536;
    void *custom_stack = mmap(nullptr, stack_bytes, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (custom_stack == MAP_FAILED) return 1;
    pthread_attr_t thread_attributes;
    valid &= pthread_attr_init(&thread_attributes) == 0 &&
             pthread_attr_setstack(&thread_attributes, custom_stack, stack_bytes) == 0;
    timer_callback_hits = 0;
    timer_callback_cookie = 0;
    struct sigevent thread_event = {};
    thread_event.sigev_notify = SIGEV_THREAD;
    thread_event.sigev_notify_function = on_timer_thread;
    thread_event.sigev_notify_attributes = &thread_attributes;
    thread_event.sigev_value.sival_int = 0x2468;
    timer_t thread_timer = nullptr;
    struct itimerspec periodic = {};
    periodic.it_value.tv_nsec = 10000000;
    periodic.it_interval.tv_nsec = 10000000;
    valid &= timer_create(CLOCK_MONOTONIC, &thread_event, &thread_timer) == 0 &&
             timer_settime(thread_timer, 0, &periodic, nullptr) == 0;
    for (int i = 0; i < 200 && timer_callback_hits < 2; i++) {
        usleep(10000);
    }
    valid &= timer_delete(thread_timer) == 0 && timer_callback_hits >= 2 && timer_callback_cookie == 0x2468;
    usleep(30000);
    pthread_attr_destroy(&thread_attributes);
    munmap(custom_stack, stack_bytes);
    return valid ? 0 : 1;
}

extern "C" int check_environment_time_and_process() {
    char mutable_entry[32];
    strcpy(mutable_entry, "BRIDGE_STEP4_A=first");
    bool valid = putenv(mutable_entry) == 0 && strcmp(getenv("BRIDGE_STEP4_A"), "first") == 0;
    // Mutating and renaming the caller-owned putenv buffer must immediately hide the old key.
    strcpy(mutable_entry, "BRIDGE_STEP4_B=second");
    valid &= getenv("BRIDGE_STEP4_A") == nullptr && strcmp(getenv("BRIDGE_STEP4_B"), "second") == 0;
    valid &= setenv("BRIDGE_STEP4_C", "third", 1) == 0 && strcmp(getenv("BRIDGE_STEP4_C"), "third") == 0;
    bool found_in_environ = false;
    for (char **cursor = environ; cursor && *cursor; cursor++) {
        if (strcmp(*cursor, "BRIDGE_STEP4_C=third") == 0) found_in_environ = true;
    }
    valid &= found_in_environ;
    valid &= unsetenv("BRIDGE_STEP4_B") == 0 && unsetenv("BRIDGE_STEP4_C") == 0 &&
             getenv("BRIDGE_STEP4_B") == nullptr && getenv("BRIDGE_STEP4_C") == nullptr;

    setprogname("/data/local/tmp/step4-demo");
    valid &= strcmp(getprogname(), "step4-demo") == 0 && __progname != nullptr &&
             strcmp(__progname, "step4-demo") == 0;

    // 2040-01-02 03:04:05 UTC (past 32-bit 2038 overflow).
    const int64_t future_epoch = INT64_C(2209086245);
    struct tm broken = {};
    struct tm *converted = gmtime64_r(&future_epoch, &broken);
    valid &= converted == &broken && broken.tm_year == 140 && broken.tm_mon == 0 && broken.tm_mday == 2 &&
             broken.tm_hour == 3 && broken.tm_min == 4 && broken.tm_sec == 5 &&
             timegm64(&broken) == future_epoch;

    tzset();
    valid &= tzname[0] != nullptr && tzname[0][0] != '\0';
    (void)timezone;
    (void)daylight;

    struct sysinfo host_info = {};
    valid &= sysinfo(&host_info) == 0 && host_info.totalram > 0 && host_info.mem_unit >= 1;
    struct rlimit64 limit = {};
    valid &= getrlimit64(RLIMIT_NOFILE, &limit) == 0 && limit.rlim_cur > 0;
    valid &= sys_signame[1] != nullptr && strcmp(sys_signame[1], "HUP") == 0 && __isthreaded >= 0;
    return valid ? 0 : 1;
}

extern "C" int check_random_search_and_getopt() {
    char state_block[128] = {};
    char *old_state = initstate(12345u, state_block, sizeof(state_block));
    bool valid = old_state != nullptr;
    long first_run = random();
    srandom(12345u);
    valid &= random() == first_run;
    valid &= setstate(old_state) == state_block;

    unsigned seed = 77u;
    int drawn = rand_r(&seed);
    valid &= drawn >= 0 && seed != 77u;
    unsigned short xsubi[3] = {1, 2, 3};
    long forty_eight = nrand48(xsubi);
    valid &= forty_eight >= 0 && arc4random_uniform(10) < 10;

    // Search trees, linear search, and doubly linked queue.
    int values[4] = {30, 10, 20, 40};
    void *tree_root = nullptr;
    for (int i = 0; i < 3; i++) {
        valid &= tsearch(&values[i], &tree_root, compare_integers) != nullptr;
    }
    valid &= tfind(&values[1], &tree_root, compare_integers) != nullptr &&
             tfind(&values[3], &tree_root, compare_integers) == nullptr;
    walked_total = 0;
    twalk(tree_root, visit_tree_node);
    valid &= walked_total == 60;
    valid &= tdelete(&values[1], &tree_root, compare_integers) != nullptr;
    freed_nodes = 0;
    tdestroy(tree_root, count_freed_node);
    valid &= freed_nodes == 2;

    int table[4] = {5, 15, 0, 0};
    size_t count = 2;
    int key_missing = 25;
    valid &= lfind(&key_missing, table, &count, sizeof(int), compare_integers) == nullptr &&
             lsearch(&key_missing, table, &count, sizeof(int), compare_integers) == &table[2] && count == 3;

    struct QueueNode {
        QueueNode *forward;
        QueueNode *backward;
        int tag;
    };
    QueueNode head = {nullptr, nullptr, 1};
    QueueNode tail = {nullptr, nullptr, 2};
    insque(&tail, &head);
    valid &= head.forward == &tail && tail.backward == &head;
    remque(&tail);
    valid &= head.forward == nullptr;

    // getopt_long_only: single-letter short option beats 1-letter long option; optreset preserves optind.
    char program[] = "prog";
    char flag_short[] = "-x";
    char flag_long[] = "-verbose=on";
    char *arguments[] = {program, flag_short, flag_long, nullptr};
    struct option long_options[] = {
        {"x", no_argument, nullptr, 200},
        {"verbose", required_argument, nullptr, 201},
        {nullptr, 0, nullptr, 0},
    };
    optind = 1;
    optreset = 1;
    int first_option = getopt_long_only(3, arguments, "x", long_options, nullptr);
    int second_option = getopt_long_only(3, arguments, "x", long_options, nullptr);
    valid &= first_option == 'x' && second_option == 201 && optarg != nullptr && strcmp(optarg, "on") == 0;

    // Reset with nonzero optind = 2 skips argument 1 and starts at -verbose=on.
    optind = 2;
    optreset = 1;
    int resumed_option = getopt_long_only(3, arguments, "x", long_options, nullptr);
    valid &= resumed_option == 201 && optarg != nullptr && strcmp(optarg, "on") == 0;
    optind = 1;
    optreset = 1;
    return valid ? 0 : 1;
}
