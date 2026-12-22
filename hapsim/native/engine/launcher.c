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
 * which cannot start anything.  3 is a JSVM/runtime-init failure (load,
 * symbols, CreateJSVM); it stays distinct from the config/usage exit 2.
 */

#define _POSIX_C_SOURCE 200809L

#include "conf.h"

#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdbool.h>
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
#include <dlfcn.h>
#endif

static const char *g_instance = NULL;
/* Filled in once the instance tree is resolved; lets a late failure event
 * still name the instance it failed on.  NULL means "not resolved yet". */
static const char *g_instance_dir = NULL;
static size_t g_param_count = 0;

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
    if (g_instance != NULL && g_instance_dir != NULL) {
        printf("HAPSIM-ENGINE-START-FAILED instance=%s dir=%s params=%zu runtime=%s "
               "appStarted=%s bootstrapOnly=%s reason=%s%s\n",
               g_instance, g_instance_dir, g_param_count, g_status.runtime, app, boot,
               g_status.reason, fresh);
    } else if (g_instance != NULL) {
        printf("HAPSIM-ENGINE-START-FAILED instance=%s runtime=%s appStarted=%s "
               "bootstrapOnly=%s reason=%s%s\n",
               g_instance, g_status.runtime, app, boot, g_status.reason, fresh);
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
        fprintf(stderr, "engine: warning: param_file %s: %s\n", path, strerror(errno));
        return;
    }
    char *line = NULL;
    size_t cap = 0;
    ssize_t n;
    while ((n = getline(&line, &cap, fp)) >= 0) {
        while (n > 0 && (line[n - 1] == '\n' || line[n - 1] == '\r'))
            line[--n] = '\0';
        char *text = line;
        while (*text && isspace((unsigned char)*text))
            text++;
        if (*text == '\0' || *text == '#')
            continue;
        char *eq = strchr(text, '=');
        if (eq == NULL) {
            fprintf(stderr, "engine: warning: %s: ignoring '%s' (no '=')\n", path, text);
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
                fprintf(stderr,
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
        fprintf(stderr, "engine: warning: ignoring param '%s' (no '=')\n", pair);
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
        fprintf(stderr, "engine: fresh-partial: remaining %s: %s (%s)\n",
                g_fresh_names[i], failed != NULL ? failed : p, g_fresh.detail[i]);
        free(failed);
        free(p);
    }
    if (!all_ok) {
        char deleted[128];
        g_fresh.attempted = 1;
        fresh_list(deleted, sizeof(deleted), 1);
        fprintf(stderr, "engine: fresh-partial: deleted %s\n", deleted);
        fprintf(stderr, "engine: fresh-partial: bootstrap not started\n");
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
        fprintf(stderr, "engine: warning: symlink %s: %s\n", sdcard, strerror(errno));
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
        fprintf(stderr, "engine: param %s=%s\n", params->items[i].key,
                params->items[i].value);
}

/* ------------------------------------------------------------------ */
/* optional ArkVM bootstrap                                           */

#ifndef HAPSIM_NO_RUNTIME
typedef void *(*CreateJSVM)(const void *option);
/* The real symbol returns bool (see docs/RUNTIME-FROM-IMAGE.md §5.1): true
 * means the executor reported success, false means it reported a failure.
 * It cannot replace HasPendingException: false does not say whether the
 * failure was an uncaught JS exception, and it carries no exception details. */
typedef bool (*ExecBuffer)(void *vm, const unsigned char *buf, int size,
                           const void *entry, const void *filename,
                           int needUpdate, void *data);
typedef int (*HasPendingFn)(const void *vm);
typedef void (*EnableUncaughtFn)(void *vm);
typedef void (*PrintExceptionFn)(const void *vm);
typedef void *(*GetAndClearFn)(const void *vm);
typedef void (*DestroyJSVM)(void *vm);

#define SYM_CREATE "_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE"
#define SYM_EXEC                                                                     \
    "_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv"
#define SYM_PENDING "_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_ENABLE_UNCAUGHT                                                          \
    "_ZN5panda6JSNApi30EnableUserUncaughtErrorHandlerEPNS_10ecmascript6EcmaVME"
#define SYM_PRINTEX "_ZN5panda6JSNApi18PrintExceptionInfoEPKNS_10ecmascript6EcmaVME"
#define SYM_CLEAREX                                                                  \
    "_ZN5panda6JSNApi28GetAndClearUncaughtExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_DESTROY "_ZN5panda6JSNApi11DestroyJSVMEPNS_10ecmascript6EcmaVME"

typedef struct {
    unsigned char b[24];
} hstr;

static void hstr_init(hstr *s, const char *str)
{
    size_t n = strlen(str);
    memset(s, 0, sizeof(*s));
    if (n <= 22) {
        s->b[0] = (unsigned char)(n << 1);
        memcpy(s->b + 1, str, n);
    } else {
        char *heap = xstrdup(str);
        unsigned long long head = ((unsigned long long)n + 1) * 2 + 1;
        memcpy(s->b + 0, &head, 8);
        memcpy(s->b + 8, &n, 8);
        memcpy(s->b + 16, &heap, 8);
    }
}

static unsigned char *read_file(const char *path, long *size)
{
    FILE *fp = fopen(path, "rb");
    if (fp == NULL)
        return NULL;
    fseek(fp, 0, SEEK_END);
    *size = ftell(fp);
    fseek(fp, 0, SEEK_SET);
    if (*size <= 0) {
        fclose(fp);
        return NULL;
    }
    unsigned char *buf = malloc((size_t)*size);
    if (buf == NULL || fread(buf, 1, (size_t)*size, fp) != (size_t)*size) {
        free(buf);
        fclose(fp);
        return NULL;
    }
    fclose(fp);
    return buf;
}

/* Optional symbols keep the bootstrap running, but their absence narrows what
 * the engine can observe.  HasPendingException is the important one: it is the
 * only way to learn whether an uncaught JS exception is pending (Execute's
 * bool only reports executor failure, not the exception itself).  Without it
 * the engine cannot prove the bootstrap succeeded, so it must not report
 * reason=ok.  Say that on stderr; stdout is the machine-readable event stream. */
static void warn_missing_bootstrap_symbol(const char *symbol, const char *consequence)
{
    fprintf(stderr, "HAPSIM-WARN bootstrap-symbol-missing symbol=%s %s\n", symbol,
            consequence);
}

static int run_bootstrap(const char *ark_lib, const char *abc_path)
{
    void *h = dlopen(ark_lib, RTLD_NOW | RTLD_GLOBAL);
    if (h == NULL) {
        fprintf(stderr, "engine: dlopen %s: %s\n", ark_lib, dlerror());
        g_status.reason = "runtime-lib";
        return 2;
    }
    CreateJSVM create = (CreateJSVM)dlsym(h, SYM_CREATE);
    ExecBuffer exec = (ExecBuffer)dlsym(h, SYM_EXEC);
    HasPendingFn pending = (HasPendingFn)dlsym(h, SYM_PENDING);
    EnableUncaughtFn enable = (EnableUncaughtFn)dlsym(h, SYM_ENABLE_UNCAUGHT);
    PrintExceptionFn print_ex = (PrintExceptionFn)dlsym(h, SYM_PRINTEX);
    GetAndClearFn clear_ex = (GetAndClearFn)dlsym(h, SYM_CLEAREX);
    DestroyJSVM destroy = (DestroyJSVM)dlsym(h, SYM_DESTROY);
    if (create == NULL || exec == NULL) {
        fprintf(stderr, "engine: missing JSNApi symbols in %s\n", ark_lib);
        g_status.reason = "symbols";
        return 3;
    }
    /* Optional capabilities: warn instead of failing, but name what is lost.
     * pending is special: without it the engine cannot prove the bootstrap
     * succeeded, so run_bootstrap reports bootstrap-unverified instead of ok. */
    if (pending == NULL)
        warn_missing_bootstrap_symbol("pending", "bootstrap-exception-undetectable");
    if (enable == NULL)
        warn_missing_bootstrap_symbol("enable", "uncaught-handler-unregistered");
    if (print_ex == NULL)
        warn_missing_bootstrap_symbol("print_ex", "exception-details-unavailable");
    if (clear_ex == NULL)
        warn_missing_bootstrap_symbol("clear_ex", "exception-not-cleared");
    if (destroy == NULL)
        warn_missing_bootstrap_symbol("destroy", "vm-not-destroyed");

    void *option = calloc(1, 64 * 1024);
    if (option == NULL)
        hapsim_die_reason("internal-error", "out of memory");
    void *vm = create(option);
    if (vm == NULL) {
        fprintf(stderr, "engine: CreateJSVM failed\n");
        g_status.reason = "jsvm-create";
        return 3;
    }

    long size = 0;
    unsigned char *abc = read_file(abc_path, &size);
    if (abc == NULL) {
        fprintf(stderr, "engine: cannot read %s\n", abc_path);
        g_status.reason = "abc-missing";
        if (destroy)
            destroy(vm);
        return 2;
    }
    if (size < 16 || memcmp(abc, "PANDA", 5) != 0) {
        fprintf(stderr, "engine: %s is not a panda abc file\n", abc_path);
        g_status.reason = "abc-invalid";
        free(abc);
        if (destroy)
            destroy(vm);
        return 2;
    }

    /* From here the bootstrap is actually starting: it is no longer a
     * pre-bootstrap failure, so bootstrapOnly becomes true. */
    g_status.bootstrap_only = 1;
    /* The real signature is Execute(vm, data, size, entry, filename, ...);
     * passing abc_path for both is what P1-P3 already did. */
    hstr filename, entry;
    hstr_init(&filename, abc_path);
    hstr_init(&entry, abc_path);
    if (enable)
        enable(vm);
    bool exec_ok = exec(vm, abc, (int)size, &entry, &filename, 0, NULL);

    int failed = 0;
    if (pending != NULL) {
        if (pending(vm)) {
            fprintf(stderr, "engine: uncaught exception in %s\n", abc_path);
            if (print_ex)
                print_ex(vm);
            if (clear_ex)
                clear_ex(vm);
            g_status.reason = "bootstrap-failed";
            failed = 1;
        } else if (!exec_ok) {
            /* Execute caught a failure that did not leave a pending
             * exception; it is still a failed bootstrap. */
            fprintf(stderr, "engine: Execute reported failure for %s\n", abc_path);
            g_status.reason = "bootstrap-failed";
            failed = 1;
        }
    }
    if (destroy)
        destroy(vm);
    free(abc);
    if (failed)
        return 1;
    /* A clean return from Execute is not proof of success when the pending
     * exception query is missing: the bootstrap may have thrown and swallowed
     * the exception.  Report an explicit degradation instead of a false ok.
     * This is deliberate even though the process still exits 0. */
    g_status.reason = (pending != NULL) ? "ok" : "bootstrap-unverified";
    return 0;
}
#endif /* HAPSIM_NO_RUNTIME */

/* ------------------------------------------------------------------ */
/* argv                                                               */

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
} Options;

static void usage(const char *argv0)
{
    fprintf(stderr,
            "usage: %s <launcher.conf> [--instance NAME] [--bundle NAME]\n"
            "       [--module NAME] [--ability NAME] [--hap FILE] [--headless]\n"
            "       [--fresh] [--check] [--ps/--pi/--pb/--psn/--pp KEY VALUE]\n",
            argv0);
    status_fail("usage-error", 2);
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
            fprintf(stderr, "engine: want %s %s %s\n", a + 2, argv[i + 1], argv[i + 2]);
            i += 2;
        } else if (a[0] == '-') {
            fprintf(stderr, "engine: unknown option '%s'\n", a);
            usage(argv[0]);
        } else if (opt->conf == NULL) {
            opt->conf = a;
        } else {
            fprintf(stderr, "engine: unexpected argument '%s'\n", a);
            usage(argv[0]);
        }
    }
    if (opt->conf == NULL)
        usage(argv[0]);
}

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

    char *v;
    fprintf(stderr, "engine: mode %s\n", opt.check ? "config-check" : "launch");
    v = conf_join(&conf, "var.H", "");
    fprintf(stderr, "engine: var.H %s\n", v);
    free(v);
    v = conf_join(&conf, "var.SYSROOT", "");
    fprintf(stderr, "engine: var.SYSROOT %s\n", v);
    free(v);
    v = conf_join(&conf, "ark_lib", ":");
    fprintf(stderr, "engine: ark_lib %s\n", v);
    free(v);
    v = conf_join(&conf, "ui_lib", ":");
    fprintf(stderr, "engine: ui_lib %s\n", v);
    free(v);
    v = conf_join(&conf, "ability_lib", ":");
    fprintf(stderr, "engine: ability_lib %s\n", v);
    free(v);
    v = conf_join(&conf, "classpath_abc", "");
    fprintf(stderr, "engine: classpath_abc %s\n", v);
    free(v);
    v = conf_join(&conf, "instance_root", "");
    fprintf(stderr, "engine: instance_root %s\n", v);
    free(v);
    fprintf(stderr, "engine: instance %s\n", instance);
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
            fprintf(stderr, "HAPSIM-ENGINE-PARAM %s=%s\n", merged.items[i].key,
                    merged.items[i].value);
        g_status.runtime = "none";
        g_status.reason = "config-check";
        printf("HAPSIM-ENGINE-CONFIG-OK conf=%s instance=%s params=%zu merged=%zu "
               "envs=%zu\n",
               opt.conf, instance, conf_count(&conf, "param"), merged.len,
               conf_count(&conf, "env"));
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

    /* The bootstrap is optional on the host build. */
    char *abc_path = conf_join(&conf, "classpath_abc", "");
    char *ark_lib = conf_join(&conf, "ark_lib", "");
