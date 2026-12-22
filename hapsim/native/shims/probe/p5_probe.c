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

/* The two symbols this probe calls directly after the framework loads. */
#define RESET_IDENTITY_SYMBOL "_ZN4OHOS11IPCSkeleton20ResetCallingIdentityEv"
#define START_STATISTICS_SYMBOL "_ZN4OHOS20IPCPayloadStatistics15StartStatisticsEv"
#define SRET_STRING_SIZE 24

static int is_shim_path(const char *shim_dir, const char *path)
{
    if (path == NULL)
        return 0;
    if (shim_dir != NULL && shim_dir[0] != '\0') {
        size_t n = strlen(shim_dir);
        if (strncmp(path, shim_dir, n) == 0 && path[n] == '/')
            return 1;
    }
    return strstr(path, "/hapsim/shims/") != NULL;
}

/* Print the child's LD_LIBRARY_PATH escaped, so a test can compare it
 * byte-for-byte (including non-UTF-8 components the shell cannot echo). */
static void report_escaped_ldpath(void)
{
    const char *value = getenv("LD_LIBRARY_PATH");
    if (value == NULL)
        value = "";
    fprintf(stderr, "P5-PROBE-LDPATH value=\"");
    for (const unsigned char *p = (const unsigned char *)value; *p != '\0'; p++) {
        unsigned char c = *p;
        if (c == '\\' || c == '"')
            fprintf(stderr, "\\%c", c);
        else if (c >= 0x20 && c < 0x7f)
            fputc((int)c, stderr);
        else
            fprintf(stderr, "\\x%02x", c);
    }
    fprintf(stderr, "\" bytes=%zu\n", strlen(value));
}

/* Call IPCSkeleton::ResetCallingIdentity (a hand-written sret entry) with a
 * 24-byte buffer.  The shim zeroes it into a valid empty short string; the
 * real library writes its own std::string.  A prefilled pattern makes the
 * shim's write observable: an entry that never ran leaves 0xaa bytes. */
static void probe_reset_identity(void *handle, const char *shim_dir)
{
    void *symbol = dlsym(handle, RESET_IDENTITY_SYMBOL);
    if (symbol == NULL) {
        fprintf(stderr, "P5-PROBE-SRET skipped=symbol-missing\n");
        return;
    }
    Dl_info info;
    const char *path = "unknown";
    if (dladdr(symbol, &info) != 0 && info.dli_fname != NULL)
        path = info.dli_fname;
    unsigned char buf[SRET_STRING_SIZE];
    memset(buf, 0xaa, sizeof buf);
    void *(*fn)(void *) = (void *(*)(void *))symbol;
    fn(buf);
    int all_zero = 1;
    for (size_t i = 0; i < sizeof buf; i++) {
        if (buf[i] != 0) {
            all_zero = 0;
            break;
        }
    }
    fprintf(stderr,
            "P5-PROBE-SRET impl=%s path=%s size=%d first8=%02x%02x%02x%02x%02x%02x%02x%02x "
            "all_zero=%d\n",
            is_shim_path(shim_dir, path) ? "shim" : "real", path, SRET_STRING_SIZE,
            buf[0], buf[1], buf[2], buf[3], buf[4], buf[5], buf[6], buf[7], all_zero);
}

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
    report_escaped_ldpath();
    /* Scenario A3/C/non-UTF-8 only need the inherited environment; stop
     * before touching the runtime so a deliberately odd LD_LIBRARY_PATH
     * cannot turn an environment assertion into a load failure. */
    if (getenv("HAPSIM_P5_PROBE_ENV_ONLY") != NULL)
        return 0;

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
            /* Same resolver the forward entry uses.  StartStatistics returns
             * 1 from the real image, so this separates "opened the real
             * library" from the resolver's NULL fallback (0), which the
             * zero-valued GetTotalCount cannot. */
            typedef void *(*resolve_fn)(const char *);
            resolve_fn resolve = (resolve_fn)dlsym(ipc_shim, "hapsim_shim_resolve_real");
            void *real = resolve != NULL ? resolve("libipc_single.z.so") : NULL;
            void *start = real != NULL ? dlsym(real, START_STATISTICS_SYMBOL) : NULL;
            int value = start != NULL ? ((int (*)(void))start)() : 0;
            Dl_info info;
            const char *real_path = "none";
            if (start != NULL && dladdr(start, &info) != 0 && info.dli_fname != NULL)
                real_path = info.dli_fname;
            fprintf(stderr, "P5-PROBE-FORWARD-REAL real=%s symbol=StartStatistics value=%d\n",
                    real_path, value);
            probe_reset_identity(ipc_shim, shim_dir);
        }
    } else {
        fprintf(stderr, "P5-PROBE-FORWARD skipped=no-shim\n");
        /* Off mode: the real libipc_single is a dependency of the loaded
         * libruntime, so RTLD_DEFAULT finds its implementation. */
        probe_reset_identity((void *)RTLD_DEFAULT, shim_dir);
    }
    return 0;
}
