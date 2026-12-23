/*
 * P5-C: local ISystemAbilityManager proxy, local SA stub objects, and the
 * C entry points the samgr shim / probes use.
 *
 * Why a hand-declared class instead of `OHOS::ISystemAbilityManager`:
 *   - the source header in this tree (API 26) and the image (7.0.0.130) do
 *     not agree on the interface's virtual order (the image has the extra
 *     CheckSystemAbility overloads and puts SetSamgrIpcPrior last), so the
 *     vtable built from the source header would dispatch framework calls to
 *     the wrong methods;
 *   - deriving `IRemoteObject` is not possible either: its constructor takes
 *     and stores a libc++ `std::u16string`, and this TU is compiled with the
 *     SDK libc++ (`std::__n1`) while the image uses `std::__h`.
 *
 * The manager class below therefore derives only from `OHOS::IRemoteBroker`
 * (which supplies a real RefBase with a single virtual base, matching the
 * image's `vptr[-0x18] == offset(RefBase)` convention) and declares the
 * image's 43 ISystemAbilityManager virtuals in the exact order read from
 * `_ZTVN4OHOS25SystemAbilityManagerProxyE` (GetSystemAbility at vptr+0x20,
 * CheckSystemAbility at +0x28, SetSamgrIpcPrior last).  The method names in
 * this TU are irrelevant to dispatch; the slot order is what matters.
 *
 * The local SA stubs travel as `sptr<IRemoteObject>`, so their vtable header
 * must use IRemoteObject's two-virtual-base shape (`virtual Parcelable,
 * virtual RefBase`): the image's inline sptr code converts
 * IRemoteObject* -> RefBase* through `vptr[-0x20]`, not `-0x18`.  LocalStub
 * therefore derives from those two virtual bases directly (Parcelable is a
 * type-only dependency; its `Marshalling` override is never called) and the
 * compiler writes both vbase offsets.  Deriving `IRemoteObject` itself is not
 * possible: its constructor and `descriptor_` member are libc++-typed
 * (`std::__h` in the image, `std::__n1` here).  The stub does not implement
 * IRemoteObject's virtual slots; the broker guard refuses to wrap it, so the
 * framework never dispatches one (still-missing item).
 *
 * Type notes:
 *   - `sptr<T>` returns use the real one-pointer sret ABI; the vtable's
 *     vbase-offset slot gives the RefBase subobject the caller
 *     retains/releases (-0x20 for the IRemoteObject-shaped stub, -0x18 for
 *     the IRemoteBroker-shaped manager).
 *   - `std::vector` returns are declared as a 24-byte POD and zeroed: an
 *     all-zero libc++ vector is a valid empty vector, and this avoids pulling
 *     `std::__n1` symbols (which the image does not export).
 *   - reference/enum parameters are opaque pointers/ints; this TU never reads
 *     them.
 *
 * The local stubs are intentionally retained for the process lifetime (one
 * permanent strong reference), so identity is stable across calls and the
 * refcount reported by hapsim_local_refcount starts at 1.  They are not a
 * full IRemoteObject implementation: the framework receives them as an
 * `sptr<IRemoteObject>` for identity/refcount and must not invoke IRemoteObject
 * methods on them yet (documented as still-missing in README/DESIGN).
 */
#include "iremote_broker.h"
#include "iremote_object.h"
#include "parcel.h"
#include <refbase.h>

#include <new>
#include <pthread.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

extern "C" {
#include "semantics.h"
#include "shim_common.h"
int hapsim_local_is_stub(const void *object);
}

class LocalStub;

namespace {

struct Pod24 {
    unsigned char bytes[24];
};

constexpr uint32_t kMaxStubs = 64;

struct StubSlot {
    uint32_t id;
    bool used;
    LocalStub *stub;
};

StubSlot g_stubs[kMaxStubs];
pthread_mutex_t g_mu = PTHREAD_MUTEX_INITIALIZER;

/* Read the offset of the virtual RefBase subobject from the object's vtable.
 * This mirrors the image's inlined sptr code: `-0x18` for a single-virtual-base
 * class (IRemoteBroker) and `-0x20` for IRemoteObject's two-base shape. */
OHOS::RefBase *refbase_of(void *object, bool remote_object)
{
    if (object == nullptr)
        return nullptr;
    void *vptr = *reinterpret_cast<void **>(object);
    intptr_t offset = *reinterpret_cast<intptr_t *>(
        static_cast<char *>(vptr) - (remote_object ? 0x20 : 0x18));
    return reinterpret_cast<OHOS::RefBase *>(static_cast<char *>(object) + offset);
}

void logf(const char *fmt, ...)
{
    char line[320];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    if (n > 0 && static_cast<size_t>(n) < sizeof line)
        hapsim_shim_log_line(line);
}

} // namespace

