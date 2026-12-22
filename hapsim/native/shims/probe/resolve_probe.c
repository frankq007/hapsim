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
#include <stdlib.h>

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
    if (from_real != NULL && dladdr(from_real, &info) != 0 && info.dli_fname != NULL)
        path = info.dli_fname;
    /* The raw dli_fname is the candidate the resolver opened (a layer path
     * built from symlinks in the p5 fixture); realpath/readlink resolve it to
     * the image file so a test can require the p06 real library rather than a
     * copy inside the shim directory. */
    char canonical[PATH_MAX];
    const char *resolved = realpath(path, canonical) != NULL ? canonical : path;
    fprintf(stderr,
            "P5-RESOLVE soname=%s real_path=%s real_realpath=%s from_shim=%d from_real=%d "
            "same_handle=%d same_symbol=%d\n",
            argv[2], path, resolved, from_shim != NULL, from_real != NULL,
            real == shim, from_real == from_shim);
    /* A NULL from_real would make same_symbol=0 true for the wrong reason: the
     * test would read "not the same symbol" from "no symbol at all".  Fail
     * explicitly instead. */
    if (from_shim == NULL || from_real == NULL) {
        fprintf(stderr, "P5-RESOLVE-FAIL soname=%s reason=%s\n", argv[2],
                from_real == NULL ? "real-symbol-missing" : "shim-symbol-missing");
        return 1;
    }
    return 0;
}
