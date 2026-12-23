/*
 * Test-only stand-in for the real libutils.z.so RefBase entry points used by the
 * shim's reference bridge.  No-op: the host test only checks that the wrappers
 * in ipc_single.c can install their handle ops, not the real refcount algorithm.
 */
#include <stddef.h>

void fake_inc_strong(void *refs, const void *owner) __asm__("_ZN4OHOS7RefBase12IncStrongRefEPKv");
void fake_inc_strong(void *refs, const void *owner)
{
    (void)refs;
    (void)owner;
}

void fake_dec_strong(void *refs, const void *owner) __asm__("_ZN4OHOS7RefBase12DecStrongRefEPKv");
void fake_dec_strong(void *refs, const void *owner)
{
    (void)refs;
    (void)owner;
}
