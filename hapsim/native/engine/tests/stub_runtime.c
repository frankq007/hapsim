/* Minimal ArkVM stand-in for the launcher's optional-symbol paths.
 *
 * The default build exports CreateJSVM + Execute only; everything else is
 * deliberately absent so the launcher has to degrade and warn.
 *
 * Compiled with -DHAPSIM_STUB_HAS_PENDING, it also exports HasPendingException
 * (returning false) so selftest.sh can pin the healthy, verified path.  The
 * Execute return value is the real ABI result (bool): true unless
 * HAPSIM_STUB_EXEC_RC says otherwise, so the "Execute reported failure"
 * branch is reachable too. */
#include <stdlib.h>

static int dummy_vm;

void *stub_create(const void *option);
void *stub_create(const void *option)
    __asm__("_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE");
void *stub_create(const void *option)
{
    (void)option;
    return &dummy_vm;
}

int stub_exec(void *vm, const unsigned char *buf, int size, const void *entry,
              const void *filename, int needUpdate, void *data);
int stub_exec(void *vm, const unsigned char *buf, int size, const void *entry,
              const void *filename, int needUpdate, void *data)
    __asm__("_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv");
int stub_exec(void *vm, const unsigned char *buf, int size, const void *entry,
              const void *filename, int needUpdate, void *data)
{
    (void)vm;
    (void)buf;
    (void)size;
    (void)entry;
    (void)filename;
    (void)needUpdate;
    (void)data;
    const char *rc = getenv("HAPSIM_STUB_EXEC_RC");
    return rc != NULL ? atoi(rc) : 1;
}

#ifdef HAPSIM_STUB_HAS_PENDING
int stub_pending(const void *vm);
int stub_pending(const void *vm)
    __asm__("_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME");
int stub_pending(const void *vm)
{
    (void)vm;
    return 0;
}
#endif
