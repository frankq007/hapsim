#ifndef HAPSIM_CONF_H
#define HAPSIM_CONF_H

#include <stddef.h>

/* Parse limits (P6-F).  A hand-edited launcher.conf or param file is
 * untrusted input; these caps turn an oversized file into a typed, fail-closed
 * error instead of unbounded allocation.  They are far above anything
 * `hapsim-launch` writes (measured: longest generated line 464 bytes, 61
 * entries for the complex/multi-module conf), so normal input is unchanged.
 * Exactly the limit is accepted; one more byte is rejected. */
#define HAPSIM_CONF_MAX_LINE_BYTES (64u * 1024u)
#define HAPSIM_CONF_MAX_FILE_BYTES (1024u * 1024u)
#define HAPSIM_CONF_MAX_ENTRIES 1024u

#define HAPSIM_PARAM_MAX_LINE_BYTES (64u * 1024u)
#define HAPSIM_PARAM_MAX_FILE_BYTES (1024u * 1024u)
#define HAPSIM_PARAM_MAX_LINES 4096u

/* One occurrence of a key.  Repeated keys keep file order; an indented
 * continuation line adds another occurrence of the previous key. */
typedef struct {
    char *key;
    char *value;
} HapsimEntry;

typedef struct {
    HapsimEntry *items;
    size_t len;
    size_t cap;
    struct {
        char *name;
        char *value;
    } *vars;
    size_t nvars;
    size_t cvars;
} HapsimConf;

/* Called just before a fatal parse/IO path exits, so the launcher can emit its
 * terminal status line and START-FAILED event.  `code` is the process exit
 * code the failure would have used. */
typedef void (*HapsimFailHook)(const char *reason, int code);
void conf_set_fail_hook(HapsimFailHook hook);

/* Print "hapsim_engine: ..." to stderr and exit 2.  The default reason token
 * is `config-error`; call hapsim_die_reason() to name a different one. */
void hapsim_die(const char *fmt, ...) __attribute__((format(printf, 1, 2), noreturn));
void hapsim_die_reason(const char *reason, const char *fmt, ...)
    __attribute__((format(printf, 2, 3), noreturn));

void conf_load(const char *path, HapsimConf *conf);
void conf_free(HapsimConf *conf);

size_t conf_count(const HapsimConf *conf, const char *key);
const char *conf_first(const HapsimConf *conf, const char *key);
void conf_require(const HapsimConf *conf, const char *key);

/* ${NAME} substitution against var.* entries.  Returns malloc'd memory. */
char *conf_subst(const HapsimConf *conf, const char *key, const char *value);

/* All values of `key`, resolved and joined with `sep`.  Returns malloc'd. */
char *conf_join(const HapsimConf *conf, const char *key, const char *sep);

/* Print every occurrence of `key` as "engine: key resolved-value". */
void conf_print(const HapsimConf *conf, const char *key);

#endif
