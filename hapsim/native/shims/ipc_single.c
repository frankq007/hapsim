/*
 * libipc_single.z.so shim (P5-B: local IPC semantics + transparent forwards).
 *
 * Export surface: surface/ipc_single.syms (104 symbols).  The hand-written
 * entries fall into three groups, recorded in surface/ipc_single_coverage.md:
 *
 *   forward  the body resolves the real symbol from the real library and
 *            calls it with the same arguments.  Used for the pure buffer
 *            MessageParcel methods (ctor/dtor/Append/raw data/interface
 *            token/raw sizes), BrokerRegistration (the real in-process
 *            registry), IPCPayloadStatistics and ServiceRegistry.  A forward
 *            that cannot reach the real library is fatal (§7.3.2 item 3):
 *            hapsim_shim_fatal writes the status file, never a fake zero.
 *
 *   local    implemented here against the semantics core: object/fd/ashmem
 *            handle marshalling, IPCSkeleton identity, IPCObjectStub dispatch.
 *
 *   stub     generated traps (log + 0); listed in the coverage table.
 *
 * ABI notes (read from the image, not guessed):
 *   - sptr<T> is one pointer: the RefBase subobject.  A function returning
 *     sptr<T> is sret with the hidden pointer in RDI; "no object" is an
 *     8-byte zero.
 *   - std::string / std::u16string returns are sret; a 24-byte zero is a valid
 *     empty libc++ string.  A by-value std::u16string parameter is passed by
 *     invisible reference.
 *   - MessageParcel derives from the real Parcel in the real libutils.z.so,
 *     which stays real.  Forwarding the ctor therefore builds a genuine
 *     MessageParcel whose buffer methods are the shipped implementation.
 */
#define _GNU_SOURCE
#include "semantics.h"
#include "shim_common.h"

#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <unistd.h>

#define IPC_SONAME "libipc_single.z.so"
#define HAPSIM_STRING_SIZE 24

/* P5-C: strong definition lives in local_sa.cpp (the image shim).  The host
 * unit test links this file without the C++ TU, so the weak fallback keeps the
 * build working and answers "not a local stub" there. */
__attribute__((weak)) int hapsim_local_is_stub(const void *object)
{
    (void)object;
    return 0;
}

/* ---- symbol names ------------------------------------------------------ */

#define SYM_MP_CTOR "_ZN4OHOS13MessageParcelC1Ev"
#define SYM_MP_CTOR_ALLOC "_ZN4OHOS13MessageParcelC1EPNS_9AllocatorE"
#define SYM_MP_DTOR "_ZN4OHOS13MessageParcelD1Ev"
#define SYM_MP_APPEND "_ZN4OHOS13MessageParcel6AppendERS0_"
#define SYM_MP_READ_RAW "_ZN4OHOS13MessageParcel11ReadRawDataEm"
#define SYM_MP_WRITE_RAW "_ZN4OHOS13MessageParcel12WriteRawDataEPKvm"
#define SYM_MP_RAW_SIZE "_ZNK4OHOS13MessageParcel14GetRawDataSizeEv"
#define SYM_MP_RAW_CAP "_ZNK4OHOS13MessageParcel18GetRawDataCapacityEv"
#define SYM_MP_READ_TOKEN "_ZN4OHOS13MessageParcel18ReadInterfaceTokenEv"
#define SYM_MP_WRITE_TOKEN \
    "_ZN4OHOS13MessageParcel19WriteInterfaceTokenENSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE"
