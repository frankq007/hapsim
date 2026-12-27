/*
 * hapsim_engine — launcher.conf front half + optional ArkVM bootstrap.
 *
 * Built twice:
 *   host cc  -DHAPSIM_NO_RUNTIME : config check, instance tree, params
 *   OHOS clang (default)         : additionally dlopen libark_jsruntime and
 *                                  execute classpath_abc (the bootstrap abc).
 *
 * Usage:
 *   hapsim_engine <launcher.conf> [--instance NAME] [--bundle NAME]
 *                 [--module NAME] [--ability NAME] [--hap FILE]
 *                 [--headless] [--check]
 *                 [--ps KEY VALUE | --pi KEY N | --pb KEY true|false
 *                  | --psn KEY V1,V2 | --pp KEY JSON]
 *
 * Exit codes: 0 the process ended normally (the bootstrap success is only
 * proven when the fd 3 status says reason=ok; reason=bootstrap-unverified is
 * also exit 0 and means success could not be established), 1 uncaught ArkTS
 * exception, 2 config/usage error, or 2 from the host (no-runtime) build,
 * which cannot start anything.  3 is an ArkTS-runtime (panda::JSNApi) init
 * failure (load, symbols, CreateJSVM); it stays distinct from the
 * config/usage exit 2.
 */

#define _POSIX_C_SOURCE 200809L

#include "conf.h"
#include "event_sanitize.h"
#include "../framesink/framesink.h"

#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <unistd.h>

#ifndef HAPSIM_NO_RUNTIME
#include "../runtime-shim/runtime_shim.h"
#include "../shims/ldpath.h"
#endif

static const char *g_instance = NULL;
/* Filled in once the instance tree is resolved; lets a late failure event
 * still name the instance it failed on.  NULL means "not resolved yet". */
static const char *g_instance_dir = NULL;
static size_t g_param_count = 0;

/* Every diagnostic is exactly one physical line.  Format into a scratch
 * buffer, drop any line terminator the interpolated values brought in, then
 * write it.  A hand-edited conf or a hostile engine argv therefore cannot
 * terminate a diagnostic early and forge a second stderr line (for example a
 * fake `HAPSIM-ENGINE-READY`).  The cap is a display limit only: parse
 * decisions never depend on it.  Usage text is the one multi-line message and
 * is printed directly (with a line-safe argv[0]). */
static void note(const char *fmt, ...) __attribute__((format(printf, 1, 2)));
static void note(const char *fmt, ...)
{
    char raw[2048];
    char safe[2048];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(raw, sizeof(raw), fmt, ap);
    va_end(ap);
    hapsim_line_safe_copy(raw, strlen(raw), safe, sizeof(safe));
    fprintf(stderr, "%s\n", safe);
}

/* ------------------------------------------------------------------ */
/* terminal status over the private fd 3 channel                       */

/* The CLI creates a pipe and passes the write end as fd 3.  Exactly one
 * `status ...` line is written there before the engine exits, on every exit
 * path (atexit covers hapsim_die too).  FD_CLOEXEC keeps a grandchild from
 * inheriting the pipe, so the CLI sees EOF as soon as the engine exits. */
#define STATUS_FD 3

typedef struct {
    const char *runtime; /* stub | arkvm | none */
    int app_started;
    int bootstrap_only;
    const char *reason;
} EngineStatus;

/* P1-P3 never start an application: only the bootstrap runs.  P4's AppRunner
 * is the only place allowed to set app_started.  `bootstrap_only` is a fact,
 * not a mode constant: it stays false until the bootstrap has actually started
 * (run_bootstrap sets it), so a pre-bootstrap failure reports false. */
static EngineStatus g_status = {"none", 0, 0, "engine-error"};
static int g_status_fd = -1;

/* --fresh is not atomic (DESIGN §18.1): the three subtrees are attempted and
 * reported independently.  The report is attached to the fd 3 status line only
 * when the reset failed, so the success line stays byte-identical to the
 * pre-existing contract.  Old consumers tokenize `key=value` pairs and ignore
 * keys they do not know. */
#define FRESH_SUBTREES 3

static const char *const g_fresh_names[FRESH_SUBTREES] = {
    "data/app",
    "data/storage",
    "cache",
};

typedef struct {
    int attempted;                   /* a --fresh reset ran and failed */
    int ok[FRESH_SUBTREES];          /* subtree is verifiably gone */
    char detail[FRESH_SUBTREES][64]; /* errno token, or "still-present" */
} FreshReport;

static FreshReport g_fresh;

static void status_open(void)
{
    struct stat st;
    if (fstat(STATUS_FD, &st) != 0 || !S_ISFIFO(st.st_mode))
        return; /* not run under the CLI: no status channel */
    int flags = fcntl(STATUS_FD, F_GETFD);
    if (flags < 0)
        return;
    if (fcntl(STATUS_FD, F_SETFD, flags | FD_CLOEXEC) != 0)
        return;
    g_status_fd = STATUS_FD;
}

/* One --fresh list as a comma-separated, space-free value.  "-" means "none":
 * an empty value would be indistinguishable from a missing key once the line
 * is split on whitespace. */
static void fresh_list(char *buf, size_t cap, int ok)
{
    size_t off = 0;
    int any = 0;
    if (cap == 0)
        return;
    buf[0] = '\0';
    for (int i = 0; i < FRESH_SUBTREES; i++) {
        if (g_fresh.ok[i] != ok)
            continue;
        int n = snprintf(buf + off, cap - off, "%s%s", any ? "," : "",
                         g_fresh_names[i]);
        if (n < 0 || (size_t)n >= cap - off)
            break;
        off += (size_t)n;
        any = 1;
    }
    if (!any)
        snprintf(buf, cap, "-");
}

/* `name:errno-token` entries for the subtrees that did not go away. */
static void fresh_detail_list(char *buf, size_t cap)
{
    size_t off = 0;
    int any = 0;
    if (cap == 0)
        return;
    buf[0] = '\0';
    for (int i = 0; i < FRESH_SUBTREES; i++) {
        if (g_fresh.ok[i])
            continue;
        int n = snprintf(buf + off, cap - off, "%s%s:%s", any ? "," : "",
                         g_fresh_names[i], g_fresh.detail[i]);
        if (n < 0 || (size_t)n >= cap - off)
            break;
        off += (size_t)n;
        any = 1;
    }
    if (!any)
        snprintf(buf, cap, "-");
}

static void status_emit(void)
{
    int fd = g_status_fd;
    if (fd < 0)
        return;
    g_status_fd = -1; /* exactly one line */
    char line[1024];
    int n = snprintf(line, sizeof(line),
                     "status runtime=%s appStarted=%s bootstrapOnly=%s reason=%s",
                     g_status.runtime, g_status.app_started ? "true" : "false",
                     g_status.bootstrap_only ? "true" : "false", g_status.reason);
    if (n > 0 && g_fresh.attempted && (size_t)n < sizeof(line)) {
        char deleted[128], remaining[128], detail[256];
        fresh_list(deleted, sizeof(deleted), 1);
        fresh_list(remaining, sizeof(remaining), 0);
        fresh_detail_list(detail, sizeof(detail));
        n += snprintf(line + n, sizeof(line) - (size_t)n,
                      " freshDeleted=%s freshRemaining=%s freshDetail=%s", deleted,
                      remaining, detail);
    }
    if (n <= 0)
        return;
    size_t len = (size_t)n < sizeof(line) ? (size_t)n : sizeof(line) - 1;
    /* Always terminate the single status line, even after truncation. */
    if (len > 0 && line[len - 1] != '\n') {
        if (len < sizeof(line) - 1)
            line[len++] = '\n';
        else
            line[len - 1] = '\n';
    }
    size_t off = 0;
    while (off < len) {
        ssize_t wrote = write(fd, line + off, len - off);
        if (wrote < 0) {
            if (errno == EINTR)
                continue;
            return;
        }
        off += (size_t)wrote;
    }
}

/* Emit the failure event on stdout (the engine event stream).  Instance and
 * dir are only included once known, so a usage/config failure before the tree
 * is resolved still produces a parseable line. */
static void event_start_failed(void)
{
    const char *app = "false";
    const char *boot = g_status.bootstrap_only ? "true" : "false";
    /* A failed --fresh carries the same per-subtree report as the fd 3 line,
     * so an event-only consumer sees the partial state too. */
    char fresh[1024];
    fresh[0] = '\0';
    if (g_fresh.attempted) {
        char deleted[128], remaining[128], detail[256];
        fresh_list(deleted, sizeof(deleted), 1);
        fresh_list(remaining, sizeof(remaining), 0);
        fresh_detail_list(detail, sizeof(detail));
        snprintf(fresh, sizeof(fresh),
                 " freshDeleted=%s freshRemaining=%s freshDetail=%s", deleted,
                 remaining, detail);
    }
    HapsimEventValues ev = {0};
    if (g_instance != NULL && g_instance_dir != NULL) {
        printf("HAPSIM-ENGINE-START-FAILED instance=%s dir=%s params=%zu runtime=%s "
               "appStarted=%s bootstrapOnly=%s reason=%s%s\n",
               hapsim_event_value(&ev, g_instance),
               hapsim_event_value(&ev, g_instance_dir), g_param_count,
               g_status.runtime, app, boot, g_status.reason, fresh);
    } else if (g_instance != NULL) {
        printf("HAPSIM-ENGINE-START-FAILED instance=%s runtime=%s appStarted=%s "
               "bootstrapOnly=%s reason=%s%s\n",
               hapsim_event_value(&ev, g_instance), g_status.runtime, app, boot,
               g_status.reason, fresh);
    } else {
        printf("HAPSIM-ENGINE-START-FAILED runtime=%s appStarted=%s bootstrapOnly=%s "
               "reason=%s%s\n",
               g_status.runtime, app, boot, g_status.reason, fresh);
    }
    fflush(stdout);
}

/* The one failure exit: record the token, write the fd 3 status line, emit
 * HAPSIM-ENGINE-START-FAILED, then exit.  hapsim_die paths reach this through
 * the hook installed in main(). */
