/*
 * Effective library-search-path diagnostic (DESIGN §7.3.2).
 *
 * hapsim-launch prepends the shim directory to LD_LIBRARY_PATH before exec;
 * the engine prints the value it actually inherited after parsing
 * launcher.conf and before it dlopens the runtime.  The line is emitted only
 * when shim injection is active (HAPSIM_SHIM_MODE=prepend + HAPSIM_SHIM_DIR):
 * with the switch off, launch injects nothing and the engine environment and
 * output stay identical to pre-P5.
 *
 * Format (one line, key=value, quoted paths):
 *   HAPSIM-LDPATH mode=prepend shim="<abs>" order="<colon list>" \
 *                 first="<first component>" match=<0|1>
 */
#ifndef HAPSIM_SHIM_LDPATH_H
#define HAPSIM_SHIM_LDPATH_H

#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static inline void hapsim_report_ldpath(void)
{
    const char *mode = getenv("HAPSIM_SHIM_MODE");
    const char *shim = getenv("HAPSIM_SHIM_DIR");
    if (mode == NULL || strcmp(mode, "prepend") != 0 || shim == NULL || shim[0] == '\0')
        return;
    const char *order = getenv("LD_LIBRARY_PATH");
    if (order == NULL)
        order = "";
    size_t first_len = strcspn(order, ":");
    int match = first_len > 0 && strlen(shim) == first_len &&
                strncmp(order, shim, first_len) == 0;
    fprintf(stderr,
            "HAPSIM-LDPATH mode=prepend shim=\"%s\" order=\"%s\" first=\"%.*s\" match=%d\n",
            shim, order, (int)first_len, order, match);
    if (!match)
        fprintf(stderr, "HAPSIM-WARN shim-order-mismatch shim=\"%s\" first=\"%.*s\"\n",
                shim, (int)first_len, order);
}

#endif