#define SYM_MP_WRITE_OBJ "_ZN4OHOS13MessageParcel17WriteRemoteObjectERKNS_4sptrINS_13IRemoteObjectEEE"
#define SYM_MP_READ_OBJ "_ZN4OHOS13MessageParcel16ReadRemoteObjectEv"
#define SYM_MP_WRITE_FD "_ZN4OHOS13MessageParcel19WriteFileDescriptorEi"
#define SYM_MP_READ_FD "_ZN4OHOS13MessageParcel18ReadFileDescriptorEv"
#define SYM_MP_WRITE_ASHMEM "_ZN4OHOS13MessageParcel11WriteAshmemENS_4sptrINS_6AshmemEEE"
#define SYM_MP_READ_ASHMEM "_ZN4OHOS13MessageParcel10ReadAshmemEv"
#define SYM_MP_CONTAIN_FD "_ZNK4OHOS13MessageParcel22ContainFileDescriptorsEv"
#define SYM_BROKER_GET "_ZN4OHOS18BrokerRegistration3GetEv"
#define SYM_BROKER_REG "_ZN4OHOS18BrokerRegistration8RegisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEERKNS1_8functionIFNS_4sptrINS_13IRemoteBrokerEEERKNSB_INS_13IRemoteObjectEEEEEEPKNS_19BrokerDelegatorBaseE"
#define SYM_BROKER_UNREG "_ZN4OHOS18BrokerRegistration10UnregisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE"
#define SYM_BROKER_NEW "_ZN4OHOS18BrokerRegistration11NewInstanceERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEERKNS_4sptrINS_13IRemoteObjectEEE"

/* ---- semantics core wiring --------------------------------------------- */

static int g_sem_ready;

static void sem_retain_op(void *refs, const void *owner)
{
    (void)hapsim_shim_ref_inc(refs, owner);
}

static void sem_release_op(void *refs, const void *owner)
{
    (void)hapsim_shim_ref_dec(refs, owner);
}

static void sem_ready(void)
{
    if (g_sem_ready)
        return;
    hapsim_sem_set_logger(hapsim_shim_log_line);
    if (hapsim_shim_ref_available())
        (void)hapsim_sem_set_handle_ops(sem_retain_op, sem_release_op);
    else
        (void)hapsim_sem_set_handle_ops(NULL, NULL);
    hapsim_sem_init();
    g_sem_ready = 1;
}

static void *ipc_real(const char *symbol)
{
    return hapsim_shim_real_symbol(IPC_SONAME, symbol);
}

static void *ipc_real_or_fatal(const char *symbol, const char *detail)
{
    void *p = ipc_real(symbol);
    if (p == NULL)
        hapsim_shim_fatal(IPC_SONAME, symbol, detail);
    return p;
}

static void *empty_string(void *sret)
{
    memset(sret, 0, HAPSIM_STRING_SIZE);
    return sret;
}

/* ---- MessageParcel lifecycle (forward + local table) ------------------- */

void hapsim_mp_ctor(void *self) __asm__("_ZN4OHOS13MessageParcelC1Ev");
void hapsim_mp_ctor(void *self)
{
    sem_ready();
    void (*real)(void *) = (void (*)(void *))ipc_real_or_fatal(SYM_MP_CTOR, "ctor");
    if (real != NULL)
        real(self);
    (void)hapsim_parcel_register(self);
}

void hapsim_mp_ctor_alloc(void *self, void *allocator)
    __asm__("_ZN4OHOS13MessageParcelC1EPNS_9AllocatorE");
void hapsim_mp_ctor_alloc(void *self, void *allocator)
{
    sem_ready();
    void (*real)(void *, void *) =
        (void (*)(void *, void *))ipc_real_or_fatal(SYM_MP_CTOR_ALLOC, "ctor-allocator");
    if (real != NULL)
        real(self, allocator);
    (void)hapsim_parcel_register(self);
}

void hapsim_mp_dtor(void *self) __asm__("_ZN4OHOS13MessageParcelD1Ev");
void hapsim_mp_dtor(void *self)
{
    sem_ready();
    /* Release local fd/object ownership first, then run the real destructor. */
    hapsim_parcel_release(self);
    void (*real)(void *) = (void (*)(void *))ipc_real_or_fatal(SYM_MP_DTOR, "dtor");
    if (real != NULL)
        real(self);
}

/* ---- pure buffer methods (transparent forward) ------------------------- */