/* A per-SA local stub.  It is handed to the framework as `sptr<IRemoteObject>`,
 * so it uses IRemoteObject's two-virtual-base vtable header: Parcelable and
 * RefBase.  That is what makes the image's inline
 * `IRemoteObject* -> RefBase*` conversion (vptr[-0x20]) land on the real
 * RefBase, so its sptr retains/releases are counted on this object rather than
 * on unmapped memory.  Parcelable is otherwise unused (Marshalling returns
 * false and is never called); the virtual slots are not IRemoteObject's and a
 * dispatch into them would be wrong, which is why the broker guard refuses to
 * wrap this object in a real proxy.  Dispatch goes through the local SA
 * registry by id, so identity and dispatch need not share a vtable. */
class LocalStub : public virtual OHOS::Parcelable, public virtual OHOS::RefBase {
public:
    explicit LocalStub(uint32_t id) : id_(id) {}
    ~LocalStub() override = default;

    bool Marshalling(OHOS::Parcel &parcel) const override
    {
        (void)parcel;
        return false;
    }

    int Dispatch(uint32_t code, void *data, void *reply, void *option)
    {
        return hapsim_sa_dispatch_id(id_, code, data, reply, option, "local-stub");
    }

    uint32_t Id() const { return id_; }

private:
    uint32_t id_;
};

/* The local manager.  New virtuals are declared in the image's order; the
 * inherited IRemoteBroker virtuals (dtor, AsObject) occupy the first slots. */
class LocalSAM : public OHOS::IRemoteBroker {
public:
    ~LocalSAM() override = default;

    virtual Pod24 ListSystemAbilities(unsigned int dumpFlags);
    virtual OHOS::sptr<OHOS::IRemoteObject> GetSystemAbility(int32_t id);
    virtual OHOS::sptr<OHOS::IRemoteObject> CheckSystemAbility(int32_t id);
    virtual int32_t RemoveSystemAbility(int32_t id);
    virtual int32_t SubscribeSystemAbility(int32_t id, const void *listener);
    virtual int32_t UnSubscribeSystemAbility(int32_t id, const void *listener);
    virtual OHOS::sptr<OHOS::IRemoteObject> GetSystemAbilityRemote(int32_t id, const void *device);
    virtual OHOS::sptr<OHOS::IRemoteObject> CheckSystemAbilityRemote(int32_t id, const void *device);
    virtual int32_t AddOnDemandSystemAbilityInfo(int32_t id, const void *name);
    virtual OHOS::sptr<OHOS::IRemoteObject> CheckSystemAbilityExist(int32_t id, void *exist);
    virtual int32_t AddSystemAbility(int32_t id, const void *ability, const void *prop);
    virtual int32_t AddSystemProcess(const void *name, const void *object);
    virtual OHOS::sptr<OHOS::IRemoteObject> LoadSystemAbility(int32_t id, int32_t timeout);
    virtual int32_t LoadSystemAbilityCb(int32_t id, const void *callback);
    virtual int32_t LoadSystemAbilityDevice(int32_t id, const void *device, const void *callback);
    virtual int32_t UnloadSystemAbility(int32_t id);
    virtual int32_t CancelUnloadSystemAbility(int32_t id);
    virtual int32_t UnloadAllIdleSystemAbility();
    virtual int32_t UnloadProcess(const void *list);
    virtual int32_t GetLruIdleSystemAbilityProc(void *infos);
    virtual int32_t OnStartSystemAbilityFail(int32_t id, int32_t err);
    virtual int32_t GetSystemProcessInfo(int32_t id, void *info);
    virtual int32_t GetRunningSystemProcess(void *infos);
    virtual int32_t SubscribeSystemProcess(const void *listener);
    virtual int32_t SubscribeLowMemSystemProcess(const void *listener);
    virtual int32_t UnSubscribeLowMemSystemProcess(const void *listener);
    virtual int32_t SendStrategy(int32_t type, void *ids, int32_t level, void *action);
    virtual int32_t UnSubscribeSystemProcess(const void *listener);
    virtual int32_t GetExtensionSaIds(const void *extension, void *ids);
    virtual int32_t GetExtensionRunningSaList(const void *extension, void *list);
    virtual OHOS::sptr<OHOS::IRemoteObject> GetLocalAbilityManagerProxy(int32_t id);
    virtual int32_t GetRunningSaExtensionInfoList(const void *extension, void *list);
    virtual int32_t GetCommonEventExtraDataIdlist(int32_t id, void *ids, const void *event);
    virtual int32_t GetOnDemandReasonExtraData(int64_t extraId, void *parcel);
    virtual int32_t GetOnDemandPolicy(int32_t id, int32_t type, void *events);
    virtual int32_t UpdateOnDemandPolicy(int32_t id, int32_t type, const void *events);
    virtual int32_t GetOnDemandSystemAbilityIds(void *ids);
    virtual int32_t SubscribeSystemAbilityInImage(int32_t id, const void *listener);
    virtual int32_t OnUserStateChanged(int32_t user, int32_t state);
    virtual int32_t SetSamgrIpcPrior(bool enable);

