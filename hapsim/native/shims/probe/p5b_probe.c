/*
 * P5-B probe: exercise the shim's IPC semantics on the real image runtime.
 *
 * It is invoked two ways:
 *   - by hapsim-launch as `--engine` (argv[1] = launcher.conf), like
 *     p5_probe.c, so the child inherits the shim-first LD_LIBRARY_PATH;
 *   - directly under the image loader with only the shim directory and the
 *     base sysroot on the path, so a forwarded entry cannot reach the real
 *     library and must write the fail-closed status file instead of faking 0.
 *
 * Everything it prints is line-oriented for tests.  No check crashes on a bad
 * handle or a bad parcel: the shim is supposed to return a typed error.
 *
 * Exit: 0 when every check that applies passed, 1 on a failed check, 2 if a
 * required symbol is missing from the shim handle.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "semantics.h"

/* All probe output goes to stderr: when hapsim-launch uses this binary as the
 * engine, stdout is reserved for the engine protocol. */
#define say(...) fprintf(stderr, __VA_ARGS__)

#define IPC_SONAME "libipc_single.z.so"
#define SAMGR_SONAME "libsamgr_proxy.z.so"
#define SYM_CHECK_ID "_ZN4OHOS29SystemAbilityStatusChangeStub22CheckInputSysAbilityIdEi"
#define PARCEL_STORAGE 512

/* Symbols are looked up by their mangled names: this probe must not depend on
 * OHOS headers that the image does not ship. */
#define SYM_MP_CTOR "_ZN4OHOS13MessageParcelC1Ev"
#define SYM_MP_DTOR "_ZN4OHOS13MessageParcelD1Ev"
#define SYM_MP_APPEND "_ZN4OHOS13MessageParcel6AppendERS0_"
#define SYM_MP_READ_RAW "_ZN4OHOS13MessageParcel11ReadRawDataEm"
#define SYM_MP_WRITE_RAW "_ZN4OHOS13MessageParcel12WriteRawDataEPKvm"
#define SYM_MP_RAW_SIZE "_ZNK4OHOS13MessageParcel14GetRawDataSizeEv"
#define SYM_MP_READ_TOKEN "_ZN4OHOS13MessageParcel18ReadInterfaceTokenEv"
#define SYM_MP_WRITE_TOKEN \
    "_ZN4OHOS13MessageParcel19WriteInterfaceTokenENSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE"
#define SYM_MP_WRITE_OBJ "_ZN4OHOS13MessageParcel17WriteRemoteObjectERKNS_4sptrINS_13IRemoteObjectEEE"
#define SYM_MP_READ_OBJ "_ZN4OHOS13MessageParcel16ReadRemoteObjectEv"
#define SYM_MP_WRITE_FD "_ZN4OHOS13MessageParcel19WriteFileDescriptorEi"
#define SYM_MP_READ_FD "_ZN4OHOS13MessageParcel18ReadFileDescriptorEv"
#define SYM_MP_CONTAIN_FD "_ZNK4OHOS13MessageParcel22ContainFileDescriptorsEv"
#define SYM_MP_WRITE_ASHMEM "_ZN4OHOS13MessageParcel11WriteAshmemENS_4sptrINS_6AshmemEEE"
#define SYM_MP_READ_ASHMEM "_ZN4OHOS13MessageParcel10ReadAshmemEv"
#define SYM_BROKER_GET "_ZN4OHOS18BrokerRegistration3GetEv"
#define SYM_STUB_SEND "_ZN4OHOS13IPCObjectStub11SendRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE"
#define SYM_STUB_ON_REMOTE \
    "_ZN4OHOS13IPCObjectStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE"
