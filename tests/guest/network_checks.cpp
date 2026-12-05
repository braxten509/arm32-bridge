// Exercise Android API 21 socket messages, address formats, DNS codecs, properties, and system tables.
//
// The 32-bit guest self-test runs these checks through the normal loader to verify the Step 5 and Step 6
// networking, resolver, system-property, passwd/mount, zlib, and OpenSL ES query handlers.
//
// Main parts, in order: external ABI declarations, helper callbacks, socket/address checks, DNS codec
// and hook checks, and system-property/table checks.

#include <SLES/OpenSLES.h>
#include <arpa/inet.h>
#include <arpa/nameser.h>
#include <errno.h>
#include <grp.h>
#include <mntent.h>
#include <netdb.h>
#include <netinet/ether.h>
#include <pwd.h>
#include <resolv.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/system_properties.h>
#include <unistd.h>
#include <utmp.h>

extern "C" {
struct ns_dtab_entry {
    const char *source;
    int (*callback)(void *return_value, void *cookie, va_list arguments);
    void *cookie;
};
struct ns_src_entry {
    const char *name;
    uint32_t flags;
};
int nsdispatch(void *return_value, const struct ns_dtab_entry *dispatch_table, const char *database,
               const char *method, const struct ns_src_entry *defaults, ...);
uint16_t _getshort(const uint8_t *source);
uint32_t _getlong(const uint8_t *source);
void __putshort(uint16_t value, uint8_t *destination);
void __putlong(uint32_t value, uint8_t *destination);
int __dn_comp(const char *expanded, uint8_t *compressed, int length, uint8_t **pointers, uint8_t **last_pointer);
int __dn_skipname(const uint8_t *compressed, const uint8_t *end_of_message);
int __dn_count_labels(const char *name);
int __b64_ntop(const uint8_t *source, size_t source_length, char *target, size_t target_size);
int __b64_pton(const char *source, uint8_t *target, size_t target_size);
int __loc_aton(const char *ascii, uint8_t *binary);
const char *__loc_ntoa(const uint8_t *binary, char *ascii);
int __sym_ston(const struct res_sym *symbols, const char *name, int *success);
const char *__p_rcode(int code);
const char *__p_time(uint32_t value);
const char *__p_secstodate(unsigned long seconds);
int __res_hnok(const char *name);
int __res_dnok(const char *name);
int __res_ownok(const char *name);
int __res_mailok(const char *name);
int __res_nameinquery(const char *name, int kind, int klass, const uint8_t *start, const uint8_t *end);
int __res_queriesmatch(const uint8_t *first_start, const uint8_t *first_end, const uint8_t *second_start,
                       const uint8_t *second_end);
int __res_send(const uint8_t *query, int query_length, uint8_t *answer, int answer_length);
void __res_send_setqhook(int (*hook)(struct sockaddr *const *server, const uint8_t **query, int *query_length,
                                     uint8_t *answer, int answer_length, int *reply_length));
extern const struct res_sym __p_class_syms[];
extern const struct res_sym __p_type_syms[];
extern const uint8_t _dist_code[];
}

static int ns_not_found_callback(void *return_value, void *cookie, va_list arguments) {
    (void)return_value;
    (void)cookie;
    (void)arguments;
    return 4; // NS_NOTFOUND
}

static int ns_success_callback(void *return_value, void *cookie, va_list arguments) {
    int extra = va_arg(arguments, int);
    int bonus = cookie ? *static_cast<int *>(cookie) : 0;
    *static_cast<int *>(return_value) = extra + bonus;
    return 1; // NS_SUCCESS
}

static int synthetic_query_hook(struct sockaddr *const *server, const uint8_t **query, int *query_length,
                                uint8_t *answer, int answer_length, int *reply_length) {
    if (!server || !*server || !query || !*query || !query_length || !reply_length || answer_length < 16) {
        return 4; // res_error
    }
    if (*query_length < 12) {
        return 4;
    }
    memcpy(answer, *query, 12);
    answer[2] |= 0x80;
    *reply_length = 12;
    return 3; // res_done
}