static void status_fail(const char *reason, int code) __attribute__((noreturn));
static void status_fail(const char *reason, int code)
{
    g_status.reason = reason;
    status_emit(); /* exactly one fd 3 line; atexit's writer becomes a no-op */
    event_start_failed();
    exit(code);
}

/* conf.c calls this for every fatal parse/IO path. */
static void fail_hook(const char *reason, int code)
{
    status_fail(reason, code);
}

/* ------------------------------------------------------------------ */
/* small string/map helpers                                           */

static char *xstrdup(const char *s)
{
    size_t n = strlen(s) + 1;
    char *out = malloc(n);
    if (out == NULL)
        hapsim_die_reason("internal-error", "out of memory");
    memcpy(out, s, n);
    return out;
}

static char *join_path(const char *a, const char *b)
{
    size_t n = strlen(a) + strlen(b) + 2;
    char *out = malloc(n);
    if (out == NULL)
        hapsim_die_reason("internal-error", "out of memory");
    snprintf(out, n, "%s/%s", a, b);
    return out;
}

/* Make `path` absolute against the current directory (it need not exist yet).
 * Used so filesystem links written into the instance never carry a relative
 * target, even when the conf's instance_root came from a relative
 * --data-root. */
static char *absolute_path(const char *path)
{
    if (path[0] == '/')
        return xstrdup(path);
    char *cwd = getcwd(NULL, 0);
    if (cwd == NULL)
        hapsim_die_reason("internal-error", "getcwd: %s", strerror(errno));
    char *out = join_path(cwd, path);
    free(cwd);
    return out;
}

static void mkdir_p_mode(const char *path, mode_t mode)
{
    char *copy = xstrdup(path);
    for (char *p = copy + 1; *p; p++) {
        if (*p != '/')
            continue;
        *p = '\0';
        if (mkdir(copy, mode) != 0 && errno != EEXIST)
            hapsim_die_reason("internal-error", "mkdir %s: %s", copy, strerror(errno));
        *p = '/';
    }
    if (mkdir(copy, mode) != 0 && errno != EEXIST)
        hapsim_die_reason("internal-error", "mkdir %s: %s", copy, strerror(errno));
    free(copy);
}

/* The param store is user-private.  The engine never writes persist.para (it
 * is user state), but it tightens any regular files already there so a
 * umask-created 0644 file cannot stay group/world readable. */
static void tighten_param_files(const char *dir)
{
    char *param_dir = join_path(dir, "data/param");
    DIR *d = opendir(param_dir);
    if (d == NULL)
        hapsim_die_reason("internal-error", "opendir %s: %s", param_dir, strerror(errno));
    struct dirent *ent;
    while ((ent = readdir(d)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0)
            continue;
        char *path = join_path(param_dir, ent->d_name);
        struct stat st;
        if (lstat(path, &st) == 0 && S_ISREG(st.st_mode) && chmod(path, 0600) != 0)
            hapsim_die_reason("internal-error", "chmod %s: %s", path, strerror(errno));
        free(path);
    }
    closedir(d);
    free(param_dir);
}

typedef struct {
    char *key;
    char *value;
} Pair;

typedef struct {
    Pair *items;
    size_t len;
    size_t cap;
} ParamMap;

static void param_set(ParamMap *map, const char *key, const char *value)
{
    for (size_t i = 0; i < map->len; i++) {
        if (strcmp(map->items[i].key, key) == 0) {
            free(map->items[i].value);
            map->items[i].value = xstrdup(value);
            return;
        }
    }
    if (map->len == map->cap) {
        map->cap = map->cap ? map->cap * 2 : 64;
        map->items = realloc(map->items, map->cap * sizeof(*map->items));
        if (map->items == NULL)
            hapsim_die_reason("internal-error", "out of memory");
    }
    map->items[map->len].key = xstrdup(key);
    map->items[map->len].value = xstrdup(value);
    map->len++;
}

static void param_free(ParamMap *map)
{
    for (size_t i = 0; i < map->len; i++) {
        free(map->items[i].key);
        free(map->items[i].value);
    }
    free(map->items);
    memset(map, 0, sizeof(*map));
}

/* A persist.para value may override user-facing keys, but not the derived
 * const.* facts or the read-only ro.* namespace.  `const.product.model` and
 * `const.product.devicetype` are the two derived product keys the owner ruled
 * overridable; every other const.* stays read-only. */
static int param_reserved(const char *key)
{
    if (strncmp(key, "ro.", 3) == 0)
        return 1;
    if (strncmp(key, "const.", 6) != 0)
        return 0;
    return strcmp(key, "const.product.model") != 0 &&
           strcmp(key, "const.product.devicetype") != 0;
}

/* Parse "key=value" lines from one file into the map.  Missing files are a
 * warning, not an error: a dev sysroot may not ship every param file.
 * `persist_layer` enables the reserved-key rule for persist.para. */
static void param_load_file_layer(ParamMap *map, const char *path, int persist_layer)
{
    FILE *fp = fopen(path, "r");
    if (fp == NULL) {
        note("engine: warning: param_file %s: %s\n", path, strerror(errno));
        return;
    }
    /* P6-F limits: a param file (including a user-maintained persist.para) is
     * untrusted.  Reject an oversized regular file before getline() allocates
     * for it; the byte/line counters below also cover streamed input. */
    struct stat st;
    if (fstat(fileno(fp), &st) == 0 && S_ISREG(st.st_mode) &&
        (unsigned long long)st.st_size > HAPSIM_PARAM_MAX_FILE_BYTES) {
        fclose(fp);
        hapsim_die_reason("param-too-large",
                          "%s: file size %lld exceeds the limit of %u bytes",
                          path, (long long)st.st_size,
                          HAPSIM_PARAM_MAX_FILE_BYTES);
    }
    char *line = NULL;
    size_t cap = 0;
    ssize_t n;
    unsigned long long total = 0;
    size_t lineno = 0;
    while ((n = getline(&line, &cap, fp)) >= 0) {
        total += (unsigned long long)n;
        if (total > HAPSIM_PARAM_MAX_FILE_BYTES) {
            free(line);
            fclose(fp);
            hapsim_die_reason("param-too-large",
                              "%s: file exceeds the limit of %u bytes", path,
                              HAPSIM_PARAM_MAX_FILE_BYTES);
        }
        lineno++;
        if (lineno > HAPSIM_PARAM_MAX_LINES) {
            free(line);
            fclose(fp);
            hapsim_die_reason("param-too-many-lines",
                              "%s: %zu lines exceed the limit of %u", path,
                              lineno, HAPSIM_PARAM_MAX_LINES);
        }
        while (n > 0 && (line[n - 1] == '\n' || line[n - 1] == '\r'))
            line[--n] = '\0';
        if ((size_t)n > HAPSIM_PARAM_MAX_LINE_BYTES) {
            free(line);
            fclose(fp);
            hapsim_die_reason("param-line-too-long",
                              "%s:%zu: line length %zu exceeds the limit of "
                              "%u bytes",
                              path, lineno, (size_t)n,
                              HAPSIM_PARAM_MAX_LINE_BYTES);
        }
        char *text = line;
        while (*text && isspace((unsigned char)*text))
            text++;
        if (*text == '\0' || *text == '#')
            continue;
        char *eq = strchr(text, '=');
        if (eq == NULL) {
            note("engine: warning: %s: ignoring '%s' (no '=')\n", path, text);
            continue;
        }
        *eq = '\0';
        char *key = text;
        char *end = key + strlen(key);
        while (end > key && isspace((unsigned char)end[-1]))
            *--end = '\0';
        char *value = eq + 1;
        while (*value && isspace((unsigned char)*value))
            value++;
        if (*key) {
            if (persist_layer && param_reserved(key)) {
                note(
                        "engine: warning: reserved param %s ignored "
                        "(persist.para cannot override a derived or read-only key)\n",
                        key);
                continue;
            }
            param_set(map, key, value);
        }
    }
    free(line);
    fclose(fp);
}

static void param_load_file(ParamMap *map, const char *path)
{
    param_load_file_layer(map, path, 0);
}

/* `key=value` from a launcher.conf `param` entry. */
static void param_from_conf(ParamMap *map, const char *pair)
{
    char *copy = xstrdup(pair);
    char *eq = strchr(copy, '=');
    if (eq == NULL) {
        note("engine: warning: ignoring param '%s' (no '=')\n", pair);
        free(copy);
        return;
    }
    *eq = '\0';
    if (*copy)
        param_set(map, copy, eq + 1);
    free(copy);
}

/* ------------------------------------------------------------------ */
/* instance tree and lock                                             */

static void validate_instance(const char *instance)
{
    size_t len = strlen(instance);
    if (len == 0 || len > 64 || strcmp(instance, ".") == 0 || strcmp(instance, "..") == 0)
        hapsim_die_reason("config-error", "instance: invalid name '%s'", instance);
    for (const char *p = instance; *p; p++) {
        if (!(isalnum((unsigned char)*p) || *p == '.' || *p == '_' || *p == '-'))
            hapsim_die_reason("config-error", "instance: invalid character '%c' in '%s'", *p,
                              instance);
    }
}

/* Atomic instance lock: an advisory flock held for the process lifetime.
 * The fd is deliberately never closed; the kernel drops the lock when the
 * process exits, so a crashed engine cannot leave a stale lock behind. */