#define SYM_STUB_PROCESS "_ZN4OHOS13IPCObjectStub12ProcessProtoEjRNS_13MessageParcelES2_RNS_13MessageOptionE"
#define SYM_SELF_TOKEN "_ZN4OHOS11IPCSkeleton14GetSelfTokenIDEv"
#define SYM_CALLING_TOKEN "_ZN4OHOS11IPCSkeleton17GetCallingTokenIDEv"
#define SYM_CALLING_UID "_ZN4OHOS11IPCSkeleton13GetCallingUidEv"
#define SYM_CALLING_PID "_ZN4OHOS11IPCSkeleton13GetCallingPidEv"

/* P5-B probe hook, exported by the ipc shim's version script. */
#define SYM_SA_REGISTER "hapsim_sa_register"

#define TOKEN_MARKER 0x48415053u /* "HAPS" */
#define STRING_SIZE 24

typedef void (*fn_ctor)(void *);
typedef void (*fn_dtor)(void *);
typedef int (*fn_append)(void *, void *);
typedef const void *(*fn_read_raw)(void *, size_t);
typedef int (*fn_write_raw)(void *, const void *, size_t);
typedef size_t (*fn_size)(const void *);
typedef void (*fn_read_sret)(void *, void *);
typedef int (*fn_write_ref)(void *, void *);
typedef int (*fn_write_fd)(void *, int);
typedef int (*fn_read_fd)(void *);
typedef int (*fn_contain_fd)(const void *);
typedef int (*fn_dispatch)(void *, unsigned, void *, void *, void *);
typedef void *(*fn_get)(void);
typedef uint64_t (*fn_token)(void);
typedef uint32_t (*fn_token32)(void);
typedef int (*fn_int)(void);
typedef int (*fn_sa_register)(uint32_t, const char *, void *, HapsimSaHandlerFn);

static void *g_ipc;
static int g_checks;
static int g_failures;
static int g_real; /* 1 when a forwarded buffer call reached the real library */

static void check(int ok, const char *what)
{
    g_checks++;
    if (!ok) {
        g_failures++;
        fprintf(stderr, "P5B-PROBE-FAIL %s\n", what);
    }
}

static void *need(const char *symbol)
{
    void *p = dlsym(g_ipc, symbol);
    if (p == NULL) {
        fprintf(stderr, "P5B-PROBE-FAIL missing-symbol %s\n", symbol);
        exit(2);
    }
    return p;
}

static int write_raw(fn_write_raw fn, void *self, const void *data, size_t size)
{
    return fn(self, data, size);
}

/* ---- fake RefBase ------------------------------------------------------ */

/* 64 zeroed bytes: IncStrongRef/DecStrongRef return immediately when the
 * weakref pointer at offset 8 is NULL (read from the image), so this is a safe
 * stand-in for an object whose lifetime the probe owns. */
static unsigned char g_fake_refs[64] __attribute__((aligned(16)));
static unsigned char g_stub401[64] __attribute__((aligned(16)));
static unsigned char g_stub403[64] __attribute__((aligned(16)));
static unsigned char g_unregistered[64] __attribute__((aligned(16)));

/* ---- dispatch handler (a fake SA living in the probe) ------------------ */

static fn_write_raw g_reply_write;
static int g_handler_calls;

static int probe_handler(uint32_t sa_id, uint32_t code, void *data, void *reply, void *option)
{
    (void)data;
    (void)option;
    (void)sa_id;
    g_handler_calls++;
    if (g_reply_write != NULL && reply != NULL)
        (void)g_reply_write(reply, "pong", 4);
    /* Deliberately not 0 for every code: proves a non-trivial return survives. */
    return code == 9 ? 123 : 0;
}

/* ---- libc++ u16string helpers (layout read from the image) ------------- */

static void build_short_u16(unsigned char *out, const char *ascii)
{
    size_t n = strlen(ascii);
    if (n > 11)
        n = 11; /* short-string bound; the probe descriptor is shorter */
    memset(out, 0, STRING_SIZE);
    out[0] = (unsigned char)(n << 1);
    uint16_t *data = (uint16_t *)(void *)(out + 2);
    for (size_t i = 0; i < n; i++)
        data[i] = (uint16_t)(unsigned char)ascii[i];
}

