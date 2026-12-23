#define _GNU_SOURCE
#include "shim_common.h"

#include <dlfcn.h>
#include <fcntl.h>
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

/* One row per (soname, symbol) seen since the process started.  The array is
 * fixed and never freed: shims run inside the engine's constructors and must
 * not depend on any later initialisation.  Counts use atomics, but lookup and
 * insertion of the row itself are not locked: the framework calls these paths
 * from one thread during start-up (documented in native/shims/README.md).  A
 * caller that intercepts from two threads at once must add a lock; atomics on
 * `count` alone do not protect g_hit_count or g_hits[]. */
typedef struct {
    const char *soname;
    const char *symbol;
    unsigned long count;
} ShimHit;

#define HAPSIM_MAX_HITS 256
static ShimHit g_hits[HAPSIM_MAX_HITS];
static size_t g_hit_count;

static void shim_write_line(const char *line)
{
    size_t len = strlen(line);
    (void)!write(STDERR_FILENO, line, len);
    const char *log = getenv("HAPSIM_SHIM_LOG");
    if (log != NULL && log[0] != '\0') {
        /* The instance directory is expected to be private (0700, owned by
         * the launching user).  Still refuse to follow a planted symlink or
         * block on a FIFO: O_NOFOLLOW|O_NONBLOCK plus S_ISREG keeps a shared
         * or pre-extracted data root from redirecting an append.  A failed
         * open/write is silent: logging must never change control flow. */
        int fd = open(log,
                      O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK,
                      0600);
        if (fd >= 0) {
            struct stat st;
            if (fstat(fd, &st) == 0 && S_ISREG(st.st_mode) && fchmod(fd, 0600) == 0)
                (void)!write(fd, line, len);
            close(fd);
        }
    }
}

static unsigned long next_count(const char *soname, const char *symbol)
{
    for (size_t i = 0; i < g_hit_count; i++) {
        if (strcmp(g_hits[i].soname, soname) == 0 && strcmp(g_hits[i].symbol, symbol) == 0)
            return __atomic_add_fetch(&g_hits[i].count, 1, __ATOMIC_RELAXED);
    }
    if (g_hit_count < HAPSIM_MAX_HITS) {
        size_t slot = g_hit_count++;
        g_hits[slot].soname = soname;
        g_hits[slot].symbol = symbol;
        g_hits[slot].count = 1;
        return 1;
    }
    return 0;
}

void hapsim_shim_hit(const char *soname, const char *symbol, const char *via)
{
    unsigned long count = next_count(soname, symbol);
    char line[1024];
    int n = snprintf(line, sizeof line,
                     "HAPSIM-SHIM-HIT soname=%s symbol=%s caller=engine via=%s count=%lu\n",
                     soname, symbol, via, count);
    if (n > 0 && (size_t)n < sizeof line)
        shim_write_line(line);
}

static long shim_unhandled(const char *soname, const char *symbol)
{
    hapsim_shim_hit(soname, symbol, "stub");
    return 0;
}

long hapsim_shim_unhandled_samgr(long id, const char *symbol)
{
    (void)id;
    return shim_unhandled("libsamgr_proxy.z.so", symbol);
}

long hapsim_shim_unhandled_ipc(long id, const char *symbol)
{
    (void)id;
    return shim_unhandled("libipc_single.z.so", symbol);
}

/* --- real-library resolver (anti-self-recursion) ------------------------- */

typedef struct {
    const char *soname;
    void *handle;
    char path[PATH_MAX];
} RealLib;

#define HAPSIM_MAX_REAL 4
static RealLib g_real[HAPSIM_MAX_REAL];
static size_t g_real_count;

static int same_file(const char *a, const char *b)
{
    char ra[PATH_MAX];
    char rb[PATH_MAX];
    if (a == NULL || b == NULL || a[0] == '\0' || b[0] == '\0')
        return 0;
    if (realpath(a, ra) == NULL || realpath(b, rb) == NULL)
        return 0;
    return strcmp(ra, rb) == 0;
}

/* The shim's own file, from dladdr.  This guard works even when
 * HAPSIM_SHIM_DIR is unset (e.g. a caller attached the shim by absolute
 * path), which is what makes the recursion protection testable in isolation. */
static const char *own_file(void)
{
    static char path[PATH_MAX];
    static int have;
    if (!have) {
        Dl_info info;
        if (dladdr((void *)(uintptr_t)hapsim_shim_resolve_real, &info) != 0 &&
            info.dli_fname != NULL) {
            const char *resolved = realpath(info.dli_fname, path);
            if (resolved != NULL)
                have = 1;
        }
    }
    return have ? path : NULL;
}

static int is_shim_dir(const char *dir)
{
    const char *shim = getenv("HAPSIM_SHIM_DIR");
    return shim != NULL && shim[0] != '\0' && same_file(dir, shim);
}

