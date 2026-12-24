/*
 * launcher.conf parsing for hapsim_engine (DESIGN §5 Step 3).
 *
 * Format:
 *   # comment
 *   key = value
 *   <whitespace>continuation-value
 *
 * An indented line appends another value to the previous key.  The engine
 * joins library lists with ':' and `native_modules` with "" (its parts carry
 * commas).  ${NAME} is resolved from `var.NAME` entries.
 */

#define _POSIX_C_SOURCE 200809L

#include "conf.h"
#include "event_sanitize.h"

#include <ctype.h>
#include <errno.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static const char *g_conf_path = "launcher.conf";
static HapsimFailHook g_fail_hook;

void conf_set_fail_hook(HapsimFailHook hook)
{
    g_fail_hook = hook;
}

static void die_v(const char *reason, int code, const char *fmt, va_list ap)
    __attribute__((noreturn));
static void die_v(const char *reason, int code, const char *fmt, va_list ap)
{
    /* A hand-edited conf can put CR/LF/other line breaks inside the values a
     * message interpolates (invalid key, unterminated ${, ...).  Render the
     * whole message first, then drop every line terminator, so a diagnostic
     * can never become a second physical line (e.g. a forged HAPSIM event).
     * The buffer is a display cap only; parse decisions are unchanged. */
    char raw[2048];
    char safe[2048];
    vsnprintf(raw, sizeof(raw), fmt, ap);
    hapsim_line_safe_copy(raw, strlen(raw), safe, sizeof(safe));
    fprintf(stderr, "hapsim_engine: %s\n", safe);
    /* Every fatal path goes through the launcher's hook, which writes the fd 3
     * status line and the START-FAILED event before exiting. */
    if (g_fail_hook != NULL)
        g_fail_hook(reason, code);
    exit(code);
}

void hapsim_die(const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    die_v("config-error", 2, fmt, ap);
}

void hapsim_die_reason(const char *reason, const char *fmt, ...)
{
    va_list ap;
    va_start(ap, fmt);
    die_v(reason, 2, fmt, ap);
}

static void *xrealloc(void *ptr, size_t size)
{
    void *out = realloc(ptr, size);
    if (out == NULL)
        hapsim_die_reason("internal-error", "out of memory");
    return out;
}

static char *xstrdup(const char *s)
{
    size_t n = strlen(s) + 1;
    char *out = xrealloc(NULL, n);
    memcpy(out, s, n);
    return out;
}

static void entry_push(HapsimConf *conf, const char *key, const char *value)
{
    if (conf->len == conf->cap) {
        conf->cap = conf->cap ? conf->cap * 2 : 32;
        conf->items = xrealloc(conf->items, conf->cap * sizeof(*conf->items));
    }
    conf->items[conf->len].key = xstrdup(key);
    conf->items[conf->len].value = xstrdup(value);
    conf->len++;
}

static char *trim(char *s)
{
    while (*s && isspace((unsigned char)*s))
        s++;
    char *end = s + strlen(s);
    while (end > s && isspace((unsigned char)end[-1]))
        end--;
    *end = '\0';
    return s;
}

static int valid_key(const char *key)
{
    if (*key == '\0')
        return 0;
    for (const char *p = key; *p; p++) {
        if (!(isalnum((unsigned char)*p) || *p == '_' || *p == '.' || *p == '-'))
            return 0;
    }
    return 1;
}

static void entry_push_limited(HapsimConf *conf, const char *key,
                               const char *value)
{
    entry_push(conf, key, value);
    if (conf->len > HAPSIM_CONF_MAX_ENTRIES)
        hapsim_die_reason("conf-too-many-keys",
                          "%s: %zu keys exceed the limit of %u",
                          g_conf_path, conf->len, HAPSIM_CONF_MAX_ENTRIES);
}

/* Reject an oversized regular file before reading it: getline() would
 * otherwise grow its buffer up to the file size.  A non-regular file has no
 * trustworthy size here, so the byte counter in parse() still fails closed. */