int hapsim_mp_append(void *self, void *other) __asm__("_ZN4OHOS13MessageParcel6AppendERS0_");
int hapsim_mp_append(void *self, void *other)
{
    sem_ready();
    /* The real entry returns bool: only AL is defined, so read it as a byte. */
    unsigned char (*real)(void *, void *) =
        (unsigned char (*)(void *, void *))ipc_real_or_fatal(SYM_MP_APPEND, "append");
    if (real == NULL)
        return 0;
    int ok = real(self, other) != 0;
    /* The real Append copied the raw buffer, including any local handle blobs.
     * Merge the local ownership so the destination can actually read them:
     * objects take one more reference, fds are duplicated.  Neither parcel is
     * invalidated by the other's destruction afterwards.
     *
     * A failed merge (table full, fd dup failure, unregistered parcel) must not
     * be reported as success: the raw bytes are already in the destination but
     * its local table lacks the handles, so a later ReadRemoteObject/
     * ReadFileDescriptor would fail.  Return false and leave the partial
     * merge for the destination's destructor to release (documented in
     * native/shims/README.md and DESIGN §7.3.2). */
    if (ok) {
        if (hapsim_parcel_append(self, other) != HAPSIM_IPC_OK)
            return 0;
    }
    return ok;
}

const void *hapsim_mp_read_raw(void *self, size_t size)
    __asm__("_ZN4OHOS13MessageParcel11ReadRawDataEm");
const void *hapsim_mp_read_raw(void *self, size_t size)
{
    sem_ready();
    const void *(*real)(void *, size_t) =
        (const void *(*)(void *, size_t))ipc_real_or_fatal(SYM_MP_READ_RAW, "read-raw");
    return real != NULL ? real(self, size) : NULL;
}

int hapsim_mp_write_raw(void *self, const void *data, size_t size)
    __asm__("_ZN4OHOS13MessageParcel12WriteRawDataEPKvm");
int hapsim_mp_write_raw(void *self, const void *data, size_t size)
{
    sem_ready();
    unsigned char (*real)(void *, const void *, size_t) =
        (unsigned char (*)(void *, const void *, size_t))ipc_real_or_fatal(SYM_MP_WRITE_RAW,
                                                                          "write-raw");
    return real != NULL ? (real(self, data, size) != 0) : 0;
}

size_t hapsim_mp_raw_size(const void *self) __asm__("_ZNK4OHOS13MessageParcel14GetRawDataSizeEv");
size_t hapsim_mp_raw_size(const void *self)
{
    sem_ready();
    size_t (*real)(const void *) =
        (size_t (*)(const void *))ipc_real_or_fatal(SYM_MP_RAW_SIZE, "raw-size");
    return real != NULL ? real(self) : 0;
}

size_t hapsim_mp_raw_capacity(const void *self)
    __asm__("_ZNK4OHOS13MessageParcel18GetRawDataCapacityEv");
size_t hapsim_mp_raw_capacity(const void *self)
{
    sem_ready();
    size_t (*real)(const void *) =
        (size_t (*)(const void *))ipc_real_or_fatal(SYM_MP_RAW_CAP, "raw-capacity");
    return real != NULL ? real(self) : 0;
}

int hapsim_mp_write_token(void *self, void *token)
    __asm__("_ZN4OHOS13MessageParcel19WriteInterfaceTokenENSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE");
int hapsim_mp_write_token(void *self, void *token)
{
    sem_ready();
    unsigned char (*real)(void *, void *) =
        (unsigned char (*)(void *, void *))ipc_real_or_fatal(SYM_MP_WRITE_TOKEN, "write-token");
    return real != NULL ? (real(self, token) != 0) : 0;
}

void hapsim_mp_read_token(void *sret, void *self)
    __asm__("_ZN4OHOS13MessageParcel18ReadInterfaceTokenEv");
void hapsim_mp_read_token(void *sret, void *self)
{
    sem_ready();
    empty_string(sret);
    void (*real)(void *, void *) =
        (void (*)(void *, void *))ipc_real_or_fatal(SYM_MP_READ_TOKEN, "read-token");
    if (real != NULL)
        real(sret, self);
}