static void acquire_lock(const char *dir)
{
    char *path = join_path(dir, ".lock");
    int fd = open(path, O_RDWR | O_CREAT | O_CLOEXEC, 0600);
    if (fd < 0)
        hapsim_die_reason("internal-error", "cannot open %s: %s", path, strerror(errno));
    /* Tighten a lock file created by an older build. */
    if (fchmod(fd, 0600) != 0)
        hapsim_die_reason("internal-error", "cannot chmod %s: %s", path, strerror(errno));
    if (flock(fd, LOCK_EX | LOCK_NB) != 0) {
        if (errno == EWOULDBLOCK || errno == EAGAIN) {
            char buf[64];
            ssize_t n = pread(fd, buf, sizeof(buf) - 1, 0);
            long pid = 0;
            if (n > 0) {
                buf[n] = '\0';
                pid = strtol(buf, NULL, 10);
            }
            if (pid > 0)
                hapsim_die_reason("instance-locked",
                                  "instance '%s' is already running (pid %ld)", g_instance,
                                  pid);
            hapsim_die_reason("instance-locked", "instance '%s' is already running",
                              g_instance);
        }
        hapsim_die_reason("internal-error", "flock %s: %s", path, strerror(errno));
    }
    if (ftruncate(fd, 0) != 0)
        hapsim_die_reason("internal-error", "cannot truncate %s: %s", path, strerror(errno));
    char line[32];
    int len = snprintf(line, sizeof(line), "%ld\n", (long)getpid());
    ssize_t wrote = len < 0 ? -1 : write(fd, line, (size_t)len);
    if (wrote != (ssize_t)len)
        hapsim_die_reason("internal-error", "cannot write %s: %s", path, strerror(errno));
    free(path);
}

/* Create the control socket for a future control loop (P7).
 *
 * Liveness is the instance flock, not this socket: create_instance() calls
 * this only after acquire_lock(), so no other engine can own the instance and
 * any file already at the path is necessarily stale.  We unlink it instead of
 * probing it with connect(), and we never accept connections yet. */
static int bind_control_socket(const char *dir)
{
    char *path = join_path(dir, "control.sock");
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    if (strlen(path) >= sizeof(addr.sun_path))
        hapsim_die_reason("socket-error", "control.sock path is too long: %s", path);
    strcpy(addr.sun_path, path);

    if (unlink(path) != 0 && errno != ENOENT)
        hapsim_die_reason("socket-error", "unlink %s: %s", path, strerror(errno));

    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0)
        hapsim_die_reason("socket-error", "socket: %s", strerror(errno));
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0)
        hapsim_die_reason("socket-error", "bind %s: %s", path, strerror(errno));
    /* The control socket is user-private, like the instance directory. */
    if (chmod(path, 0600) != 0)
        hapsim_die_reason("internal-error", "chmod %s: %s", path, strerror(errno));
    free(path);
    return fd;
}

/* "Permission denied" -> "permission-denied": the fd 3 line is split on
 * whitespace, so a strerror() string cannot travel in it verbatim. */
static void errno_token(int err, char *buf, size_t cap)
{
    const char *msg = strerror(err);
    size_t off = 0;
    if (cap == 0)
        return;
    for (size_t i = 0; msg[i] != '\0' && off + 1 < cap; i++) {
        unsigned char c = (unsigned char)msg[i];
        if (isalnum(c)) {
            buf[off++] = (char)tolower(c);
        } else if (off > 0 && buf[off - 1] != '-') {
            buf[off++] = '-';
        }
    }
    while (off > 0 && buf[off - 1] == '-')
        off--;
    buf[off] = '\0';
    if (buf[0] == '\0')
        snprintf(buf, cap, "error");
}

/* Remove a file or directory tree.  Missing paths are fine.  Returns 0 when
 * the whole subtree is gone, otherwise the first errno that blocked it and
 * sets *failed_path (malloc'ed) to the offending path.  Failures are returned,
 * not fatal: --fresh reports them subtree by subtree. */
static int remove_tree(const char *path, char **failed_path)
{
    struct stat st;
    if (lstat(path, &st) != 0) {
        if (errno == ENOENT)
            return 0;
        int err = errno;
        *failed_path = xstrdup(path);
        return err;
    }
    if (!S_ISDIR(st.st_mode)) {
        if (unlink(path) != 0 && errno != ENOENT) {
            int err = errno;
            *failed_path = xstrdup(path);
            return err;
        }
        return 0;
    }
    DIR *d = opendir(path);
    if (d == NULL) {
        int err = errno;
        *failed_path = xstrdup(path);
        return err;
    }
    struct dirent *ent;
    while ((ent = readdir(d)) != NULL) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0)
            continue;
        char *child = join_path(path, ent->d_name);
        int err = remove_tree(child, failed_path);
        free(child);
        if (err != 0) {
            closedir(d);
            return err;
        }
    }
    closedir(d);
    if (rmdir(path) != 0 && errno != ENOENT) {
        int err = errno;
        *failed_path = xstrdup(path);
        return err;
    }
    return 0;
}

/* --fresh: clear application data only; bundles, the param store and the
 * instance lock/socket machinery survive.  Call only while holding the lock.
 *
 * Not atomic (DESIGN §18.1 item 15): every subtree is attempted and reported
 * independently.  The criterion is the filesystem, not remove_tree's first
 * error: a subtree counts as deleted only when it is verifiably gone; a
 * partial delete (even a mostly-successful one) stays in `remaining`.  Returns
 * 0 only when all three are gone. */
static int reset_app_data(const char *dir)
{
    int all_ok = 1;
    for (int i = 0; i < FRESH_SUBTREES; i++) {
        char *p = join_path(dir, g_fresh_names[i]);
        char *failed = NULL;
        int err = remove_tree(p, &failed);
        struct stat st;
        int ok;
        if (lstat(p, &st) != 0) {
            ok = (errno == ENOENT);
            if (!ok && err == 0)
                err = errno;
        } else {
            ok = 0;
        }
        g_fresh.ok[i] = ok;
        if (ok) {
            free(failed);
            free(p);
            continue;
        }
        all_ok = 0;
        if (err == 0) {
            snprintf(g_fresh.detail[i], sizeof(g_fresh.detail[i]), "still-present");
        } else {
            errno_token(err, g_fresh.detail[i], sizeof(g_fresh.detail[i]));
        }
        note("engine: fresh-partial: remaining %s: %s (%s)\n",
                g_fresh_names[i], failed != NULL ? failed : p, g_fresh.detail[i]);
        free(failed);
        free(p);
    }
    if (!all_ok) {
        char deleted[128];
        g_fresh.attempted = 1;
        fresh_list(deleted, sizeof(deleted), 1);
        note("engine: fresh-partial: deleted %s\n", deleted);
        note("engine: fresh-partial: bootstrap not started\n");
    }
    return all_ok ? 0 : 1;
}

/* Merge the parameter layers in DESIGN §7.10 order into `params`:
 * system.para -> hapsim.para (both `param_file` entries, in conf order) ->
 * launcher.conf `param` -> persist.para.  persist.para is applied last so a
 * value the user explicitly set always wins.  It is never written back: the
 * merged, derived set must not masquerade as user state.
 *
 * Read-only, so --check can use it to print the merged table without touching
 * the instance. */
static void seed_params(ParamMap *params, const HapsimConf *conf,
                        const char *instance_dir)
{
    for (size_t i = 0; i < conf->len; i++) {
        if (strcmp(conf->items[i].key, "param_file") != 0)
            continue;
        char *p = conf_subst(conf, "param_file", conf->items[i].value);
        param_load_file(params, p);
        free(p);
    }
    for (size_t i = 0; i < conf->len; i++) {
        if (strcmp(conf->items[i].key, "param") != 0)
            continue;
        param_from_conf(params, conf->items[i].value);
    }

    char *persist = join_path(instance_dir, "data/param/persist.para");
    if (access(persist, F_OK) == 0)
        param_load_file_layer(params, persist, 1);
    free(persist);
}

static void create_instance(const char *root, const char *instance, ParamMap *params,
                            const HapsimConf *conf, int fresh)
{
    /* Deep defence: the CLI owns the dedicated-data-root contract, but never
     * follow a symlinked run/ or instance dir into a shared directory.  Check
     * run/ *before* creating anything below it.  The engine also never chmods
     * an existing run/ or data root: only directories it creates stay
     * user-private (the instance dir below is the documented exception: it is
     * a hapsim sandbox, not a user directory). */
    struct stat st;
    if (lstat(root, &st) == 0) {
        if (!S_ISDIR(st.st_mode))
            hapsim_die_reason("data-root-not-dedicated",
                              "%s is not a real directory", root);
    } else if (errno != ENOENT) {
        hapsim_die_reason("internal-error", "lstat %s: %s", root, strerror(errno));
    }
    char *rel = join_path(root, instance);
    mkdir_p_mode(rel, 0700);
    if (lstat(rel, &st) != 0 || !S_ISDIR(st.st_mode))
        hapsim_die_reason("data-root-not-dedicated",
                          "%s is not a real directory", rel);
    /* Resolve once so the sdcard symlink target stays absolute even when the
     * conf's instance_root (or --data-root) was relative. */
    char *dir = absolute_path(rel);
    free(rel);
    /* Remembered for a failure event emitted after the tree exists. */
    g_instance_dir = xstrdup(dir);
    /* The sandbox is user-private (0700); a pre-existing 0755 instance dir is
     * tightened (see the exception above). */
    if (chmod(dir, 0700) != 0)
        hapsim_die_reason("internal-error", "chmod %s: %s", dir, strerror(errno));

    /* Lock before touching any app data: --fresh must never delete a live
     * instance's data.  The lock fd lives for the process lifetime. */
    acquire_lock(dir);
    /* A partially failed reset must not start anything: the tree may be half
     * deleted, so report deleted/remaining and refuse the bootstrap. */
    if (fresh && reset_app_data(dir) != 0)
        status_fail("fresh-partial", 2);

    static const char *subdirs[] = {
        "cache", "files", "data/param", "data/app", "data/bundles",
        "data/storage/el1/bundle", "data/storage/el2/base",
        "storage/emulated/0", "mnt/expand",
    };
    for (size_t i = 0; i < sizeof(subdirs) / sizeof(subdirs[0]); i++) {
        char *p = join_path(dir, subdirs[i]);
        mkdir_p_mode(p, 0700);
        free(p);
    }

    /* sdcard -> /abs/instance/storage/emulated/0, like a device. */
    char *sdcard = join_path(dir, "sdcard");
    char *emulated = join_path(dir, "storage/emulated/0");
    if (symlink(emulated, sdcard) != 0 && errno != EEXIST)
        note("engine: warning: symlink %s: %s\n", sdcard, strerror(errno));
    free(sdcard);
    free(emulated);

    tighten_param_files(dir);

    seed_params(params, conf, dir);

    int sock = bind_control_socket(dir);
    (void)sock; /* P3 keeps the socket open for the process lifetime. */
    free(dir);
}