    /* The manager is local: there is no wire IRemoteObject behind it.  Return
     * NULL so framework callers take their unavailable branch instead of
     * retaining/dispatching an object that cannot back those slots. */
    OHOS::sptr<OHOS::IRemoteObject> AsObject() override { return nullptr; }
};

namespace {

LocalSAM *g_manager;

/* caller holds g_mu */
LocalStub *find_stub_locked(uint32_t id)
{
    for (size_t i = 0; i < kMaxStubs; i++) {
        if (g_stubs[i].used && g_stubs[i].id == id)
            return g_stubs[i].stub;
    }
    return nullptr;
}

/* caller holds g_mu */
LocalStub *ensure_stub_locked(uint32_t id)
{
    LocalStub *stub = find_stub_locked(id);
    if (stub != nullptr)
        return stub;
    for (size_t i = 0; i < kMaxStubs; i++) {
        if (g_stubs[i].used)
            continue;
        stub = new LocalStub(id);
        /* One permanent strong reference: identity must survive every caller
         * releasing its sptr.  `stub` is the stable owner token. */
        refbase_of(stub, true)->IncStrongRef(stub);
        g_stubs[i].id = id;
        g_stubs[i].stub = stub;
        g_stubs[i].used = true;
        return stub;
    }
    logf("HAPSIM-SHIM-FAIL reason=local-stub-table-full saId=%u\n", id);
    return nullptr;
}

void register_defaults_locked()
{
    static bool done;
    if (done)
        return;
    done = true;
    static const struct {
        uint32_t id;
        const char *name;
    } kDefaults[] = {
        {180, "ability_manager"},
        {401, "bundle_manager"},
    };
    for (const auto &entry : kDefaults) {
        LocalStub *stub = ensure_stub_locked(entry.id);
        int rc = hapsim_sa_register(entry.id, entry.name,
                                    stub != nullptr ? static_cast<void *>(stub) : nullptr, nullptr);
        logf("HAPSIM-SHIM-SA-DEFAULT saId=%u name=%s rc=%d\n", entry.id, entry.name, rc);
    }
}

OHOS::sptr<OHOS::IRemoteObject> make_sptr(LocalStub *stub)
{
    if (stub == nullptr)
        return nullptr;
    /* The framework stores this pointer in sptr<IRemoteObject> and retains /
     * releases it through the IRemoteObject vbase slot (vptr[-0x20]); the
     * object is not a full IRemoteObject implementation yet. */
    return OHOS::sptr<OHOS::IRemoteObject>(reinterpret_cast<OHOS::IRemoteObject *>(stub));
}

OHOS::sptr<OHOS::IRemoteObject> ability_for(int32_t id, const char *via, const char *verb)
{
    if (!hapsim_sa_id_valid(id)) {
        logf("HAPSIM-SHIM-SA-%s via=%s saId=%d result=invalid rc=%d\n", verb, via, id,
             HAPSIM_IPC_ERR_INVALID_HANDLE);
        return nullptr;
    }
    pthread_mutex_lock(&g_mu);
    register_defaults_locked();
    void *registered = hapsim_sa_lookup(static_cast<uint32_t>(id));
    LocalStub *stub = registered != nullptr ? ensure_stub_locked(static_cast<uint32_t>(id)) : nullptr;
    pthread_mutex_unlock(&g_mu);
    if (stub == nullptr) {
        /* A registered id with a full stub table never produced an object, and
         * is not the same thing as an unknown id; keep the failure visible in
         * the log without changing the FAIL line ensure_stub_locked emitted. */
        logf("HAPSIM-SHIM-SA-%s via=%s saId=%d result=%s\n", verb, via, id,
             registered != nullptr ? "table-full" : "miss");
        return nullptr;
    }
    logf("HAPSIM-SHIM-SA-%s via=%s saId=%d result=stub object=%p\n", verb, via, id,
         static_cast<void *>(stub));
    return make_sptr(stub);
}

int32_t unimplemented(const char *method)
{
    logf("HAPSIM-SHIM-SA-UNIMPL method=%s rc=%d\n", method, HAPSIM_IPC_ERR_UNIMPLEMENTED);
    return HAPSIM_IPC_ERR_UNIMPLEMENTED;
}

} // namespace