/* ---- local handle marshalling ------------------------------------------ */

/* A 16-byte blob written through the *real* WriteRawData and read through the
 * real ReadRawData, so the byte stream lives in the genuine Parcel buffer.
 * Local object/fd/ashmem handles never pretend to be kernel binder objects. */
#define MAGIC_REMOTE 0x48415052u /* HAPR */
#define MAGIC_ASHMEM 0x48415041u /* HAPA */
#define MAGIC_FD 0x48415046u     /* HAPF */

typedef struct {
    uint32_t magic;
    uint32_t kind;
    uint64_t id;
} HandleBlob;

static int real_write_blob(void *self, const HandleBlob *blob)
{
    /* WriteRawData returns bool; read only AL. */
    unsigned char (*real)(void *, const void *, size_t) =
        (unsigned char (*)(void *, const void *, size_t))ipc_real_or_fatal(SYM_MP_WRITE_RAW,
                                                                          "write-handle");
    if (real == NULL)
        return 0;
    return real(self, blob, sizeof(*blob)) != 0;
}

static int real_read_blob(void *self, uint32_t magic, HandleBlob *out)
{
    const void *(*real)(void *, size_t) =
        (const void *(*)(void *, size_t))ipc_real_or_fatal(SYM_MP_READ_RAW, "read-handle");
    if (real == NULL)
        return 0;
    const void *p = real(self, sizeof(*out));
    if (p == NULL) {
        hapsim_shim_log_line("HAPSIM-SHIM-FAIL reason=read-handle-no-data\n");
        return 0;
    }
    memcpy(out, p, sizeof(*out));
    if (out->magic != magic) {
        char line[160];
        int n = snprintf(line, sizeof line,
                         "HAPSIM-SHIM-FAIL reason=bad-handle-blob magic=%u expected=%u\n",
                         out->magic, magic);
        if (n > 0 && (size_t)n < sizeof line)
            hapsim_shim_log_line(line);
        return 0;
    }
    return 1;
}

/* Construct a caller sptr<T> at `sret` from the RefBase* stored in the table. */
static int construct_sptr(void *sret, void *refs)
{
    if (refs == NULL) {
        memset(sret, 0, sizeof(void *));
        return 0;
    }
    *(void **)sret = refs;
    if (hapsim_shim_ref_inc(refs, sret) != 0) {
        memset(sret, 0, sizeof(void *));
        hapsim_shim_log_line("HAPSIM-SHIM-FAIL reason=sptr-construct-refbase-missing\n");
        return -1;
    }
    return 0;
}

int hapsim_mp_write_remote_object(void *self, void *object)
    __asm__("_ZN4OHOS13MessageParcel17WriteRemoteObjectERKNS_4sptrINS_13IRemoteObjectEEE");
int hapsim_mp_write_remote_object(void *self, void *object)
{
    sem_ready();
    void *refs = object != NULL ? *(void **)object : NULL;
    HandleBlob blob = {MAGIC_REMOTE, HAPSIM_HANDLE_REMOTE, 0};
    if (refs != NULL && hapsim_handle_put(self, refs, HAPSIM_HANDLE_REMOTE, &blob.id) !=
                            HAPSIM_IPC_OK)
        return 0;
    return real_write_blob(self, &blob);
}

void hapsim_mp_read_remote_object(void *sret, void *self)
    __asm__("_ZN4OHOS13MessageParcel16ReadRemoteObjectEv");
void hapsim_mp_read_remote_object(void *sret, void *self)
{
    sem_ready();
    memset(sret, 0, sizeof(void *));
    HandleBlob blob;
    if (!real_read_blob(self, MAGIC_REMOTE, &blob))
        return;
    if (blob.id == 0)
        return; /* a null remote object round-trips to an empty sptr */
    void *refs = NULL;
    if (hapsim_handle_get(blob.id, HAPSIM_HANDLE_REMOTE, &refs) != HAPSIM_IPC_OK)
        return;
    (void)construct_sptr(sret, refs);
}

