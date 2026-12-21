/*
 * P0.6 first-frame probe: rasterize a frame with the device's own ArkUI /
 * Rosen graphics stack, without RenderService and without a GPU.
 *
 * libace_compatible.z.so pulls in librender_service_client.z.so and
 * lib2d_graphics.z.so (Skia).  Rosen's RSRecordCmdUtils creates a
 * RecordingCanvas (a NoDrawCanvas) that records drawing into a DrawCmdList
 * entirely on the client side, without any RS node or IPC.  The recorded
 * list is replayed onto a CPU raster surface
 * (Drawing::Surface::MakeRasterN32Premul) and encoded as PNG -- again by the
 * image's own Skia.
 *
 * Nothing here talks to RenderService, samgr or EGL, so it works on a
 * headless WSL2 host where the emulator's /dev/teleport_express GPU device
 * does not exist.
 *
 * This is deliberately plain C: the image libraries use libc++ with the
 * std::__h inline namespace, while the SDK clang headers use std::__n1.
 * Calling through exact mangled names avoids needing a compatible STL.
 * shared_ptr appears only as an opaque two-word value (pointer + control
 * block), and Brush is an opaque buffer initialized by the device's own
 * constructor.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <execinfo.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef struct {
    void *ptr;
    void *ctrl;
} shared_ptr_t;

typedef struct {
    float x, y;
} pointf_t;

typedef struct {
    float left, top, right, bottom;
} rectf_t;

/* The device's ark target options code calls these (declared by the image as
 * plain C).  The libraries are dlopen'd after main starts, so exporting them
 * from the executable is enough for the global symbol scope. */
__attribute__((visibility("default"))) const char *GetHardwareModel(void)
{
    return "hapsim";
}
__attribute__((visibility("default"))) const char *GetProductModel(void)
{
    return "hapsim";
}

/* Optional fault backtrace (HAPSIM_BT=1).  The image libraries are stripped
 * but exported symbols still name the failing call via dladdr. */
static void fault_handler(int sig, siginfo_t *info, void *uc)
{
    (void)uc;
    char line[256];
    int n = snprintf(line, sizeof(line), "\nfirst-frame: signal %d at %p\n",
        sig, info ? info->si_addr : NULL);
    if (n > 0) {
        (void)write(2, line, (size_t)n);
    }
    void *frames[32];
    int count = backtrace(frames, 32);
    for (int i = 0; i < count; i++) {
        Dl_info dli;
        if (dladdr(frames[i], &dli) != 0 && dli.dli_fname != NULL) {
            n = snprintf(line, sizeof(line), "  #%d %p %s+0x%lx (%s)\n", i,
                frames[i], dli.dli_sname ? dli.dli_sname : "?",
                (unsigned long)((char *)frames[i] - (char *)dli.dli_saddr),
                dli.dli_fname);
        } else {
            n = snprintf(line, sizeof(line), "  #%d %p\n", i, frames[i]);
        }
        if (n > 0) {
            (void)write(2, line, (size_t)n);
        }
    }
    _exit(77);
}

static void install_fault_handler(void)
{
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_sigaction = fault_handler;
    sa.sa_flags = SA_SIGINFO;
    sigaction(SIGSEGV, &sa, NULL);
    sigaction(SIGABRT, &sa, NULL);
    sigaction(SIGBUS, &sa, NULL);
}

static void die(const char *what, const char *detail)
{
    fprintf(stderr, "first-frame: %s%s%s\n", what, detail ? ": " : "",
        detail ? detail : "");
    exit(2);
}

static void *need(void *handle, const char *name)
{
    void *p = dlsym(handle, name);
    if (p == NULL) {
        fprintf(stderr, "first-frame: missing symbol %s\n", name);
        exit(3);
    }
    return p;
}

typedef struct {
    int32_t left, top, right, bottom;
} recti_t;

/* RSRecordCmdUtils: records drawing without any RS node or IPC. */
/* std::shared_ptr is non-trivial, so the Itanium C++ ABI returns it through
 * a hidden pointer in RDI and takes `this` in RSI.  shared_ptr arguments are
 * likewise passed by invisible reference.  Declaring these as plain C struct
 * returns would corrupt the caller's stack. */