static int u16_equals_ascii(const unsigned char *s, const char *ascii)
{
    size_t len;
    const uint16_t *data;
    if ((s[0] & 1u) != 0) {
        memcpy(&len, s + 8, sizeof len);
        memcpy(&data, s + 16, sizeof data);
    } else {
        len = (size_t)(s[0] >> 1);
        data = (const uint16_t *)(const void *)(s + 2);
    }
    size_t want = strlen(ascii);
    if (len != want)
        return 0;
    for (size_t i = 0; i < want; i++) {
        if (data[i] != (uint16_t)(unsigned char)ascii[i])
            return 0;
    }
    return 1;
}

/* ---- scenarios --------------------------------------------------------- */

static void parcel_lifecycle(unsigned char *p, fn_ctor ctor, fn_dtor dtor, fn_write_raw wraw,
                             fn_read_raw rraw, fn_size raw_size)
{
    ctor(p);
    size_t empty = raw_size(p);
    int wrote = write_raw(wraw, p, "P5-B", 5);
    size_t used = raw_size(p);
    const void *back = rraw(p, 5);
    int same = back != NULL && memcmp(back, "P5-B", 5) == 0;
    say("P5B-PARCEL empty=%zu wrote=%d used=%zu readback=%d\n", empty, wrote, used, same);
    check(empty == 0, "new MessageParcel reported a non-empty raw buffer");
    if (g_real) {
        check(wrote == 1, "WriteRawData was not forwarded to the real library");
        check(used >= 5, "GetRawDataSize did not reflect the forwarded write");
        check(same, "ReadRawData did not return the forwarded bytes");
    }
    dtor(p);
}

static void parcel_token(unsigned char *p, fn_ctor ctor, fn_dtor dtor, fn_write_ref wtok,
                         fn_read_sret rtok, int *available)
{
    if (wtok == NULL || rtok == NULL) {
        *available = 0;
        return;
    }
    /* 10 chars: the 24-byte libc++ u16string is short-form only up to 11
     * chars (data starts at offset 2).  A longer name needs heap allocation,
     * which this C probe cannot do with the same ABI. */
    static const char descriptor[] = "hapsim.p5b";
    unsigned char token[STRING_SIZE];
    build_short_u16(token, descriptor);
    ctor(p);
    int wrote = wtok(p, token);
    unsigned char out[STRING_SIZE];
    memset(out, 0xaa, sizeof out);
    rtok(out, p);
    int roundtrip = u16_equals_ascii(out, descriptor);
    say("P5B-TOKEN wrote=%d roundtrip=%d raw=%02x%02x%02x%02x%02x%02x%02x%02x\n", wrote,
           roundtrip, out[0], out[1], out[2], out[3], out[4], out[5], out[6], out[7]);
    *available = wrote == 1;
    if (g_real && wrote == 1)
        check(roundtrip, "WriteInterfaceToken/ReadInterfaceToken did not round-trip");
    dtor(p);
}