static int property_foreach_hits = 0;

static void count_property_callback(const prop_info *info, void *cookie) {
    if (info && cookie && *static_cast<int *>(cookie) == 77) {
        property_foreach_hits += 1;
    }
}

extern "C" int check_socket_messages_and_addresses() {
    bool valid = true;

    // 1. sendmsg / recvmsg with SCM_RIGHTS file-descriptor passing + __cmsg_nxthdr.
    int pair[2] = {-1, -1};
    int pipe_fds[2] = {-1, -1};
    if (socketpair(AF_UNIX, SOCK_DGRAM, 0, pair) == 0 && pipe(pipe_fds) == 0) {
        char payload_out[4] = {'O', 'K', '!', '\0'};
        struct iovec send_iov = {payload_out, 3};
        union {
            char bytes[CMSG_SPACE(sizeof(int))];
            struct cmsghdr aligned;
        } control_out;
        memset(&control_out, 0, sizeof(control_out));
        struct msghdr outgoing = {};
        outgoing.msg_iov = &send_iov;
        outgoing.msg_iovlen = 1;
        outgoing.msg_control = control_out.bytes;
        outgoing.msg_controllen = sizeof(control_out.bytes);
        struct cmsghdr *first_out = CMSG_FIRSTHDR(&outgoing);
        first_out->cmsg_level = SOL_SOCKET;
        first_out->cmsg_type = SCM_RIGHTS;
        first_out->cmsg_len = CMSG_LEN(sizeof(int));
        memcpy(CMSG_DATA(first_out), &pipe_fds[1], sizeof(int));
        valid &= CMSG_NXTHDR(&outgoing, first_out) == nullptr;
        valid &= sendmsg(pair[0], &outgoing, 0) == 3;

        char payload_in[8] = {};
        struct iovec receive_iov = {payload_in, sizeof(payload_in)};
        union {
            char bytes[CMSG_SPACE(sizeof(int))];
            struct cmsghdr aligned;
        } control_in;
        memset(&control_in, 0, sizeof(control_in));
        struct msghdr incoming = {};
        incoming.msg_iov = &receive_iov;
        incoming.msg_iovlen = 1;
        incoming.msg_control = control_in.bytes;
        incoming.msg_controllen = sizeof(control_in.bytes);
        ssize_t received_len = recvmsg(pair[1], &incoming, 0);
        int received_fd = -1;
        struct cmsghdr *first_in = CMSG_FIRSTHDR(&incoming);
        if (first_in && first_in->cmsg_level == SOL_SOCKET && first_in->cmsg_type == SCM_RIGHTS) {
            memcpy(&received_fd, CMSG_DATA(first_in), sizeof(int));
        }
        bool pipe_roundtrip = false;
        if (received_fd >= 0) {
            char marker = 'Z';
            char read_back = 0;
            pipe_roundtrip = write(received_fd, &marker, 1) == 1 && read(pipe_fds[0], &read_back, 1) == 1 &&
                             read_back == 'Z';
            close(received_fd);
        }
        valid &= received_len == 3 && memcmp(payload_in, "OK!", 3) == 0 && pipe_roundtrip;

        // Invalid iovec checks: excessive count -> EMSGSIZE, null iov with nonzero count -> EFAULT.
        struct msghdr bad_count = {};
        bad_count.msg_iov = &send_iov;
        bad_count.msg_iovlen = 2000;
        errno = 0;
        valid &= sendmsg(pair[0], &bad_count, 0) == -1 && errno == EMSGSIZE;

        struct msghdr null_iov = {};
        null_iov.msg_iov = nullptr;
        null_iov.msg_iovlen = 1;
        errno = 0;
        valid &= sendmsg(pair[0], &null_iov, 0) == -1 && errno == EFAULT;

        // 2. sendmmsg / recvmmsg batch of two datagrams.
        char first_text[] = "one";
        char second_text[] = "two";
        struct iovec batch_out_iov[2] = {{first_text, 3}, {second_text, 3}};
        struct mmsghdr batch_out[2] = {};
        batch_out[0].msg_hdr.msg_iov = &batch_out_iov[0];
        batch_out[0].msg_hdr.msg_iovlen = 1;
        batch_out[1].msg_hdr.msg_iov = &batch_out_iov[1];
        batch_out[1].msg_hdr.msg_iovlen = 1;
        int sent_count = sendmmsg(pair[0], batch_out, 2, 0);

        char batch_first_in[8] = {};
        char batch_second_in[8] = {};
        struct iovec batch_in_iov[2] = {{batch_first_in, sizeof(batch_first_in)},
                                        {batch_second_in, sizeof(batch_second_in)}};
        struct mmsghdr batch_in[2] = {};
        batch_in[0].msg_hdr.msg_iov = &batch_in_iov[0];
        batch_in[0].msg_hdr.msg_iovlen = 1;
        batch_in[1].msg_hdr.msg_iov = &batch_in_iov[1];
        batch_in[1].msg_hdr.msg_iovlen = 1;
        int received_count = recvmmsg(pair[1], batch_in, 2, MSG_DONTWAIT, nullptr);
        valid &= sent_count == 2 && received_count == 2 && batch_in[0].msg_len == 3 && batch_in[1].msg_len == 3 &&
                 memcmp(batch_first_in, "one", 3) == 0 && memcmp(batch_second_in, "two", 3) == 0;

        close(pipe_fds[0]);
        close(pipe_fds[1]);
        close(pair[0]);
        close(pair[1]);
    } else {
        valid = false;
    }

    // 3. IPv4 BSD, NSAP, Ethernet address conversions, and protocol/nsdispatch tables.
    struct in_addr parsed = {};
    valid &= inet_aton("10.1.2.3", &parsed) == 1 && inet_netof(parsed) == 10 && inet_lnaof(parsed) == 0x00010203u;
    struct in_addr rebuilt = inet_makeaddr(10, 0x00010203u);
    valid &= rebuilt.s_addr == parsed.s_addr && inet_network("192.168.1") == 0x00C0A801u;

    uint8_t nsap_bytes[8] = {};
    char nsap_text[32] = {};
    int nsap_len = inet_nsap_addr("0x47.0005.80", nsap_bytes, sizeof(nsap_bytes));
    valid &= nsap_len == 4 && inet_nsap_ntoa(nsap_len, nsap_bytes, nsap_text) == nsap_text &&
             strcmp(nsap_text, "0x47.0005.80") == 0;

    struct ether_addr ethernet = {};
    char ethernet_text[32] = {};
    valid &= ether_aton_r("aa:0b:cc:11:22:33", &ethernet) == &ethernet &&
             ether_ntoa_r(&ethernet, ethernet_text) == ethernet_text && strcmp(ethernet_text, "aa:b:cc:11:22:33") == 0;

    struct protoent *tcp_entry = getprotobyname("tcp");
    valid &= tcp_entry != nullptr && tcp_entry->p_proto == 6;
    struct protoent *udp_entry = getprotobynumber(17);
    valid &= udp_entry != nullptr && strcmp(udp_entry->p_name, "udp") == 0;
    valid &= hstrerror(HOST_NOT_FOUND) != nullptr && strlen(hstrerror(HOST_NOT_FOUND)) > 0;

    int cookie_value = 30;
    int dispatch_out = 0;
    struct ns_dtab_entry table[] = {
        {"files", ns_not_found_callback, nullptr},
        {"dns", ns_success_callback, &cookie_value},
        {nullptr, nullptr, nullptr},
    };
    struct ns_src_entry defaults[] = {
        {"files", 1}, // stop on NS_SUCCESS (1), continue on NS_NOTFOUND (4)
        {"dns", 1},
        {nullptr, 0},
    };
    int dispatch_status = nsdispatch(&dispatch_out, table, "hosts", "gethostbyname", defaults, 12);
    valid &= dispatch_status == 1 && dispatch_out == 42;
    return valid ? 0 : 1;
}