typedef void (*utils_ctor_fn)(void *);
typedef void *(*utils_begin_fn)(void *, const recti_t *);
typedef void (*utils_finish_fn)(void *ret, void *self);
typedef void (*record_playback_fn)(void *, void *);
typedef void (*draw_color_fn)(void *, uint32_t, int);
typedef void (*draw_rect_fn)(void *, const rectf_t *);
typedef void (*draw_circle_fn)(void *, const pointf_t *, float);
typedef void (*draw_text_fn)(void *, const void *, float, float);
typedef void (*attach_brush_fn)(void *, const void *);
typedef void (*brush_ctor_fn)(void *, int);
typedef void (*typeface_make_fn)(void *ret, const char *, int);
typedef void (*font_ctor_fn)(void *);
typedef void (*font_set_typeface_fn)(void *, const shared_ptr_t *);
typedef void (*font_set_size_fn)(void *, float);
typedef void (*textblob_make_fn)(void *ret, const char *, const void *, int);
/* Surface::MakeRasterN32Premul(int, int) */
typedef void (*surface_make_fn)(void *ret, int, int);
typedef void (*surface_canvas_fn)(void *ret, void *self);
typedef void (*snapshot_fn)(void *ret, const void *self);
typedef void (*encode_fn)(void *ret, const void *self, int, int);
typedef const void *(*data_ptr_fn)(const void *);
typedef size_t (*data_size_fn)(const void *);

typedef struct {
    void *title;
    void *card_title;
    void *card_sub;
    void *button;
} blobs_t;

static void draw_ui_frame(void *canvas, attach_brush_fn attach_brush,
    brush_ctor_fn brush_ctor, draw_color_fn draw_color,
    draw_rect_fn draw_rect, draw_circle_fn draw_circle)
{
    /* Brush is an opaque device-side object; 256 bytes is comfortably larger
     * than the current layout and the constructor initializes all of it. */
    union {
        max_align_t align;
        unsigned char bytes[256];
    } brush;

    /* Page background. */
    draw_color(canvas, 0xFF101014u, 3 /* BlendMode::SRC_OVER */);

    /* App bar. */
    brush_ctor(&brush, (int)0xFF0A59F7u);
    attach_brush(canvas, &brush);
    rectf_t bar = { 0.f, 0.f, 360.f, 56.f };
    draw_rect(canvas, &bar);

    /* Card. */
    brush_ctor(&brush, (int)0xFF1C1C24u);
    attach_brush(canvas, &brush);
    rectf_t card = { 16.f, 80.f, 344.f, 248.f };
    draw_rect(canvas, &card);

    /* Accent circle inside the card. */
    brush_ctor(&brush, (int)0xFF48B0FFu);
    attach_brush(canvas, &brush);
    pointf_t center = { 60.f, 140.f };
    draw_circle(canvas, &center, 24.f);

    /* Two "list rows" as flat bars. */
    brush_ctor(&brush, (int)0xFF2A2A34u);
    attach_brush(canvas, &brush);
    rectf_t row1 = { 16.f, 272.f, 344.f, 316.f };
    draw_rect(canvas, &row1);
    rectf_t row2 = { 16.f, 328.f, 344.f, 372.f };
    draw_rect(canvas, &row2);

    /* Bottom action bar in the accent color. */
    brush_ctor(&brush, (int)0xFF0A59F7u);
    attach_brush(canvas, &brush);
    rectf_t action = { 16.f, 584.f, 344.f, 624.f };
    draw_rect(canvas, &action);
}

/* Text is drawn directly on the CPU canvas: RecordingCanvas serializes text as
 * a typeface id that is resolved through Typeface::RegisterCallBackFunc, which
 * only the full ACE/RS stack installs.  In this standalone process the
 * recorded text op is dropped at playback, so keep text out of the command
 * list and rasterize it with the same Skia canvas. */
