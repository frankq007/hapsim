/*
 * Anti-self-recursion probe.
 *
 *   resolve_probe <shim-dir>/libsamgr_proxy.z.so libsamgr_proxy.z.so
 *
 * Loads the shim, calls its resolver for the same SONAME, and reports where
 * the "real" library came from.  A correct resolver skips both the shim
 * directory and the shim's own file, so the real handle and symbols must
 * differ from the shim's.  Run it with HAPSIM_SHIM_DIR unset to exercise the
 * dladdr-based own-file guard alone.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <limits.h>
#include <stdio.h>

typedef void *(*resolve_fn)(const char *);

int main(int argc, char **argv)
{
    if (argc != 3) {
        fprintf(stderr, "usage: %s <shim.so> <soname>\n", argv[0]);
        return 2;
    }
    void *shim = dlopen(argv[1], RTLD_LAZY | RTLD_LOCAL);
    if (shim == NULL) {
        fprintf(stderr, "P5-RESOLVE-SHIM-DLOPEN-FAIL error=%s\n", dlerror());
        return 1;
    }
    resolve_fn resolve = (resolve_fn)dlsym(shim, "hapsim_shim_resolve_real");
    if (resolve == NULL) {
        fprintf(stderr, "P5-RESOLVE-DLSYM-FAIL error=%s\n", dlerror());
        return 1;
    }
    void *real = resolve(argv[2]);
    if (real == NULL) {
        fprintf(stderr, "P5-RESOLVE soname=%s real=none\n", argv[2]);
        return 1;
    }
    const char *symbol = "_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv";
    void *from_shim = dlsym(shim, symbol);
    void *from_real = dlsym(real, symbol);
    Dl_info info;
    const char *path = "unknown";
    if (dladdr(from_real, &info) != 0 && info.dli_fname != NULL)
        path = info.dli_fname;
    fprintf(stderr,
            "P5-RESOLVE soname=%s real_path=%s same_handle=%d same_symbol=%d\n",
            argv[2], path, real == shim, from_real == from_shim);
    return 0;
}
