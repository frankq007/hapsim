/*
 * P5-B IPC semantics core.
 *
 * This file holds the parts of the shim that are pure, local IPC semantics and
 * do not need the real framework: the per-parcel lifecycle table, the local
 * object/fd handle tables, the broker registration index, the local SA
 * registry with dispatch, the synthetic identity rule and the SA trace.
 *
 * It is deliberately portable C11 (libc + pthread only) so the same code runs
 * inside the OHOS musl shims and in a host unit test.  The wrappers in
 * ipc_single.c/samgr_proxy.c translate the real C++ ABIs (sptr, std::u16string,
 * std::function) into the opaque pointers used here.
 *
 * Handle model (documented in native/shims/README.md):
 *   - an sptr<T> is one pointer: the RefBase subobject used for refcounting.
 *     The wrappers pass that pointer as `refs`.
 *   - putting a handle retains `refs` once; the parcel owns that reference and
 *     releases it in its destructor.  Reading never retains in the shim: the
 *     caller constructs its own sptr (which calls IncStrongRef).
 *   - ids carry a generation, so a stale/forged id is rejected instead of
 *     aliasing a reused slot.
 *   - a bad id/parcel never crashes: it returns a typed error and a log line.
 */
#ifndef HAPSIM_SEMANTICS_H
#define HAPSIM_SEMANTICS_H

#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>

/* Controlled IPC/dispatch results.  Negative errno values, never a blanket 0:
 * a caller can tell "not implemented" from "bad parcel" from "bad handle". */
enum {
    HAPSIM_IPC_OK = 0,
    HAPSIM_IPC_ERR_INVALID_PARCEL = -22, /* -EINVAL */
    HAPSIM_IPC_ERR_INVALID_HANDLE = -9,  /* -EBADF  */
    HAPSIM_IPC_ERR_UNIMPLEMENTED = -38,  /* -ENOSYS */
    HAPSIM_IPC_ERR_UNKNOWN_OBJECT = -2,  /* -ENOENT */
    HAPSIM_IPC_ERR_NO_REAL_LIB = -67,    /* -ENOLINK */
    HAPSIM_IPC_ERR_FULL = -12,           /* -ENOMEM */
    HAPSIM_IPC_ERR_EXISTS = -17          /* -EEXIST */
};

/* Object handle kinds.  A remote object and an Ashmem object are not
 * interchangeable; reading an Ashmem id as a remote object (or vice versa) is
 * rejected. */
enum {
    HAPSIM_HANDLE_REMOTE = 1,
    HAPSIM_HANDLE_ASHMEM = 2
};

typedef void (*HapsimSemLogFn)(const char *line);
/* `owner` is the unique objectId passed to RefBase::IncStrongRef/DecStrongRef;
 * it must be the same value at retain and release. */
typedef void (*HapsimSemRetainFn)(void *refs, const void *owner);
typedef void (*HapsimSemReleaseFn)(void *refs, const void *owner);

/* Install the shim logger / real refcount operations.  Both are optional; the
 * unit test supplies a capture logger and counting ops, the shim supplies the
 * per-instance logger and RefBase::IncStrongRef/DecStrongRef.  Without retain
 * and release ops the handle table refuses to put a reference (fail-closed). */
void hapsim_sem_init(void);
void hapsim_sem_set_logger(HapsimSemLogFn fn);
int hapsim_sem_set_handle_ops(HapsimSemRetainFn retain, HapsimSemReleaseFn release);
void hapsim_sem_log(const char *line);

/* ---- MessageParcel lifecycle ------------------------------------------ */
int hapsim_parcel_register(void *self);
int hapsim_parcel_known(const void *self);
void hapsim_parcel_release(void *self);

/* Merge the local object/fd ownership of `src` into `dst`, matching the raw
 * buffer the real MessageParcel::Append copied.  Every shared object takes one
 * more reference (owners is counted, so each parcel releases its own); every
 * fd is duplicated for the destination.  Source and destination may then be
 * destroyed independently.  `dst == src` is a no-op. */
int hapsim_parcel_append(void *dst, void *src);

/* ---- object handle table ---------------------------------------------- */
int hapsim_handle_put(void *parcel, void *refs, int kind, uint64_t *out_id);
int hapsim_handle_get(uint64_t id, int kind, void **out_refs);
int hapsim_handle_live(uint64_t id, int kind);

/* ---- fd table ---------------------------------------------------------- */
int hapsim_fd_put(void *parcel, int fd, uint64_t *out_id);
int hapsim_fd_get(void *parcel, uint64_t id, int *out_fd);
int hapsim_parcel_has_fds(const void *self);

/* ---- broker registration index ---------------------------------------- */
int hapsim_broker_record(const char *utf8_name, const void *delegator, uint32_t *out_index);
/* Record only when the real BrokerRegistration::Register returned success
 * (`ok == 1`).  A failed registration must not appear in the local index. */
int hapsim_broker_record_if_ok(int ok, const char *utf8_name, const void *delegator,
                               uint32_t *out_index);
/* Drop this name from the local index (BrokerRegistration::Unregister). */
void hapsim_broker_remove(const char *utf8_name);
size_t hapsim_broker_count(void);
size_t hapsim_broker_unique(void);
int hapsim_broker_contains(const char *utf8_name);

/* ---- local SA registry + dispatch ------------------------------------- */
typedef int (*HapsimSaHandlerFn)(uint32_t sa_id, uint32_t code, void *data, void *reply,
                                 void *option);
int hapsim_sa_register(uint32_t sa_id, const char *name, void *stub, HapsimSaHandlerFn handler);
/* Remove one local registration.  Returns HAPSIM_IPC_OK when the id was
 * registered, HAPSIM_IPC_ERR_UNKNOWN_OBJECT (-2) otherwise.  A removed id no
 * longer resolves through the local proxy; objects handed out earlier keep
 * their own strong references (in-process lifetime is the caller's). */
int hapsim_sa_unregister(uint32_t sa_id);
void *hapsim_sa_lookup(uint32_t sa_id);
size_t hapsim_sa_count(void);
/* Real range check for a SystemAbility id: non-negative and below 0x1000000
 * (read from the image's CheckInputSysAbilityId).  Inline so the samgr shim
 * can use it without linking the whole ipc semantics core. */
static inline int hapsim_sa_id_valid(int32_t id)
{
    return id >= 0 && id < 0x1000000;
}
int hapsim_sa_dispatch(void *self, uint32_t code, void *data, void *reply, void *option,
                       const char *via);
/* Same dispatch, addressed by sa id instead of the registered stub pointer.
 * Used by the P5-C local stub object: the proxy hands out one object, while
 * the registration may name a different stub pointer. */
int hapsim_sa_dispatch_id(uint32_t sa_id, uint32_t code, void *data, void *reply, void *option,
                          const char *via);

/* ---- synthetic identity ------------------------------------------------ */
uint64_t hapsim_identity_token(uid_t uid);

/* ---- SA trace ---------------------------------------------------------- */
int hapsim_trace_sa_enabled(uint32_t sa_id);
void hapsim_trace_sa(uint32_t sa_id, const char *name, uint32_t code, int result);

#endif /* HAPSIM_SEMANTICS_H */
