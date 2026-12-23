/*
 * libsamgr_proxy.z.so shim (P5-B).
 *
 * Export surface: surface/samgr_proxy.syms (8 symbols).  Seven are written
 * here; the eighth is the SystemAbilityLoadCallbackStub VTT object emitted by
 * generated/samgr_proxy_stubs.S.
 *
 * Semantics:
 *   - ServiceRegistry::GetInstance() is a transparent forward to the real
 *     library.  In this environment IPCSkeleton::GetContextObject() is a
 *     controlled empty sptr, so the real GetInstance returns an empty sptr
 *     without attempting binder I/O (verified from the image disassembly).
 *   - SystemAbilityManagerClient::GetInstance() returns a local client handle.
 *   - GetSystemAbilityManager() keeps returning an empty sptr and records why.
 *     There is no type-safe local ISystemAbilityManager proxy yet: creating an
 *     sptr<ISystemAbilityManager> requires a real vtable/RefBase object, and a
 *     fake one would be UB.  The local SA registry is exercised through the
 *     ipc shim's dispatch entry points (P5-B tests) and will back a real proxy
 *     in P5-C.
 *
 * sret ABIs: ServiceRegistry::GetInstance and GetSystemAbilityManager return
 * sptr<T> by value, so they take the hidden return pointer in RDI.  P5-A
 * returned a raw pointer in RAX and left that buffer untouched; that was an
 * ABI defect fixed here (DESIGN §13).
 */
#define _GNU_SOURCE
#include "semantics.h"
#include "shim_common.h"

#include <dlfcn.h>
#include <stdio.h>
#include <string.h>

#define SAMGR_SONAME "libsamgr_proxy.z.so"

#define SYM_SERVICE_REGISTRY "_ZN4OHOS15ServiceRegistry11GetInstanceEv"

static char g_client[64];

static void *samgr_real_or_fatal(const char *symbol, const char *detail)
{
    void *p = hapsim_shim_real_symbol(SAMGR_SONAME, symbol);
    if (p == NULL)
        hapsim_shim_fatal(SAMGR_SONAME, symbol, detail);
    return p;
}

/* sptr<IServiceRegistry> ServiceRegistry::GetInstance() */
void hapsim_samgr_service_registry(void *sret) __asm__("_ZN4OHOS15ServiceRegistry11GetInstanceEv");
void hapsim_samgr_service_registry(void *sret)
{
    hapsim_shim_hit(SAMGR_SONAME, SYM_SERVICE_REGISTRY, "forward");
    memset(sret, 0, sizeof(void *));
    void (*real)(void *) =
        (void (*)(void *))samgr_real_or_fatal(SYM_SERVICE_REGISTRY, "service-registry");
    if (real != NULL)
        real(sret);
}

void *hapsim_samgr_client_instance(void)
    __asm__("_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv");
void *hapsim_samgr_client_instance(void)
{
    hapsim_shim_hit(SAMGR_SONAME,
                    "_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv", "entry");
    return g_client;
}

/* sptr<ISystemAbilityManager> GetSystemAbilityManager(): ask the ipc shim for
 * the local manager object and hand back a real retained sptr. */
void hapsim_samgr_client_manager(void *sret, void *self)
    __asm__("_ZN4OHOS26SystemAbilityManagerClient23GetSystemAbilityManagerEv");
void hapsim_samgr_client_manager(void *sret, void *self)
{
    (void)self;
    hapsim_shim_hit(SAMGR_SONAME,
                    "_ZN4OHOS26SystemAbilityManagerClient23GetSystemAbilityManagerEv", "entry");
    if (sret == NULL)
        return;
    memset(sret, 0, sizeof(void *));
    /* The local objects and their SA registry live in the ipc shim (that is
     * where dispatch is observed).  Resolve its factory through the global
     * scope instead of copying state into this shim. */
    void (*factory)(void *) = (void (*)(void *))dlsym(RTLD_DEFAULT, "hapsim_local_manager_sptr");
    if (factory == NULL) {
        hapsim_shim_log_line(
            "HAPSIM-SHIM-SA-MANAGER result=null reason=local-factory-missing\n");
        return;
    }
    factory(sret);
    if (*(void **)sret == NULL) {
        hapsim_shim_log_line("HAPSIM-SHIM-SA-MANAGER result=null reason=local-manager-null\n");
        return;
    }
    char line[160];
    int n = snprintf(line, sizeof line, "HAPSIM-SHIM-SA-MANAGER result=local object=%p\n",
                     *(void **)sret);
    if (n > 0 && (size_t)n < sizeof line)
        hapsim_shim_log_line(line);
}

/* StatusChangeStub::StatusChangeStub() */
void hapsim_samgr_status_change_ctor(void) __asm__("_ZN4OHOS29SystemAbilityStatusChangeStubC2Ev");
void hapsim_samgr_status_change_ctor(void)
{
    hapsim_shim_hit(SAMGR_SONAME,
                    "_ZN4OHOS29SystemAbilityStatusChangeStubC2Ev", "entry");
}

/* bool CheckInputSysAbilityId(int32_t): the real library accepts only
 * non-negative ids below 0x1000000, so mirror that range instead of always
 * answering 1. */
int hapsim_samgr_check_ability_id(int id)
    __asm__("_ZN4OHOS29SystemAbilityStatusChangeStub22CheckInputSysAbilityIdEi");
int hapsim_samgr_check_ability_id(int id)
{
    hapsim_shim_hit(SAMGR_SONAME,
                    "_ZN4OHOS29SystemAbilityStatusChangeStub22CheckInputSysAbilityIdEi", "entry");
    return hapsim_sa_id_valid((int32_t)id);
}

int hapsim_samgr_status_change_on_remote(void *self, unsigned code, void *data, void *reply,
                                         void *option)
    __asm__("_ZN4OHOS29SystemAbilityStatusChangeStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE");
int hapsim_samgr_status_change_on_remote(void *self, unsigned code, void *data, void *reply,
                                         void *option)
{
    (void)self;
    (void)data;
    (void)reply;
    (void)option;
    hapsim_shim_hit(SAMGR_SONAME,
                    "_ZN4OHOS29SystemAbilityStatusChangeStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE",
                    "entry");
    char line[160];
    int n = snprintf(line, sizeof line,
                     "HAPSIM-SHIM-DISPATCH via=status-change-stub code=%u result=unimplemented rc=%d\n",
                     code, HAPSIM_IPC_ERR_UNIMPLEMENTED);
    if (n > 0 && (size_t)n < sizeof line)
        hapsim_shim_log_line(line);
    return HAPSIM_IPC_ERR_UNIMPLEMENTED;
}

int hapsim_samgr_load_callback_on_remote(void *self, unsigned code, void *data, void *reply,
                                         void *option)
    __asm__("_ZN4OHOS29SystemAbilityLoadCallbackStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE");
int hapsim_samgr_load_callback_on_remote(void *self, unsigned code, void *data, void *reply,
                                         void *option)
{
    (void)self;
    (void)data;
    (void)reply;
    (void)option;
    hapsim_shim_hit(SAMGR_SONAME,
                    "_ZN4OHOS29SystemAbilityLoadCallbackStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE",
                    "entry");
    char line[160];
    int n = snprintf(line, sizeof line,
                     "HAPSIM-SHIM-DISPATCH via=load-callback-stub code=%u result=unimplemented rc=%d\n",
                     code, HAPSIM_IPC_ERR_UNIMPLEMENTED);
    if (n > 0 && (size_t)n < sizeof line)
        hapsim_shim_log_line(line);
    return HAPSIM_IPC_ERR_UNIMPLEMENTED;
}
