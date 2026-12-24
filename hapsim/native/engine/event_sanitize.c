/*
 * event_sanitize.c — display-form sanitizer shared by launcher.c and
 * runtime_shim.c.  See event_sanitize.h and DESIGN §7.13.
 */
#include "event_sanitize.h"

/* Decode one UTF-8 sequence, stopping at NUL.  An invalid or truncated
 * sequence yields U+FFFD and consumes one byte, matching how a JS string
 * would expose undecodable input (one replacement code unit). */
static size_t utf8_next(const unsigned char *s, unsigned int *cp)
{
    unsigned char b = s[0];
    if (b < 0x80) {
        *cp = b;
        return 1;
    }
    size_t need;
    unsigned int v;
    if ((b & 0xe0) == 0xc0) {
        need = 1;
        v = b & 0x1fu;
    } else if ((b & 0xf0) == 0xe0) {
        need = 2;
        v = b & 0x0fu;
    } else if ((b & 0xf8) == 0xf0) {
        need = 3;
        v = b & 0x07u;
    } else {
        *cp = 0xfffdu;
        return 1;
    }
    for (size_t k = 1; k <= need; k++) {
        unsigned char c = s[k];
        if (c == 0 || (c & 0xc0) != 0x80) {
            *cp = 0xfffdu;
            return 1;
        }
        v = (v << 6) | (c & 0x3fu);
    }
    *cp = v;
    return need + 1;
}

/* The safe set from bootstrap.js's TOKEN_UNSAFE: [^A-Za-z0-9._:@/+\-]. */
static int event_path_safe(unsigned int cp)
{
    return (cp >= 'A' && cp <= 'Z') || (cp >= 'a' && cp <= 'z') ||
           (cp >= '0' && cp <= '9') || cp == '.' || cp == '_' || cp == ':' ||
           cp == '@' || cp == '/' || cp == '+' || cp == '-';
}

/* Line-terminator set shared by the "one physical line" projection.  ASCII
 * breaks are dropped byte-wise; the two multi-byte breaks (NEL/LS/PS) are
 * dropped as whole UTF-8 sequences so the rest of the input stays untouched
 * (including invalid UTF-8, which a lossy decode would rewrite). */
static int line_break_byte(unsigned char c)
{
    return c == '\n' || c == '\r' || c == '\v' || c == '\f' || c == 0x1c ||
           c == 0x1d || c == 0x1e;
}

size_t hapsim_line_safe_copy(const char *in, size_t len, char *out, size_t cap)
{
    if (cap == 0)
        return 0;
    const unsigned char *p = (const unsigned char *)(in != NULL ? in : "");
    size_t n = 0;
    for (size_t i = 0; i < len; i++) {
        unsigned char c = p[i];
        if (line_break_byte(c))
            continue;
        if (c == 0xc2 && i + 1 < len && p[i + 1] == 0x85) {
            i++; /* NEL U+0085 */
            continue;
        }
        if (c == 0xe2 && i + 2 < len && p[i + 1] == 0x80 &&
            (p[i + 2] == 0xa8 || p[i + 2] == 0xa9)) {
            i += 2; /* LS U+2028 / PS U+2029 */
            continue;
        }
        if (n + 1 >= cap)
            break;
        out[n++] = (char)c;
    }
    out[n] = '\0';
    return n;
}

/* The sanitizer contract is documented in event_sanitize.h.  cap < 4 is
 * handled here so no caller can be written past its buffer. */
void hapsim_sanitize_event_value(const char *in, char *out, size_t cap)
{
    const unsigned char *p = (const unsigned char *)(in != NULL ? in : "");
    size_t n = 0;
    unsigned int units = 0;
    int truncated = 0;
    if (cap < 4) {
        if (cap > 0)
            out[0] = '\0';
        return;
    }
    while (*p != 0) {
        unsigned int cp;
        p += utf8_next(p, &cp);
        if (cp <= 0x1f || (cp >= 0x7f && cp <= 0x9f) || cp == 0x2028 ||
            cp == 0x2029)
            continue;
        int safe = cp < 0x80 && event_path_safe(cp);
        unsigned int need = cp > 0xffff ? 2u : 1u;
        if (units + need > HAPSIM_EVENT_VALUE_MAX || n + need + 4 > cap) {
            truncated = 1;
            break;
        }
        for (unsigned int k = 0; k < need; k++)
            out[n++] = safe ? (char)cp : '_';
        units += need;
    }
    if (truncated) {
        out[n++] = '.';
        out[n++] = '.';
        out[n++] = '.';
    }
    out[n] = '\0';
}

/* Same safe-set projection as hapsim_sanitize_event_value, without the
 * 64-unit display cap: normal absolute paths stay byte-identical while a
 * space, "=" or control character can still not forge a field or a line. */
void hapsim_sanitize_event_path(const char *in, char *out, size_t cap)
{
    const unsigned char *p = (const unsigned char *)(in != NULL ? in : "");
    size_t n = 0;
    if (cap == 0)
        return;
    while (*p != 0) {
        unsigned int cp;
        p += utf8_next(p, &cp);
        if (cp <= 0x1f || (cp >= 0x7f && cp <= 0x9f) || cp == 0x2028 ||
            cp == 0x2029)
            continue;
        int safe = cp < 0x80 && event_path_safe(cp);
        unsigned int need = cp > 0xffff ? 2u : 1u;
        if (n + need + 1 > cap)
            break;
        for (unsigned int k = 0; k < need; k++)
            out[n++] = safe ? (char)cp : '_';
    }
    out[n] = '\0';
}
