/*
 * event_sanitize — the one display-form sanitizer for machine-parsed HAPSIM
 * event lines.
 *
 * Both the launcher (engine event echoes: dir=, abc=, conf=, size=, path=,
 * module=, entry=) and the runtime shim (frame path=, module=, entry=,
 * etsstdlib path=) write caller-supplied strings into space-separated
 * `key=value` lines.  A raw space or "=" can forge a second field (e.g.
 * appStarted=true), and control characters can split the line.  This module
 * applies the bootstrap's sanitizeToken rules to produce a display-only copy;
 * the authoritative value
 * stays in the conf/realpath form.
 *
 * Shared by native/engine/launcher.c and native/runtime-shim/runtime_shim.c
 * so the two event producers cannot drift.
 */
#ifndef HAPSIM_EVENT_SANITIZE_H
#define HAPSIM_EVENT_SANITIZE_H

#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Display cap: 64 UTF-16 code units, exactly as bootstrap.js's sanitizeToken. */
#define HAPSIM_EVENT_VALUE_MAX 64
/* Worst case is 64 bytes of "_" plus "..." plus the NUL; 80 keeps the old
 * frame-path buffer size and leaves slack. */
#define HAPSIM_EVENT_VALUE_CAP 80

/* Write the sanitized display form of `in` into `out` (NUL-terminated).
 * C0/C1 and U+2028/U+2029 are dropped; safe-set characters are kept and
 * every other code unit becomes "_"; the result is capped at
 * HAPSIM_EVENT_VALUE_MAX UTF-16 units followed by "...".  `cap` must be at
 * least 4: a smaller cap still terminates safely and yields "". */
void hapsim_sanitize_event_value(const char *in, char *out, size_t cap);

/* Same safe-set rule as hapsim_sanitize_event_value, but without the 64-unit
 * display cap: unsafe code units become "_", C0/C1 and U+2028/U+2029 are
 * dropped, and the result is bounded only by `cap` (no "..." is appended).
 * Use for path= fields whose exact value is part of a contract and may be a
 * normal absolute path longer than 64 UTF-16 units (the etsstdlib path).
 * `cap` must be > 0. */
void hapsim_sanitize_event_path(const char *in, char *out, size_t cap);

/* Copy `len` bytes of `in` into `out`, dropping every code point that a
 * line-oriented consumer treats as a line break: LF, CR, VT, FF, FS, GS, RS,
 * NEL (U+0085), LS (U+2028) and PS (U+2029).  Every other byte, including
 * spaces, '=' and invalid UTF-8, is preserved verbatim.
 *
 * This is the "one physical line" projection used for the engine's diagnostic
 * and param-echo text.  The full display sanitizer above replaces every unsafe
 * character with '_', which would corrupt legitimate param values such as
 * "Persisted Model"; here the only contract is that an interpolated value can
 * never terminate the line and forge a second `HAPSIM-*` event.  `out` is
 * always NUL-terminated and the return value is the number of bytes written
 * (excluding the NUL).  `cap` must be > 0; a too-small buffer truncates.
 */
size_t hapsim_line_safe_copy(const char *in, size_t len, char *out, size_t cap);

/* Thin per-call wrapper: hands out one of four rotating buffers so a single
 * event line can carry several sanitized values without aliasing.  Engine
 * and shim are single-threaded; the buffer lives with the caller. */
typedef struct {
    char bufs[4][HAPSIM_EVENT_VALUE_CAP];
    unsigned next;
} HapsimEventValues;

static inline const char *hapsim_event_value(HapsimEventValues *ev,
                                             const char *value)
{
    char *out = ev->bufs[ev->next++ % 4u];
    hapsim_sanitize_event_value(value, out, HAPSIM_EVENT_VALUE_CAP);
    return out;
}

#ifdef __cplusplus
}
#endif

#endif /* HAPSIM_EVENT_SANITIZE_H */
