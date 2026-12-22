/*
 * P5-A spike probe: load the image's AbilityRuntime framework under the
 * launch-injected shim path and exercise the P0.6 failure path.
 *
 * Invoked like the engine (argv[1] = launcher.conf) so hapsim-launch spawns
 * it with the same environment it would give hapsim_engine.  It reads
 * `ability_lib` from the conf (first entry), dlopens it, resolves
 * OHOS::AppExecFwk::BundleMgrHelper::PreConnect() and calls it on a zeroed
 * object.  That path is exactly what P0.6 showed failing with empty shims:
 * Connect(false) -> SystemAbilityManagerClient::GetInstance() ->
 * GetSystemAbilityManager().
 *
 * Output is line-oriented for tests.  Exit: 0 ok, 1 dlopen failed, 2 usage,
 * 3 PreConnect missing.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "ldpath.h"

static char *read_conf_value(const char *conf_path, const char *key, char *out, size_t out_size)
{
    FILE *file = fopen(conf_path, "re");
    if (file == NULL)
        return NULL;
    char line[4096];
    size_t key_len = strlen(key);
    char *found = NULL;
    while (fgets(line, sizeof line, file) != NULL) {
        char *p = line;
        while (*p == ' ' || *p == '\t')
            p++;
        if (strncmp(p, key, key_len) != 0)
            continue;
        p += key_len;
        while (*p == ' ' || *p == '\t')
            p++;
        if (*p != '=')
            continue;
        p++;
        while (*p == ' ' || *p == '\t')
            p++;
        char *end = p + strlen(p);
        while (end > p && (end[-1] == '\n' || end[-1] == '\r' || end[-1] == ' ' || end[-1] == '\t'))
            end--;
        *end = '\0';
        snprintf(out, out_size, "%s", p);
        found = out;
        break;
    }
    fclose(file);
    return found;
}

static void expand_vars(const char *host, const char *sysroot, const char *in, char *out,
                        size_t out_size)
{
    /* Only the first ability_lib entry is needed; a colon is the engine's
     * list separator and never appears inside these paths. */
    size_t used = 0;
    for (size_t i = 0; in[i] != '\0' && in[i] != ':'; i++) {
        const char *replacement = NULL;
        size_t skip = 0;
        if (strncmp(in + i, "${H}", 4) == 0) {
            replacement = host;
            skip = 4;
        } else if (strncmp(in + i, "${SYSROOT}", 10) == 0) {
            replacement = sysroot;
            skip = 10;
        }
        if (replacement != NULL) {
            int n = snprintf(out + used, out_size - used, "%s", replacement);
            if (n < 0 || (size_t)n >= out_size - used)
                return;
            used += (size_t)n;
            i += skip - 1;
        } else if (used + 1 < out_size) {
            out[used++] = in[i];
        }
    }
    out[used] = '\0';
}

int main(int argc, char **argv)
{
    if (argc < 2) {
        fprintf(stderr, "usage: %s <launcher.conf> [engine args...]\n", argv[0]);
        return 2;
    }
    char host[4096] = "";
    char sysroot[4096] = "";
    char ability[4096] = "";
    if (read_conf_value(argv[1], "var.H", host, sizeof host) == NULL ||
        read_conf_value(argv[1], "var.SYSROOT", sysroot, sizeof sysroot) == NULL ||
        read_conf_value(argv[1], "ability_lib", ability, sizeof ability) == NULL) {
        fprintf(stderr, "P5-PROBE-CONF-FAIL conf=%s\n", argv[1]);
        return 1;
    }
    char lib[8192];
    expand_vars(host, sysroot, ability, lib, sizeof lib);
    fprintf(stderr, "P5-PROBE-LIB path=%s\n", lib);

    const char *mode = getenv("HAPSIM_SHIM_MODE");
    const char *shim_dir = getenv("HAPSIM_SHIM_DIR");
    const char *shim_log = getenv("HAPSIM_SHIM_LOG");
    const char *ld_path = getenv("LD_LIBRARY_PATH");
    fprintf(stderr, "P5-PROBE-ENV shim_mode=%s shim_dir=%s shim_log=%s ld_library_path=%s\n",
            mode != NULL ? mode : "unset", shim_dir != NULL ? "set" : "unset",
            shim_log != NULL ? "set" : "unset", ld_path != NULL ? "set" : "unset");
    hapsim_report_ldpath();

    void *handle = dlopen(lib, RTLD_LAZY | RTLD_GLOBAL);
    if (handle == NULL) {
        fprintf(stderr, "P5-PROBE-DLOPEN-FAIL error=%s\n", dlerror());
        return 1;
    }
    fprintf(stderr, "P5-PROBE-DLOPEN-OK\n");

    void *get_instance = dlsym(handle, "_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv");
    Dl_info info;
    if (get_instance != NULL && dladdr(get_instance, &info) != 0 && info.dli_fname != NULL) {
        /* Prefer the launch-provided shim directory: a development pack may
         * hold the shim anywhere, and the installed path is not a contract
         * for the probe.  The installed-layout substring is only a fallback. */
        int is_shim = 0;
        if (shim_dir != NULL) {
            size_t n = strlen(shim_dir);
            is_shim = strncmp(info.dli_fname, shim_dir, n) == 0 && info.dli_fname[n] == '/';
        }
        if (!is_shim && strstr(info.dli_fname, "/hapsim/shims/") != NULL)
            is_shim = 1;
        fprintf(stderr, "P5-PROBE-IMPL impl=%s path=%s\n", is_shim ? "shim" : "real",
                info.dli_fname);
    } else {
        fprintf(stderr, "P5-PROBE-IMPL impl=unknown\n");
    }

    void (*pre_connect)(void *) =
        (void (*)(void *))dlsym(handle, "_ZN4OHOS10AppExecFwk15BundleMgrHelper10PreConnectEv");
    if (pre_connect == NULL) {
        fprintf(stderr, "P5-PROBE-DLSYM-FAIL error=%s\n", dlerror());
        return 3;
    }
    /* A zeroed object is enough for Connect(false): libc++ mutex and empty
     * containers are valid all-zero, and the path under test does not read
     * BundleMgrHelper state beyond the "not connected" branch. */
    static unsigned char helper[512];
    memset(helper, 0, sizeof helper);
    pre_connect(helper);
    fprintf(stderr, "P5-PROBE-PRECONNECT-OK\n");

    /* Exercise the forward path without relying on the framework importing
     * the symbol: load the ipc shim by absolute path and call the one entry
     * that resolves the real library.  Off mode skips this (no shim dir). */
    if (shim_dir != NULL && shim_dir[0] != '\0') {
        char ipc_path[4096];
        snprintf(ipc_path, sizeof ipc_path, "%s/libipc_single.z.so", shim_dir);
        void *ipc_shim = dlopen(ipc_path, RTLD_LAZY | RTLD_LOCAL);
        if (ipc_shim == NULL) {
            fprintf(stderr, "P5-PROBE-FORWARD skipped=shim-load-failed error=%s\n", dlerror());
        } else {
            long long (*total)(void) = (long long (*)(void))dlsym(
                ipc_shim, "_ZN4OHOS20IPCPayloadStatistics13GetTotalCountEv");
            if (total == NULL) {
                fprintf(stderr, "P5-PROBE-FORWARD skipped=symbol-missing\n");
            } else {
                fprintf(stderr, "P5-PROBE-FORWARD result=%lld\n", total());
            }
        }
    } else {
        fprintf(stderr, "P5-PROBE-FORWARD skipped=no-shim\n");
    }
    return 0;
}