static void note_skip(const char *soname, const char *dir, const char *reason)
{
    char line[PATH_MAX + 160];
    int n = snprintf(line, sizeof line, "HAPSIM-SHIM-SKIP soname=%s dir=%s reason=%s\n",
                     soname, dir, reason);
    if (n > 0 && (size_t)n < sizeof line)
        shim_write_line(line);
}

/* A candidate must be a regular file before dlopen.  `access(R_OK)` accepts a
 * directory or a device/FIFO; dlopen on those either fails or blocks.  Opening
 * with O_NONBLOCK lets us fstat a FIFO without waiting, and O_NOFOLLOW is
 * deliberately not used: a symlink to a regular file is a legitimate library
 * (the p5 image layer itself is built from symlinks). */
static int is_regular_file(const char *path)
{
    int fd = open(path, O_RDONLY | O_CLOEXEC | O_NONBLOCK);
    if (fd < 0)
        return 0;
    struct stat st;
    int regular = fstat(fd, &st) == 0 && S_ISREG(st.st_mode);
    close(fd);
    return regular;
}

void *hapsim_shim_real_open(const char *soname, char *path, size_t path_size)
{
    if (path != NULL && path_size > 0)
        path[0] = '\0';
    for (size_t i = 0; i < g_real_count; i++) {
        if (strcmp(g_real[i].soname, soname) == 0) {
            if (path != NULL && path_size > 0)
                snprintf(path, path_size, "%s", g_real[i].path);
            return g_real[i].handle;
        }
    }

    const char *path_env = getenv("LD_LIBRARY_PATH");
    if (path_env != NULL) {
        const char *cursor = path_env;
        while (*cursor != '\0') {
            const char *end = strchr(cursor, ':');
            size_t len = end != NULL ? (size_t)(end - cursor) : strlen(cursor);
            if (len > 0 && len < PATH_MAX) {
                char dir[PATH_MAX];
                memcpy(dir, cursor, len);
                dir[len] = '\0';
                /* A relative component yields a relative candidate, exactly as
                 * the loader would interpret it (relative to the current
                 * directory).  hapsim-launch prepends an absolute shim dir but
                 * does not rewrite the caller's components. */
                char candidate[PATH_MAX * 2];
                snprintf(candidate, sizeof candidate, "%s/%s", dir, soname);
                if (access(candidate, R_OK) == 0) {
                    const char *own = own_file();
                    if (is_shim_dir(dir)) {
                        note_skip(soname, dir, "shim-dir");
                    } else if (own != NULL && same_file(candidate, own)) {
                        /* Without HAPSIM_SHIM_DIR this is the only guard: a
                         * directory that happens to hold this shim's file. */
                        note_skip(soname, dir, "self");
                    } else if (!is_regular_file(candidate)) {
                        /* Directory, FIFO, device: never dlopen it; keep
                         * looking at the later components. */
                        note_skip(soname, dir, "not-regular");
                    } else {
                        void *handle = dlopen(candidate, RTLD_LAZY | RTLD_LOCAL);
                        char line[PATH_MAX * 2 + 128];
                        int n = snprintf(line, sizeof line,
                                         "HAPSIM-SHIM-REAL soname=%s path=%s status=%s\n",
                                         soname, candidate, handle != NULL ? "ok" : "fail");
                        if (n > 0 && (size_t)n < sizeof line)
                            shim_write_line(line);
                        if (handle != NULL) {
                            /* Cache only a successful open.  A regular file
                             * that fails to load (corrupt, wrong ABI) is
                             * reported and skipped, not cached as "no real
                             * library", so a later component can still be
                             * tried. */
                            if (g_real_count < HAPSIM_MAX_REAL) {
                                RealLib *slot = &g_real[g_real_count++];
                                slot->soname = soname;
                                slot->handle = handle;
                                snprintf(slot->path, sizeof slot->path, "%s", candidate);
                            }
                            if (path != NULL && path_size > 0)
                                snprintf(path, path_size, "%s", candidate);
                            return handle;
                        }
                    }
                }
            }
            if (end == NULL)
                break;
            cursor = end + 1;
        }
    }
    /* Negative result: cache it only after every component was exhausted so
     * later intercepted calls do not rescan. */
    if (g_real_count < HAPSIM_MAX_REAL) {
        RealLib *slot = &g_real[g_real_count++];
        slot->soname = soname;
        slot->handle = NULL;
        slot->path[0] = '\0';
    }
    return NULL;
}

void *hapsim_shim_resolve_real(const char *soname)
{
    return hapsim_shim_real_open(soname, NULL, 0);
}

void *hapsim_shim_real_symbol(const char *soname, const char *symbol)
{
    void *handle = hapsim_shim_real_open(soname, NULL, 0);
    return handle != NULL ? dlsym(handle, symbol) : NULL;
}

/* --- logging / refcount / fatal status ---------------------------------- */

void hapsim_shim_log_line(const char *line)
{
    if (line != NULL && line[0] != '\0')
        shim_write_line(line);
}

/* RefBase::IncStrongRef(const void*) / DecStrongRef(const void*).  `refs` is
 * the RefBase* an sptr stores (already adjusted through virtual inheritance),
 * so the member call is (refs, owner).  Cached: the resolver itself caches the
 * real handle, and these are the only two symbols needed here. */