static void parcel_objects(unsigned char *p, fn_ctor ctor, fn_dtor dtor, fn_write_ref wobj,
                           fn_read_sret robj, fn_write_ref washmem, fn_read_sret rashmem)
{
    ctor(p);
    /* A null sptr is an address holding NULL; the shim writes id 0. */
    void *null_sptr = NULL;
    int wrote_null = wobj(p, &null_sptr);
    void *null_read = (void *)1;
    robj(&null_read, p);
    say("P5B-OBJ null_write=%d null_read=%d\n", wrote_null, null_read == NULL);

    void *fake_sptr = g_fake_refs;
    int wrote_fake = wobj(p, &fake_sptr);
    void *fake_read = NULL;
    robj(&fake_read, p);
    say("P5B-OBJ fake_write=%d fake_match=%d\n", wrote_fake,
           fake_read == (void *)g_fake_refs);

    void *fake_ashmem = g_fake_refs;
    int wrote_ashmem = washmem(p, &fake_ashmem);
    void *ashmem_read = NULL;
    rashmem(&ashmem_read, p);
    say("P5B-ASHMEM write=%d match=%d\n", wrote_ashmem,
           ashmem_read == (void *)g_fake_refs);

    if (g_real) {
        check(wrote_null == 1, "WriteRemoteObject(NULL) was not forwarded");
        check(null_read == NULL, "a null remote object did not read back null");
        check(wrote_fake == 1, "WriteRemoteObject did not accept a local handle");
        check(fake_read == (void *)g_fake_refs,
              "ReadRemoteObject did not return the local handle");
        check(wrote_ashmem == 1, "WriteAshmem did not accept a local handle");
        check(ashmem_read == (void *)g_fake_refs,
              "ReadAshmem did not return the local handle");
    }
    dtor(p);
}

static void parcel_fd(unsigned char *p, fn_ctor ctor, fn_dtor dtor, fn_write_fd wfd,
                      fn_read_fd rfd, fn_contain_fd contain)
{
    int fds[2];
    if (pipe(fds) != 0) {
        check(0, "pipe() failed");
        return;
    }
    struct stat want;
    int have_want = fstat(fds[0], &want) == 0;
    ctor(p);
    int wrote = wfd(p, fds[0]);
    int contains = contain(p);
    int got = rfd(p);
    int same = 0;
    int data_ok = 0;
    if (got >= 0 && have_want) {
        struct stat st;
        if (fstat(got, &st) == 0)
            same = st.st_dev == want.st_dev && st.st_ino == want.st_ino;
        if (write(fds[1], "x", 1) == 1) {
            char c = 0;
            data_ok = read(got, &c, 1) == 1 && c == 'x';
        }
    }
    say("P5B-FD write=%d contains=%d read=%d same_inode=%d data=%d\n", wrote, contains, got,
           same, data_ok);
    if (g_real) {
        check(wrote == 1, "WriteFileDescriptor did not accept the fd");
        check(contains == 1, "ContainFileDescriptors did not see the written fd");
        check(got >= 0, "ReadFileDescriptor returned no fd");
        check(same, "the read fd is not a descriptor for the written file");
        check(data_ok, "data written through the original pipe was not readable via the read fd");
    }
    if (got >= 0)
        close(got);
    close(fds[0]);
    close(fds[1]);
    dtor(p);
}

/* Append carries the local handle tables with the raw buffer: after the real
 * Append copied the source bytes, the destination must serve object/Ashmem/fd
 * reads, and destroying the source first must not invalidate them. */
static void parcel_append(unsigned char *src, unsigned char *dst, fn_ctor ctor, fn_dtor dtor,
                          fn_append append, fn_write_ref wobj, fn_read_sret robj,
                          fn_write_fd wfd, fn_read_fd rfd, fn_write_ref washmem,
                          fn_read_sret rashmem, fn_contain_fd contain)
{
    if (append == NULL) {
        say("P5B-APPEND skipped=no-symbol\n");
        return;
    }
    int fds[2];
    if (pipe(fds) != 0) {
        check(0, "Append: pipe() failed");
        return;
    }
    ctor(src);
    ctor(dst);
    void *fake_obj = g_fake_refs;
    void *fake_ashmem = g_fake_refs;
    int wrote_obj = wobj(src, &fake_obj);
    int wrote_ashmem = washmem(src, &fake_ashmem);
    int wrote_fd = wfd(src, fds[0]);
    int appended = append(dst, src);
    dtor(src); /* source gone before the destination is read */
    void *obj = NULL;
    robj(&obj, dst);
    int contains = contain(dst);
    void *ashmem = NULL;
    rashmem(&ashmem, dst);
    int fd = rfd(dst);
    say("P5B-APPEND write=%d/%d/%d append=%d obj=%d ashmem=%d fd=%d contains=%d\n", wrote_obj,
           wrote_ashmem, wrote_fd, appended, obj == (void *)g_fake_refs,
           ashmem == (void *)g_fake_refs, fd, contains);
    if (g_real) {
        check(wrote_obj == 1 && wrote_ashmem == 1 && wrote_fd == 1,
              "Append: writing the source handles was not forwarded");
        check(appended == 1, "Append did not succeed");
        check(obj == (void *)g_fake_refs,
              "Append: the destination lost the appended remote object");
        check(ashmem == (void *)g_fake_refs,
              "Append: the destination lost the appended Ashmem");
        check(fd >= 0, "Append: the destination lost the appended fd");
        check(contains == 1, "Append: ContainFileDescriptors did not see the appended fd");
    }
    if (fd >= 0)
        close(fd);
    close(fds[0]);
    close(fds[1]);
    dtor(dst);
}

