/*
 * wm_facade.h — the C ABI between the engine and the local libwm.z.so.
 *
 * Everything inside libwm is C++ (OHOS::Rosen::Window and its local subclass);
 * the engine is C and only ever sees these opaque handles and plain structs.
 * The ABI is deliberately narrow:
 *
 *   create(instance, window name, surface, sink) -> handle
 *   show(handle, draw list)                      -> writes the D1 frame
 *   destroy(handle)                              -> releases the object
 *
 * "surface" is the D1 frame sink handle (a HapsimFrameConfig plus its write
 * function), not an RSSurfaceNode.  GetSurfaceNode() returns null on purpose;
 * no RS object is fabricated.  A missing sink is the typed surface-unavailable
 * failure, never a silent fallback to the frame writer.
 *
 * The caller and the local Window object are built from the same headers in
 * the same build.  This is not an ABI promise for the image's prebuilt
 * ACE/AbilityRuntime (their vtable differs; see spikes/p5d/README.md §10).
 */
#ifndef HAPSIM_WM_FACADE_H
#define HAPSIM_WM_FACADE_H

#include <stddef.h>

#include "../framesink/framesink.h"

#ifdef __cplusplus
extern "C" {
#endif

#define HAPSIM_WM_DETAIL_MAX 128

typedef struct HapsimWm HapsimWm;

/* The D1 frame sink write, passed as a function pointer so the libwm DSO
 * links no second copy of the sink. */
typedef HapsimFrameStatus (*HapsimWmSinkFn)(const HapsimFrameConfig *cfg,
                                            const char *draw_list,
                                            char hash_hex[65], long *frame_out,
                                            char *detail, size_t detail_cap);

typedef struct {
    const char *instance;
    const char *window_name;
    /* The surface handle: D1 sink config.  NULL means no surface. */
    const HapsimFrameConfig *frame;
    HapsimWmSinkFn sink;
} HapsimWmConfig;

typedef enum {
    HAPSIM_WM_OK = 0,
    HAPSIM_WM_CREATE_FAILED = 1,
    HAPSIM_WM_SHOW_FAILED = 2,
    HAPSIM_WM_SURFACE_UNAVAILABLE = 3,
    /* Defensive: the local Destroy override always returns WM_OK in D2. */
    HAPSIM_WM_DESTROY_FAILED = 4
} HapsimWmStatus;

typedef struct {
    char hash[65];
    long frame;
    char detail[HAPSIM_WM_DETAIL_MAX];
} HapsimWmResult;

/* All three print their own HAPSIM-WM-* events on stdout.  `out` may be NULL.
 * On success `out` carries the frame number and the SHA-256 the sink returned. */
HapsimWm *hapsim_wm_create(const HapsimWmConfig *cfg, HapsimWmResult *out);
HapsimWmStatus hapsim_wm_show(HapsimWm *wm, const char *draw_list,
                              HapsimWmResult *out);
HapsimWmStatus hapsim_wm_destroy(HapsimWm *wm, HapsimWmResult *out);
const char *hapsim_wm_version(void);

#ifdef __cplusplus
}
#endif

#endif /* HAPSIM_WM_FACADE_H */
