/*
 * P5-D spike probe: load the image's ArkUI/AbilityRuntime stack with
 * RTLD_NOW.  The engine already loads libark_jsruntime with RTLD_NOW; if the
 * real first-frame path needs libace and libruntime in the same process, an
 * eager binding failure is a concrete blocker (and names the symbol).
 *
 * This is a spike, not part of the product.  Run through run-dlopen-now.sh so
 * the image order, the P5 shims and the GetHardwareModel/GetProductModel
 * hooks are in place.
 */
#include <dlfcn.h>
#include <link.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

__attribute__((visibility("default"))) const char *GetHardwareModel(void)
{
    return "hapsim";
}
__attribute__((visibility("default"))) const char *GetProductModel(void)
{
    return "hapsim";
}

static int list_one(struct dl_phdr_info *info, size_t size, void *data)
{
    (void)size;
    (void)data;
    if (info->dlpi_name != NULL && info->dlpi_name[0] != '\0')
        fprintf(stderr, "LOADED %s\n", info->dlpi_name);
    return 0;
}

int main(int argc, char **argv)
{
    if (argc < 2) {
        fprintf(stderr, "usage: %s <lib.so> [...]\n", argv[0]);
        return 2;
    }
    /* LD_PRELOAD of an SDK-built .so segfaults this image loader; loading the
     * sampler explicitly after startup works and starts its constructor. */
    const char *sampler = getenv("HAPSIM_DLOPEN_SAMPLER");
    if (sampler != NULL && sampler[0] != '\0') {
        void *hs = dlopen(sampler, RTLD_NOW | RTLD_GLOBAL);
        if (hs == NULL) {
            fprintf(stderr, "SAMPLER-FAIL %s: %s\n", sampler, dlerror());
            return 1;
        }
        fprintf(stderr, "SAMPLER-OK %s\n", sampler);
    }

    /* HAPSIM_DLOPEN_LAZY=1 isolates "constructors spin" from "eager
     * relocation is slow": with lazy binding only data relocations happen
     * up front, so a hang here points at an initializer rather than at
     * symbol resolution. */
    int mode = getenv("HAPSIM_DLOPEN_LAZY") ? RTLD_LAZY : RTLD_NOW;
    for (int i = 1; i < argc; i++) {
        void *h = dlopen(argv[i], mode | RTLD_GLOBAL);
        if (h == NULL) {
            fprintf(stderr, "DLOPEN-NOW-FAIL %s: %s\n", argv[i], dlerror());
            return 1;
        }
        fprintf(stderr, "DLOPEN-NOW-OK %s\n", argv[i]);
        if (getenv("HAPSIM_DLOPEN_LIST") != NULL)
            dl_iterate_phdr(list_one, NULL);
    }
    return 0;
}