static void print_params(const ParamMap *params)
{
    for (size_t i = 0; i < params->len; i++)
        note("engine: param %s=%s\n", params->items[i].key,
                params->items[i].value);
}


/* ------------------------------------------------------------------ */
/* argv                                                               */

typedef struct {
    /* `flag` keeps the argv spelling ("--ps" ...) so the Bootstrap argv is a
     * verbatim replay, never a rebuilt string. */
    const char *flag;
    const char *key;
    const char *value;
} WantArg;

typedef struct {
    const char *conf;
    const char *instance;
    const char *bundle;
    const char *module;
    const char *ability;
    const char *hap;
    int headless;
    int fresh;
    int check;
    WantArg *want;
    size_t want_len;
    size_t want_cap;
} Options;

static void usage(const char *argv0)
{
    /* argv[0] is caller-controlled; keep the help text multi-line but make
     * the interpolated program name line-safe so it cannot append a fake
     * event line after the usage block. */
    char safe0[256];
    hapsim_line_safe_copy(argv0, strlen(argv0), safe0, sizeof(safe0));
    fprintf(stderr,
            "usage: %s <launcher.conf> [--instance NAME] [--bundle NAME]\n"
            "       [--module NAME] [--ability NAME] [--hap FILE] [--headless]\n"
            "       [--fresh] [--check] [--ps/--pi/--pb/--psn/--pp KEY VALUE]\n",
            safe0);
    status_fail("usage-error", 2);
}

static void want_push(Options *opt, const char *flag, const char *key,
                      const char *value)
{
    if (opt->want_len == opt->want_cap) {
        opt->want_cap = opt->want_cap ? opt->want_cap * 2 : 8;
        opt->want = realloc(opt->want, opt->want_cap * sizeof(*opt->want));
        if (opt->want == NULL)
            hapsim_die_reason("internal-error", "out of memory");
    }
    opt->want[opt->want_len].flag = flag;
    opt->want[opt->want_len].key = key;
    opt->want[opt->want_len].value = value;
    opt->want_len++;
}

static void parse_args(int argc, char **argv, Options *opt)
{
    memset(opt, 0, sizeof(*opt));
    for (int i = 1; i < argc; i++) {
        const char *a = argv[i];
        if (strcmp(a, "--help") == 0 || strcmp(a, "-h") == 0) {
            usage(argv[0]);
        } else if (strcmp(a, "--instance") == 0 && i + 1 < argc) {
            opt->instance = argv[++i];
        } else if (strcmp(a, "--bundle") == 0 && i + 1 < argc) {
            opt->bundle = argv[++i];
        } else if (strcmp(a, "--module") == 0 && i + 1 < argc) {
            opt->module = argv[++i];
        } else if (strcmp(a, "--ability") == 0 && i + 1 < argc) {
            opt->ability = argv[++i];
        } else if (strcmp(a, "--hap") == 0 && i + 1 < argc) {
            opt->hap = argv[++i];
        } else if (strcmp(a, "--headless") == 0) {
            opt->headless = 1;
        } else if (strcmp(a, "--fresh") == 0 || strcmp(a, "--reset") == 0) {
            opt->fresh = 1;
        } else if (strcmp(a, "--check") == 0) {
            opt->check = 1;
        } else if ((strcmp(a, "--ps") == 0 || strcmp(a, "--pi") == 0 ||
                    strcmp(a, "--pb") == 0 || strcmp(a, "--psn") == 0 ||
                    strcmp(a, "--pp") == 0) &&
                   i + 2 < argc) {
            note("engine: want %s %s %s\n", a + 2, argv[i + 1], argv[i + 2]);
            want_push(opt, a, argv[i + 1], argv[i + 2]);
            i += 2;
        } else if (a[0] == '-') {
            note("engine: unknown option '%s'\n", a);
            usage(argv[0]);
        } else if (opt->conf == NULL) {
            opt->conf = a;
        } else {
            note("engine: unexpected argument '%s'\n", a);
            usage(argv[0]);
        }
    }
    if (opt->conf == NULL)
        usage(argv[0]);
}

/* P5-D1 frame size "WxH": decimal, 1..HAPSIM_FRAME_MAX_DIM each, and
 * W*H <= HAPSIM_FRAME_MAX_PIXELS (8 MiB RGBA8).  Returns 0 on success. */
static int parse_frame_size(const char *text, int *w, int *h)
{
    if (text == NULL || text[0] == '\0')
        return -1;
    char *end = NULL;
    errno = 0;
    long a = strtol(text, &end, 10);
    if (end == text || errno != 0 || *end != 'x')
        return -1;
    const char *second = end + 1;
    errno = 0;
    long b = strtol(second, &end, 10);
    if (end == second || errno != 0 || *end != '\0')
        return -1;
    if (a < 1 || a > HAPSIM_FRAME_MAX_DIM || b < 1 || b > HAPSIM_FRAME_MAX_DIM)
        return -1;
    if ((unsigned long)a * (unsigned long)b > HAPSIM_FRAME_MAX_PIXELS)
        return -1;
    *w = (int)a;
    *h = (int)b;
    return 0;
}

/* P8-E: the bundle and module names are spliced into the mock ohm URLs
 * (@bundle:<bundle>/<module>/ets/mocks/...), so only the characters the
 * runtime's own record names use are accepted.  An empty/invalid name is a
 * config error, never a silently mangled URL. */
static int entry_name_ok(const char *name)
{
    if (name == NULL || name[0] == '\0' || strlen(name) > 200)
        return 0;
    for (const char *p = name; *p != '\0'; p++) {
        char c = *p;
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-';
        if (!ok)
            return 0;
    }
    return 1;
}

#ifndef HAPSIM_NO_RUNTIME
/* Build the argv handed to com.hapsim.Bootstrap.main(args) (DESIGN Step 6).
 *
 * Every element is a pointer into launcher.conf or the engine's own argv:
 * nothing is concatenated, escaped or reordered.  `--` is always present, even
 * when there are no want triples, and an absent module/ability is represented
 * exactly as the contract says (empty string for module, the pair omitted for
 * ability). */
static const char **build_bootstrap_argv(const Options *opt, const char *bundle,
                                         const char *instance, const char *module,
                                         int arkui, int frame_on,
                                         const char *frame_size_text,
                                         int *out_argc)
{
    size_t n = 6 + 3 * opt->want_len;
    if (opt->ability != NULL)
        n += 2;
    if (opt->headless)
        n += 1;
    /* P5-D0: only present when the conf carries an arkui page, so the default
     * argv (and every selftest trace) is unchanged. */
    if (arkui)
        n += 1;
    /* P5-D1: the facade needs the requested frame size to lay out the draw
     * list.  The value is a conf string pointer, never concatenated. */
    if (frame_on)
        n += 2;
    const char **list = malloc(n * sizeof(*list));
    if (list == NULL)
        hapsim_die_reason("internal-error", "out of memory");
    size_t i = 0;
    list[i++] = bundle;
    list[i++] = "--instance";
    list[i++] = instance;
    list[i++] = "--module";
    list[i++] = module;
    if (opt->ability != NULL) {
        list[i++] = "--ability";
        list[i++] = opt->ability;
    }
    if (opt->headless)
        list[i++] = "--headless";
    if (arkui)
        list[i++] = "--hapsim-arkui";
    if (frame_on) {
        list[i++] = "--hapsim-frame-size";
        list[i++] = frame_size_text;
    }
    list[i++] = "--";
    for (size_t k = 0; k < opt->want_len; k++) {
        list[i++] = opt->want[k].flag;
        list[i++] = opt->want[k].key;
        list[i++] = opt->want[k].value;
    }
    *out_argc = (int)i;
    return list;
}

/* The single place that emits the post-bootstrap success event.
 *
 * Owner decision pending (A/B/C): plan A is implemented now — no new token,
 * `HAPSIM-BOOTSTRAP-OK` plus fd 3 `reason=ok` IS the success event and
 * `appStarted` stays false (the application does not start until P5's
 * AppRunner).  If B (`HAPSIM-APP-STARTED`, appStarted=false) or C
 * (appStarted=true) is chosen, only this function and the docs/tests change. */
static void emit_bootstrap_success(const char *instance, const char *dir,
                                   size_t params, const char *abc, int verified)
{
    HapsimEventValues ev = {0};
    printf("HAPSIM-ENGINE-READY instance=%s dir=%s params=%zu runtime=arkvm "
           "appStarted=false bootstrapOnly=true\n",
           hapsim_event_value(&ev, instance),
           hapsim_event_value(&ev, dir), params);
    if (verified)
        printf("HAPSIM-BOOTSTRAP-OK instance=%s abc=%s\n",
               hapsim_event_value(&ev, instance),
               hapsim_event_value(&ev, abc));
}

/* P8-C entry success.  Deliberately not BOOTSTRAP-OK: bootstrap.js never ran
 * and appStarted is false, but bootstrapOnly is false too (no bootstrap
 * module/export started).  HAPSIM-ENTRY-OK names the exact ohm URL and the
 * extracted abc the engine actually executed. */
static void emit_entry_success(const char *instance, const char *dir,
                               size_t params, const char *abc,
                               const char *ohm)
{
    HapsimEventValues ev = {0};
    printf("HAPSIM-ENGINE-READY instance=%s dir=%s params=%zu runtime=arkvm "
           "appStarted=false bootstrapOnly=false\n",
           hapsim_event_value(&ev, instance),
           hapsim_event_value(&ev, dir), params);
    printf("HAPSIM-ENTRY-OK instance=%s ohm=%s abc=%s\n",
           hapsim_event_value(&ev, instance), hapsim_event_value(&ev, ohm),
           hapsim_event_value(&ev, abc));
}

