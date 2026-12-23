/*
 * Shared plumbing for the P5-A same-SONAME shims.
 *
 * Every shim is loaded by the image's musl loader because its SONAME matches
 * a DT_NEEDED/dlopen name in the framework closure.  This file provides:
 *
 *   - HAPSIM-SHIM-HIT logging (stderr and the per-instance log), with a
 *     per-symbol call counter so evidence can name entry points and counts;
 *   - the anti-self-recursion resolver: a shim that wants the real
 *     implementation must not dlopen its own SONAME (the loader would hand
 *     back the shim).  The resolver walks LD_LIBRARY_PATH in order, skips the
 *     shim directory (HAPSIM_SHIM_DIR) and this shim's own file, requires
 *     each candidate to be a regular file, and opens the first one that both
 *     loads and is not this shim, by absolute path with
 *     RTLD_LAZY | RTLD_LOCAL.  A candidate that exists but fails to load is
 *     logged (status=fail) and skipped; only a successful handle is cached,
 *     and a negative result is cached only after every component was tried.
 *
 * This is a spike: no MessageParcel/IPC wire semantics live here, and the
 * resolver is deliberately not RTLD_GLOBAL (real symbols must not enter the
 * global scope and shadow the shim).
 */
#ifndef HAPSIM_SHIM_COMMON_H
#define HAPSIM_SHIM_COMMON_H

#include <stddef.h>

/* Log one interception.  `via` is "entry", "stub" or "forward". */
void hapsim_shim_hit(const char *soname, const char *symbol, const char *via);

/* Generic traps generated from surface/<tag>.syms: log and return 0. */
long hapsim_shim_unhandled_samgr(long id, const char *symbol);
long hapsim_shim_unhandled_ipc(long id, const char *symbol);

/* Open the real library that carries `soname`, skipping this shim and the
 * shim directory.  Returns NULL only when no component yields a loadable
 * regular file.  `path` (optional) receives the path that was opened. */
void *hapsim_shim_resolve_real(const char *soname);
void *hapsim_shim_real_open(const char *soname, char *path, size_t path_size);

/* dlsym on the resolved real library; used by the forwarded entries. */
void *hapsim_shim_real_symbol(const char *soname, const char *symbol);

/* Log one line to stderr and the per-instance 0600 log (same channel as
 * HAPSIM-SHIM-HIT).  Used as the semantics core's logger. */
void hapsim_shim_log_line(const char *line);

/* Take/drop one strong reference on `refs` (the RefBase* held by an sptr) via
 * the real libutils.  Returns 0 on success, -1 when the symbol is missing;
 * the handle table refuses to store a reference it cannot retain. */
int hapsim_shim_ref_inc(void *refs, const void *owner);
int hapsim_shim_ref_dec(void *refs, const void *owner);

/* 1 when both RefBase symbols resolved; the semantics core refuses to store a
 * reference when this is 0 (fail-closed rather than a lifetime bug). */
int hapsim_shim_ref_available(void);

/* Record a fatal forward failure: a forwarded entry could not reach the real
 * implementation.  Writes a machine-readable status line to
 * $HAPSIM_SHIM_STATUS (launcher-provided, per instance) and logs the reason.
 * If that channel cannot be written (open/fstat/chmod/write fails), the process
 * hard-exits with status 3 instead of letting an empty pre-created file look
 * like success; the engine then never prints READY/BOOTSTRAP-OK.  A *missing*
 * HAPSIM_SHIM_STATUS is treated as "no channel" (standalone use): it is logged
 * and the caller still returns its controlled error.  On a successful status
 * write the caller returns its controlled error as before. */
void hapsim_shim_fatal(const char *soname, const char *symbol, const char *detail);

#endif