static void check_file_size(FILE *fp)
{
    struct stat st;
    if (fstat(fileno(fp), &st) == 0 && S_ISREG(st.st_mode) &&
        (unsigned long long)st.st_size > HAPSIM_CONF_MAX_FILE_BYTES)
        hapsim_die_reason("conf-too-large",
                          "%s: file size %lld exceeds the limit of %u bytes",
                          g_conf_path, (long long)st.st_size,
                          HAPSIM_CONF_MAX_FILE_BYTES);
}

static void parse(FILE *fp, HapsimConf *conf)
{
    char *line = NULL;
    size_t cap = 0;
    ssize_t n;
    size_t lineno = 0;
    unsigned long long total = 0;

    check_file_size(fp);
    while ((n = getline(&line, &cap, fp)) >= 0) {
        total += (unsigned long long)n;
        if (total > HAPSIM_CONF_MAX_FILE_BYTES)
            hapsim_die_reason("conf-too-large",
                              "%s: file exceeds the limit of %u bytes",
                              g_conf_path, HAPSIM_CONF_MAX_FILE_BYTES);
        lineno++;
        while (n > 0 && (line[n - 1] == '\n' || line[n - 1] == '\r'))
            line[--n] = '\0';
        if ((size_t)n > HAPSIM_CONF_MAX_LINE_BYTES)
            hapsim_die_reason("conf-line-too-long",
                              "%s:%zu: line length %zu exceeds the limit of "
                              "%u bytes",
                              g_conf_path, lineno, (size_t)n,
                              HAPSIM_CONF_MAX_LINE_BYTES);

        int indented = (n > 0) && isspace((unsigned char)line[0]);
        char *text = trim(line);
        if (*text == '\0' || *text == '#')
            continue;

        if (indented) {
            if (conf->len == 0)
                hapsim_die("%s:%zu: continuation line without a key", g_conf_path, lineno);
            entry_push_limited(conf, conf->items[conf->len - 1].key, text);
            continue;
        }

        char *eq = strchr(text, '=');
        if (eq == NULL)
            hapsim_die("%s:%zu: expected 'key = value'", g_conf_path, lineno);
        *eq = '\0';
        char *key = trim(text);
        char *value = trim(eq + 1);
        if (!valid_key(key))
            hapsim_die("%s:%zu: invalid key '%s'", g_conf_path, lineno, key);
        entry_push_limited(conf, key, value);
    }
    free(line);
}

static void collect_vars(HapsimConf *conf)
{
    for (size_t i = 0; i < conf->len; i++) {
        const char *key = conf->items[i].key;
        if (strncmp(key, "var.", 4) != 0)
            continue;
        if (conf->nvars == conf->cvars) {
            conf->cvars = conf->cvars ? conf->cvars * 2 : 8;
            conf->vars = xrealloc(conf->vars, conf->cvars * sizeof(*conf->vars));
        }
        conf->vars[conf->nvars].name = xstrdup(key + 4);
        conf->vars[conf->nvars].value = xstrdup(conf->items[i].value);
        conf->nvars++;
    }
    for (size_t i = 0; i < conf->nvars; i++) {
        if (strstr(conf->vars[i].value, "${") != NULL)
            hapsim_die("var.%s: nested variable references are not supported",
                       conf->vars[i].name);
    }
}

void conf_load(const char *path, HapsimConf *conf)
{
    g_conf_path = path;
    memset(conf, 0, sizeof(*conf));

    FILE *fp = fopen(path, "r");
    if (fp == NULL)
        hapsim_die("cannot open %s: %s", path, strerror(errno));
    parse(fp, conf);
    fclose(fp);
    collect_vars(conf);
}

void conf_free(HapsimConf *conf)
{
    for (size_t i = 0; i < conf->len; i++) {
        free(conf->items[i].key);
        free(conf->items[i].value);
    }
    free(conf->items);
    for (size_t i = 0; i < conf->nvars; i++) {
        free(conf->vars[i].name);
        free(conf->vars[i].value);
    }
    free(conf->vars);
    memset(conf, 0, sizeof(*conf));
}