/* ---- LocalSAM bodies --------------------------------------------------- */

Pod24 LocalSAM::ListSystemAbilities(unsigned int dumpFlags)
{
    (void)dumpFlags;
    Pod24 empty{};
    size_t n = hapsim_sa_count();
    logf("HAPSIM-SHIM-SA-LIST count=%zu result=empty-vector\n", n);
    return empty;
}

OHOS::sptr<OHOS::IRemoteObject> LocalSAM::GetSystemAbility(int32_t id)
{
    return ability_for(id, "GetSystemAbility", "GET");
}

OHOS::sptr<OHOS::IRemoteObject> LocalSAM::CheckSystemAbility(int32_t id)
{
    return ability_for(id, "CheckSystemAbility", "CHECK");
}

int32_t LocalSAM::RemoveSystemAbility(int32_t id)
{
    if (!hapsim_sa_id_valid(id))
        return HAPSIM_IPC_ERR_INVALID_HANDLE;
    int rc = hapsim_sa_unregister(static_cast<uint32_t>(id));
    logf("HAPSIM-SHIM-SA-REMOVE saId=%d rc=%d\n", id, rc);
    return rc == HAPSIM_IPC_OK ? 0 : rc;
}

int32_t LocalSAM::SubscribeSystemAbility(int32_t, const void *) { return unimplemented("SubscribeSystemAbility"); }
int32_t LocalSAM::UnSubscribeSystemAbility(int32_t, const void *) { return unimplemented("UnSubscribeSystemAbility"); }
OHOS::sptr<OHOS::IRemoteObject> LocalSAM::GetSystemAbilityRemote(int32_t id, const void *)
{
    return ability_for(id, "GetSystemAbility(remote)", "GET");
}
OHOS::sptr<OHOS::IRemoteObject> LocalSAM::CheckSystemAbilityRemote(int32_t id, const void *)
{
    return ability_for(id, "CheckSystemAbility(remote)", "CHECK");
}
int32_t LocalSAM::AddOnDemandSystemAbilityInfo(int32_t, const void *) { return unimplemented("AddOnDemandSystemAbilityInfo"); }
OHOS::sptr<OHOS::IRemoteObject> LocalSAM::CheckSystemAbilityExist(int32_t id, void *exist)
{
    OHOS::sptr<OHOS::IRemoteObject> ability =
        ability_for(id, "CheckSystemAbility(exist)", "CHECK");
    /* The image's contract (if_system_ability_manager.h:154) makes isExist an
     * out-parameter: true means the SA exists.  Derive it from the very lookup
     * that produced the return value, so the two can never disagree, and write
     * it only when the caller passed a non-null pointer. */
    if (exist != nullptr)
        *static_cast<bool *>(exist) = ability != nullptr;
    return ability;
}
int32_t LocalSAM::AddSystemAbility(int32_t, const void *, const void *) { return unimplemented("AddSystemAbility"); }
int32_t LocalSAM::AddSystemProcess(const void *, const void *) { return unimplemented("AddSystemProcess"); }
OHOS::sptr<OHOS::IRemoteObject> LocalSAM::LoadSystemAbility(int32_t id, int32_t)
{
    return ability_for(id, "LoadSystemAbility(timeout)", "LOAD");
}
int32_t LocalSAM::LoadSystemAbilityCb(int32_t id, const void *) { (void)id; return unimplemented("LoadSystemAbility(callback)"); }
int32_t LocalSAM::LoadSystemAbilityDevice(int32_t id, const void *, const void *) { (void)id; return unimplemented("LoadSystemAbility(device)"); }
int32_t LocalSAM::UnloadSystemAbility(int32_t) { return unimplemented("UnloadSystemAbility"); }
int32_t LocalSAM::CancelUnloadSystemAbility(int32_t) { return unimplemented("CancelUnloadSystemAbility"); }
int32_t LocalSAM::UnloadAllIdleSystemAbility() { return unimplemented("UnloadAllIdleSystemAbility"); }
int32_t LocalSAM::UnloadProcess(const void *) { return unimplemented("UnloadProcess"); }
int32_t LocalSAM::GetLruIdleSystemAbilityProc(void *) { return unimplemented("GetLruIdleSystemAbilityProc"); }
int32_t LocalSAM::OnStartSystemAbilityFail(int32_t, int32_t) { return unimplemented("OnStartSystemAbilityFail"); }
int32_t LocalSAM::GetSystemProcessInfo(int32_t, void *) { return unimplemented("GetSystemProcessInfo"); }
int32_t LocalSAM::GetRunningSystemProcess(void *) { return unimplemented("GetRunningSystemProcess"); }
int32_t LocalSAM::SubscribeSystemProcess(const void *) { return unimplemented("SubscribeSystemProcess"); }
int32_t LocalSAM::SubscribeLowMemSystemProcess(const void *) { return unimplemented("SubscribeLowMemSystemProcess"); }
int32_t LocalSAM::UnSubscribeLowMemSystemProcess(const void *) { return unimplemented("UnSubscribeLowMemSystemProcess"); }
int32_t LocalSAM::SendStrategy(int32_t, void *, int32_t, void *) { return unimplemented("SendStrategy"); }
int32_t LocalSAM::UnSubscribeSystemProcess(const void *) { return unimplemented("UnSubscribeSystemProcess"); }
int32_t LocalSAM::GetExtensionSaIds(const void *, void *) { return unimplemented("GetExtensionSaIds"); }
int32_t LocalSAM::GetExtensionRunningSaList(const void *, void *) { return unimplemented("GetExtensionRunningSaList"); }
OHOS::sptr<OHOS::IRemoteObject> LocalSAM::GetLocalAbilityManagerProxy(int32_t id)
{
    return ability_for(id, "GetLocalAbilityManagerProxy", "GET");
}
int32_t LocalSAM::GetRunningSaExtensionInfoList(const void *, void *) { return unimplemented("GetRunningSaExtensionInfoList"); }
int32_t LocalSAM::GetCommonEventExtraDataIdlist(int32_t, void *, const void *) { return unimplemented("GetCommonEventExtraDataIdlist"); }
int32_t LocalSAM::GetOnDemandReasonExtraData(int64_t, void *) { return unimplemented("GetOnDemandReasonExtraData"); }
int32_t LocalSAM::GetOnDemandPolicy(int32_t, int32_t, void *) { return unimplemented("GetOnDemandPolicy"); }
int32_t LocalSAM::UpdateOnDemandPolicy(int32_t, int32_t, const void *) { return unimplemented("UpdateOnDemandPolicy"); }
int32_t LocalSAM::GetOnDemandSystemAbilityIds(void *) { return unimplemented("GetOnDemandSystemAbilityIds"); }
int32_t LocalSAM::SubscribeSystemAbilityInImage(int32_t, const void *) { return unimplemented("SubscribeSystemAbilityInImage"); }
int32_t LocalSAM::OnUserStateChanged(int32_t, int32_t) { return unimplemented("OnUserStateChanged"); }
int32_t LocalSAM::SetSamgrIpcPrior(bool) { return unimplemented("SetSamgrIpcPrior"); }

