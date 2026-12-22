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
 *     back the shim).  The resolver walks LD_LIBRARY_PATH, skips the shim
 *     directory (HAPSIM_SHIM_DIR) and this shim's own file, then opens the
 *     first real file by absolute path with RTLD_LAZY | RTLD_LOCAL.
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
 * shim directory.  Returns NULL when no real file exists.  `path` (optional)
 * receives the absolute path that was opened. */
void *hapsim_shim_resolve_real(const char *soname);
void *hapsim_shim_real_open(const char *soname, char *path, size_t path_size);

/* dlsym on the resolved real library; used by the single forward probe. */
void *hapsim_shim_real_symbol(const char *soname, const char *symbol);

#endif