/* The real CheckInputSysAbilityId range, via the samgr shim. */
static void check_sa_id_range(void)
{
    void *samgr = dlopen(SAMGR_SONAME, RTLD_NOW | RTLD_LOCAL);
    if (samgr == NULL) {
        say("P5B-CHECK-ID skipped=no-samgr\n");
        return;
    }
    typedef int (*fn_check_id)(int);
    fn_check_id f = (fn_check_id)dlsym(samgr, SYM_CHECK_ID);
    if (f == NULL) {
        say("P5B-CHECK-ID skipped=no-symbol\n");
        dlclose(samgr);
        return;
    }
    int neg = f(-1);
    int zero = f(0);
    int last = f(0xFFFFFF);
    int over = f(0x1000000);
    say("P5B-CHECK-ID neg=%d zero=%d last=%d over=%d\n", neg, zero, last, over);
    check(neg == 0, "CheckInputSysAbilityId accepted -1");
    check(zero == 1, "CheckInputSysAbilityId rejected 0");
    check(last == 1, "CheckInputSysAbilityId rejected 0xFFFFFF");
    check(over == 0, "CheckInputSysAbilityId accepted 0x1000000");
    dlclose(samgr);
}


typedef struct {
    uint32_t magic;
    uint32_t kind;
    uint64_t id;
} HandleBlob;

static void parcel_forged(unsigned char *p, fn_ctor ctor, fn_dtor dtor, fn_write_raw wraw,
                          fn_read_sret robj, fn_read_fd rfd)
{
    ctor(p);
    HandleBlob forged = {0x48415052u, HAPSIM_HANDLE_REMOTE, 0xdeadbeefcafef00dULL};
    int wrote = write_raw(wraw, p, &forged, sizeof forged);
    void *obj = (void *)1;
    robj(&obj, p);
    say("P5B-FORGED obj_write=%d obj_read=%d\n", wrote, obj == NULL);

    HandleBlob bad_magic = {0x00000000u, 0, 0};
    (void)write_raw(wraw, p, &bad_magic, sizeof bad_magic);
    void *obj2 = (void *)1;
    robj(&obj2, p);
    say("P5B-FORGED bad_magic_read=%d\n", obj2 == NULL);

    HandleBlob forged_fd = {0x48415046u, 0, 0x1122334455667788ULL};
    (void)write_raw(wraw, p, &forged_fd, sizeof forged_fd);
    int fd = rfd(p);
    say("P5B-FORGED fd_read=%d\n", fd);

    if (g_real) {
        check(obj == NULL, "a forged remote-object id produced an object");
        check(obj2 == NULL, "a blob with a bad magic produced an object");
        check(fd == -1, "a forged fd id produced a descriptor");
    }
    dtor(p);
}