int hapsim_mp_write_fd(void *self, int fd)
    __asm__("_ZN4OHOS13MessageParcel19WriteFileDescriptorEi");
int hapsim_mp_write_fd(void *self, int fd)
{
    sem_ready();
    HandleBlob blob = {MAGIC_FD, 0, 0};
    if (hapsim_fd_put(self, fd, &blob.id) != HAPSIM_IPC_OK)
        return 0;
    return real_write_blob(self, &blob);
}
int hapsim_mp_read_fd(void *self) __asm__("_ZN4OHOS13MessageParcel18ReadFileDescriptorEv");
int hapsim_mp_read_fd(void *self)
{
    sem_ready();
    HandleBlob blob;
    if (!real_read_blob(self, MAGIC_FD, &blob))
        return -1;
    if (blob.id == 0)
        return -1;
    int fd = -1;
    if (hapsim_fd_get(self, blob.id, &fd) != HAPSIM_IPC_OK)
        return -1;
    return fd;
}

int hapsim_mp_contain_fds(const void *self)
    __asm__("_ZNK4OHOS13MessageParcel22ContainFileDescriptorsEv");
int hapsim_mp_contain_fds(const void *self)
{
    sem_ready();
    return hapsim_parcel_has_fds(self);
}

int hapsim_mp_write_ashmem(void *self, void *ashmem)
    __asm__("_ZN4OHOS13MessageParcel11WriteAshmemENS_4sptrINS_6AshmemEEE");
int hapsim_mp_write_ashmem(void *self, void *ashmem)
{
    sem_ready();
    void *refs = ashmem != NULL ? *(void **)ashmem : NULL;
    HandleBlob blob = {MAGIC_ASHMEM, HAPSIM_HANDLE_ASHMEM, 0};
    if (refs != NULL && hapsim_handle_put(self, refs, HAPSIM_HANDLE_ASHMEM, &blob.id) !=
                            HAPSIM_IPC_OK)
        return 0;
    return real_write_blob(self, &blob);
}

void hapsim_mp_read_ashmem(void *sret, void *self)
    __asm__("_ZN4OHOS13MessageParcel10ReadAshmemEv");
void hapsim_mp_read_ashmem(void *sret, void *self)
{
    sem_ready();
    memset(sret, 0, sizeof(void *));
    HandleBlob blob;
    if (!real_read_blob(self, MAGIC_ASHMEM, &blob))
        return;
    if (blob.id == 0)
        return;
    void *refs = NULL;
    if (hapsim_handle_get(blob.id, HAPSIM_HANDLE_ASHMEM, &refs) != HAPSIM_IPC_OK)
        return;
    (void)construct_sptr(sret, refs);
}

/* ---- BrokerRegistration: the real registry, with a local index --------- */

/* libc++ basic_string<char16_t> layout (verified against the image's
 * BrokerRegistration::Register and Str16ToStr8): is_long is bit 0 of byte 0;
 * long form has size at 8 and data at 16; short form has size = byte0 >> 1
 * and data at 2. */
static void u16_descriptor(const void *s, char *out, size_t out_size)
{
    if (out_size == 0)
        return;
    out[0] = '\0';
    if (s == NULL) {
        snprintf(out, out_size, "<null>");
        return;
    }
    const unsigned char *b = (const unsigned char *)s;
    size_t len;
    const uint16_t *data;
    if ((b[0] & 1u) != 0) {
        memcpy(&len, b + 8, sizeof len);
        memcpy(&data, b + 16, sizeof data);
    } else {
        len = (size_t)(b[0] >> 1);
        data = (const uint16_t *)(b + 2);
    }
    if (data == NULL) {
        snprintf(out, out_size, "<bad>");
        return;
    }
    if (len > 120)
        len = 120; /* bound a misread layout instead of walking off the end */
    size_t o = 0;
    for (size_t i = 0; i < len && o + 1 < out_size; i++) {
        uint16_t c = data[i];
        if (c == 0)
            break;
        out[o++] = (c >= 0x20 && c < 0x7f) ? (char)c : '?';
    }
    out[o] = '\0';
    if (o == 0)
        snprintf(out, out_size, "<empty>");
}