#ifndef HAPSIM_NO_RUNTIME
    g_status.runtime = "arkvm";
    if (access(abc_path, R_OK) != 0) {
        fprintf(stderr, "engine: classpath_abc not found: %s\n", abc_path);
        status_fail("abc-missing", 2);
    }
    int rc = run_bootstrap(ark_lib, abc_path);
    if (rc == 0) {
        /* P1-P3 ran only the bootstrap: the application did not start.
         * run_bootstrap already chose the terminal reason: `ok` only when the
         * pending-exception query was available (a verified success), and
         * `bootstrap-unverified` when it was missing.  Exit 0 means the
         * process ended normally, not that the bootstrap succeeded. */
        int verified = strcmp(g_status.reason, "ok") == 0;
        printf("HAPSIM-ENGINE-READY instance=%s dir=%s params=%zu runtime=arkvm "
               "appStarted=false bootstrapOnly=%s\n",
               instance, instance_dir, params.len,
               g_status.bootstrap_only ? "true" : "false");
        if (verified)
            printf("HAPSIM-BOOTSTRAP-OK instance=%s abc=%s\n", instance, abc_path);
    } else {
        status_fail(g_status.reason, rc);
    }
#else
    /* Host build has no runtime: nothing ran.  Report a failed start (exit 2,
     * "cannot start") so an agent can never mistake it for a normal exit.  No
     * bootstrap started, so bootstrapOnly stays false. */
    g_status.runtime = "stub";
    fprintf(stderr,
            "engine: HAPSIM-UNIMPL runtime-stub (host build has no ArkVM; the "
            "application did not start)\n");
    status_fail("runtime-stub", 2);
#endif
    free(instance_dir);
    free(abc_path);
    free(ark_lib);
    param_free(&params);
    conf_free(&conf);
    return 0;
}