static void draw_text_layer(void *canvas, const blobs_t *blobs,
    attach_brush_fn attach_brush, brush_ctor_fn brush_ctor,
    draw_text_fn draw_text)
{
    union {
        max_align_t align;
        unsigned char bytes[256];
    } brush;

    brush_ctor(&brush, (int)0xFFFFFFFFu);
    attach_brush(canvas, &brush);
    if (blobs->title != NULL) {
        draw_text(canvas, blobs->title, 20.f, 37.f);
    }
    if (blobs->card_title != NULL) {
        draw_text(canvas, blobs->card_title, 100.f, 144.f);
    }
    if (blobs->card_sub != NULL) {
        draw_text(canvas, blobs->card_sub, 100.f, 172.f);
    }
    if (blobs->button != NULL) {
        draw_text(canvas, blobs->button, 152.f, 611.f);
    }
}

int main(int argc, char **argv)
{
    const char *out = argc > 1 ? argv[1] : "first-frame.png";
    const int width = 360;
    const int height = 640;
    if (getenv("HAPSIM_BT") != NULL) {
        install_fault_handler();
    }

    void *ace = dlopen("libace_compatible.z.so", RTLD_NOW | RTLD_GLOBAL);
    if (ace == NULL) {
        die("dlopen(libace_compatible.z.so)", dlerror());
    }
    fprintf(stderr, "stage: dlopen ok\n");

    utils_ctor_fn utils_ctor = (utils_ctor_fn)need(ace,
        "_ZN4OHOS5Rosen16RSRecordCmdUtilsC1Ev");
    utils_begin_fn utils_begin = (utils_begin_fn)need(ace,
        "_ZN4OHOS5Rosen16RSRecordCmdUtils14BeginRecordingERNS0_7Drawing5RectIE");
    utils_finish_fn utils_finish = (utils_finish_fn)need(ace,
        "_ZN4OHOS5Rosen16RSRecordCmdUtils15FinishRecordingEv");
    record_playback_fn record_playback = (record_playback_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing9RecordCmd8PlaybackEPNS1_6CanvasE");
    draw_color_fn draw_color = (draw_color_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing15RecordingCanvas9DrawColorEjNS1_9BlendModeE");
    draw_rect_fn draw_rect = (draw_rect_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing15RecordingCanvas8DrawRectERKNS1_5RectFE");
    draw_circle_fn draw_circle = (draw_circle_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing15RecordingCanvas10DrawCircleERKNS1_6PointFEf");
    draw_text_fn draw_text = (draw_text_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing10CoreCanvas12DrawTextBlobEPKNS1_8TextBlobEff");
    typeface_make_fn typeface_make = (typeface_make_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing8Typeface12MakeFromFileEPKci");
    font_ctor_fn font_ctor = (font_ctor_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing4FontC1Ev");
    font_set_typeface_fn font_set_typeface = (font_set_typeface_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing4Font11SetTypefaceENSt3__h10shared_ptrINS1_8TypefaceEEE");
    font_set_size_fn font_set_size = (font_set_size_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing4Font7SetSizeEf");
    textblob_make_fn textblob_make = (textblob_make_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing8TextBlob14MakeFromStringEPKcRKNS1_4FontENS1_12TextEncodingE");
    attach_brush_fn attach_brush = (attach_brush_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing10CoreCanvas11AttachBrushERKNS1_5BrushE");
    brush_ctor_fn brush_ctor = (brush_ctor_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing5BrushC1Ei");
    surface_make_fn make_surface = (surface_make_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing7Surface19MakeRasterN32PremulEii");
    surface_canvas_fn get_canvas = (surface_canvas_fn)need(ace,
        "_ZN4OHOS5Rosen7Drawing7Surface9GetCanvasEv");
    snapshot_fn snapshot = (snapshot_fn)need(ace,
        "_ZNK4OHOS5Rosen7Drawing7Surface16GetImageSnapshotEv");
    encode_fn encode = (encode_fn)need(ace,
        "_ZNK4OHOS5Rosen7Drawing5Image12EncodeToDataENS1_18EncodedImageFormatEi");
    data_ptr_fn data_ptr = (data_ptr_fn)need(ace,
        "_ZNK4OHOS5Rosen7Drawing4Data7GetDataEv");
    data_size_fn data_size = (data_size_fn)need(ace,
        "_ZNK4OHOS5Rosen7Drawing4Data7GetSizeEv");

    fprintf(stderr, "stage: symbols ok\n");

    /* RSRecordCmdUtils owns the recording canvas and turns it into a
     * RecordCmd.  Unlike RSCanvasNode it never touches RSTransactionProxy,
     * so no RenderService/samgr connection is attempted. */
    union {
        max_align_t align;
        unsigned char bytes[128];
    } utils;
    utils_ctor(&utils);
    recti_t bounds = { 0, 0, width, height };
    void *canvas = utils_begin(&utils, &bounds);
    fprintf(stderr, "stage: recording canvas %p\n", canvas);
    if (canvas == NULL) {
        die("RSRecordCmdUtils::BeginRecording returned null", NULL);
    }
    /* Text needs a typeface from the image's font files.  The run script
     * extracts /system/fonts/HarmonyOS_Sans.ttf and passes it here; without
     * it the frame is drawn without text rather than failing. */
    blobs_t blobs = { NULL, NULL, NULL, NULL };
    const char *font_path = getenv("HAPSIM_FONT");
    if (font_path != NULL && font_path[0] != '\0') {
        shared_ptr_t typeface = { NULL, NULL };
        typeface_make(&typeface, font_path, 0);
        if (typeface.ptr != NULL) {
            union {
                max_align_t align;
                unsigned char bytes[512];
            } font;
            font_ctor(&font);
            font_set_typeface(&font, &typeface);
            font_set_size(&font, 20.f);
            textblob_make(&blobs.title, "hapsim", &font, 0 /* UTF8 */);
            font_set_size(&font, 18.f);
            textblob_make(&blobs.card_title, "ArkUI first frame", &font, 0);
            font_set_size(&font, 13.f);
            textblob_make(&blobs.card_sub, "recorded by libace + Skia", &font, 0);
            font_set_size(&font, 16.f);
            textblob_make(&blobs.button, "OPEN", &font, 0);
        } else {
            fprintf(stderr, "warning: cannot load typeface %s; text skipped\n",
                font_path);
        }
    }

    draw_ui_frame(canvas, attach_brush, brush_ctor, draw_color, draw_rect,
        draw_circle);

    shared_ptr_t record = { NULL, NULL };
    utils_finish(&record, &utils);
    fprintf(stderr, "stage: record cmd %p\n", record.ptr);
    if (record.ptr == NULL) {
        die("RSRecordCmdUtils::FinishRecording returned null", NULL);
    }

    fprintf(stderr, "stage: making surface\n");
    shared_ptr_t surface = { NULL, NULL };
    make_surface(&surface, width, height);
    fprintf(stderr, "stage: surface %p\n", surface.ptr);
    if (surface.ptr == NULL) {
        die("MakeRasterN32Premul returned null", NULL);
    }
    shared_ptr_t cpu_canvas = { NULL, NULL };
    get_canvas(&cpu_canvas, surface.ptr);
    if (cpu_canvas.ptr == NULL) {
        die("Surface::GetCanvas returned null", NULL);
    }

    record_playback(record.ptr, cpu_canvas.ptr);
    fprintf(stderr, "stage: playback ok\n");
    draw_text_layer(cpu_canvas.ptr, &blobs, attach_brush, brush_ctor, draw_text);
    fprintf(stderr, "stage: text overlay drawn\n");

    shared_ptr_t image = { NULL, NULL };
    snapshot(&image, surface.ptr);
    if (image.ptr == NULL) {
        die("GetImageSnapshot returned null", NULL);
    }
    /* EncodedImageFormat::PNG == 1 */
    shared_ptr_t png = { NULL, NULL };
    encode(&png, image.ptr, 1, 100);
    if (png.ptr == NULL) {
        die("Image::EncodeToData(PNG) returned null", NULL);
    }
    const void *data = data_ptr(png.ptr);
    size_t size = data_size(png.ptr);
    if (data == NULL || size == 0) {
        die("encoded PNG is empty", NULL);
    }

    FILE *fp = fopen(out, "wb");
    if (fp == NULL) {
        die("fopen", out);
    }
    if (fwrite(data, 1, size, fp) != size) {
        fclose(fp);
        die("short write", out);
    }
    fclose(fp);

    printf("FIRST-FRAME-OK %s %dx%d %zu bytes\n", out, width, height, size);
    return 0;
}