/* P5-B: a forwarded shim entry that could not reach the real library writes a
 * status file (HAPSIM_SHIM_STATUS, per instance).  It is a process-level fact,
 * not a legitimate zero result, so the engine maps it to the existing
 * `symbols` runtime-init failure and exit 3 (DESIGN §7.3.2 acceptance 3).
 *
 * "Absent" and "unreadable/not a regular file" are different: an absent file
 * (or an empty one the launcher pre-created) means no failure, while a path
 * that exists but cannot be read as a regular file is itself a failure.  The
 * launcher strips/creates the channel and removes a stale file, but a path
 * swapped afterwards must still fail closed.  The variable only counts when
 * launch actually injected shims (HAPSIM_SHIM_DIR is set with it), so a stray
 * HAPSIM_SHIM_STATUS alone cannot force exit 3. */
typedef enum {
    SHIM_STATUS_ABSENT = 0, /* no channel / file does not exist: no failure */
    SHIM_STATUS_OK,         /* empty, or a line that is not our failure marker */
    SHIM_STATUS_FAIL,       /* HAPSIM-SHIM-REAL-FAIL */
    SHIM_STATUS_ERROR       /* exists but unreadable or not a regular file */
} ShimStatus;

static ShimStatus shim_status_read(char *line, size_t line_size, int *err)
{
    if (err != NULL)
        *err = 0;
    line[0] = '\0';
    const char *shim_dir = getenv("HAPSIM_SHIM_DIR");
    if (shim_dir == NULL || shim_dir[0] == '\0')
        return SHIM_STATUS_ABSENT;
    const char *path = getenv("HAPSIM_SHIM_STATUS");
    if (path == NULL || path[0] == '\0')
        return SHIM_STATUS_ABSENT;
    /* open + fstat, never fopen: O_NOFOLLOW refuses a planted symlink and the
     * S_ISREG check refuses a directory/FIFO without blocking on it. */
    int fd = open(path, O_RDONLY | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK);
    if (fd < 0) {
        if (errno == ENOENT)
            return SHIM_STATUS_ABSENT;
        if (err != NULL)
            *err = errno;
        return SHIM_STATUS_ERROR;
    }
    struct stat st;
    errno = 0;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) {
        if (err != NULL)
            *err = (errno != 0) ? errno : EINVAL;
        close(fd);
        return SHIM_STATUS_ERROR;
    }
    ssize_t n = read(fd, line, line_size - 1);
    close(fd);
    if (n < 0) {
        if (err != NULL)
            *err = errno;
        line[0] = '\0';
        return SHIM_STATUS_ERROR;
    }
    line[n] = '\0';
    if (n == 0)
        return SHIM_STATUS_OK; /* pre-created empty file: no failure */
    if (strncmp(line, "HAPSIM-SHIM-REAL-FAIL", 21) == 0)
        return SHIM_STATUS_FAIL;
    /* Non-empty but not our marker: do not trust a half-written/foreign file. */
    return SHIM_STATUS_ERROR;
}

static void runtime_result_fields(HapsimRuntimeResult result, const char **reason,
                                  int *code)
{
    switch (result) {
    case HAPSIM_RUNTIME_OK:
        *reason = "ok";
        *code = 0;
        break;
    case HAPSIM_RUNTIME_UNVERIFIED:
        *reason = "bootstrap-unverified";
        *code = 0;
        break;
    case HAPSIM_RUNTIME_BOOTSTRAP_FAILED:
        *reason = "bootstrap-failed";
        *code = 1;
        break;
    case HAPSIM_RUNTIME_ENTRY_MISSING:
        *reason = "bootstrap-entry-missing";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_LIB:
        *reason = "runtime-lib";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_SYMBOLS:
        *reason = "symbols";
        *code = 3;
        break;
    case HAPSIM_RUNTIME_JSVM:
        *reason = "jsvm-create";
        *code = 3;
        break;
    case HAPSIM_RUNTIME_ABC_MISSING:
        *reason = "abc-missing";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ABC_INVALID:
        *reason = "abc-invalid";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ETSSTDLIB:
        *reason = "etsstdlib-unloadable";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ARKUI_ENTRY_MISSING:
        *reason = "arkui-page-entry-missing";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ARKUI_PAGE_FAILED:
        *reason = "arkui-page-failed";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_FRAME_SINK_OPEN_FAILED:
        *reason = "frame-sink-open-failed";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_FRAME_SIZE_INVALID:
        *reason = "frame-size-invalid";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_FRAME_RASTER_FAILED:
        *reason = "raster-failed";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_FRAME_PNG_ENCODE_FAILED:
        *reason = "png-encode-failed";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_WM_CREATE_FAILED:
        *reason = "wm-create-failed";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_WM_SHOW_FAILED:
        *reason = "wm-show-failed";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_WM_SURFACE_UNAVAILABLE:
        *reason = "surface-unavailable";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_WM_DESTROY_FAILED:
        *reason = "wm-destroy-failed";
        *code = 2;
        break;
    /* P8-C entry mode.  ENTRY_OK reuses the internal "ok" token so the fd 3
     * status line keeps its schema; the launcher's success branch emits the
     * ENTRY-OK event instead of BOOTSTRAP-OK. */
    case HAPSIM_RUNTIME_ENTRY_OK:
        *reason = "ok";
        *code = 0;
        break;
    case HAPSIM_RUNTIME_ENTRY_PRELOAD_MISSING:
        *reason = "entry-preload-missing";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ENTRY_PRELOAD_INVALID:
        *reason = "entry-preload-invalid";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ENTRY_PRELOAD_FAILED:
        *reason = "entry-preload-failed";
        *code = 1;
        break;
    case HAPSIM_RUNTIME_ENTRY_RECORD_MISSING:
        *reason = "entry-record-missing";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ENTRY_MODULE_FAILED:
        *reason = "entry-module-failed";
        *code = 1;
        break;
    case HAPSIM_RUNTIME_ENTRY_MOCKS_MISSING:
        *reason = "entry-mocks-missing";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ENTRY_MOCKS_INVALID:
        *reason = "entry-mocks-invalid";
        *code = 2;
        break;
    case HAPSIM_RUNTIME_ENTRY_MOCKS_FAILED:
        *reason = "entry-mocks-failed";
        *code = 1;
        break;
    case HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED:
        *reason = "entry-chain-failed";
        *code = 1;
        break;
    default:
        *reason = "internal-error";
        *code = 2;
        break;
    }
}

/* Preflight for the P5-D0 page abc: only the 5-byte panda magic.  Anything
 * else is rejected before the runtime sees it, so a bad page cannot reach
 * libpandafile (which aborts on some bad files). */
static int has_panda_magic(const char *path)
{
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0)
        return 0;
    unsigned char magic[5];
    ssize_t n = read(fd, magic, sizeof magic);
    close(fd);
    return n == (ssize_t)sizeof magic && memcmp(magic, "PANDA", 5) == 0;
}

/* Decode one ULEB128 integer.  Panda string tags are uint32 (StringItem
 * caps the length at 0x7fffffff), so a truncated value or one that needs
 * more than five bytes is not a tag.  Returns the bytes consumed, or 0. */
static size_t uleb128_decode(const unsigned char *buf, size_t avail,
                             unsigned long long *out)
{
    unsigned long long value = 0;
    size_t i;
    for (i = 0; i < avail && i < 5; i++) {
        unsigned char byte = buf[i];
        value |= (unsigned long long)(byte & 0x7f) << (7 * i);
        if ((byte & 0x80) == 0) {
            if (value > 0xffffffffULL)
                return 0;
            *out = value;
            return i + 1;
        }
    }
    return 0;
}

/* Decode one UTF-8 scalar value at *pos, rejecting malformed, overlong,
 * surrogate and out-of-range forms.  Returns 0 instead of guessing. */
static int utf8_decode_one(const unsigned char *s, size_t len, size_t *pos,
                           unsigned int *cp)
{
    size_t i = *pos;
    unsigned char c = s[i];
    size_t need;
    unsigned int value;

    if (c < 0x80) {
        *cp = c;
        *pos = i + 1;
        return 1;
    }
    if ((c & 0xe0) == 0xc0) {
        value = c & 0x1f;
        need = 1;
    } else if ((c & 0xf0) == 0xe0) {
        value = c & 0x0f;
        need = 2;
    } else if ((c & 0xf8) == 0xf0) {
        value = c & 0x07;
        need = 3;
    } else {
        return 0;
    }
    if (i + need >= len)
        return 0;
    for (size_t k = 1; k <= need; k++) {
        unsigned char cc = s[i + k];
        if ((cc & 0xc0) != 0x80)
            return 0;
        value = (value << 6) | (cc & 0x3f);
    }
    if ((need == 1 && value < 0x80) || (need == 2 && value < 0x800) ||
        (need == 3 && value < 0x10000) || value > 0x10ffff ||
        (value >= 0xd800 && value <= 0xdfff))
        return 0;
    *cp = value;
    *pos = i + need + 1;
    return 1;
}

/* Append one code point in MUTF-8, the encoding panda's StringItem writes.
 * Supplementary characters become a CESU-8 surrogate pair (6 bytes), not the
 * 4-byte UTF-8 form. */
static size_t mutf8_put(unsigned char *out, size_t o, unsigned int cp)
{
    if (cp < 0x80) {
        out[o++] = (unsigned char)cp;
    } else if (cp < 0x800) {
        out[o++] = (unsigned char)(0xc0 | (cp >> 6));
        out[o++] = (unsigned char)(0x80 | (cp & 0x3f));
    } else if (cp < 0x10000) {
        out[o++] = (unsigned char)(0xe0 | (cp >> 12));
        out[o++] = (unsigned char)(0x80 | ((cp >> 6) & 0x3f));
        out[o++] = (unsigned char)(0x80 | (cp & 0x3f));
    } else {
        unsigned int v = cp - 0x10000;
        o = mutf8_put(out, o, 0xd800 + (v >> 10));
        o = mutf8_put(out, o, 0xdc00 + (v & 0x3ff));
    }
    return o;
}

