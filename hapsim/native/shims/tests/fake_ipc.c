/*
 * Test-only stand-in for the real libipc_single.z.so, loaded by the shim's own
 * resolver (LD_LIBRARY_PATH) when the host unit test exercises the hand-written
 * wrappers in ipc_single.c.  It exports only the mangled symbols those wrappers
 * forward, so the wiring is tested without the OHOS ABI or the image.
 *
 * The "real" Register rejects exactly one sentinel object pointer; that lets the
 * test prove a failed Register is not recorded in the local broker index.
 */
#include <stddef.h>
#include <stdint.h>

#define SYM_BROKER_GET "_ZN4OHOS18BrokerRegistration3GetEv"
#define SYM_BROKER_REG \
    "_ZN4OHOS18BrokerRegistration8RegisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEERKNS1_8functionIFNS_4sptrINS_13IRemoteBrokerEEERKNSB_INS_13IRemoteObjectEEEEEEPKNS_19BrokerDelegatorBaseE"
#define SYM_BROKER_UNREG \
    "_ZN4OHOS18BrokerRegistration10UnregisterERKNSt3__h12basic_stringIDsNS1_11char_traitsIDsEENS1_9allocatorIDsEEEE"
#define SYM_MP_APPEND "_ZN4OHOS13MessageParcel6AppendERS0_"

#define REJECT_OBJECT ((const void *)(uintptr_t)0xdeadbeefu)

void *fake_broker_get(void) __asm__(SYM_BROKER_GET);
void *fake_broker_get(void)
{
    static int instance;
    return &instance;
}

unsigned char fake_broker_register(void *self, const void *descriptor, const void *creator,
                                   const void *object) __asm__(SYM_BROKER_REG);
unsigned char fake_broker_register(void *self, const void *descriptor, const void *creator,
                                   const void *object)
{
    (void)self;
    (void)descriptor;
    (void)creator;
    return object != REJECT_OBJECT ? 1u : 0u;
}

void fake_broker_unregister(void *self, const void *descriptor) __asm__(SYM_BROKER_UNREG);
void fake_broker_unregister(void *self, const void *descriptor)
{
    (void)self;
    (void)descriptor;
}

/* The real Append copies bytes and returns bool; the test only needs the
 * success leg so the wrapper reaches its local-table merge. */
unsigned char fake_mp_append(void *self, void *other) __asm__(SYM_MP_APPEND);
unsigned char fake_mp_append(void *self, void *other)
{
    (void)self;
    (void)other;
    return 1u;
}
