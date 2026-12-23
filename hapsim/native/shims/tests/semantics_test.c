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

#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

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
    int a, b;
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

int main(void)
{
    hapsim_sem_set_logger(capture_log);
    hapsim_sem_set_handle_ops(count_retain, count_release);

    test_parcel_lifecycle();
    test_handle_lifecycle();
    test_fd_lifecycle();
    test_broker_index();
    test_sa_registry_and_dispatch();
    test_identity_is_stable();
    test_trace_filter();
    test_dispatch_trace_line();

    if (g_failures != 0) {
        fprintf(stderr, "P5B-SEMANTICS-FAIL checks=%d failures=%d\n", g_checks, g_failures);
        return 1;
    }
    printf("P5B-SEMANTICS-OK checks=%d\n", g_checks);
    return 0;
}