static void dispatch_checks(unsigned char *data, unsigned char *reply, unsigned char *opt,
                            fn_ctor ctor, fn_dtor dtor, fn_dispatch on_remote, fn_dispatch send,
                            fn_dispatch process)
{
    ctor(data);
    ctor(reply);

    int rc = on_remote(g_stub401, 7, data, reply, opt);
    say("P5B-DISPATCH via=on-remote-request code=7 rc=%d calls=%d\n", rc, g_handler_calls);
    check(rc == 0, "OnRemoteRequest did not dispatch a registered SA");
    check(g_handler_calls == 1, "the registered handler was not called");

    rc = on_remote(g_stub401, 9, data, reply, opt);
    say("P5B-DISPATCH via=on-remote-request code=9 rc=%d\n", rc);
    check(rc == 123, "a non-trivial handler result was not returned");

    rc = on_remote(g_stub401, 7, NULL, reply, opt);
    say("P5B-DISPATCH invalid-parcel-null rc=%d\n", rc);
    check(rc == HAPSIM_IPC_ERR_INVALID_PARCEL, "a NULL data parcel was not rejected");

    rc = on_remote(g_stub401, 7, (void *)g_unregistered, reply, opt);
    say("P5B-DISPATCH invalid-parcel-unregistered rc=%d\n", rc);
    check(rc == HAPSIM_IPC_ERR_INVALID_PARCEL, "an unregistered parcel was not rejected");

    rc = on_remote(g_unregistered, 7, data, reply, opt);
    say("P5B-DISPATCH unknown-object rc=%d\n", rc);
    check(rc == HAPSIM_IPC_ERR_UNKNOWN_OBJECT, "an unregistered stub was not rejected");

    rc = on_remote(g_stub403, 7, data, reply, opt);
    say("P5B-DISPATCH unimplemented rc=%d\n", rc);
    check(rc == HAPSIM_IPC_ERR_UNIMPLEMENTED, "a NULL handler did not return unimplemented");

    rc = send(g_stub401, 7, data, reply, opt);
    say("P5B-DISPATCH via=send-request rc=%d\n", rc);
    check(rc == 0, "SendRequest did not dispatch a registered SA");

    rc = send(g_stub401, 7, NULL, reply, opt);
    say("P5B-DISPATCH via=send-request invalid-parcel rc=%d\n", rc);
    check(rc == HAPSIM_IPC_ERR_INVALID_PARCEL, "SendRequest did not reject a NULL parcel");

    rc = send(g_unregistered, 7, data, reply, opt);
    say("P5B-DISPATCH via=send-request unknown-object rc=%d\n", rc);
    check(rc == HAPSIM_IPC_ERR_UNKNOWN_OBJECT,
          "SendRequest did not reject an unregistered stub");

    rc = process(g_stub401, 9, data, reply, opt);
    say("P5B-DISPATCH via=process-proto rc=%d\n", rc);
    check(rc == 123, "ProcessProto did not return the handler result");

    dtor(data);
    dtor(reply);
}

static void identity_checks(void)
{
    fn_token self = (fn_token)need(SYM_SELF_TOKEN);
    fn_token32 calling = (fn_token32)need(SYM_CALLING_TOKEN);
    fn_int uid = (fn_int)need(SYM_CALLING_UID);
    fn_int pid = (fn_int)need(SYM_CALLING_PID);
    unsigned long long a = (unsigned long long)self();
    unsigned long long b = (unsigned long long)self();
    uint32_t token = calling();
    int real_uid = (int)getuid();
    int real_pid = (int)getpid();
    int marker = (int)(a >> 32) == (int)TOKEN_MARKER;
    say("P5B-ID self=%016llx repeat=%d calling=%08x uid=%d pid=%d real_uid=%d "
           "real_pid=%d marker=%d stable=%d\n",
           a, a == b, token, uid(), pid(), real_uid, real_pid, marker, a == b);
    check(a == b, "the synthetic token changed between calls");
    check(marker, "the synthetic token has no fixed HAPS marker");
    check((a & 0xffffffffULL) == (unsigned long long)(uint32_t)real_uid,
          "the synthetic token does not carry the real uid");
    check(token == (uint32_t)real_uid, "GetCallingTokenID is not the synthetic uid token");
    check(uid() == real_uid, "GetCallingUid is not the real uid");
    check(pid() == real_pid, "GetCallingPid is not the real pid");
}

