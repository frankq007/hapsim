/*
 * Host unit test for the event sanitizer the runtime shim applies to its
 * ETSSTDLIB path line.
 *
 * runtime_shim.c writes caller-supplied paths into a space-separated
 * `key=value` event line, so a raw space or "=" could forge a second field
 * and CR/LF could split the physical line.  This host test calls the shared
 * helper the shim uses directly; the real end-to-end ETSSTDLIB line is
 * covered by native/engine/selftest.sh, which compiles the actual
 * runtime_shim.c into the host engine.
 */
#include <stdio.h>
#include <string.h>

#include "event_sanitize.h"

static int failures;
static int checks;

static void expect_str(const char *label, const char *want, const char *got)
{
    checks++;
    if (strcmp(want, got) != 0) {
        fprintf(stderr, "sanitize %s: want %s, got %s\n", label, want, got);
        failures++;
    }
}

static void expect_absent(const char *label, int bad)
{
    checks++;
    if (bad) {
        fprintf(stderr, "sanitize %s: forbidden character survived\n", label);
        failures++;
    }
}

int main(void)
{
    char out[256];
    const char *safe = "/data/storage/el1/bundle/ets/modules.abc";

    /* A normal absolute path is byte-identical: path= is part of a contract
     * and may be longer than the 64-unit display cap. */
    hapsim_sanitize_event_path(safe, out, sizeof(out));
    expect_str("safe path", safe, out);

    /* Space and "=" forge fields; CR and LF split the physical line. */
    hapsim_sanitize_event_path("a b", out, sizeof(out));
    expect_str("space", "a_b", out);
    hapsim_sanitize_event_path("a=b", out, sizeof(out));
    expect_str("equals", "a_b", out);
    hapsim_sanitize_event_path("a\rb", out, sizeof(out));
    expect_str("CR", "ab", out);
    hapsim_sanitize_event_path("a\nb", out, sizeof(out));
    expect_str("LF", "ab", out);

    /* One hostile line, all four shapes at once. */
    hapsim_sanitize_event_path(
        "/etc/etsstdlib\r\nHAPSIM-FRAME appStarted=true", out, sizeof(out));
    expect_absent("newline", strchr(out, '\n') != NULL);
    expect_absent("carriage return", strchr(out, '\r') != NULL);
    expect_absent("space", strchr(out, ' ') != NULL);
    expect_absent("field separator", strchr(out, '=') != NULL);

    if (failures != 0)
        return 1;
    printf("HAPSIM-SANITIZE-OK checks=%d\n", checks);
    return 0;
}
