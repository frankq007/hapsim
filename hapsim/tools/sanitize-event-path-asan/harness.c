/*
 * Fixed harness for tools/sanitize-event-path-asan/run.sh.
 *
 * run.sh extracts utf8_next/event_path_safe/hapsim_sanitize_event_value from
 * native/engine/event_sanitize.c and prepends them (plus a
 * sanitize_event_path wrapper) to this file, so the functions are declared
 * before use.  Do not compile this file by itself.
 *
 * Every case runs with exact-size malloc buffers for cap=0..8 and cap=80:
 * ASAN reports any write at or past buf[cap].  In addition the harness checks
 * that cap==0 writes nothing, 1<=cap<4 writes only an empty string, cap>=4 is
 * NUL-terminated inside the buffer, nothing is written past the terminator,
 * and cap=80 gets the exact expected sanitized value.
 */
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define SENTINEL 0x5a

static int failures;
static int checks;

static void fail(const char *label, size_t cap, const char *why)
{
    printf("FAIL %-12s cap=%-3zu %s\n", label, cap, why);
    failures++;
}

/* Characters the sanitized display form may contain (TOKEN_UNSAFE's safe set;
 * "_" is both a safe character and the replacement). */
static int display_char(unsigned char c)
{
    return (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') ||
           (c >= '0' && c <= '9') || c == '.' || c == '_' || c == ':' ||
           c == '@' || c == '/' || c == '+' || c == '-';
}

static void run_case(const char *label, const char *in, const char *want80)
{
    static const size_t caps[] = {0, 1, 2, 3, 4, 5, 6, 7, 8, 80};

    for (size_t i = 0; i < sizeof(caps) / sizeof(caps[0]); i++) {
        size_t cap = caps[i];
        checks++;
        if (cap == 0) {
            /* Must not touch the buffer at all; NULL makes a write fatal. */
            sanitize_event_path(in, NULL, 0);
            continue;
        }
        unsigned char *buf = malloc(cap); /* exact size: ASAN watches the edge */
        if (buf == NULL) {
            fail(label, cap, "malloc failed");
            continue;
        }
        memset(buf, SENTINEL, cap);
        sanitize_event_path(in, (char *)buf, cap);

        if (memchr(buf, 0, cap) == NULL) {
            fail(label, cap, "not NUL-terminated within cap");
        } else if (cap < 4) {
            if (buf[0] != 0)
                fail(label, cap, "cap<4 must yield an empty string");
            for (size_t k = 1; k < cap; k++)
                if (buf[k] != SENTINEL)
                    fail(label, cap, "cap<4 wrote past out[0]");
        } else {
            size_t len = strlen((char *)buf);
            for (size_t k = 0; k < len; k++)
                if (!display_char(buf[k]))
                    fail(label, cap, "non-display byte in output");
            for (size_t k = len + 1; k < cap; k++)
                if (buf[k] != SENTINEL)
                    fail(label, cap, "wrote past the terminator");
            if (cap == 80 && strcmp((char *)buf, want80) != 0) {
                printf("FAIL %-12s cap=%-3zu got=\"%s\" want=\"%s\"\n",
                       label, cap, (char *)buf, want80);
                failures++;
            }
        }
        free(buf);
    }
}

int main(void)
{
    /* 40 x U+1F600: 80 UTF-16 units, so 32 emoji (64 units) then "...". */
    char emoji[1 + 40 * 4];
    for (int i = 0; i < 40; i++)
        memcpy(emoji + i * 4, "\xf0\x9f\x98\x80", 4);
    emoji[40 * 4] = '\0';
    char want_emoji[68];
    memset(want_emoji, '_', 64);
    memcpy(want_emoji + 64, "...", 4);

    /* 100 ASCII units: 64 then "...". */
    char longa[101];
    memset(longa, 'a', 100);
    longa[100] = '\0';
    char want_longa[68];
    memset(want_longa, 'a', 64);
    memcpy(want_longa + 64, "...", 4);

    run_case("clean", "/tmp/x/frame.rgba", "/tmp/x/frame.rgba");
    run_case("injection", "f.rgba appStarted=true", "f.rgba_appStarted_true");
    run_case("controls", "a\tb\x1b" "c\x7f" "d\xc2\x9d" "e\xe2\x80\xa8" "f",
             "abcdef");
    run_case("emoji-x40", emoji, want_emoji);
    run_case("ascii-x100", longa, want_longa);
    run_case("trunc-seq", "a\xe2\x80", "a__");
    run_case("overlong", "\xc0\xaf", "/");
    run_case("null-in", NULL, "");

    if (failures != 0) {
        printf("SANITIZE-EVENT-PATH-ASAN-FAIL checks=%d failures=%d\n", checks,
               failures);
        return 1;
    }
    printf("SANITIZE-EVENT-PATH-ASAN-OK checks=%d\n", checks);
    return 0;
}