static void broker_check(void)
{
    fn_get get = (fn_get)need(SYM_BROKER_GET);
    /* Only compare the pointer: the shim returns NULL (never a fabricated
     * singleton) when the real registry is unreachable, and a caller that
     * dereferences it would SIGSEGV before the engine reads the fatal status.
     * The probe therefore asserts the NULL contract without touching it. */
    void *instance = get();
    say("P5B-BROKER instance=%d\n", instance != NULL);
    if (g_real)
        check(instance != NULL, "BrokerRegistration::Get returned NULL");
    else
        check(instance == NULL, "a missing real registry returned a fabricated instance");
}

static void report_trace_file(void)
{
    const char *path = getenv("HAPSIM_TRACE_SA_FILE");
    const char *spec = getenv("HAPSIM_TRACE_SA");
    if (path == NULL || path[0] == '\0') {
        say("P5B-TRACE spec=%s file=none\n", spec != NULL ? spec : "unset");
        return;
    }
    FILE *file = fopen(path, "re");
    int lines = 0;
    int has401 = 0;
    int has402 = 0;
    if (file != NULL) {
        char line[512];
        while (fgets(line, sizeof line, file) != NULL) {
            if (line[0] == '\0')
                continue;
            lines++;
            if (strstr(line, "401\t") != NULL)
                has401 = 1;
            if (strstr(line, "402\t") != NULL)
                has402 = 1;
        }
        fclose(file);
    }
    say("P5B-TRACE spec=%s lines=%d has401=%d has402=%d\n", spec != NULL ? spec : "unset",
           lines, has401, has402);
}

