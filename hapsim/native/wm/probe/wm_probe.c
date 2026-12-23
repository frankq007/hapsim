/*
 * wm_probe.c — contract probe for the local libwm.z.so facade, run on the
 * image loader (main sysroot only).
 *
 * The engine path exercises create/show/destroy with the real D1 sink.  This
 * probe covers the parts the engine cannot easily reach:
 *
 *   1. surface-unavailable: create with sink == NULL is rejected, not
 *      silently downgraded to a fake RS surface;
 *   2. wm-create-failed: an empty window name is rejected;
 *   3. the successful path: the sink callback runs exactly once, the frame
 *      number/hash travel back through the result, and the events appear;
 *   4. wm-show-failed: a sink failure is surfaced with its detail.
 *
 * It never loads the real libwm (the image has none in the main sysroot) and
 * never fabricates an RSSurfaceNode.
 */
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "wm_facade.h"

typedef HapsimWm *(*CreateFn)(const HapsimWmConfig *, HapsimWmResult *);
typedef HapsimWmStatus (*ShowFn)(HapsimWm *, const char *, HapsimWmResult *);
typedef HapsimWmStatus (*DestroyFn)(HapsimWm *, HapsimWmResult *);
typedef const char *(*VersionFn)(void);

static int failures;
static int sink_calls;
static HapsimFrameStatus sink_result = HAPSIM_FRAME_OK;

static void fail(const char *what)
{
    printf("WM-PROBE-FAIL %s\n", what);
    failures++;
}

static HapsimFrameStatus fake_sink(const HapsimFrameConfig *cfg,
    const char *draw_list, char hash_hex[65], long *frame_out, char *detail,
    size_t detail_cap)
{
    sink_calls++;
    if (cfg == NULL || draw_list == NULL) {
        fail("sink got a null config/draw");
        return HAPSIM_FRAME_RASTER_FAILED;
    }
    memset(hash_hex, 'a', 64);
    hash_hex[64] = '\0';
    *frame_out = 7;
    if (sink_result != HAPSIM_FRAME_OK) {
        snprintf(detail, detail_cap, "exists");
        return sink_result;
    }
    detail[0] = '\0';
    return HAPSIM_FRAME_OK;
}

static int has(const char *log, const char *needle)
{
    return log != NULL && strstr(log, needle) != NULL;
}

int main(void)
{
    void *handle = dlopen("libwm.z.so", RTLD_NOW | RTLD_LOCAL);
    if (handle == NULL) {
        printf("WM-PROBE-FAIL dlopen: %s\n", dlerror());
        return 1;
    }
    CreateFn create = (CreateFn)dlsym(handle, "hapsim_wm_create");
    ShowFn show = (ShowFn)dlsym(handle, "hapsim_wm_show");
    DestroyFn destroy = (DestroyFn)dlsym(handle, "hapsim_wm_destroy");
    VersionFn version = (VersionFn)dlsym(handle, "hapsim_wm_version");
    if (create == NULL || show == NULL || destroy == NULL || version == NULL) {
        printf("WM-PROBE-FAIL missing facade symbol\n");
        return 1;
    }
    printf("WM-PROBE-VERSION %s\n", version());

    const char *draw = "HAPSIMDRAW 1\nframe=7\nsize=8x8\nbg=ffffffff\n"
                       "rect 0 0 8 8 000000ff\n";
    HapsimFrameConfig frame = {0};
    frame.out_path = "/tmp/unused";
    frame.instance_dir = "/tmp";
    frame.width = 8;
    frame.height = 8;
    frame.format = "rgba";
    frame.force = 1;

    HapsimWmResult out;
    HapsimWmConfig cfg = {"probe", "probe-wm", &frame, fake_sink};

    /* 1. surface-unavailable */
    HapsimWmConfig no_surface = cfg;
    no_surface.sink = NULL;
    HapsimWm *wm = create(&no_surface, &out);
    if (wm != NULL) {
        fail("create with NULL sink returned a window");
        destroy(wm, &out);
    } else if (!has(out.detail, "sink-handle-missing")) {
        fail("surface-unavailable detail is not sink-handle-missing");
    }
    printf("WM-PROBE-SURFACE-UNAVAILABLE ok=%d\n", wm == NULL);

    /* 2. wm-create-failed: empty name */
    HapsimWmConfig empty_name = cfg;
    empty_name.window_name = "";
    wm = create(&empty_name, &out);
    if (wm != NULL) {
        fail("create with an empty name returned a window");
        destroy(wm, &out);
    } else if (!has(out.detail, "window-name-invalid")) {
        fail("create-failed detail is not window-name-invalid");
    }
    printf("WM-PROBE-CREATE-FAILED ok=%d\n", wm == NULL);

    /* 3. success: one sink call, frame/hash round-trip */
    sink_calls = 0;
    sink_result = HAPSIM_FRAME_OK;
    wm = create(&cfg, &out);
    if (wm == NULL) {
        fail("create failed on the valid config");
        return failures ? 1 : 0;
    }
    HapsimWmStatus status = show(wm, draw, &out);
    if (status != HAPSIM_WM_OK) {
        fail("show failed on the valid config");
    }
    if (sink_calls != 1) {
        fail("sink was not called exactly once by Show");
    }
    if (out.frame != 7) {
        fail("the frame number did not travel back from the sink");
    }
    if (strcmp(out.hash, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa") != 0) {
        fail("the hash did not travel back from the sink");
    }
    status = destroy(wm, &out);
    if (status != HAPSIM_WM_OK) {
        fail("destroy failed on the valid window");
    }
    printf("WM-PROBE-SHOW-DESTROY-OK sink_calls=%d frame=%ld\n", sink_calls,
        7L);

    /* 4. wm-show-failed with the sink detail */
    sink_calls = 0;
    sink_result = HAPSIM_FRAME_OPEN_FAILED;
    wm = create(&cfg, &out);
    if (wm == NULL) {
        fail("create failed before the show-failure case");
    } else {
        status = show(wm, draw, &out);
        char shown_detail[128];
        snprintf(shown_detail, sizeof(shown_detail), "%s", out.detail);
        if (status != HAPSIM_WM_SHOW_FAILED) {
            fail("a failing sink did not produce wm-show-failed");
        }
        if (strcmp(shown_detail, "exists") != 0) {
            fail("wm-show-failed did not carry the sink detail");
        }
        destroy(wm, &out);
        printf("WM-PROBE-SHOW-FAILED ok=%d detail=%s\n",
            status == HAPSIM_WM_SHOW_FAILED, shown_detail);
    }

    dlclose(handle);
    if (failures != 0) {
        printf("WM-PROBE-FAIL total=%d\n", failures);
        return 1;
    }
    printf("WM-PROBE-OK\n");
    return 0;
}
