/*
 * Host unit test for the portable P5-B IPC semantics core.
 *
 * Build/run (no image needed):
 *   native/shims/tests/run.sh
 *
 * The real shims link the same semantics.c; this test pins the behaviour that
 * does not need OHOS musl: handle generations, refcount ownership, fd dup
 * ownership, bounds/stale/double-release, the broker index, local SA dispatch
 * error codes, the deterministic identity and the SA trace filter.
 */
#define _GNU_SOURCE
#include "semantics.h"
#include "shim_common.h"

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

/* Hand-written wrappers in ipc_single.c (linked into this test).  Their C
 * identifiers are translation-unit local because the definitions carry the
 * mangled ABI names, so reference the exported symbols directly. */
int broker_register(void *self, const void *descriptor, const void *creator, const void *object)
    __asm__("_ZN4OHOS18BrokerRegistration8RegisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEERKNS1_8functionIFNS_4sptrINS_13IRemoteBrokerEEERKNSB_INS_13IRemoteObjectEEEEEEPKNS_19BrokerDelegatorBaseE");
void broker_unregister(void *self, const void *descriptor)
    __asm__("_ZN4OHOS18BrokerRegistration10UnregisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE");
int mp_append(void *self, void *other) __asm__("_ZN4OHOS13MessageParcel6AppendERS0_");

static int g_failures;
static int g_checks;

#define CHECK(cond)                                                                  \
    do {                                                                             \
        g_checks++;                                                                  \
        if (!(cond)) {                                                               \
            g_failures++;                                                            \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);          \
        }                                                                            \
    } while (0)

