/*
 * framesink.h — the P5-D1 software frame sink.
 *
 * The page/facade decides *what* to draw and hands the engine a compact,
 * deterministic draw list (see arkts/bootstrap/bootstrap.js: HAPSIMDRAW 1).
 * The ArkTS runtime has no filesystem, so the C engine parses that list,
 * rasterizes it on the CPU, and writes the frame.  This module is the only
 * place that touches pixels or the frame file.
 *
 * Why a self-written rasterizer instead of the image's libskia_canvaskit:
 *   - Skia loads and rasterizes correctly (probe evidence in
 *     spikes/p5d/README.md §9), but libskia_canvaskit.z.so lives only in the
 *     P0.6 graphics closure (.work/sysroot-p06, ~273 MB), not in the main
 *     image sysroot the P3/P5-D0 gates run on.  Using it would make this
 *     hard gate depend on that closure, EGL/GLESv3 and ICU, and would mix two
 *     extracted sysroots (two libc++ copies) in the ArkTS-host process.
 *   - A ~300-line rasterizer (solid rects + an embedded 8x8 ASCII font) needs
 *     no library, no font file, and is byte-deterministic by construction.
 * See spikes/p5d/README.md §9 for the full evidence and the decision.
 */
#ifndef HAPSIM_FRAMESINK_H
#define HAPSIM_FRAMESINK_H

#include <stddef.h>

/* Limits.  The frame-size cap bounds the single allocation the sink makes
 * (W*H*4 bytes) and is checked by both the CLI and the engine:
 *   - each dimension 1..4096 (no multiply overflow, no absurd lines)
 *   - W*H <= 2,097,152 pixels (8 MiB of RGBA8).
 * A PNG (stored deflate, see below) is additionally capped at 2 MiB total
 * file bytes (all chunks); larger frames must use rgba or pam. */
#define HAPSIM_FRAME_MAX_DIM 4096
#define HAPSIM_FRAME_MAX_PIXELS 2097152u
#define HAPSIM_FRAME_MAX_PNG_BYTES 2097152u

typedef enum {
    HAPSIM_FRAME_OK = 0,
    /* width/height outside the limits above (config class; the launcher
     * rejects this before the runtime starts, this is the defense in depth). */
    HAPSIM_FRAME_SIZE_INVALID,
    /* The output file could not be validated, opened or written (path escape,
     * already exists without force, symlink, permissions, disk error). */
    HAPSIM_FRAME_OPEN_FAILED,
    /* The draw list was malformed, the frame could not be allocated, or the
     * rasterizer rejected it. */
    HAPSIM_FRAME_RASTER_FAILED,
    /* PNG encoding failed or would exceed HAPSIM_FRAME_MAX_PNG_BYTES. */
    HAPSIM_FRAME_PNG_FAILED
} HapsimFrameStatus;

typedef struct {
    const char *out_path;     /* absolute path (resolved by the launcher) */
    const char *instance_dir; /* containment root; both are realpath'd here */
    int width;
    int height;
    const char *format; /* "rgba" (rgba8 + text header), "pam", or "png" */
    int force;          /* overwrite an existing regular file */
} HapsimFrameConfig;

/* Validate, rasterize and write one frame.  On success fills hash_hex (needs
 * 65 bytes) with the SHA-256 of the exact bytes written and returns
 * HAPSIM_FRAME_OK.  On failure fills detail (may be empty) and returns a
 * typed status; nothing is left behind.  Emits no stdout event (the caller
 * owns the event stream); non-ASCII text warnings go to stderr. */
HapsimFrameStatus hapsim_frame_sink_write(const HapsimFrameConfig *cfg,
                                          const char *draw_list, char hash_hex[65],
                                          long *frame_out, char *detail,
                                          size_t detail_cap);

#endif /* HAPSIM_FRAMESINK_H */