static void (*g_inc_ref)(void *, const void *);
static void (*g_dec_ref)(void *, const void *);
static int g_ref_looked_up;

static void shim_ref_lookup(void)
{
    if (g_ref_looked_up)
        return;
    g_ref_looked_up = 1;
    g_inc_ref = (void (*)(void *, const void *))hapsim_shim_real_symbol(
        "libutils.z.so", "_ZN4OHOS7RefBase12IncStrongRefEPKv");
    g_dec_ref = (void (*)(void *, const void *))hapsim_shim_real_symbol(
        "libutils.z.so", "_ZN4OHOS7RefBase12DecStrongRefEPKv");
    if (g_inc_ref == NULL || g_dec_ref == NULL) {
        shim_write_line("HAPSIM-SHIM-FAIL reason=refbase-symbol-missing "
                        "soname=libutils.z.so\n");
    }
}

int hapsim_shim_ref_available(void)
{
    shim_ref_lookup();
    return g_inc_ref != NULL && g_dec_ref != NULL;
}

int hapsim_shim_ref_inc(void *refs, const void *owner)
{
    shim_ref_lookup();
    if (g_inc_ref == NULL)
        return -1;
    g_inc_ref(refs, owner);
    return 0;
}

int hapsim_shim_ref_dec(void *refs, const void *owner)
{
    shim_ref_lookup();
    if (g_dec_ref == NULL)
        return -1;
    g_dec_ref(refs, owner);
    return 0;
}

/* A forwarded entry that could not reach the real library is not a legitimate
 * zero result.  Write one machine-readable status line for the engine to map
 * to `symbols`/exit 3 (DESIGN §7.3.2 acceptance 3).  Only the first failure is
 * recorded: it is a process-level property, and rewriting the file on every
 * later call would just churn. */
static int g_fatal_written;

/* The status channel could not record a process-level failure.  A pre-created
 * empty status file cannot tell "no failure" from "failure but the write did
 * not land", so the process must not continue as if the failure never happened.
 * Log the reason (stderr and the per-instance log) and hard-exit with the
 * engine's `symbols` code (3).  `_exit` is deliberate: the engine's atexit
 * status writer never runs, so no READY/BOOTSTRAP-OK line can appear.  This is
 * the last resort for open/fstat/chmod/write failures; a missing
 * HAPSIM_SHIM_STATUS is *no channel* (also no failure for the engine) and is
 * handled by logging only, matching the documented absent-is-no-failure rule. */
static void status_unrecordable(const char *reason) __attribute__((noreturn));
static void status_unrecordable(const char *reason)
{
    char line[160];
    int n = snprintf(line, sizeof line, "HAPSIM-SHIM-FAIL reason=%s\n", reason);
    if (n > 0 && (size_t)n < sizeof line)
        shim_write_line(line);
    _exit(3);
}

void hapsim_shim_fatal(const char *soname, const char *symbol, const char *detail)
{
    char line[512];
    int n = snprintf(line, sizeof line,
                     "HAPSIM-SHIM-FAIL soname=%s symbol=%s reason=real-unavailable detail=%s\n",
                     soname != NULL ? soname : "?", symbol != NULL ? symbol : "?",
                     detail != NULL ? detail : "-");
    if (n > 0 && (size_t)n < sizeof line)
        shim_write_line(line);

    /* Only the first *successful* status write is enough; but never mark the
     * channel done until the write actually landed.  Marking it before the
     * open (the previous behaviour) turned every later failure into a silent
     * success when the status path was unusable. */
    if (__atomic_load_n(&g_fatal_written, __ATOMIC_RELAXED) != 0)
        return;
    const char *path = getenv("HAPSIM_SHIM_STATUS");
    if (path == NULL || path[0] == '\0') {
        shim_write_line("HAPSIM-SHIM-FAIL reason=status-path-unset\n");
        return;
    }
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK,
                  0600);
    if (fd < 0)
        status_unrecordable("status-open-failed");
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) {
        close(fd);
        status_unrecordable("status-not-regular");
    }
    /* An existing 0644 file keeps its mode through O_TRUNC; the documented
     * 0600 is enforced here and a failure refuses the write. */
    if (fchmod(fd, 0600) != 0) {
        close(fd);
        status_unrecordable("status-chmod-failed");
    }
    char status[512];
    int m = snprintf(status, sizeof status,
                     "HAPSIM-SHIM-REAL-FAIL soname=%s symbol=%s reason=real-unavailable\n",
                     soname != NULL ? soname : "?", symbol != NULL ? symbol : "?");
    int wrote = 0;
    if (m > 0 && (size_t)m < sizeof status) {
        ssize_t w = write(fd, status, (size_t)m);
        wrote = w == (ssize_t)m;
    }
    close(fd);
    if (!wrote)
        status_unrecordable("status-write-failed");
    __atomic_store_n(&g_fatal_written, 1, __ATOMIC_RELAXED);
}