#define CHECK_EQ(actual, expected)                                                   \
    do {                                                                             \
        long long a_ = (long long)(actual);                                          \
        long long e_ = (long long)(expected);                                        \
        g_checks++;                                                                  \
        if (a_ != e_) {                                                              \
            g_failures++;                                                            \
            fprintf(stderr, "FAIL %s:%d: %s == %lld, expected %lld\n", __FILE__,     \
                    __LINE__, #actual, a_, e_);                                     \
        }                                                                            \
    } while (0)

/* ---- capture logger / counting ref ops --------------------------------- */

static char g_last_log[1024];
static int g_log_count;

static void capture_log(const char *line)
{
    snprintf(g_last_log, sizeof g_last_log, "%s", line);
    g_log_count++;
}

static int g_retains;
static int g_releases;
static void *g_last_released;

static void count_retain(void *refs, const void *owner)
{
    (void)owner;
    (void)refs;
    g_retains++;
}

static void count_release(void *refs, const void *owner)
{
    (void)owner;
    g_last_released = refs;
    g_releases++;
}

/* ---- tests -------------------------------------------------------------- */

static void test_parcel_lifecycle(void)
{
    int a = 0, b = 0;
    CHECK_EQ(hapsim_parcel_known(&a), 0);
    CHECK_EQ(hapsim_parcel_register(&a), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_parcel_register(&a), HAPSIM_IPC_OK); /* idempotent */
    CHECK(hapsim_parcel_known(&a));
    CHECK_EQ(hapsim_parcel_register(NULL), HAPSIM_IPC_ERR_INVALID_PARCEL);
    CHECK_EQ(hapsim_parcel_register(&b), HAPSIM_IPC_OK);
    hapsim_parcel_release(&a);
    CHECK_EQ(hapsim_parcel_known(&a), 0);
    CHECK(hapsim_parcel_known(&b));
    hapsim_parcel_release(&b);
    hapsim_parcel_release(&b); /* double release is a no-op, not a crash */
}

static void test_handle_lifecycle(void)
{
    int parcel, other;
    CHECK_EQ(hapsim_parcel_register(&parcel), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_parcel_register(&other), HAPSIM_IPC_OK);

    int ref_a = 0x11, ref_b = 0x22;
    uint64_t id = 0;
    int before_r = g_retains;
    CHECK_EQ(hapsim_handle_put(&parcel, &ref_a, HAPSIM_HANDLE_REMOTE, &id), HAPSIM_IPC_OK);
    CHECK_EQ(g_retains - before_r, 1); /* the parcel owns one reference */
    CHECK(id != 0);
    CHECK_EQ(hapsim_handle_live(id, HAPSIM_HANDLE_REMOTE), 1);
    CHECK_EQ(hapsim_handle_live(id, HAPSIM_HANDLE_ASHMEM), 0); /* wrong kind */

    void *got = NULL;
    CHECK_EQ(hapsim_handle_get(id, HAPSIM_HANDLE_REMOTE, &got), HAPSIM_IPC_OK);
    CHECK(got == &ref_a);
    /* Reading does not retain: the caller's sptr does that. */
    CHECK_EQ(g_retains - before_r, 1);

    /* A forged id, a zero id, an out-of-range index and wrong kind all fail. */
    CHECK_EQ(hapsim_handle_get(0, HAPSIM_HANDLE_REMOTE, &got), HAPSIM_IPC_ERR_INVALID_HANDLE);
    CHECK_EQ(hapsim_handle_get(id ^ 0xffffffffu, HAPSIM_HANDLE_REMOTE, &got),
             HAPSIM_IPC_ERR_INVALID_HANDLE);
    CHECK_EQ(hapsim_handle_get(0xffffffffffffffffULL, HAPSIM_HANDLE_REMOTE, &got),
             HAPSIM_IPC_ERR_INVALID_HANDLE);
    CHECK_EQ(hapsim_handle_get(id, HAPSIM_HANDLE_ASHMEM, &got), HAPSIM_IPC_ERR_INVALID_HANDLE);

    /* A parcel that was never registered is rejected before any retain. */
    uint64_t bad_id = 0;
    int before_bad = g_retains;
    CHECK_EQ(hapsim_handle_put(&ref_b, &ref_a, HAPSIM_HANDLE_REMOTE, &bad_id),
             HAPSIM_IPC_ERR_INVALID_PARCEL);
    CHECK_EQ(g_retains - before_bad, 0);

    /* Destroying the owning parcel releases exactly once and invalidates ids. */
    int before_rel = g_releases;
    hapsim_parcel_release(&parcel);
    CHECK_EQ(g_releases - before_rel, 1);
    CHECK(g_last_released == &ref_a);
    CHECK_EQ(hapsim_handle_live(id, HAPSIM_HANDLE_REMOTE), 0);
    CHECK_EQ(hapsim_handle_get(id, HAPSIM_HANDLE_REMOTE, &got), HAPSIM_IPC_ERR_INVALID_HANDLE);

    /* A second put reuses the slot with a new generation: the old id is stale. */
    uint64_t id2 = 0;
    CHECK_EQ(hapsim_handle_put(&other, &ref_b, HAPSIM_HANDLE_ASHMEM, &id2), HAPSIM_IPC_OK);
    CHECK(id2 != id);
    CHECK_EQ(hapsim_handle_get(id, HAPSIM_HANDLE_REMOTE, &got), HAPSIM_IPC_ERR_INVALID_HANDLE);
    CHECK_EQ(hapsim_handle_get(id2, HAPSIM_HANDLE_ASHMEM, &got), HAPSIM_IPC_OK);
    hapsim_parcel_release(&other);
}

static void test_fd_lifecycle(void)
{
    int parcel;
    CHECK_EQ(hapsim_parcel_register(&parcel), HAPSIM_IPC_OK);
    int fds[2];
    CHECK_EQ(pipe(fds), 0);
    CHECK_EQ(hapsim_parcel_has_fds(&parcel), 0);
    uint64_t id = 0;
    CHECK_EQ(hapsim_fd_put(&parcel, fds[0], &id), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_parcel_has_fds(&parcel), 1);
    CHECK_EQ(hapsim_fd_put(&parcel, -1, &id), HAPSIM_IPC_ERR_INVALID_HANDLE);

    uint64_t good = 0;
    uint64_t first = 0;
    CHECK_EQ(hapsim_fd_put(&parcel, fds[0], &first), HAPSIM_IPC_OK);
    good = first;
    int got = -1;
    CHECK_EQ(hapsim_fd_get(&parcel, good, &got), HAPSIM_IPC_OK);
    CHECK(got >= 0);
    CHECK(got != fds[0]); /* a dup, so closing the caller's fd does not break it */
    CHECK(write(fds[1], "x", 1) == 1);
    char c = 0;
    CHECK(read(got, &c, 1) == 1);
    CHECK(c == 'x');
    CHECK_EQ(hapsim_fd_get(&parcel, 9999, &got), HAPSIM_IPC_ERR_INVALID_HANDLE);
    CHECK_EQ(hapsim_fd_get(&parcel, 0, &got), HAPSIM_IPC_ERR_INVALID_HANDLE);

    /* A foreign parcel cannot read our fd table. */
    int foreign = 0;
    CHECK_EQ(hapsim_fd_get(&foreign, first, &got), HAPSIM_IPC_ERR_INVALID_PARCEL);

    int owned = -1;
    CHECK_EQ(hapsim_fd_get(&parcel, first, &owned), HAPSIM_IPC_OK);
    /* Release closes the parcel-owned dups; our caller-owned dup is still open. */
    hapsim_parcel_release(&parcel);
    errno = 0;
    CHECK(fcntl(owned, F_GETFD) >= 0);
    CHECK_EQ(close(owned), 0);
    CHECK_EQ(hapsim_parcel_known(&parcel), 0);
    close(fds[0]);
    close(fds[1]);
}

static void test_parcel_append(void)
{
    int src, dst;
    CHECK_EQ(hapsim_parcel_register(&src), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_parcel_register(&dst), HAPSIM_IPC_OK);

    int ref_obj = 0x31, ref_ashmem = 0x32;
    uint64_t obj_id = 0, ashmem_id = 0, fd_id = 0;
    int before = g_retains;
    CHECK_EQ(hapsim_handle_put(&src, &ref_obj, HAPSIM_HANDLE_REMOTE, &obj_id), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_handle_put(&src, &ref_ashmem, HAPSIM_HANDLE_ASHMEM, &ashmem_id),
             HAPSIM_IPC_OK);
    int fds[2];
    CHECK_EQ(pipe(fds), 0);
    CHECK_EQ(hapsim_fd_put(&src, fds[0], &fd_id), HAPSIM_IPC_OK);
    CHECK_EQ(g_retains - before, 2);

    /* Append shares each object (one more reference) and dups each fd. */
    CHECK_EQ(hapsim_parcel_append(&dst, &src), HAPSIM_IPC_OK);
    CHECK_EQ(g_retains - before, 4);
    CHECK_EQ(hapsim_parcel_has_fds(&dst), 1);

    /* Destroying the source releases its two references but the destination
     * still owns the ids and can read them. */
    int releases = g_releases;
    hapsim_parcel_release(&src);
    CHECK_EQ(g_releases - releases, 2);
    CHECK_EQ(hapsim_handle_live(obj_id, HAPSIM_HANDLE_REMOTE), 1);
    void *got = NULL;
    CHECK_EQ(hapsim_handle_get(obj_id, HAPSIM_HANDLE_REMOTE, &got), HAPSIM_IPC_OK);
    CHECK(got == &ref_obj);
    CHECK_EQ(hapsim_handle_get(ashmem_id, HAPSIM_HANDLE_ASHMEM, &got), HAPSIM_IPC_OK);
    CHECK(got == &ref_ashmem);
    int got_fd = -1;
    CHECK_EQ(hapsim_fd_get(&dst, fd_id, &got_fd), HAPSIM_IPC_OK);
    CHECK(got_fd >= 0);
    CHECK(write(fds[1], "y", 1) == 1);
    char c = 0;
    CHECK(read(got_fd, &c, 1) == 1 && c == 'y');
    close(got_fd);

    /* Self-append is a no-op (no extra retain, no duplicate ownership). */
    int retains_before_self = g_retains;
    CHECK_EQ(hapsim_parcel_append(&dst, &dst), HAPSIM_IPC_OK);
    CHECK_EQ(g_retains - retains_before_self, 0);

    /* The destination releases the references it retained; the ids die now. */
    hapsim_parcel_release(&dst);
    CHECK_EQ(g_releases - releases, 4);
    CHECK_EQ(hapsim_handle_live(obj_id, HAPSIM_HANDLE_REMOTE), 0);
    close(fds[0]);
    close(fds[1]);

    /* A missing source/destination parcel is rejected, not dereferenced. */
    int unknown = 0;
    CHECK_EQ(hapsim_parcel_append(&dst, &unknown), HAPSIM_IPC_ERR_INVALID_PARCEL);
    CHECK_EQ(hapsim_parcel_append(NULL, &src), HAPSIM_IPC_ERR_INVALID_PARCEL);
}

/* The merge side of Append can fail after the real bytes were already copied.
 * Pin the two device cases the wrapper now turns into a false result: a table
 * that would overflow, and an fd dup that fails. */
static void test_parcel_append_failure(void)
{
    int src, dst;
    CHECK_EQ(hapsim_parcel_register(&src), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_parcel_register(&dst), HAPSIM_IPC_OK);

    /* Destination holds one object, source holds the per-parcel maximum: the
     * capacity precheck rejects the whole merge, so nothing is duplicated. */
    int own = 0x41;
    uint64_t own_id = 0;
    CHECK_EQ(hapsim_handle_put(&dst, &own, HAPSIM_HANDLE_REMOTE, &own_id), HAPSIM_IPC_OK);
    int filled = 1;
    for (int i = 0; i < 1024; i++) { /* OBJ_PER_PARCEL_MAX */
        int ref = i;
        uint64_t id = 0;
        if (hapsim_handle_put(&src, &ref, HAPSIM_HANDLE_REMOTE, &id) != HAPSIM_IPC_OK) {
            filled = 0;
            break;
        }
    }
    CHECK_EQ(filled, 1);
    int retains_before = g_retains;
    CHECK_EQ(hapsim_parcel_append(&dst, &src), HAPSIM_IPC_ERR_FULL);
    CHECK_EQ(g_retains - retains_before, 0); /* no partial merge, no leak */
    CHECK_EQ(hapsim_handle_live(own_id, HAPSIM_HANDLE_REMOTE), 1);

    hapsim_parcel_release(&src);
    hapsim_parcel_release(&dst);

    /* fd dup failure: the object half merges, the fd half fails.  Run in a
     * child because it lowers RLIMIT_NOFILE for the whole process. */
    pid_t pid = fork();
    CHECK(pid >= 0);
    if (pid == 0) {
        int cs, cd;
        (void)hapsim_parcel_register(&cs);
        (void)hapsim_parcel_register(&cd);
        int fds[2];
        if (pipe(fds) != 0)
            _exit(20);
        uint64_t fid = 0;
        if (hapsim_fd_put(&cs, fds[0], &fid) != HAPSIM_IPC_OK)
            _exit(21);
        struct rlimit rl;
        if (getrlimit(RLIMIT_NOFILE, &rl) != 0)
            _exit(22);
        rl.rlim_cur = 3; /* stdin/stdout/stderr fill the table: dup must fail */
        if (setrlimit(RLIMIT_NOFILE, &rl) != 0)
            _exit(23);
        int rc = hapsim_parcel_append(&cd, &cs);
        _exit(rc == HAPSIM_IPC_ERR_INVALID_HANDLE ? 0 : 24);
    }
    int status = 0;
    CHECK(waitpid(pid, &status, 0) == pid);
    CHECK(WIFEXITED(status));
    CHECK_EQ(WEXITSTATUS(status), 0);
}

/* The wrapper must report failure when the local merge fails, even though the
 * (faked) real Append returned success and the bytes are already in the target. */
static void test_append_wrapper_failure(void)
{
    int dst, empty;
    CHECK_EQ(hapsim_parcel_register(&dst), HAPSIM_IPC_OK);
    /* An unregistered source cannot be merged; the wrapper must return 0. */
    CHECK_EQ(mp_append(&dst, &empty), 0);

    /* A registered empty source merges trivially and the wrapper returns the
     * real Append result (1 from the fake library). */
    CHECK_EQ(hapsim_parcel_register(&empty), HAPSIM_IPC_OK);
    CHECK_EQ(mp_append(&dst, &empty), 1);
    hapsim_parcel_release(&dst);
    hapsim_parcel_release(&empty);
}

/* Build a libc++ short basic_string<char16_t> (size in byte 0 >> 1, data at
 * offset 2) exactly as ipc_single.c parses it. */
static void build_u16_short(unsigned char out[24], const char *ascii)
{
    size_t n = strlen(ascii);
    if (n > 11)
        n = 11;
    memset(out, 0, 24);
    out[0] = (unsigned char)(n << 1);
    uint16_t *data = (uint16_t *)(void *)(out + 2);
    for (size_t i = 0; i < n; i++)
        data[i] = (uint16_t)(unsigned char)ascii[i];
}

/* Exercise the real call sites in ipc_single.c against the fake real registry:
 * a failed Register is not recorded, Unregister removes the local row. */
static void test_broker_wiring(void)
{
    unsigned char ok_desc[24];
    unsigned char fail_desc[24];
    build_u16_short(ok_desc, "host.ok");
    build_u16_short(fail_desc, "host.fail");
    CHECK_EQ(hapsim_broker_contains("host.ok"), 0);

    CHECK_EQ(broker_register(NULL, ok_desc, (void *)0x1, (void *)0x2), 1);
    CHECK_EQ(hapsim_broker_contains("host.ok"), 1);

    /* The fake real Register rejects the sentinel object; the wrapper must not
     * add it to the local index. */
    CHECK_EQ(broker_register(NULL, fail_desc, (void *)0x1,
                                    (const void *)(uintptr_t)0xdeadbeefu),
             0);
    CHECK_EQ(hapsim_broker_contains("host.fail"), 0);

    broker_unregister(NULL, ok_desc);
    CHECK_EQ(hapsim_broker_contains("host.ok"), 0);
}

static void test_broker_index(void)
{
    size_t base_obs = hapsim_broker_count();
    size_t base_unique = hapsim_broker_unique();
    uint32_t idx = 0;
    CHECK_EQ(hapsim_broker_record("OHOS::A", (void *)0x1, &idx), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_broker_record("OHOS::B", (void *)0x2, &idx), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_broker_record("OHOS::A", (void *)0x3, &idx), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_broker_count() - base_obs, 3);
    CHECK_EQ(hapsim_broker_unique() - base_unique, 2);
    CHECK_EQ(hapsim_broker_contains("OHOS::A"), 1);
    CHECK_EQ(hapsim_broker_contains("OHOS::B"), 1);
    CHECK_EQ(hapsim_broker_contains("OHOS::C"), 0);
    CHECK_EQ(hapsim_broker_contains(NULL), 0);

    /* A failed real Register must not enter the local index; Unregister drops
     * an existing entry so contains() matches the real registry. */
    CHECK_EQ(hapsim_broker_record_if_ok(0, "OHOS::FAIL", (void *)0x4, &idx), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_broker_contains("OHOS::FAIL"), 0);
    CHECK_EQ(hapsim_broker_record_if_ok(1, "OHOS::OK", (void *)0x5, &idx), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_broker_contains("OHOS::OK"), 1);
    hapsim_broker_remove("OHOS::A");
    CHECK_EQ(hapsim_broker_contains("OHOS::A"), 0);
    CHECK_EQ(hapsim_broker_contains("OHOS::B"), 1);
    hapsim_broker_remove("OHOS::OK");
    CHECK_EQ(hapsim_broker_contains("OHOS::OK"), 0);
    hapsim_broker_remove("OHOS::missing"); /* no-op, not a crash */
}

static void test_sa_id_range(void)
{
    /* The real CheckInputSysAbilityId accepts [0, 0x1000000). */
    CHECK_EQ(hapsim_sa_id_valid(-1), 0);
    CHECK_EQ(hapsim_sa_id_valid(0), 1);
    CHECK_EQ(hapsim_sa_id_valid(0xFFFFFF), 1);
    CHECK_EQ(hapsim_sa_id_valid(0x1000000), 0);
}

static int ok_handler(uint32_t sa_id, uint32_t code, void *data, void *reply, void *option)
{
    (void)data;
    (void)reply;
    (void)option;
    return (int)(sa_id == 401 && code == 7) ? HAPSIM_IPC_OK : HAPSIM_IPC_ERR_UNIMPLEMENTED;
}

/* The SA registry stores the stub pointer by value, so it must outlive both
 * tests that use it. */
static int g_sa_stub;
static int g_other_stub;

static void test_sa_registry_and_dispatch(void)
{
    int data, reply;
    CHECK_EQ(hapsim_parcel_register(&data), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_parcel_register(&reply), HAPSIM_IPC_OK);

    int *stub = &g_sa_stub, *other_stub = &g_other_stub;
    CHECK_EQ(hapsim_sa_register(401, "bundle_manager", stub, ok_handler), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_sa_register(401, "dup", stub, ok_handler), HAPSIM_IPC_ERR_EXISTS);
    CHECK_EQ(hapsim_sa_register(500, "unimpl", other_stub, NULL), HAPSIM_IPC_OK);
    CHECK(hapsim_sa_lookup(401) == stub);
    CHECK(hapsim_sa_lookup(999) == NULL);
    CHECK(hapsim_sa_count() >= 2);

    CHECK_EQ(hapsim_sa_dispatch(stub, 7, &data, &reply, NULL, "send-request"), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_sa_dispatch(stub, 8, &data, &reply, NULL, "send-request"),
             HAPSIM_IPC_ERR_UNIMPLEMENTED);
    CHECK_EQ(hapsim_sa_dispatch(stub, 7, NULL, &reply, NULL, "send-request"),
             HAPSIM_IPC_ERR_INVALID_PARCEL);
    CHECK_EQ(hapsim_sa_dispatch(stub, 7, &data, &data, NULL, "send-request"),
             HAPSIM_IPC_OK);
    int foreign = 0;
    CHECK_EQ(hapsim_sa_dispatch(stub, 7, &foreign, &reply, NULL, "send-request"),
             HAPSIM_IPC_ERR_INVALID_PARCEL);
    CHECK_EQ(hapsim_sa_dispatch(other_stub, 1, &data, &reply, NULL, "process-proto"),
             HAPSIM_IPC_ERR_UNIMPLEMENTED);
    CHECK_EQ(hapsim_sa_dispatch(&foreign, 1, &data, &reply, NULL, "send-request"),
             HAPSIM_IPC_ERR_UNKNOWN_OBJECT);

    hapsim_parcel_release(&data);
    hapsim_parcel_release(&reply);
}

static void test_identity_is_stable(void)
{
    uint64_t a = hapsim_identity_token(1000);
    uint64_t b = hapsim_identity_token(1000);
    uint64_t c = hapsim_identity_token(1001);
    CHECK_EQ(a, b); /* deterministic across calls, no per-run randomness */
    CHECK(a != c);
    CHECK((a >> 32) == 0x48415053ULL);
    CHECK((uint32_t)a == 1000u);
}

static void test_trace_filter(void)
{
    unsetenv("HAPSIM_TRACE_SA");
    unsetenv("HAPSIM_TRACE_SA_FILE");
    CHECK_EQ(hapsim_trace_sa_enabled(401), 0);
    setenv("HAPSIM_TRACE_SA", "all", 1);
    CHECK_EQ(hapsim_trace_sa_enabled(401), 1);
    setenv("HAPSIM_TRACE_SA", "saId=401", 1);
    CHECK_EQ(hapsim_trace_sa_enabled(401), 1);
    CHECK_EQ(hapsim_trace_sa_enabled(402), 0);
    setenv("HAPSIM_TRACE_SA", "off", 1);
    CHECK_EQ(hapsim_trace_sa_enabled(401), 0);

    char path[] = "/tmp/hapsim-sem-trace.XXXXXX";
    int fd = mkstemp(path);
    CHECK(fd >= 0);
    close(fd);
    unlink(path);
    setenv("HAPSIM_TRACE_SA", "saId=401", 1);
    setenv("HAPSIM_TRACE_SA_FILE", path, 1);
    hapsim_trace_sa(401, "bundle_manager", 7, HAPSIM_IPC_OK);
    hapsim_trace_sa(402, "other", 7, HAPSIM_IPC_OK); /* filtered out */
    FILE *f = fopen(path, "re");
    CHECK(f != NULL);
    if (f != NULL) {
        char line[256] = "";
        CHECK(fgets(line, sizeof line, f) != NULL);
        CHECK(strstr(line, "401\tbundle_manager\t7\tok\tshim-native") != NULL);
        CHECK(fgets(line, sizeof line, f) == NULL); /* exactly one line */
        fclose(f);
    }
    unlink(path);
    unsetenv("HAPSIM_TRACE_SA");
    unsetenv("HAPSIM_TRACE_SA_FILE");
}

static void test_trace_enforces_mode_and_logs_open_failure(void)
{
    /* An existing 0644 file must become 0600 even with a permissive umask:
     * O_CREAT's mode says nothing about a file that already exists. */
    char path[] = "/tmp/hapsim-sem-trace-mode.XXXXXX";
    int fd = mkstemp(path);
    CHECK(fd >= 0);
    if (fd >= 0) {
        close(fd);
        CHECK_EQ(chmod(path, 0644), 0);
        mode_t old = umask(0);
        setenv("HAPSIM_TRACE_SA", "all", 1);
        setenv("HAPSIM_TRACE_SA_FILE", path, 1);
        hapsim_trace_sa(401, "mode", 3, HAPSIM_IPC_OK);
        umask(old);
        struct stat st;
        CHECK_EQ(stat(path, &st), 0);
        CHECK_EQ(st.st_mode & 0777, 0600);
        unlink(path);
    }
    unsetenv("HAPSIM_TRACE_SA");
    unsetenv("HAPSIM_TRACE_SA_FILE");

    /* A destination that cannot be opened is reported once instead of being
     * silently ignored. */
    setenv("HAPSIM_TRACE_SA", "all", 1);
    setenv("HAPSIM_TRACE_SA_FILE", "/nonexistent-hapsim-trace-dir/t.tsv", 1);
    g_log_count = 0;
    g_last_log[0] = '\0';
    hapsim_trace_sa(401, "bad-path", 3, HAPSIM_IPC_OK);
    CHECK(strstr(g_last_log, "reason=trace-open-failed") != NULL);
    unsetenv("HAPSIM_TRACE_SA");
    unsetenv("HAPSIM_TRACE_SA_FILE");
}

static void test_dispatch_trace_line(void)
{
    int data, reply;
    CHECK_EQ(hapsim_parcel_register(&data), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_parcel_register(&reply), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_sa_register(401, "bundle_manager", &g_sa_stub, ok_handler),
             HAPSIM_IPC_ERR_EXISTS);
    setenv("HAPSIM_TRACE_SA", "saId=401", 1);
    g_log_count = 0;
    hapsim_sa_dispatch(&g_sa_stub, 7, &data, &reply, NULL, "send-request");
    CHECK(g_log_count >= 2); /* trace line + dispatch line */
    CHECK(strstr(g_last_log, "HAPSIM-SHIM-DISPATCH") != NULL);
    CHECK(strstr(g_last_log, "saId=401") != NULL);
    CHECK(strstr(g_last_log, "result=ok") != NULL);
    unsetenv("HAPSIM_TRACE_SA");
    hapsim_parcel_release(&data);
    hapsim_parcel_release(&reply);
}

/* P5-C: unregister is the inverse of register, and dispatch-by-id must go
 * through the same parcel/handler checks as dispatch-by-stub.  Uses id 777 so
 * it cannot disturb the 401 registrations above. */
static int id_handler(uint32_t sa_id, uint32_t code, void *data, void *reply, void *option)
{
    (void)data;
    (void)reply;
    (void)option;
    return (sa_id == 777 && code == 3) ? HAPSIM_IPC_OK : HAPSIM_IPC_ERR_UNIMPLEMENTED;
}

static void test_sa_unregister_and_dispatch_id(void)
{
    static int stub;
    int data, reply;
    int foreign = 0;
    CHECK_EQ(hapsim_parcel_register(&data), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_parcel_register(&reply), HAPSIM_IPC_OK);

    size_t before = hapsim_sa_count();
    CHECK_EQ(hapsim_sa_register(777, "unreg", &stub, id_handler), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_sa_count(), before + 1);
    CHECK_EQ(hapsim_sa_dispatch_id(777, 3, &data, &reply, NULL, "local-stub"), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_sa_dispatch_id(777, 4, &data, &reply, NULL, "local-stub"),
             HAPSIM_IPC_ERR_UNIMPLEMENTED);
    CHECK_EQ(hapsim_sa_dispatch_id(778, 3, &data, &reply, NULL, "local-stub"),
             HAPSIM_IPC_ERR_UNKNOWN_OBJECT);
    CHECK_EQ(hapsim_sa_dispatch_id(777, 3, NULL, &reply, NULL, "local-stub"),
             HAPSIM_IPC_ERR_INVALID_PARCEL);
    CHECK_EQ(hapsim_sa_dispatch_id(777, 3, &foreign, &reply, NULL, "local-stub"),
             HAPSIM_IPC_ERR_INVALID_PARCEL);

    CHECK_EQ(hapsim_sa_unregister(777), HAPSIM_IPC_OK);
    CHECK_EQ(hapsim_sa_count(), before);
    CHECK(hapsim_sa_lookup(777) == NULL);
    CHECK_EQ(hapsim_sa_dispatch_id(777, 3, &data, &reply, NULL, "local-stub"),
             HAPSIM_IPC_ERR_UNKNOWN_OBJECT);
    /* The second unregister is a typed miss, not a silent success. */
    CHECK_EQ(hapsim_sa_unregister(777), HAPSIM_IPC_ERR_UNKNOWN_OBJECT);
    CHECK_EQ(hapsim_sa_unregister(0x1000000), HAPSIM_IPC_ERR_UNKNOWN_OBJECT);
    CHECK_EQ(hapsim_sa_count(), before);

    hapsim_parcel_release(&data);
    hapsim_parcel_release(&reply);
}

/* The status channel is the only signal that a forwarded entry never reached
 * the real library.  When it cannot record the failure (open/fstat/chmod/write
 * fails) the shim must not let the launcher's pre-created empty file pass as
 * "no failure": it logs and _exit(3).  Both cases run in a child so the test
 * process survives the hard exit. */
static int child_status(const char *path, int fsize_zero)
{
    setenv("HAPSIM_SHIM_STATUS", path, 1);
    unsetenv("HAPSIM_SHIM_LOG");
    if (fsize_zero) {
        /* open() succeeds, write(2) fails with EFBIG, and SIGXFSZ is ignored so
         * the shim's own _exit(3) is what the parent observes. */
        struct rlimit rl = {0, 0};
        if (setrlimit(RLIMIT_FSIZE, &rl) != 0)
            _exit(90);
        signal(SIGXFSZ, SIG_IGN);
    }
    hapsim_shim_fatal("libipc_single.z.so", "_ZN4OHOS18BrokerRegistration3GetEv", "test");
    _exit(0); /* unreachable: every unrecordable path exits 3 */
}

/* Fork, give the child a pipe on stderr (so a failed file write cannot also
 * swallow the diagnostic), and return its exit status plus what it logged. */
static int run_status_child(const char *path, int fsize_zero, char *log, size_t log_size)
{
    int fds[2];
    if (log_size == 0 || pipe(fds) != 0)
        return -1;
    log[0] = '\0';
    pid_t pid = fork();
    if (pid < 0)
        return -1;
    if (pid == 0) {
        close(fds[0]);
        dup2(fds[1], STDERR_FILENO);
        close(fds[1]);
        child_status(path, fsize_zero);
    }
    close(fds[1]);
    size_t used = 0;
    while (used + 1 < log_size) {
        ssize_t n = read(fds[0], log + used, log_size - 1 - used);
        if (n <= 0)
            break;
        used += (size_t)n;
    }
    log[used] = '\0';
    close(fds[0]);
    int status = 0;
    if (waitpid(pid, &status, 0) != pid)
        return -1;
    return WIFEXITED(status) ? WEXITSTATUS(status) : -1;
}

static void test_fatal_unrecordable(void)
{
    char tmpl[] = "/tmp/hapsim-status-XXXXXX";
    char *root = mkdtemp(tmpl);
    CHECK(root != NULL);
    if (root == NULL)
        return;

    char bad[PATH_MAX];
    char write_fail[PATH_MAX];
    snprintf(bad, sizeof bad, "%s/bad", root);
    snprintf(write_fail, sizeof write_fail, "%s/status", root);

    char log[512];

    /* open() on a directory is EISDIR: unrecordable, hard exit 3. */
    CHECK_EQ(mkdir(bad, 0700), 0);
    CHECK_EQ(run_status_child(bad, 0, log, sizeof log), 3);
    CHECK(strstr(log, "reason=status-open-failed") != NULL);

    /* open() succeeds on a fresh empty file; write() fails and the file stays
     * empty.  This is the exact fail-open shape the fix must prevent. */
    int seed = open(write_fail, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    CHECK(seed >= 0);
    if (seed >= 0)
        close(seed);
    CHECK_EQ(run_status_child(write_fail, 1, log, sizeof log), 3);
    CHECK(strstr(log, "reason=status-write-failed") != NULL);
    struct stat st;
    CHECK(fstatat(AT_FDCWD, write_fail, &st, 0) == 0);
    CHECK(S_ISREG(st.st_mode));
    CHECK_EQ(st.st_size, 0);

    unlink(write_fail);
    rmdir(bad);
    rmdir(root);
}

/* A usable channel still records the failure: documented 0600 mode (even under
 * umask 000), the REAL-FAIL marker, and no process exit.  A missing channel is
 * "no channel" (standalone use), logged but not fatal. */
static void test_fatal_status_channel(void)
{
    char tmpl[] = "/tmp/hapsim-status-ok-XXXXXX";
    char *root = mkdtemp(tmpl);
    CHECK(root != NULL);
    if (root == NULL)
        return;
    char good[PATH_MAX];
    snprintf(good, sizeof good, "%s/status", root);

    /* Absent path first: the retry flag is still clear, so the call takes the
     * "no channel" branch and returns instead of exiting. */
    CHECK(unsetenv("HAPSIM_SHIM_STATUS") == 0);
    hapsim_shim_fatal("libipc_single.z.so", "Sym", "test");
    CHECK(access(good, F_OK) != 0);

    /* Pre-seed 0644: O_TRUNC keeps the old mode, so only the shim's fchmod can
     * restore the documented 0600. */
    mode_t old = umask(0);
    int seed = open(good, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0644);
    CHECK(seed >= 0);
    if (seed >= 0)
        close(seed);
    CHECK(setenv("HAPSIM_SHIM_STATUS", good, 1) == 0);
    hapsim_shim_fatal("libipc_single.z.so", "_ZN4OHOS18BrokerRegistration3GetEv", "test");
    umask(old);
    struct stat st;
    CHECK(fstatat(AT_FDCWD, good, &st, 0) == 0);
    CHECK(S_ISREG(st.st_mode));
    CHECK_EQ(st.st_mode & 0777, 0600);

    int fd = open(good, O_RDONLY | O_CLOEXEC);
    CHECK(fd >= 0);
    if (fd >= 0) {
        char buf[512] = {0};
        ssize_t n = read(fd, buf, sizeof buf - 1);
        CHECK(n > 0);
        CHECK(strstr(buf, "HAPSIM-SHIM-REAL-FAIL") != NULL);
        CHECK(strstr(buf, "reason=real-unavailable") != NULL);
        close(fd);
    }

    unlink(good);
    rmdir(root);
    unsetenv("HAPSIM_SHIM_STATUS");
}

int main(void)
{
    hapsim_sem_set_logger(capture_log);
    hapsim_sem_set_handle_ops(count_retain, count_release);

    test_parcel_lifecycle();
    test_handle_lifecycle();
    test_fd_lifecycle();
    test_parcel_append();
    test_parcel_append_failure();
    test_broker_index();
    test_sa_id_range();
    test_sa_registry_and_dispatch();
    test_identity_is_stable();
    test_trace_filter();
    test_trace_enforces_mode_and_logs_open_failure();
    test_dispatch_trace_line();
    test_sa_unregister_and_dispatch_id();
    /* Status-channel exit tests run before anything sets the "already wrote"
     * flag, so each forked child starts with it clear. */
    test_fatal_unrecordable();
    test_fatal_status_channel();
    /* ipc_single.c wiring last: sem_ready() installs the shim's logger/ref ops,
     * which would otherwise displace the capture logger/counting ops above. */
    test_broker_wiring();
    test_append_wrapper_failure();

    if (g_failures != 0) {
        fprintf(stderr, "P5B-SEMANTICS-FAIL checks=%d failures=%d\n", g_checks, g_failures);
        return 1;
    }
    printf("P5B-SEMANTICS-OK checks=%d\n", g_checks);
    return 0;
}
