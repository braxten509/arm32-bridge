// Exercise Android's 32-bit filesystem and event interfaces through the normal guest loader.
// The guest self-test calls these checks for directory traversal, filesystem status buffers,
// and event delivery. Each can also be called directly from the PC bridge.

#include <errno.h>
#include <fcntl.h>
#include <fts.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/epoll.h>
#include <sys/eventfd.h>
#include <sys/stat.h>
#include <sys/statfs.h>
#include <unistd.h>

extern "C" int __statfs64(const char *, size_t, void *);
extern "C" int __fstatfs64(int, size_t, void *);

static int compare_names(const FTSENT **left, const FTSENT **right) {
    return strcmp((*left)->fts_name, (*right)->fts_name);
}

static bool walk_children(char *root, int directory) {
    char *roots[] = {root, nullptr};
    FTS *stream = fts_open(roots, FTS_PHYSICAL | FTS_NOCHDIR, compare_names);
    if (!stream) return false;

    FTSENT *parent = fts_read(stream);
    bool valid = parent && parent->fts_info == FTS_D;
    bool requested_skip = false;
    for (FTSENT *child = valid ? fts_children(stream, 0) : nullptr; child; child = child->fts_link) {
        valid &= child->fts_parent == parent;
        if (strcmp(child->fts_name, "skip") == 0) requested_skip = fts_set(stream, child, FTS_SKIP) == 0;
    }
    // This file did not exist when the stream opened or when the root's children were listed.
    int late = openat(directory, "keep/late", O_WRONLY | O_CREAT | O_EXCL, 0600);
    if (late >= 0) close(late);
    bool saw_late = false;
    bool saw_hidden = false;
    bool saw_root_end = false;
    FTSENT *entry;
    while ((entry = fts_read(stream)) != nullptr) {
        if (entry->fts_info == FTS_F) {
            saw_late |= strcmp(entry->fts_name, "late") == 0;
            saw_hidden |= strcmp(entry->fts_name, "hidden") == 0;
        }
        if (entry == parent && entry->fts_info == FTS_DP) saw_root_end = true;
    }
    bool clean_end = errno == 0;
    return fts_close(stream) == 0 && clean_end && valid && requested_skip && saw_late && !saw_hidden && saw_root_end;
}

extern "C" int check_directory_walk() {
    char root[] = "bridge-walk-XXXXXX";
    if (!mkdtemp(root)) return 1;
    int directory = open(root, O_RDONLY | O_DIRECTORY);
    bool passed = false;
    if (directory >= 0) {
        if (mkdirat(directory, "keep", 0700) == 0 && mkdirat(directory, "skip", 0700) == 0) {
            int hidden = openat(directory, "skip/hidden", O_WRONLY | O_CREAT | O_EXCL, 0600);
            if (hidden >= 0) {
                close(hidden);
                passed = walk_children(root, directory);
            }
        }
        unlinkat(directory, "keep/late", 0);
        unlinkat(directory, "skip/hidden", 0);
        unlinkat(directory, "keep", AT_REMOVEDIR);
        unlinkat(directory, "skip", AT_REMOVEDIR);
        close(directory);
    }
    return rmdir(root) == 0 && passed ? 0 : 1;
}

extern "C" int check_filesystem_status() {
    constexpr size_t kernel_size = 84;
    constexpr unsigned char sentinel = 0xa5;
    struct statfs expected;
    int directory = open(".", O_RDONLY | O_DIRECTORY);
    if (directory < 0) return 1;
    bool valid = fstatfs(directory, &expected) == 0 && expected.f_bsize != 0;
    const size_t sizes[] = {kernel_size, sizeof(expected)};
    for (size_t size : sizes) {
        struct statfs actual;
        auto *bytes = reinterpret_cast<unsigned char *>(&actual);
        memset(bytes, sentinel, sizeof(actual));
        valid &= __statfs64(".", size, &actual) == 0 && actual.f_type == expected.f_type &&
                 actual.f_bsize == expected.f_bsize && bytes[kernel_size] == sentinel;
        memset(bytes, sentinel, sizeof(actual));
        valid &= __fstatfs64(directory, size, &actual) == 0 && actual.f_type == expected.f_type &&
                 actual.f_bsize == expected.f_bsize && bytes[kernel_size] == sentinel;
        errno = 0;
        valid &= __fstatfs64(directory, kernel_size - 1, &actual) == -1 && errno == EINVAL;
    }
    close(directory);
    return valid ? 0 : 1;
}

extern "C" int check_event_delivery() {
    constexpr uint64_t cookie = UINT64_C(0xfedcba9876543210);
    int counter = eventfd(0, EFD_NONBLOCK);
    if (counter < 0) return 1;
    int queue = epoll_create1(EPOLL_CLOEXEC);
    epoll_event requested = {};
    requested.events = EPOLLIN;
    requested.data.u64 = cookie;
    epoll_event ready = {};
    eventfd_t received = 0;
    bool valid = queue >= 0 && epoll_ctl(queue, EPOLL_CTL_ADD, counter, &requested) == 0 &&
                 epoll_wait(queue, &ready, 1, 0) == 0 && eventfd_write(counter, cookie) == 0 &&
                 epoll_pwait(queue, &ready, 1, 0, nullptr) == 1 && (ready.events & EPOLLIN) &&
                 ready.data.u64 == cookie && eventfd_read(counter, &received) == 0 && received == cookie &&
                 epoll_wait(queue, &ready, 1, 0) == 0;
    if (queue >= 0) close(queue);
    close(counter);
    return valid ? 0 : 1;
}
