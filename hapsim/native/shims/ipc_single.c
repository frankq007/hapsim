/*
 * libipc_single.z.so shim (P5-A spike).
 *
 * Export surface: surface/ipc_single.syms (104 symbols).  Nineteen are
 * hand-written here; the rest are generated traps that log and return 0.
 *
 * MessageParcel/BinderInvoker/IPCObjectStub semantics are NOT implemented.
 * The point of this spike is to prove the interception path: calls land in
 * the shim instead of failing to resolve, and no constructor SIGSEGVs.
 *
 * std::string returns use the libc++ sret convention (hidden pointer in RDI).
 * Zeroing the 24-byte object produces a valid empty short string, so callers
 * that destroy the result do not touch an uninitialised buffer.
 */
#include "shim_common.h"

#include <string.h>
#include <unistd.h>

#define HAPSIM_STRING_SIZE 24

static char g_ipc_skeleton[64];
static char g_broker_registration[64];

static void *empty_string(void *sret)
{
    memset(sret, 0, HAPSIM_STRING_SIZE);
    return sret;
}

void *hapsim_ipc_skeleton_instance(void) __asm__("_ZN4OHOS11IPCSkeleton11GetInstanceEv");
void *hapsim_ipc_skeleton_instance(void)
{
    hapsim_shim_hit("libipc_single.z.so", "_ZN4OHOS11IPCSkeleton11GetInstanceEv", "entry");
    return g_ipc_skeleton;
}

int hapsim_ipc_calling_pid(void) __asm__("_ZN4OHOS11IPCSkeleton13GetCallingPidEv");
int hapsim_ipc_calling_pid(void)
{
    return (int)getpid();
}

int hapsim_ipc_calling_sid(void) __asm__("_ZN4OHOS11IPCSkeleton13GetCallingSidEv");
int hapsim_ipc_calling_sid(void)
{
    return 0;
}

int hapsim_ipc_calling_uid(void) __asm__("_ZN4OHOS11IPCSkeleton13GetCallingUidEv");
int hapsim_ipc_calling_uid(void)
{
    return (int)getuid();
}

unsigned long long hapsim_ipc_self_token(void) __asm__("_ZN4OHOS11IPCSkeleton14GetSelfTokenIDEv");
unsigned long long hapsim_ipc_self_token(void)
{
    return 0;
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

void *hapsim_ipc_context_object(void) __asm__("_ZN4OHOS11IPCSkeleton16GetContextObjectEv");
void *hapsim_ipc_context_object(void)
{
    hapsim_shim_hit("libipc_single.z.so", "_ZN4OHOS11IPCSkeleton16GetContextObjectEv", "entry");
    return NULL;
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

unsigned long long hapsim_ipc_calling_token(void) __asm__("_ZN4OHOS11IPCSkeleton17GetCallingTokenIDEv");
unsigned long long hapsim_ipc_calling_token(void)
{
    return 0;
}

void *hapsim_ipc_calling_device_id(void *sret) __asm__("_ZN4OHOS11IPCSkeleton18GetCallingDeviceIDEv");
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

void hapsim_ipc_set_max_work_thread(int number) __asm__("_ZN4OHOS11IPCSkeleton19SetMaxWorkThreadNumEi");
void hapsim_ipc_set_max_work_thread(int number)
{
    (void)number;
}

void *hapsim_ipc_reset_calling_identity(void *sret) __asm__("_ZN4OHOS11IPCSkeleton20ResetCallingIdentityEv");
void *hapsim_ipc_reset_calling_identity(void *sret)
{
    hapsim_shim_hit("libipc_single.z.so", "_ZN4OHOS11IPCSkeleton20ResetCallingIdentityEv", "entry");
    return empty_string(sret);
}

unsigned long long hapsim_ipc_calling_full_token(void) __asm__("_ZN4OHOS11IPCSkeleton21GetCallingFullTokenIDEv");
unsigned long long hapsim_ipc_calling_full_token(void)
{
    return 0;
}

void *hapsim_ipc_secure_string(void *sret, void *input)
    __asm__("_ZN4OHOS18IPCProcessSkeleton21ConvertToSecureStringERKNSt3__h12basic_stringIcNS1_11char_traitsIcEENS1_9allocatorIcEEEE");
void *hapsim_ipc_secure_string(void *sret, void *input)
{
    (void)input;
    return empty_string(sret);
}

void *hapsim_ipc_broker_registration(void) __asm__("_ZN4OHOS18BrokerRegistration3GetEv");
void *hapsim_ipc_broker_registration(void)
{
    return g_broker_registration;
}

/* The single forwarded entry: proves the resolver can reach the real library
 * without recursing into this shim.  IPCPayloadStatistics is a read-only
 * counter accessor, so forwarding it cannot steer framework state. */
long long hapsim_ipc_payload_total_count(void)
    __asm__("_ZN4OHOS20IPCPayloadStatistics13GetTotalCountEv");
long long hapsim_ipc_payload_total_count(void)
{
    static const char *const symbol = "_ZN4OHOS20IPCPayloadStatistics13GetTotalCountEv";
    hapsim_shim_hit("libipc_single.z.so", symbol, "forward");
    long long (*real)(void) = (long long (*)(void))hapsim_shim_real_symbol(
        "libipc_single.z.so", symbol);
    return real != NULL ? real() : 0;
}
