/*
 * libsamgr_proxy.z.so shim (P5-A spike).
 *
 * Export surface: surface/samgr_proxy.syms (8 symbols).  Seven are
 * hand-written here with controlled results; the eighth is the
 * SystemAbilityLoadCallbackStub VTT object, emitted zeroed by
 * generated/samgr_proxy_stubs.S.
 *
 * Nothing here speaks the real samgr wire protocol: GetSystemAbilityManager
 * returns NULL (no ability manager), so framework callers take their
 * "service unavailable" path instead of crashing while binder is missing.
 */
#include "shim_common.h"

static char g_client[64];
static char g_registry[64];

void *hapsim_samgr_client_instance(void) __asm__("_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv");
void *hapsim_samgr_client_instance(void)
{
    hapsim_shim_hit("libsamgr_proxy.z.so",
                    "_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv", "entry");
    return g_client;
}

void *hapsim_samgr_client_manager(void) __asm__("_ZN4OHOS26SystemAbilityManagerClient23GetSystemAbilityManagerEv");
void *hapsim_samgr_client_manager(void)
{
    hapsim_shim_hit("libsamgr_proxy.z.so",
                    "_ZN4OHOS26SystemAbilityManagerClient23GetSystemAbilityManagerEv", "entry");
    /* No local SA registry is wired into native samgr yet (P5-B). */
    return NULL;
}

void *hapsim_samgr_service_registry(void) __asm__("_ZN4OHOS15ServiceRegistry11GetInstanceEv");
void *hapsim_samgr_service_registry(void)
{
    hapsim_shim_hit("libsamgr_proxy.z.so", "_ZN4OHOS15ServiceRegistry11GetInstanceEv", "entry");
    return g_registry;
}

/* StatusChangeStub::StatusChangeStub() */
void hapsim_samgr_status_change_ctor(void) __asm__("_ZN4OHOS29SystemAbilityStatusChangeStubC2Ev");
void hapsim_samgr_status_change_ctor(void)
{
    hapsim_shim_hit("libsamgr_proxy.z.so",
                    "_ZN4OHOS29SystemAbilityStatusChangeStubC2Ev", "entry");
}

/* bool CheckInputSysAbilityId(int32_t) */
int hapsim_samgr_check_ability_id(int id) __asm__("_ZN4OHOS29SystemAbilityStatusChangeStub22CheckInputSysAbilityIdEi");
int hapsim_samgr_check_ability_id(int id)
{
    (void)id;
    hapsim_shim_hit("libsamgr_proxy.z.so",
                    "_ZN4OHOS29SystemAbilityStatusChangeStub22CheckInputSysAbilityIdEi", "entry");
    return 1;
}

int hapsim_samgr_status_change_on_remote(void *self, unsigned code, void *data, void *reply,
                                         void *option)
    __asm__("_ZN4OHOS29SystemAbilityStatusChangeStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE");
int hapsim_samgr_status_change_on_remote(void *self, unsigned code, void *data, void *reply,
                                         void *option)
{
    (void)self;
    (void)code;
    (void)data;
    (void)reply;
    (void)option;
    hapsim_shim_hit("libsamgr_proxy.z.so",
                    "_ZN4OHOS29SystemAbilityStatusChangeStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE",
                    "entry");
    /* Controlled error: no dispatch happens, but the call is intercepted. */
    return -1;
}

int hapsim_samgr_load_callback_on_remote(void *self, unsigned code, void *data, void *reply,
                                         void *option)
    __asm__("_ZN4OHOS29SystemAbilityLoadCallbackStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE");
int hapsim_samgr_load_callback_on_remote(void *self, unsigned code, void *data, void *reply,
                                         void *option)
{
    (void)self;
    (void)code;
    (void)data;
    (void)reply;
    (void)option;
    hapsim_shim_hit("libsamgr_proxy.z.so",
                    "_ZN4OHOS29SystemAbilityLoadCallbackStub15OnRemoteRequestEjRNS_13MessageParcelES2_RNS_13MessageOptionE",
                    "entry");
    return -1;
}