void *hapsim_broker_get(void) __asm__("_ZN4OHOS18BrokerRegistration3GetEv");
void *hapsim_broker_get(void)
{
    sem_ready();
    void *(*real)(void) = (void *(*)(void))ipc_real_or_fatal(SYM_BROKER_GET, "broker-get");
    /* No fabricated fallback object: a missing real registry returns NULL and
     * has already written the fatal status, so the engine stops the run
     * (symbols/exit 3) instead of letting a fake singleton be used. */
    return real != NULL ? real() : NULL;
}

int hapsim_broker_register(void *self, const void *descriptor, const void *creator,
                           const void *object)
    __asm__("_ZN4OHOS18BrokerRegistration8RegisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEERKNS1_8functionIFNS_4sptrINS_13IRemoteBrokerEEERKNSB_INS_13IRemoteObjectEEEEEEPKNS_19BrokerDelegatorBaseE");
int hapsim_broker_register(void *self, const void *descriptor, const void *creator,
                           const void *object)
{
    sem_ready();
    /* Register returns bool: only AL is meaningful. */
    unsigned char (*real)(void *, const void *, const void *, const void *) =
        (unsigned char (*)(void *, const void *, const void *, const void *))ipc_real_or_fatal(
            SYM_BROKER_REG, "broker-register");
    int ok = real != NULL ? (real(self, descriptor, creator, object) != 0) : 0;
    char name[128];
    u16_descriptor(descriptor, name, sizeof name);
    uint32_t index = 0;
    /* The local index only mirrors the real registry: a failed Register is not
     * recorded, so unique()/contains() cannot claim an entry that the real
     * library rejected. */
    (void)hapsim_broker_record_if_ok(ok, name, object, &index);
    char line[320];
    int n = snprintf(line, sizeof line,
                     "HAPSIM-SHIM-BROKER-REGISTER name=%s index=%u result=%d count=%zu\n",
                     name, index, ok, hapsim_broker_count());
    if (n > 0 && (size_t)n < sizeof line)
        hapsim_shim_log_line(line);
    return ok;
}

void hapsim_broker_unregister(void *self, const void *descriptor)
    __asm__("_ZN4OHOS18BrokerRegistration10UnregisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE");
void hapsim_broker_unregister(void *self, const void *descriptor)
{
    sem_ready();
    void (*real)(void *, const void *) =
        (void (*)(void *, const void *))ipc_real_or_fatal(SYM_BROKER_UNREG,
                                                          "broker-unregister");
    if (real != NULL)
        real(self, descriptor);
    char name[128];
    u16_descriptor(descriptor, name, sizeof name);
    /* Unregister removes the local observation too. */
    hapsim_broker_remove(name);
    char line[256];
    int n = snprintf(line, sizeof line, "HAPSIM-SHIM-BROKER-UNREGISTER name=%s\n", name);
    if (n > 0 && (size_t)n < sizeof line)
        hapsim_shim_log_line(line);
}

void hapsim_broker_new_instance(void *sret, void *self, const void *descriptor,
                                const void *object)
    __asm__("_ZN4OHOS18BrokerRegistration11NewInstanceERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEERKNS_4sptrINS_13IRemoteObjectEEE");