/* Convert a UTF-8 export name into the panda string-table form: MUTF-8
 * bytes, the UTF-16 code-unit length and the is_ascii flag.  Returns 0 on
 * malformed UTF-8 or when the name does not fit `cap`. */
static int name_to_table(const char *name, unsigned char *out, size_t cap,
                         size_t *out_len, unsigned int *utf16_len, int *ascii)
{
    size_t n = strlen(name);
    size_t i = 0;
    size_t o = 0;

    *utf16_len = 0;
    *ascii = 1;
    while (i < n) {
        unsigned int cp;
        if (!utf8_decode_one((const unsigned char *)name, n, &i, &cp))
            return 0;
        if (o + 6 > cap)
            return 0;
        o = mutf8_put(out, o, cp);
        *utf16_len += cp >= 0x10000 ? 2 : 1;
        if (cp >= 0x80)
            *ascii = 0;
    }
    *out_len = o;
    return 1;
}

/* True when `name` is a whole panda string-table entry in the abc.  Panda
 * stores each string as ULEB128 tag = (utf16_length << 1) | is_ascii, then
 * the MUTF-8 bytes and a NUL (libpandafile StringItem::Write).  Matching the
 * tag, the exact bytes and the trailing NUL anchors the name on both sides.
 * A bare substring search (or only a right anchor) is a false-positive
 * machine: on the real hapsim-arkui.abc, "Render", "in" and "arkuiRend" all
 * occur inside arkuiRender/initialRender, so they printed a full successful
 * PAGE-OK even though the runtime's GetExportObjectFromOhmUrl had silently
 * fallen back to the first export.  ULEB128 covers names whose tag needs
 * more than one byte (UTF-16 length >= 64); non-ASCII names use is_ascii=0
 * and MUTF-8 (supplementary characters as CESU-8), handled above instead of
 * falling back to a substring.  The read is capped so a hostile file cannot
 * make the preflight read unbounded memory. */
static int file_has_export_name(const char *path, const char *name)
{
    size_t name_len = strlen(name);
    if (name_len == 0 || name_len > (SIZE_MAX - 8) / 2)
        return 0;
    size_t want_cap = name_len * 2 + 8;
    unsigned char *want = malloc(want_cap);
    if (want == NULL)
        return 0;
    size_t want_len = 0;
    unsigned int utf16_len = 0;
    int ascii = 0;
    if (!name_to_table(name, want, want_cap, &want_len, &utf16_len, &ascii)) {
        free(want);
        return 0;
    }
    unsigned long long tag = ((unsigned long long)utf16_len << 1) |
                             (unsigned long long)ascii;

    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        free(want);
        return 0;
    }
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) {
        close(fd);
        free(want);
        return 0;
    }
    const off_t cap = 64 * 1024 * 1024;
    if (st.st_size <= 0 || st.st_size > cap) {
        close(fd);
        free(want);
        return 0;
    }
    size_t size = (size_t)st.st_size;
    unsigned char *buf = malloc(size);
    if (buf == NULL) {
        close(fd);
        free(want);
        return 0;
    }
    size_t off = 0;
    int ok = 1;
    while (off < size) {
        ssize_t n = read(fd, buf + off, size - off);
        if (n < 0) {
            ok = 0;
            break;
        }
        if (n == 0)
            break;
        off += (size_t)n;
    }
    close(fd);
    int found = 0;
    if (ok) {
        for (size_t i = 0; i + 1 < off; i++) {
            unsigned long long value;
            size_t used = uleb128_decode(buf + i, off - i, &value);
            if (used == 0 || value != tag)
                continue;
            size_t p = i + used;
            if (p + want_len >= off)
                continue;
            if (memcmp(buf + p, want, want_len) == 0 && buf[p + want_len] == 0) {
                found = 1;
                break;
            }
        }
    }
    free(buf);
    free(want);
    return found;
}

/* Outcome of reading the build-time LOCAL_EXPORT export manifest.  The
 * manifest (arkts/page/build.sh writes <abc>.exports next to the abc) is the
 * only source of truth for "is this name an export": the panda string table
 * also contains every string literal and every property/method name, so a
 * string-table hit (initialRender, hello, ViewPU) does not prove an export.
 * The string table is kept only as a cross-check that the manifest and the
 * abc actually belong together. */
enum {
    MANIFEST_OK = 0,
    MANIFEST_UNREADABLE = -1,
    MANIFEST_PARSE = -2
};

static int manifest_space_byte(unsigned char c)
{
    return c == ' ' || c == '\t' || c == '\r' || c == '\n' || c == '\f' ||
           c == '\v';
}

/* Look `name` up in the manifest: one export_name per line, '#' comments and
 * blank lines ignored, CR and leading/trailing ASCII whitespace stripped, the
 * rest compared as raw UTF-8 bytes (no normalization).  Returns MANIFEST_OK
 * with *found set, MANIFEST_UNREADABLE when the path cannot be opened/read as
 * a regular file, or MANIFEST_PARSE when the file has no valid line (empty,
 * comments only, too large).  Fail-closed: the caller must never execute on a
 * manifest that did not answer. */
static int manifest_lookup(const char *path, const char *name, int *found)
{
    *found = 0;
    if (path == NULL || path[0] == '\0')
        return MANIFEST_UNREADABLE;
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0)
        return MANIFEST_UNREADABLE;
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) {
        close(fd);
        return MANIFEST_UNREADABLE;
    }
    const off_t cap = 1024 * 1024;
    if (st.st_size < 0 || st.st_size > cap) {
        close(fd);
        return MANIFEST_PARSE;
    }
    size_t size = (size_t)st.st_size;
    char *buf = malloc(size + 1);
    if (buf == NULL) {
        close(fd);
        return MANIFEST_PARSE;
    }
    size_t off = 0;
    while (off < size) {
        ssize_t n = read(fd, buf + off, size - off);
        if (n < 0) {
            free(buf);
            close(fd);
            return MANIFEST_PARSE;
        }
        if (n == 0)
            break;
        off += (size_t)n;
    }
    close(fd);
    buf[off] = '\0';
    size_t name_len = strlen(name);
    int valid_lines = 0;
    size_t i = 0;
    while (i < off) {
        size_t j = i;
        while (j < off && buf[j] != '\n')
            j++;
        size_t start = i;
        size_t end = j;
        while (start < end && manifest_space_byte((unsigned char)buf[start]))
            start++;
        while (end > start && manifest_space_byte((unsigned char)buf[end - 1]))
            end--;
        if (end > start && buf[start] != '#') {
            valid_lines++;
            if (end - start == name_len &&
                memcmp(buf + start, name, name_len) == 0) {
                *found = 1;
                free(buf);
                return MANIFEST_OK;
            }
        }
        i = j < off ? j + 1 : off;
    }
    free(buf);
    if (valid_lines == 0)
        return MANIFEST_PARSE;
    return MANIFEST_OK;
}
#endif /* HAPSIM_NO_RUNTIME */