/* ---- C entry points ---------------------------------------------------- */

extern "C" {

/* sptr<ISystemAbilityManager> GetSystemAbilityManager(): write a retained
 * sptr (one pointer) into `sret`.  The manager is retained once for the
 * process lifetime and once more for this caller. */
void hapsim_local_manager_sptr(void *sret)
{
    if (sret == nullptr)
        return;
    memset(sret, 0, sizeof(void *));
    pthread_mutex_lock(&g_mu);
    register_defaults_locked();
    if (g_manager == nullptr) {
        g_manager = new LocalSAM();
        refbase_of(g_manager, false)->IncStrongRef(g_manager);
    }
    LocalSAM *manager = g_manager;
    pthread_mutex_unlock(&g_mu);
    OHOS::sptr<OHOS::IRemoteBroker> held(manager);
    *reinterpret_cast<void **>(sret) = static_cast<void *>(manager);
    /* Transfer the reference held by `held` to the caller's sret: clearing the
     * sptr without releasing it is the same one-reference handoff the image's
     * inline constructor performs. */
    held.ForceSetRefPtr(nullptr);
    logf("HAPSIM-SHIM-SA-MANAGER result=local object=%p\n", static_cast<void *>(manager));
}

/* sptr<IRemoteObject> for a registered id.  Returns 0 and a non-null sret on
 * success, HAPSIM_IPC_ERR_UNKNOWN_OBJECT when the id is not registered. */
int hapsim_local_get_ability(uint32_t id, void *sret)
{
    if (sret == nullptr)
        return HAPSIM_IPC_ERR_INVALID_PARCEL;
    memset(sret, 0, sizeof(void *));
    pthread_mutex_lock(&g_mu);
    register_defaults_locked();
    void *registered = hapsim_sa_lookup(id);
    LocalStub *stub = registered != nullptr ? ensure_stub_locked(id) : nullptr;
    pthread_mutex_unlock(&g_mu);
    if (stub == nullptr)
        return HAPSIM_IPC_ERR_UNKNOWN_OBJECT;
    OHOS::sptr<OHOS::IRemoteObject> held = make_sptr(stub);
    *reinterpret_cast<void **>(sret) = static_cast<void *>(stub);
    held.ForceSetRefPtr(nullptr);
    return HAPSIM_IPC_OK;
}

/* Release one caller-held sptr<IRemoteObject>/sptr<ISystemAbilityManager> in
 * `sret` (the same adjustment the image's inline sptr destructor performs). */
int hapsim_local_release_sptr(void *sret)
{
    if (sret == nullptr)
        return HAPSIM_IPC_ERR_INVALID_PARCEL;
    void *object = *reinterpret_cast<void **>(sret);
    if (object == nullptr)
        return HAPSIM_IPC_OK;
    OHOS::RefBase *refs = refbase_of(object, hapsim_local_is_stub(object) != 0);
    if (refs == nullptr)
        return HAPSIM_IPC_ERR_INVALID_HANDLE;
    refs->DecStrongRef(sret);
    memset(sret, 0, sizeof(void *));
    return HAPSIM_IPC_OK;
}

int hapsim_local_refcount(uint32_t id)
{
    pthread_mutex_lock(&g_mu);
    LocalStub *stub = find_stub_locked(id);
    pthread_mutex_unlock(&g_mu);
    if (stub == nullptr)
        return -1;
    return static_cast<OHOS::RefBase *>(stub)->GetSptrRefCount();
}

int hapsim_local_manager_refcount(void)
{
    pthread_mutex_lock(&g_mu);
    LocalSAM *manager = g_manager;
    pthread_mutex_unlock(&g_mu);
    if (manager == nullptr)
        return 0;
    return static_cast<OHOS::RefBase *>(manager)->GetSptrRefCount();
}

int hapsim_local_is_stub(const void *object)
{
    if (object == nullptr)
        return 0;
    pthread_mutex_lock(&g_mu);
    int found = 0;
    for (size_t i = 0; i < kMaxStubs; i++) {
        if (g_stubs[i].used && static_cast<const void *>(g_stubs[i].stub) == object) {
            found = 1;
            break;
        }
    }
    pthread_mutex_unlock(&g_mu);
    return found;
}

int hapsim_local_stub_send(uint32_t id, uint32_t code, void *data, void *reply, void *option)
{
    pthread_mutex_lock(&g_mu);
    LocalStub *stub = find_stub_locked(id);
    pthread_mutex_unlock(&g_mu);
    if (stub == nullptr)
        return HAPSIM_IPC_ERR_UNKNOWN_OBJECT;
    return stub->Dispatch(code, data, reply, option);
}

size_t hapsim_local_registered_count(void)
{
    return hapsim_sa_count();
}

} // extern "C"