size_t conf_count(const HapsimConf *conf, const char *key)
{
    size_t n = 0;
    for (size_t i = 0; i < conf->len; i++)
        if (strcmp(conf->items[i].key, key) == 0)
            n++;
    return n;
}

const char *conf_first(const HapsimConf *conf, const char *key)
{
    for (size_t i = 0; i < conf->len; i++)
        if (strcmp(conf->items[i].key, key) == 0)
            return conf->items[i].value;
    return NULL;
}

void conf_require(const HapsimConf *conf, const char *key)
{
    if (conf_count(conf, key) == 0)
        hapsim_die("%s: missing required key '%s'", g_conf_path, key);
}

static const char *lookup_var(const HapsimConf *conf, const char *name, size_t len)
{
    for (size_t i = 0; i < conf->nvars; i++) {
        if (strlen(conf->vars[i].name) == len &&
            strncmp(conf->vars[i].name, name, len) == 0)
            return conf->vars[i].value;
    }
    return NULL;
}

char *conf_subst(const HapsimConf *conf, const char *key, const char *value)
{
    size_t cap = strlen(value) + 64;
    char *out = xrealloc(NULL, cap);
    size_t used = 0;
    const char *p = value;

    while (*p) {
        if (p[0] == '$' && p[1] == '{') {
            const char *end = strchr(p + 2, '}');
            if (end == NULL)
                hapsim_die("%s: unterminated ${ in '%s'", key, value);
            const char *repl = lookup_var(conf, p + 2, (size_t)(end - (p + 2)));
            if (repl == NULL)
                hapsim_die("%s: unknown variable '%.*s'", key,
                           (int)(end - (p + 2)), p + 2);
            size_t rlen = strlen(repl);
            if (used + rlen + 1 > cap) {
                cap = (used + rlen + 1) * 2;
                out = xrealloc(out, cap);
            }
            memcpy(out + used, repl, rlen);
            used += rlen;
            p = end + 1;
        } else {
            if (used + 2 > cap) {
                cap *= 2;
                out = xrealloc(out, cap);
            }
            out[used++] = *p++;
        }
    }
    out[used] = '\0';
    return out;
}

char *conf_join(const HapsimConf *conf, const char *key, const char *sep)
{
    size_t count = conf_count(conf, key);
    char **parts = xrealloc(NULL, (count ? count : 1) * sizeof(*parts));
    size_t total = 0;
    size_t n = 0;
    for (size_t i = 0; i < conf->len; i++) {
        if (strcmp(conf->items[i].key, key) != 0)
            continue;
        parts[n] = conf_subst(conf, key, conf->items[i].value);
        total += strlen(parts[n]);
        n++;
    }
    size_t seplen = strlen(sep);
    size_t alloc = total + (n > 1 ? (n - 1) * seplen : 0) + 1;
    char *out = xrealloc(NULL, alloc);
    size_t used = 0;
    for (size_t i = 0; i < n; i++) {
        if (i > 0) {
            memcpy(out + used, sep, seplen);
            used += seplen;
        }
        size_t len = strlen(parts[i]);
        memcpy(out + used, parts[i], len);
        used += len;
        free(parts[i]);
    }
    free(parts);
    out[used] = '\0';
    return out;
}

void conf_print(const HapsimConf *conf, const char *key)
{
    for (size_t i = 0; i < conf->len; i++) {
        if (strcmp(conf->items[i].key, key) != 0)
            continue;
        char *value = conf_subst(conf, key, conf->items[i].value);
        char raw[2048];
        char safe[2048];
        snprintf(raw, sizeof(raw), "engine: %s %s", key, value);
        hapsim_line_safe_copy(raw, strlen(raw), safe, sizeof(safe));
        fprintf(stderr, "%s\n", safe);
        free(value);
    }
}