int main(int argc, char **argv)
{
    /* The status channel and its atexit writer must exist before any exit
     * path, including usage() and hapsim_die(). */
    status_open();
    atexit(status_emit);

    /* Event stream is stdout and must flush per line for agents. */
    setvbuf(stdout, NULL, _IOLBF, 0);
    /* Every fatal path (usage, conf parse, lock, socket, ...) emits the fd 3
     * status line and START-FAILED event through the launcher hook. */
    conf_set_fail_hook(fail_hook);
    Options opt;
    parse_args(argc, argv, &opt);

    HapsimConf conf;
    conf_load(opt.conf, &conf);

    conf_require(&conf, "var.H");
    conf_require(&conf, "var.SYSROOT");
    conf_require(&conf, "ark_lib");
    conf_require(&conf, "ui_lib");
    conf_require(&conf, "ability_lib");
    conf_require(&conf, "bundle_lib");
    conf_require(&conf, "window_lib");
    conf_require(&conf, "samgr_lib");
    conf_require(&conf, "instance_root");
    conf_require(&conf, "instance");
    conf_require(&conf, "env");
    conf_require(&conf, "classpath_abc");
    conf_require(&conf, "main_module");
    conf_require(&conf, "main_function");
    conf_require(&conf, "param_file");
    conf_require(&conf, "param");

    const char *instance = conf_first(&conf, "instance");
    validate_instance(instance);
    g_instance = instance;
    if (conf_count(&conf, "instance") > 1)
        hapsim_die_reason("config-error", "instance is specified more than once");
    if (opt.instance != NULL && strcmp(opt.instance, instance) != 0)
        hapsim_die_reason("config-error",
                          "--instance '%s' does not match launcher.conf instance '%s'",
                          opt.instance, instance);
    const char *conf_bundle = conf_first(&conf, "bundle");
    if (opt.bundle != NULL && conf_bundle != NULL && strcmp(opt.bundle, conf_bundle) != 0)
        hapsim_die_reason("config-error",
                          "--bundle '%s' does not match launcher.conf bundle '%s'", opt.bundle,
                          conf_bundle);
    /* P4 resolves the entry keys for real: an empty value is as unusable as a
     * missing one.  conf_require above still owns the missing-key reason. */
    if (conf_first(&conf, "main_module")[0] == '\0')
        hapsim_die_reason("config-error", "main_module: must not be empty");
    if (conf_first(&conf, "main_function")[0] == '\0')
        hapsim_die_reason("config-error", "main_function: must not be empty");
    const char *conf_module = conf_first(&conf, "module");
#ifndef HAPSIM_NO_RUNTIME
    /* argv[0] is the bundle name, never the host HAP path.  opt->bundle and
     * the conf value were already proven equal above; the empty string keeps
     * the element contract (one element per slot) when neither exists. */
    const char *bundle_name =
        opt.bundle != NULL ? opt.bundle : (conf_bundle != NULL ? conf_bundle : "");
    const char *module_name =
        opt.module != NULL ? opt.module : (conf_module != NULL ? conf_module : "");
#else
    (void)conf_bundle;
    (void)conf_module;
#endif

    char *v;
    note("engine: mode %s\n", opt.check ? "config-check" : "launch");
    v = conf_join(&conf, "var.H", "");
    note("engine: var.H %s\n", v);
    free(v);
    v = conf_join(&conf, "var.SYSROOT", "");
    note("engine: var.SYSROOT %s\n", v);
    free(v);
    v = conf_join(&conf, "ark_lib", ":");
    note("engine: ark_lib %s\n", v);
    free(v);
    v = conf_join(&conf, "ui_lib", ":");
    note("engine: ui_lib %s\n", v);
    free(v);
    v = conf_join(&conf, "ability_lib", ":");
    note("engine: ability_lib %s\n", v);
    free(v);
    v = conf_join(&conf, "classpath_abc", "");
    note("engine: classpath_abc %s\n", v);
    free(v);
    /* Experimental, absent by default: the P5-D etsstdlib switch.  Printing
     * nothing when it is unset keeps the default engine output unchanged. */
    v = conf_join(&conf, "etsstdlib_abc", "");
    if (v[0] != '\0')
        note("engine: etsstdlib_abc %s\n", v);
    free(v);
    v = conf_join(&conf, "arkui_page_abc", "");
    if (v[0] != '\0')
        note("engine: arkui_page_abc %s\n", v);
    free(v);
    v = conf_join(&conf, "arkui_page_exports", "");
    if (v[0] != '\0')
        note("engine: arkui_page_exports %s\n", v);
    free(v);
    v = conf_join(&conf, "entry_ohm", "");
    if (v[0] != '\0')
        note("engine: entry_ohm %s\n", v);
    free(v);
    v = conf_join(&conf, "entry_preload_abc", "");
    if (v[0] != '\0')
        note("engine: entry_preload_abc %s\n", v);
    free(v);
    v = conf_join(&conf, "entry_mocks_abc", "");
    if (v[0] != '\0')
        note("engine: entry_mocks_abc %s\n", v);
    free(v);
    v = conf_join(&conf, "entry_chain", "");
    if (v[0] != '\0')
        note("engine: entry_chain %s\n", v);
    free(v);
    v = conf_join(&conf, "instance_root", "");
    note("engine: instance_root %s\n", v);
    free(v);
    note("engine: instance %s\n", instance);
    conf_print(&conf, "env");
    conf_print(&conf, "param_file");
    conf_print(&conf, "param");

    if (opt.check) {
        /* Observability without side effects: print the merged parameter table
         * to stderr so it never mixes into a machine-readable stdout stream.
         * Precedence (param_file < conf param < persist.para) stays testable
         * even though the engine no longer writes persist.para. */
        char *check_root = conf_join(&conf, "instance_root", "");
        char *check_dir = join_path(check_root, instance);
        ParamMap merged = {0};
        seed_params(&merged, &conf, check_dir);
        for (size_t i = 0; i < merged.len; i++)
            note("HAPSIM-ENGINE-PARAM %s=%s\n", merged.items[i].key,
                    merged.items[i].value);
        g_status.runtime = "none";
        g_status.reason = "config-check";
        HapsimEventValues ev = {0};
        printf("HAPSIM-ENGINE-CONFIG-OK conf=%s instance=%s params=%zu merged=%zu "
               "envs=%zu\n",
               hapsim_event_value(&ev, opt.conf),
               hapsim_event_value(&ev, instance), conf_count(&conf, "param"),
               merged.len, conf_count(&conf, "env"));
        param_free(&merged);
        free(check_dir);
        free(check_root);
        conf_free(&conf);
        return 0;
    }

    /* Instance tree + param seeding. */
    char *root = conf_join(&conf, "instance_root", "");
    char *instance_dir = join_path(root, instance);
    ParamMap params = {0};
    create_instance(root, instance, &params, &conf, opt.fresh);
    free(root);
    g_param_count = params.len;
    print_params(&params);

    /* P5: report the search order the loader actually received, after the conf
     * is parsed and before the runtime is dlopen'ed (DESIGN §7.3.2).  Emitted
     * only when launch injected a shim, so an off/no-shim run stays identical
     * to pre-P5 output. */
#ifndef HAPSIM_NO_RUNTIME
    hapsim_report_ldpath();
#endif

    /* The bootstrap is optional on the host build. */
    char *abc_path = conf_join(&conf, "classpath_abc", "");
    char *ark_lib = conf_join(&conf, "ark_lib", "");
    char *etsstdlib_abc = conf_join(&conf, "etsstdlib_abc", "");
    char *arkui_page_abc = conf_join(&conf, "arkui_page_abc", "");
    char *arkui_page_exports = conf_join(&conf, "arkui_page_exports", "");
    char *arkui_page_module = conf_join(&conf, "arkui_page_module", "");
    char *arkui_page_entry = conf_join(&conf, "arkui_page_entry", "");
    /* P8-C entry mode.  Absent by default; only `hapsim run --entry-ohm`
     * writes these keys. */
    char *entry_ohm = conf_join(&conf, "entry_ohm", "");
    char *entry_preload_abc = conf_join(&conf, "entry_preload_abc", "");
    /* P8-E kit mocks / chain.  Absent by default; only the matching CLI flags
     * write these keys, so the P8-C conf stays byte-identical. */
    char *entry_mocks_abc = conf_join(&conf, "entry_mocks_abc", "");
    char *entry_bundle = conf_join(&conf, "entry_bundle", "");
    char *entry_module = conf_join(&conf, "entry_module", "");
    char *entry_chain_text = conf_join(&conf, "entry_chain", "");
    int entry_chain = 0;
    int entry_on = entry_ohm[0] != '\0';
    /* P5-D1 software frame sink.  Absent by default; only --frame-out writes
     * these keys, and only together with --with-arkui. */
    char *frame_out = conf_join(&conf, "frame_out", "");
    char *frame_size = conf_join(&conf, "frame_size", "");
    char *frame_format = conf_join(&conf, "frame_format", "");
    char *frame_force_text = conf_join(&conf, "frame_force", "");
    int arkui_on = arkui_page_abc[0] != '\0';
    int frame_on = frame_out[0] != '\0';
    int frame_w = 0, frame_h = 0, frame_force = 0;
    if (arkui_on && (arkui_page_module[0] == '\0' || arkui_page_entry[0] == '\0')) {
        hapsim_die_reason("config-error",
                          "arkui_page_abc requires arkui_page_module and "
                          "arkui_page_entry");
    }
    if (frame_on) {
        /* The frame sink draws what the page built, so it cannot stand alone.
         * The CLI rejects this too; this is the tampered-conf defense. */
        if (!arkui_on)
            hapsim_die_reason("config-error",
                              "frame_out requires arkui_page_abc "
                              "(--frame-out requires --with-arkui)");
        if (parse_frame_size(frame_size, &frame_w, &frame_h) != 0) {
            note("engine: frame size '%s' is invalid\n", frame_size);
            HapsimEventValues ev = {0};
            printf("HAPSIM-FRAME-FAIL reason=frame-size-invalid size=%s"
                   " appStarted=false\n",
                   hapsim_event_value(&ev, frame_size));
            status_fail("frame-size-invalid", 2);
        }
        if (strcmp(frame_format, "rgba") != 0 && strcmp(frame_format, "pam") != 0 &&
            strcmp(frame_format, "png") != 0)
            hapsim_die_reason("config-error",
                              "frame_format must be rgba, pam or png");
        frame_force = strcmp(frame_force_text, "1") == 0;
    }
    /* P5-D2 window-facade switch.  Only the CLI writes this key and only as
     * "1"; a tampered conf with any other value is a config error. */
    char *wm_on_text = conf_join(&conf, "wm_on", "");
    int wm_on = 0;
    if (wm_on_text[0] != '\0') {
        if (strcmp(wm_on_text, "1") == 0) {
            wm_on = 1;
        } else if (strcmp(wm_on_text, "0") != 0) {
            hapsim_die_reason("config-error", "wm_on must be 0 or 1");
        }
    }
    if (wm_on && !frame_on) {
        /* The window path exists to drive the D1 frame sink through a local
         * Window; without a sink there is nothing to show.  Fail closed and
         * say why; never quietly run without a window. */
        note("engine: wm_on requires frame_out\n");
        printf("HAPSIM-WM-FAIL reason=wm-without-frame appStarted=false\n");
        status_fail("wm-without-frame", 2);
    }
    /* P8-C entry mode.  A tampered conf that sets only the preload, or mixes
     * entry with the bootstrap/page/frame shapes, is rejected before any
     * runtime work.  The preload is preflighted here so a missing or
     * non-panda facade abc gets its own reason, like the page abc does; the
     * shim repeats the checks so it also fails closed on its own. */
    if (entry_preload_abc[0] != '\0' && !entry_on)
        hapsim_die_reason("config-error",
                          "entry_preload_abc requires entry_ohm");
    if (entry_on) {
        if (arkui_on || frame_on || wm_on)
            hapsim_die_reason("config-error",
                              "entry_ohm cannot be combined with the "
                              "arkui_page/frame/window keys");
        if (etsstdlib_abc[0] != '\0')
            hapsim_die_reason("config-error",
                              "entry_ohm cannot be combined with etsstdlib_abc");
        if (entry_preload_abc[0] == '\0') {
            note("engine: entry_ohm requires entry_preload_abc\n");
            status_fail("entry-preload-missing", 2);
        }
        if (access(entry_preload_abc, R_OK) != 0) {
            note("engine: entry_preload_abc not found: %s\n", entry_preload_abc);
            status_fail("entry-preload-missing", 2);
        }
#ifndef HAPSIM_NO_RUNTIME
        /* The host build has no panda reader; it fails at runtime-stub anyway.
         * The runtime build rejects a non-panda preload before libpandafile
         * (which aborts on some bad files) ever sees it. */
        if (!has_panda_magic(entry_preload_abc)) {
            note("engine: entry_preload_abc is not a panda abc: %s\n",
                 entry_preload_abc);
            status_fail("entry-preload-invalid", 2);
        }
#endif
    }
    /* P8-E kit mocks / chain.  Every combination is checked here so a
     * tampered conf cannot reach the runtime with half a registration. */
    if (entry_chain_text[0] != '\0') {
        if (strcmp(entry_chain_text, "1") == 0) {
            entry_chain = 1;
        } else if (strcmp(entry_chain_text, "0") != 0) {
            hapsim_die_reason("config-error", "entry_chain must be 0 or 1");
        }
    }
    if (entry_mocks_abc[0] != '\0' && !entry_on)
        hapsim_die_reason("config-error",
                          "entry_mocks_abc requires entry_ohm");
    if (entry_chain && entry_mocks_abc[0] == '\0')
        hapsim_die_reason("config-error",
                          "entry_chain requires entry_mocks_abc");
    if (entry_mocks_abc[0] != '\0') {
        if (!entry_name_ok(entry_bundle) || !entry_name_ok(entry_module))
            hapsim_die_reason("config-error",
                              "entry_mocks_abc requires valid entry_bundle "
                              "and entry_module");
        if (access(entry_mocks_abc, R_OK) != 0) {
            note("engine: entry_mocks_abc not found: %s\n", entry_mocks_abc);
            status_fail("entry-mocks-missing", 2);
        }
#ifndef HAPSIM_NO_RUNTIME
        if (!has_panda_magic(entry_mocks_abc)) {
            note("engine: entry_mocks_abc is not a panda abc: %s\n",
                 entry_mocks_abc);
            status_fail("entry-mocks-invalid", 2);
        }
#endif
    }
#ifndef HAPSIM_NO_RUNTIME
    g_status.runtime = "arkvm";
    /* P5-D0: the page lives in the same abc as the bootstrap (the 1.1 VM
     * executes exactly one abc), so the ON path executes arkui_page_abc and
     * treats it as the effective classpath.  Preflight it separately so a
     * missing or non-panda page abc gets its own reason instead of the
     * generic abc-missing/abc-invalid. */
    const char *effective_abc = arkui_on ? arkui_page_abc : abc_path;
    if (arkui_on) {
        if (access(arkui_page_abc, R_OK) != 0) {
            note("engine: arkui_page_abc not found: %s\n",
                    arkui_page_abc);
            HapsimEventValues ev = {0};
            printf("HAPSIM-ARKUI-FAIL reason=page-missing path=%s"
                   " appStarted=false\n",
                   hapsim_event_value(&ev, arkui_page_abc));
            status_fail("arkui-page-missing", 2);
        }
        if (!has_panda_magic(arkui_page_abc)) {
            note("engine: arkui_page_abc is not a panda abc: %s\n",
                    arkui_page_abc);
            HapsimEventValues ev = {0};
            printf("HAPSIM-ARKUI-FAIL reason=page-invalid path=%s"
                   " appStarted=false\n",
                   hapsim_event_value(&ev, arkui_page_abc));
            status_fail("arkui-page-invalid", 2);
        }
        /* The manifest written by arkts/page/build.sh is the only export
         * truth: the abc string table also holds string literals and
         * property/method names, so initialRender/hello/ViewPU all look like
         * "names in the file" even though none is an export.  The runtime
         * falls back to the first export for an unknown entry, so a guess
         * here would print a false PAGE-OK.  Fail closed, in this order:
         *   manifest missing/parse error -> page-invalid (never execute)
         *   entry not listed             -> page-entry-missing
         *   manifest says yes, abc says no (manifest/abc mismatch)
         *                                -> page-entry-missing
         * then execute as before. */
        int manifest_found = 0;
        int manifest_rc =
            manifest_lookup(arkui_page_exports, arkui_page_entry, &manifest_found);
        if (manifest_rc == MANIFEST_UNREADABLE) {
            note("engine: arkui_page_exports not readable: %s\n",
                    arkui_page_exports);
            printf("HAPSIM-ARKUI-FAIL reason=page-invalid"
                   " detail=manifest-missing appStarted=false\n");
            status_fail("arkui-page-invalid", 2);
        }
        if (manifest_rc == MANIFEST_PARSE) {
            note(
                    "engine: arkui_page_exports has no usable export line: %s\n",
                    arkui_page_exports);
            printf("HAPSIM-ARKUI-FAIL reason=page-invalid"
                   " detail=manifest-parse appStarted=false\n");
            status_fail("arkui-page-invalid", 2);
        }
        if (!manifest_found ||
            !file_has_export_name(arkui_page_abc, arkui_page_entry)) {
            note(
                    "engine: arkui_page_entry '%s' is not an export of %s"
                    " (manifest %s)\n",
                    arkui_page_entry, arkui_page_abc, arkui_page_exports);
            HapsimEventValues ev = {0};
            printf("HAPSIM-ARKUI-FAIL reason=page-entry-missing module=%s"
                   " entry=%s appStarted=false\n",
                   hapsim_event_value(&ev, arkui_page_module),
                   hapsim_event_value(&ev, arkui_page_entry));
            status_fail("arkui-page-entry-missing", 2);
        }
    }
    if (access(effective_abc, R_OK) != 0) {
        note("engine: classpath_abc not found: %s\n", effective_abc);
        status_fail("abc-missing", 2);
    }
    int bootstrap_argc = 0;
    const char **bootstrap_argv =
        build_bootstrap_argv(&opt, bundle_name, instance, module_name, arkui_on,
                             frame_on, frame_size, &bootstrap_argc);
    HapsimRuntimeConfig config = {
        .ark_lib = ark_lib,
        .classpath_abc = effective_abc,
        .main_module = conf_first(&conf, "main_module"),
        .main_function = conf_first(&conf, "main_function"),
        .argv = bootstrap_argv,
        .argc = bootstrap_argc,
        .instance_dir = instance_dir,
        .etsstdlib_abc = etsstdlib_abc,
        .arkui_page_abc = arkui_page_abc,
        .arkui_page_module = arkui_page_module,
        .arkui_page_entry = arkui_page_entry,
        .frame_out = frame_on ? frame_out : NULL,
        .frame_format = frame_on ? frame_format : NULL,
        .frame_w = frame_w,
        .frame_h = frame_h,
        .frame_force = frame_force,
        .wm_on = wm_on,
        .instance_name = instance,
        .entry_ohm = entry_on ? entry_ohm : NULL,
        .entry_preload_abc = entry_on ? entry_preload_abc : NULL,
        .entry_mocks_abc = entry_on && entry_mocks_abc[0] != '\0'
                               ? entry_mocks_abc
                               : NULL,
        .entry_bundle = entry_on && entry_mocks_abc[0] != '\0' ? entry_bundle
                                                               : NULL,
        .entry_module = entry_on && entry_mocks_abc[0] != '\0' ? entry_module
                                                               : NULL,
        .entry_chain = entry_on ? entry_chain : 0,
    };
    HapsimRuntimeResult result = hapsim_runtime_start(&config);
    free(bootstrap_argv);
    const char *reason = "internal-error";
    int code = 2;
    runtime_result_fields(result, &reason, &code);
    g_status.reason = reason;
    /* bootstrapOnly is a fact: only a result that actually entered the module
     * entry counts.  entry-missing and every pre-bootstrap failure stay false. */
    g_status.bootstrap_only = hapsim_runtime_started(result) ? 1 : 0;
    char shim_line[256] = "";
    int shim_err = 0;
    ShimStatus shim = shim_status_read(shim_line, sizeof shim_line, &shim_err);
    if (shim == SHIM_STATUS_FAIL || shim == SHIM_STATUS_ERROR) {
        /* The bootstrap's own result does not matter: a forwarding failure
         * means the pack's real library is unusable, which is exactly the
         * `symbols` (exit 3) condition, not a success.  Keep the bootstrap
         * reason on stderr instead of silently replacing it. */
        if (shim == SHIM_STATUS_FAIL) {
            note("engine: shim forward failure: %s", shim_line);
        } else {
            note("engine: shim status unreadable (errno=%d)", shim_err);
        }
        note("engine: bootstrap result reason=%s code=%d (overridden by shim status)",
                reason, code);
        g_status.reason = "symbols";
        status_fail("symbols", 3);
    } else if (code != 0) {
        status_fail(reason, code);
    } else if (result == HAPSIM_RUNTIME_ENTRY_OK) {
        /* P8-C entry success: the record ran, not the bootstrap. */
        emit_entry_success(instance, instance_dir, params.len, effective_abc,
                           entry_ohm);
    } else {
        /* Plan A success event: HAPSIM-BOOTSTRAP-OK + reason=ok.  A missing
         * pending symbol degrades to reason=bootstrap-unverified and no
         * BOOTSTRAP-OK; exit 0 only means the process ended normally. */
        emit_bootstrap_success(instance, instance_dir, params.len, effective_abc,
                               strcmp(reason, "ok") == 0);
    }
#else
    /* Host build has no runtime: nothing ran.  Report a failed start (exit 2,
     * "cannot start") so an agent can never mistake it for a normal exit.  No
     * bootstrap started, so bootstrapOnly stays false. */
    (void)frame_w;
    (void)frame_h;
    (void)frame_force;
    g_status.runtime = "stub";
    note(
            "engine: HAPSIM-UNIMPL runtime-stub (host build has no ArkVM; the "
            "application did not start)\n");
    status_fail("runtime-stub", 2);
#endif
    free(instance_dir);
    free(abc_path);
    free(ark_lib);
    free(etsstdlib_abc);
    free(arkui_page_abc);
    free(arkui_page_exports);
    free(arkui_page_module);
    free(arkui_page_entry);
    free(frame_out);
    free(frame_size);
    free(frame_format);
    free(frame_force_text);
    free(wm_on_text);
    free(entry_ohm);
    free(entry_preload_abc);
    free(entry_mocks_abc);
    free(entry_bundle);
    free(entry_module);
    free(entry_chain_text);
    param_free(&params);
    conf_free(&conf);
    return 0;
}