int main(int argc, char **argv)
{
    (void)argc;
    (void)argv; /* launched like the engine; the conf is not needed here */

    g_ipc = dlopen(IPC_SONAME, RTLD_NOW | RTLD_LOCAL);
    if (g_ipc == NULL) {
        say("P5B-PROBE-DLOPEN-FAIL %s\n", dlerror());
        return 2;
    }
    Dl_info info;
    const char *path = "unknown";
    if (dladdr((void *)dlsym(g_ipc, SYM_MP_CTOR), &info) != 0 && info.dli_fname != NULL)
        path = info.dli_fname;
    say("P5B-PROBE-DLOPEN-OK path=%s\n", path);

    fn_ctor ctor = (fn_ctor)need(SYM_MP_CTOR);
    fn_dtor dtor = (fn_dtor)need(SYM_MP_DTOR);
    fn_write_raw wraw = (fn_write_raw)need(SYM_MP_WRITE_RAW);
    fn_read_raw rraw = (fn_read_raw)need(SYM_MP_READ_RAW);
    fn_size raw_size = (fn_size)need(SYM_MP_RAW_SIZE);
    fn_write_ref wobj = (fn_write_ref)need(SYM_MP_WRITE_OBJ);
    fn_read_sret robj = (fn_read_sret)need(SYM_MP_READ_OBJ);
    fn_write_fd wfd = (fn_write_fd)need(SYM_MP_WRITE_FD);
    fn_read_fd rfd = (fn_read_fd)need(SYM_MP_READ_FD);
    fn_contain_fd contain = (fn_contain_fd)need(SYM_MP_CONTAIN_FD);
    fn_write_ref washmem = (fn_write_ref)need(SYM_MP_WRITE_ASHMEM);
    fn_read_sret rashmem = (fn_read_sret)need(SYM_MP_READ_ASHMEM);
    fn_dispatch on_remote = (fn_dispatch)need(SYM_STUB_ON_REMOTE);
    fn_dispatch send = (fn_dispatch)need(SYM_STUB_SEND);
    fn_dispatch process = (fn_dispatch)need(SYM_STUB_PROCESS);
    fn_sa_register sa_register = (fn_sa_register)dlsym(g_ipc, SYM_SA_REGISTER);
    fn_write_ref wtok = (fn_write_ref)dlsym(g_ipc, SYM_MP_WRITE_TOKEN);
    fn_read_sret rtok = (fn_read_sret)dlsym(g_ipc, SYM_MP_READ_TOKEN);
    fn_append append = (fn_append)dlsym(g_ipc, SYM_MP_APPEND);
    g_reply_write = wraw;

    /* Probe real-library reachability up front: in the bad-real-lib scenario
     * the real buffer methods are absent, the shim must have written its
     * fail-closed status file, and every forward-dependent check is skipped. */
    unsigned char probe_parcel[PARCEL_STORAGE] __attribute__((aligned(16)));
    memset(probe_parcel, 0, sizeof probe_parcel);
    ctor(probe_parcel);
    g_real = write_raw(wraw, probe_parcel, "p", 1) == 1;
    dtor(probe_parcel);
    say("P5B-PROBE-MODE real=%s\n", g_real ? "present" : "missing");

    /* Every parcel the shim sees is constructed through its ctor, which is
     * also what registers it in the local parcel table. */
    unsigned char p1[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char p2[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char p3[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char p4[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char p5[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char p6[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char p7[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char p8[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char p9[PARCEL_STORAGE] __attribute__((aligned(16)));
    unsigned char option[64] __attribute__((aligned(16)));
    memset(p1, 0, sizeof p1);
    memset(p2, 0, sizeof p2);
    memset(p3, 0, sizeof p3);
    memset(p4, 0, sizeof p4);
    memset(p5, 0, sizeof p5);
    memset(p6, 0, sizeof p6);
    memset(p7, 0, sizeof p7);
    memset(p8, 0, sizeof p8);
    memset(p9, 0, sizeof p9);
    memset(option, 0, sizeof option);

    parcel_lifecycle(p1, ctor, dtor, wraw, rraw, raw_size);

    int token_available = 0;
    parcel_token(p2, ctor, dtor, wtok, rtok, &token_available);
    say("P5B-TOKEN available=%d\n", token_available);

    parcel_objects(p3, ctor, dtor, wobj, robj, washmem, rashmem);
    parcel_fd(p4, ctor, dtor, wfd, rfd, contain);
    parcel_forged(p5, ctor, dtor, wraw, robj, rfd);
    parcel_append(p8, p9, ctor, dtor, append, wobj, robj, wfd, rfd, washmem, rashmem, contain);
    check_sa_id_range();

    if (sa_register != NULL) {
        /* The fake SA lives in the probe; only the shim build exports the
         * registration hook.  Against the bare real library this is skipped. */
        int rc = sa_register(401, "probe.sa", g_stub401, probe_handler);
        say("P5B-SA-REGISTER saId=401 rc=%d\n", rc);
        check(rc == HAPSIM_IPC_OK, "registering the fake SA failed");
        rc = sa_register(402, "probe.sa.unimplemented", g_stub403, NULL);
        say("P5B-SA-REGISTER saId=402 rc=%d\n", rc);
        check(rc == HAPSIM_IPC_OK, "registering the unimplemented fake SA failed");
        rc = sa_register(401, "probe.sa.again", g_stub401, probe_handler);
        say("P5B-SA-REGISTER duplicate rc=%d\n", rc);
        check(rc == HAPSIM_IPC_ERR_EXISTS, "a duplicate saId was not rejected");
        dispatch_checks(p6, p7, option, ctor, dtor, on_remote, send, process);
    } else {
        say("P5B-SA skipped=no-hook\n");
    }
    identity_checks();
    broker_check();
    report_trace_file();

    say("P5B-PROBE-OK checks=%d failures=%d real=%d\n", g_checks, g_failures, g_real);
    return g_failures == 0 ? 0 : 1;
}