void hapsim_broker_new_instance(void *sret, void *self, const void *descriptor,
                                const void *object)
{
    sem_ready();
    memset(sret, 0, sizeof(void *));
    /* P5-C: the local SA stubs are only RefBase/identity-compatible; they are
     * not a full IRemoteObject implementation.  Letting the image's registry
     * wrap one in a real proxy would hand the framework an object whose
     * virtual slots do not match.  Do not copy the creator std::function
     * either (it is a libc++ __h object).  Return the typed "unimplemented"
     * path instead of faking a proxy. */
    void *object_ptr = object != NULL ? *(void **)object : NULL;
    if (object_ptr != NULL && hapsim_local_is_stub(object_ptr)) {
        hapsim_shim_log_line(
            "HAPSIM-SHIM-BROKER new-instance result=none reason=local-stub-unsupported rc=-38\n");
        return;
    }
    void (*real)(void *, void *, const void *, const void *) =
        (void (*)(void *, void *, const void *, const void *))ipc_real_or_fatal(
            SYM_BROKER_NEW, "broker-new-instance");
    if (real != NULL)
        real(sret, self, descriptor, object);
}

/* ---- IPCObjectStub dispatch ------------------------------------------- */

int hapsim_stub_send_request(void *self, unsigned code, void *data, void *reply, void *option)
    __asm__("_ZN4OHOS13IPCObjectStub11SendRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE");
int hapsim_stub_send_request(void *self, unsigned code, void *data, void *reply, void *option)
{
    sem_ready();
    return hapsim_sa_dispatch(self, code, data, reply, option, "send-request");
}

int hapsim_stub_on_remote_request(void *self, unsigned code, void *data, void *reply,
                                  void *option)
    __asm__("_ZN4OHOS13IPCObjectStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE");
int hapsim_stub_on_remote_request(void *self, unsigned code, void *data, void *reply,
                                  void *option)
{
    sem_ready();
    return hapsim_sa_dispatch(self, code, data, reply, option, "on-remote-request");
}

int hapsim_stub_process_proto(void *self, unsigned code, void *data, void *reply, void *option)
    __asm__("_ZN4OHOS13IPCObjectStub12ProcessProtoEjRNS_13MessageParcelES2_RNS_13MessageOptionE");
int hapsim_stub_process_proto(void *self, unsigned code, void *data, void *reply, void *option)
{
    sem_ready();
    return hapsim_sa_dispatch(self, code, data, reply, option, "process-proto");
}

/* ---- IPCSkeleton identity --------------------------------------------- */

static char g_ipc_skeleton[64];

void *hapsim_ipc_skeleton_instance(void) __asm__("_ZN4OHOS11IPCSkeleton11GetInstanceEv");
void *hapsim_ipc_skeleton_instance(void)
{
    hapsim_shim_hit(IPC_SONAME, "_ZN4OHOS11IPCSkeleton11GetInstanceEv", "entry");
    return g_ipc_skeleton;
}

int hapsim_ipc_calling_pid(void) __asm__("_ZN4OHOS11IPCSkeleton13GetCallingPidEv");
int hapsim_ipc_calling_pid(void)
{
    return (int)getpid();
}

/* std::string GetCallingSid(): sret, not an int. */
void hapsim_ipc_calling_sid(void *sret) __asm__("_ZN4OHOS11IPCSkeleton13GetCallingSidEv");
void hapsim_ipc_calling_sid(void *sret)
{
    empty_string(sret);
}

int hapsim_ipc_calling_uid(void) __asm__("_ZN4OHOS11IPCSkeleton13GetCallingUidEv");
int hapsim_ipc_calling_uid(void)
{
    return (int)getuid();
}

uint64_t hapsim_ipc_self_token(void) __asm__("_ZN4OHOS11IPCSkeleton14GetSelfTokenIDEv");
uint64_t hapsim_ipc_self_token(void)
{
    return hapsim_identity_token(getuid());
}

int hapsim_ipc_is_local(void) __asm__("_ZN4OHOS11IPCSkeleton14IsLocalCallingEv");
int hapsim_ipc_is_local(void)
{
    return 1;
}

void hapsim_ipc_join_work_thread(void) __asm__("_ZN4OHOS11IPCSkeleton14JoinWorkThreadEv");
void hapsim_ipc_join_work_thread(void)
{
}