extern "C" int check_dns_codecs_and_tables() {
    bool valid = true;

    // 1. Wire-format integers and domain name compression/expansion.
    uint8_t wire_words[6] = {};
    __putshort(0x1234, wire_words);
    __putlong(0x89ABCDEFu, wire_words + 2);
    valid &= _getshort(wire_words) == 0x1234 && _getlong(wire_words + 2) == 0x89ABCDEFu;

    uint8_t packet[128] = {};
    uint8_t *pointers[8] = {packet, nullptr};
    int first_len = __dn_comp("www.example.com", packet, 64, pointers, pointers + 8);
    int second_len = __dn_comp("mail.example.com", packet + first_len, 64, pointers, pointers + 8);
    char expanded[64] = {};
    int skipped = __dn_skipname(packet + first_len, packet + first_len + second_len);
    int consumed = dn_expand(packet, packet + first_len + second_len, packet + first_len, expanded, sizeof(expanded));
    valid &= first_len == 17 && second_len == 7 && skipped == 7 && consumed == 7 &&
             strcmp(expanded, "mail.example.com") == 0 && __dn_count_labels("www.example.com") == 3;

    // 2. Base64 strict quartet checks and RFC 1876 LOC round-trip.
    char encoded[32] = {};
    uint8_t decoded[32] = {};
    int encoded_len = __b64_ntop(reinterpret_cast<const uint8_t *>("Hello"), 5, encoded, sizeof(encoded));
    int decoded_len = __b64_pton(encoded, decoded, sizeof(decoded));
    valid &= encoded_len == 8 && strcmp(encoded, "SGVsbG8=") == 0 && decoded_len == 5 &&
             memcmp(decoded, "Hello", 5) == 0;
    valid &= __b64_pton("TQ", decoded, sizeof(decoded)) == -1 && __b64_pton("TWE", decoded, sizeof(decoded)) == -1;

    uint8_t location_binary[16] = {};
    char location_text[128] = {};
    valid &= __loc_aton("40 15 0.000 N 111 39 0.000 W 1387.00m 10m 100m 10m", location_binary) == 16 &&
             __loc_ntoa(location_binary, location_text) == location_text && strstr(location_text, "40 15 0.000 N") != nullptr;

    // 3. DNS symbol tables, validators, query builder, and query hook ABI.
    int found_flag = 0;
    valid &= __sym_ston(__p_class_syms, "IN", &found_flag) == 1 && found_flag == 1;
    valid &= __sym_ston(__p_type_syms, "AAAA", &found_flag) == 28 && found_flag == 1;
    valid &= strcmp(__p_class(1), "IN") == 0 && strcmp(__p_type(28), "AAAA") == 0 && strcmp(__p_rcode(3), "NXDOMAIN") == 0;
    valid &= strcmp(__p_time(3661), "1h1m1s") == 0 && strcmp(__p_secstodate(0), "19700101000000") == 0;
    valid &= __res_hnok("game-server.example.com") == 1 && __res_hnok("-bad-.example.com") == 0 &&
             __res_dnok("a_b.example.com") == 1 && __res_ownok("*.example.com") == 1 &&
             __res_mailok("admin.example.com") == 1;

    uint8_t query_packet[128] = {};
    int query_len = res_mkquery(0, "example.com", 1, 1, nullptr, 0, nullptr, query_packet, sizeof(query_packet));
    valid &= query_len > 12 && __res_nameinquery("example.com", 1, 1, query_packet, query_packet + query_len) == 1 &&
             __res_queriesmatch(query_packet, query_packet + query_len, query_packet, query_packet + query_len) == 1;

    uint8_t answer_packet[64] = {};
    __res_send_setqhook(synthetic_query_hook);
    int hook_reply_len = __res_send(query_packet, query_len, answer_packet, sizeof(answer_packet));
    __res_send_setqhook(nullptr);
    valid &= hook_reply_len == 12 && answer_packet[0] == query_packet[0] && answer_packet[1] == query_packet[1] &&
             (answer_packet[2] & 0x80) != 0;
    return valid ? 0 : 1;
}