/* sptr<IRemoteObject> GetContextObject(): sret; no local context object. */
void hapsim_ipc_context_object(void *sret) __asm__("_ZN4OHOS11IPCSkeleton16GetContextObjectEv");
void hapsim_ipc_context_object(void *sret)
{
    hapsim_shim_hit(IPC_SONAME, "_ZN4OHOS11IPCSkeleton16GetContextObjectEv", "entry");
    memset(sret, 0, sizeof(void *));
    hapsim_shim_log_line("HAPSIM-SHIM-SA-MANAGER result=null reason=no-context-object\n");
}

void *hapsim_ipc_local_device_id(void *sret) __asm__("_ZN4OHOS11IPCSkeleton16GetLocalDeviceIDEv");
void *hapsim_ipc_local_device_id(void *sret)
{
    return empty_string(sret);
}

int hapsim_ipc_calling_real_pid(void) __asm__("_ZN4OHOS11IPCSkeleton17GetCallingRealPidEv");
int hapsim_ipc_calling_real_pid(void)
{
    return (int)getpid();
}

uint32_t hapsim_ipc_calling_token(void) __asm__("_ZN4OHOS11IPCSkeleton17GetCallingTokenIDEv");
uint32_t hapsim_ipc_calling_token(void)
{
    return (uint32_t)hapsim_identity_token(getuid());
}

void *hapsim_ipc_calling_device_id(void *sret)
    __asm__("_ZN4OHOS11IPCSkeleton18GetCallingDeviceIDEv");
void *hapsim_ipc_calling_device_id(void *sret)
{
    return empty_string(sret);
}

int hapsim_ipc_set_calling_identity(void *identity, int is_local)
    __asm__("_ZN4OHOS11IPCSkeleton18SetCallingIdentityERNSt3__h12basic_stringIcNS1_11char_traitsIcEENS1_9allocatorIcEEEEb");
int hapsim_ipc_set_calling_identity(void *identity, int is_local)
{
    (void)identity;
    (void)is_local;
    return 1;
}

int hapsim_ipc_set_max_work_thread(int number)
    __asm__("_ZN4OHOS11IPCSkeleton19SetMaxWorkThreadNumEi");
int hapsim_ipc_set_max_work_thread(int number)
{
    (void)number;
    return 1;
}

void *hapsim_ipc_reset_calling_identity(void *sret)
    __asm__("_ZN4OHOS11IPCSkeleton20ResetCallingIdentityEv");
void *hapsim_ipc_reset_calling_identity(void *sret)
{
    hapsim_shim_hit(IPC_SONAME, "_ZN4OHOS11IPCSkeleton20ResetCallingIdentityEv", "entry");
    return empty_string(sret);
}

uint64_t hapsim_ipc_calling_full_token(void)
    __asm__("_ZN4OHOS11IPCSkeleton21GetCallingFullTokenIDEv");
uint64_t hapsim_ipc_calling_full_token(void)
{
    return hapsim_identity_token(getuid());
}

void *hapsim_ipc_secure_string(void *sret, void *input)
    __asm__("_ZN4OHOS18IPCProcessSkeleton21ConvertToSecureStringERKNSt3__h12basic_stringIcNS1_11char_traitsIcEENS1_9allocatorIcEEEE");
void *hapsim_ipc_secure_string(void *sret, void *input)
{
    (void)input;
    return empty_string(sret);
}

/* ---- IPCPayloadStatistics forward ------------------------------------- */

long long hapsim_ipc_payload_total_count(void)
    __asm__("_ZN4OHOS20IPCPayloadStatistics13GetTotalCountEv");
long long hapsim_ipc_payload_total_count(void)
{
    static const char *const symbol = "_ZN4OHOS20IPCPayloadStatistics13GetTotalCountEv";
    hapsim_shim_hit(IPC_SONAME, symbol, "forward");
    long long (*real)(void) = (long long (*)(void))ipc_real_or_fatal(symbol, "payload-count");
    return real != NULL ? real() : 0;
}