extern "C" int check_system_properties_and_tables() {
    bool valid = true;

    // 1. System properties + 32-byte PROP_NAME_MAX safety guard.
    const char *long_name = "debug.bridge.very_long_property_name_past_32_bytes";
    valid &= __system_property_set("debug.bridge.test", "ok21") == 0;
    valid &= __system_property_set(long_name, "safe") == 0;
    char value_buffer[PROP_VALUE_MAX] = {};
    valid &= __system_property_get("debug.bridge.test", value_buffer) == 4 && strcmp(value_buffer, "ok21") == 0;

    const prop_info *long_info = __system_property_find(long_name);
    struct {
        char name[PROP_NAME_MAX];
        uint32_t canary;
    } guarded = {{}, 0x5A5A5A5Au};
    char long_value[PROP_VALUE_MAX] = {};
    int read_len = long_info ? __system_property_read(long_info, guarded.name, long_value) : -1;
    valid &= long_info != nullptr && read_len == 4 && strcmp(long_value, "safe") == 0 &&
             guarded.canary == 0x5A5A5A5Au && strlen(guarded.name) == PROP_NAME_MAX - 1;
    valid &= __system_property_serial(long_info) > 0 && __system_property_find_nth(0) != nullptr;

    property_foreach_hits = 0;
    int cookie = 77;
    valid &= __system_property_foreach(count_property_callback, &cookie) == 0 && property_foreach_hits >= 2;

    // 2. passwd, group, mount table (raw-byte UTF-8 + octal escape), and utmp no-ops.
    struct passwd entry = {};
    struct passwd *found_passwd = nullptr;
    char tiny_buffer[4] = {};
    valid &= getpwuid_r(getuid(), &entry, tiny_buffer, sizeof(tiny_buffer), &found_passwd) == ERANGE;
    char passwd_buffer[512] = {};
    valid &= getpwuid_r(getuid(), &entry, passwd_buffer, sizeof(passwd_buffer), &found_passwd) == 0 &&
             found_passwd == &entry && entry.pw_uid == getuid() && entry.pw_name != nullptr;
    struct group *found_group = getgrgid(getgid());
    valid &= found_group != nullptr && found_group->gr_gid == getgid();

    char mount_path[] = "/tmp/arm32_bridge_mnt_XXXXXX";
    int mount_fd = mkstemp(mount_path);
    if (mount_fd >= 0) {
        const char *mount_line = "/dev/block /mnt/caf\xC3\xA9\\040dir ext4 rw 1 2\n";
        valid &= write(mount_fd, mount_line, strlen(mount_line)) == static_cast<ssize_t>(strlen(mount_line));
        close(mount_fd);
        FILE *mount_file = setmntent(mount_path, "r");
        struct mntent mount_entry = {};
        char mount_storage[256] = {};
        struct mntent *parsed_mount =
            mount_file ? getmntent_r(mount_file, &mount_entry, mount_storage, sizeof(mount_storage)) : nullptr;
        valid &= parsed_mount == &mount_entry && strcmp(mount_entry.mnt_fsname, "/dev/block") == 0 &&
                 strcmp(mount_entry.mnt_dir, "/mnt/caf\xC3\xA9 dir") == 0 && strcmp(mount_entry.mnt_type, "ext4") == 0 &&
                 mount_entry.mnt_freq == 1 && mount_entry.mnt_passno == 2;
        if (mount_file) {
            valid &= endmntent(mount_file) == 1;
        }
        unlink(mount_path);
    } else {
        valid = false;
    }

    errno = 0;
    valid &= utmpname("/var/run/utmp") == -1 && errno == ENOTSUP && getutent() == nullptr;

    // 3. Verify API 21 libz internal symbol export and OpenSL ES query symbol resolve.
    SLuint32 engine_interface_count = 0;
    SLresult sl_status = slQueryNumSupportedEngineInterfaces(&engine_interface_count);
    valid &= _dist_code[0] == 0 && (sl_status == SL_RESULT_SUCCESS || sl_status == SL_RESULT_FEATURE_UNSUPPORTED);
    return valid ? 0 : 1;
}
