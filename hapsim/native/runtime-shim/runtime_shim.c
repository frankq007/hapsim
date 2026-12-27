/*
 * runtime_shim.c — ArkVM JSNApi ABI adapter for the P4 bootstrap entry.
 *
 * The symbol set below is the one verified in docs/RUNTIME-FROM-IMAGE.md §5:
 * CreateJSVM, ExecuteModuleBufferSecure, GetExportObjectFromOhmUrl,
 * JSValueRef::IsFunction, StringRef::NewFromUtf8, ArrayRef::New,
 * ArrayRef::SetValueAt and FunctionRef::Call.  HasPendingException stays the
 * only way to prove success, so it remains optional in the symbol table but
 * decisive for the result code.
 *
 * Local<T> is a single uintptr_t in this ABI (jsnapi_expo.h), so it travels
 * as an integer over these C function pointers.  That is the same assumption
 * the existing 24-byte std::__h::string adapter makes.
 */
#define _POSIX_C_SOURCE 200809L

#include "runtime_shim.h"

#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../engine/event_sanitize.h"
#include "../framesink/framesink.h"
#include "../wm/wm_facade.h"

typedef void *(*CreateJSVM)(const void *option);
typedef bool (*ExecBuffer)(void *vm, const unsigned char *buf, int size,
                           const void *entry, const void *filename,
                           int needUpdate, void *data);
typedef bool (*ExecModuleSecure)(void *vm, unsigned char *buf, int size,
                                 const void *filename, int needUpdate,
                                 void *fileMapper);
typedef uintptr_t (*GetExportFn)(void *vm, const void *ohm_url,
                                 const void *key);
typedef bool (*IsFunctionFn)(void *self, const void *vm);
typedef uintptr_t (*StringNewFn)(const void *vm, const char *utf8, int length);
typedef uintptr_t (*ArrayNewFn)(const void *vm, unsigned int length);
typedef bool (*ArraySetFn)(const void *vm, uintptr_t array,
                           unsigned int index, uintptr_t value);
typedef uintptr_t (*CallFn)(void *self, const void *vm, uintptr_t this_obj,
                            const uintptr_t *argv, int argc, bool is_new);
/* P8-E: ExecuteModuleBuffer(vm, buf, size, filename, needUpdate) executes one
 * module record from an already-loaded abc buffer.  The shim uses it for the
 * pre-executed kit mocks and for the chain's sibling page records.  It is the
 * 5-argument overload, distinct from the 7-argument script Execute above. */
typedef bool (*ExecModuleBufferFn)(void *vm, const unsigned char *buf, int size,
                                   const void *filename, bool needUpdate);
/* P8-E kit registration: only resolved when entry_mocks_abc is set. */
typedef void (*SetStringFn)(void *vm, const void *value);
typedef void (*SetMockListFn)(void *vm, const void *value);
typedef uintptr_t (*GetGlobalFn)(const void *vm);
typedef bool (*HasPendingFn)(const void *vm);
typedef void (*EnableUncaughtFn)(void *vm);
typedef void (*PrintExceptionFn)(const void *vm);
typedef uintptr_t (*GetAndClearFn)(const void *vm);
typedef void (*DestroyJSVM)(void *vm);
/* P5-D1: turn the page entry's returned object into its `draw` string.  These
 * are ordinary member functions (implicit `this`, then the vm).  All five are
 * present in the image runtime; the frame path fails closed if any is absent. */
typedef uintptr_t (*ObjGetFn)(void *self, const void *vm, const char *key);
typedef uintptr_t (*ValueToStringFn)(void *self, const void *vm);
typedef int (*StrUtf8LenFn)(void *self, const void *vm, bool);
typedef int (*StrWriteUtf8Fn)(void *self, const void *vm, char *buf,
                              unsigned int cap, bool);

#define SYM_CREATE "_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE"
#define SYM_EXEC                                                                     \
    "_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv"
#define SYM_EXECM                                                                    \
    "_ZN5panda6JSNApi25ExecuteModuleBufferSecureEPNS_10ecmascript6EcmaVMEPhiRKNSt3__h12basic_stringIcNS5_11char_traitsIcEENS5_9allocatorIcEEEEbPv"
#define SYM_EXPORT                                                                   \
    "_ZN5panda6JSNApi25GetExportObjectFromOhmUrlEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEESC_"
#define SYM_ISFN "_ZN5panda10JSValueRef10IsFunctionEPKNS_10ecmascript6EcmaVME"
#define SYM_STR                                                                      \
    "_ZN5panda9StringRef11NewFromUtf8EPKNS_10ecmascript6EcmaVMEPKci"
#define SYM_ARR "_ZN5panda8ArrayRef3NewEPKNS_10ecmascript6EcmaVMEj"
#define SYM_ARRSET                                                                   \
    "_ZN5panda8ArrayRef10SetValueAtEPKNS_10ecmascript6EcmaVMENS_5LocalINS_10JSValueRefEEEjS7_"
#define SYM_CALL                                                                     \
    "_ZN5panda11FunctionRef4CallEPKNS_10ecmascript6EcmaVMENS_5LocalINS_10JSValueRefEEEPKS7_ib"
#define SYM_PENDING "_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_ENABLE_UNCAUGHT                                                          \
    "_ZN5panda6JSNApi30EnableUserUncaughtErrorHandlerEPNS_10ecmascript6EcmaVME"
#define SYM_PRINTEX "_ZN5panda6JSNApi18PrintExceptionInfoEPKNS_10ecmascript6EcmaVME"
#define SYM_CLEAREX                                                                  \
    "_ZN5panda6JSNApi28GetAndClearUncaughtExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_DESTROY "_ZN5panda6JSNApi11DestroyJSVMEPNS_10ecmascript6EcmaVME"
#define SYM_OBJGET "_ZN5panda9ObjectRef3GetEPKNS_10ecmascript6EcmaVMEPKc"
#define SYM_TOSTRING                                                               \
    "_ZN5panda10JSValueRef8ToStringEPKNS_10ecmascript6EcmaVME"
#define SYM_UTF8LEN                                                                \
    "_ZN5panda9StringRef10Utf8LengthEPKNS_10ecmascript6EcmaVMEb"
#define SYM_WRITEUTF8                                                              \
    "_ZN5panda9StringRef9WriteUtf8EPKNS_10ecmascript6EcmaVMEPcjb"
/* P8-E symbols.  Resolved only when the mocks/chain keys are set so the
 * default and P8-C paths keep exactly their old symbol contract. */
#define SYM_EXECMOD                                                                  \
    "_ZN5panda6JSNApi19ExecuteModuleBufferEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEEb"
#define SYM_SETBUNDLE                                                                \
    "_ZN5panda6JSNApi13SetBundleNameEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEE"
#define SYM_SETMOCK                                                                  \
    "_ZN5panda6JSNApi17SetMockModuleListEPNS_10ecmascript6EcmaVMERKNSt3__h3mapINS4_12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEESB_NS4_4lessISB_EENS9_INS4_4pairIKSB_SB_EEEEEE"
#define SYM_GETGLOBAL "_ZN5panda6JSNApi15GetGlobalObjectEPKNS_10ecmascript6EcmaVME"

/* native/runtime-shim/kit_mocks.cpp.  Weak so the host selftest build (which
 * compiles this file with cc and never links the C++ helper) still links; the
 * mocks path fails closed when the symbol is absent. */
extern int hapsim_kit_register(void *vm,
                               void (*set_bundle_name)(void *, const void *),
                               void (*set_mock_list)(void *, const void *),
                               const char *bundle, const char *module,
                               char *hilog_ohm, size_t hilog_cap,
                               char *router_ohm, size_t router_cap)
    __attribute__((weak));

/* The chain's ohm URLs travel through the driver's reply string.  Bound them
 * so a hostile/garbled reply cannot drive an unbounded string into the
 * runtime, and cap the number of sibling records one run may execute. */
#define HAPSIM_CHAIN_MAX_STEPS 64
#define HAPSIM_CHAIN_MAX_NAV 8
#define HAPSIM_CHAIN_MAX_OHM 512
#define HAPSIM_P8_MOCK_OHM_CAP 640

/* 24-byte std::__h::basic_string, classic libc++ layout. */
typedef struct {
    unsigned char b[24];
} hstr;

static void hstr_init(hstr *s, const char *str)
{
    size_t n = strlen(str);
    memset(s, 0, sizeof(*s));
    if (n <= 22) {
        s->b[0] = (unsigned char)(n << 1);
        memcpy(s->b + 1, str, n);
    } else {
        char *heap = malloc(n + 1);
        if (heap == NULL)
            return;
        memcpy(heap, str, n + 1);
        unsigned long long head = ((unsigned long long)n + 1) * 2 + 1;
        memcpy(s->b + 0, &head, 8);
        memcpy(s->b + 8, &n, 8);
        memcpy(s->b + 16, &heap, 8);
    }
}

static unsigned char *read_file(const char *path, long *size)
{
    FILE *fp = fopen(path, "rb");
    if (fp == NULL)
        return NULL;
    fseek(fp, 0, SEEK_END);
    *size = ftell(fp);
    fseek(fp, 0, SEEK_SET);
    if (*size <= 0) {
        fclose(fp);
        return NULL;
    }
    unsigned char *buf = malloc((size_t)*size);
    if (buf == NULL || fread(buf, 1, (size_t)*size, fp) != (size_t)*size) {
        free(buf);
        fclose(fp);
        return NULL;
    }
    fclose(fp);
    return buf;
}

/* main_module is a logical module name; the bootstrap abc records it with
 * slashes, addressed through an ohm URL.  "com.hapsim.Bootstrap" therefore
 * becomes "@bundle:com/hapsim/Bootstrap".  This is a string transformation
 * only: argv elements are never touched. */
static char *bootstrap_ohm_url(const char *main_module)
{
    size_t n = strlen(main_module);
    char *url = malloc(n + sizeof("@bundle:"));
    if (url == NULL)
        return NULL;
    memcpy(url, "@bundle:", sizeof("@bundle:") - 1);
    for (size_t i = 0; i < n; i++)
        url[sizeof("@bundle:") - 1 + i] =
            main_module[i] == '.' ? '/' : main_module[i];
    url[sizeof("@bundle:") - 1 + n] = '\0';
    return url;
}

/* Experimental etsstdlib loading (default off).  The image ships
 * /system/etc/etsstdlib.abc as ArkTS static 1.2 (panda file version 0x07000100);
 * this 1.1 runtime's libpandafile aborts on it.  The device's real consumer is
 * the static VM's ETS_BOOT_FILE option (es2panda), which JSNApi 1.1 does not
 * expose.  The closest available JSNApi entry is Execute(), so this switch
 * hands the file to that; a version preflight keeps an incompatible file from
 * aborting the engine before we can report it.  Only reached when
 * HapsimRuntimeConfig.etsstdlib_abc is non-empty. */
static HapsimRuntimeResult run_etsstdlib(void *vm, ExecBuffer exec,
                                         HasPendingFn pending, const char *path)
{
    /* The path is conf-derived; print only its sanitized display form so an
     * embedded space/"=" cannot forge a field (e.g. appStarted=true) and a
     * control character cannot split the event line.  The uncapped safe-set
     * form keeps a normal absolute path byte-identical (the 64-unit display
     * cap would truncate it); the authoritative value still goes to
     * read_file()/exec() unchanged. */
    char path_display[512];
    hapsim_sanitize_event_path(path, path_display, sizeof(path_display));
    long size = 0;
    unsigned char *abc = read_file(path, &size);
    if (abc == NULL) {
        fprintf(stderr, "HAPSIM-ETSSTDLIB-FAIL reason=missing path=%s\n", path_display);
        return HAPSIM_RUNTIME_ETSSTDLIB;
    }
    if (size < 16 || memcmp(abc, "PANDA", 5) != 0) {
        fprintf(stderr, "HAPSIM-ETSSTDLIB-FAIL reason=not-panda path=%s\n", path_display);
        free(abc);
        return HAPSIM_RUNTIME_ETSSTDLIB;
    }
    unsigned int version = (unsigned int)abc[12] | ((unsigned int)abc[13] << 8) |
                           ((unsigned int)abc[14] << 16) |
                           ((unsigned int)abc[15] << 24);
    /* 1.1-era abc files seen in this image use 0x09/0x18.  The static 1.2
     * stdlib uses the 0xMMmmpp release tuple (0x07000100), which the 1.1
     * libpandafile rejects.  Refuse anything with high bits set instead of
     * letting libpandafile abort the whole engine. */
    if (version > 0xffu) {
        fprintf(stderr,
                "HAPSIM-ETSSTDLIB-FAIL reason=incompatible-version format=0x%08x"
                " runtime=1.1 path=%s\n",
                version, path_display);
        free(abc);
        return HAPSIM_RUNTIME_ETSSTDLIB;
    }
    hstr entry_string, file_string;
    hstr_init(&entry_string, path);
    hstr_init(&file_string, path);
    bool ok = exec(vm, abc, (int)size, &entry_string, &file_string, 0, NULL);
    int pending_now = pending != NULL ? (pending(vm) ? 1 : 0) : 0;
    free(abc);
    if (!ok || pending_now) {
        fprintf(stderr, "HAPSIM-ETSSTDLIB-FAIL reason=execute-failed path=%s\n",
                path_display);
        return HAPSIM_RUNTIME_ETSSTDLIB;
    }
    fprintf(stderr, "HAPSIM-ETSSTDLIB-OK path=%s\n", path_display);
    return HAPSIM_RUNTIME_OK;
}

typedef struct {
    ObjGetFn obj_get;
    ValueToStringFn to_string;
    StrUtf8LenFn utf8_len;
    StrWriteUtf8Fn write_utf8;
} DrawSymbols;

/* Read the `draw` string property from the page entry's return value.  On
 * failure returns NULL and names the reason in detail.  The caller owns the
 * returned buffer. */
static char *page_draw_list(void *vm, uintptr_t ret_val, const DrawSymbols *sym,
                            char *detail, size_t detail_cap)
{
    if (sym->obj_get == NULL || sym->to_string == NULL ||
        sym->utf8_len == NULL || sym->write_utf8 == NULL) {
        snprintf(detail, detail_cap, "draw-symbol-missing");
        return NULL;
    }
    if (ret_val == 0) {
        snprintf(detail, detail_cap, "return-missing");
        return NULL;
    }
    uintptr_t draw_val = sym->obj_get((void *)ret_val, vm, "draw");
    if (draw_val == 0) {
        snprintf(detail, detail_cap, "draw-missing");
        return NULL;
    }
    uintptr_t str = sym->to_string((void *)draw_val, vm);
    if (str == 0) {
        snprintf(detail, detail_cap, "draw-not-string");
        return NULL;
    }
    int n = sym->utf8_len((void *)str, vm, true);
    if (n <= 0 || n > 131072) {
        snprintf(detail, detail_cap, "draw-size");
        return NULL;
    }
    /* Zeroed, not just allocated: the 1.1 StringRef::WriteUtf8 does not
     * reliably NUL-terminate, and Utf8Length can report one byte more than the
     * content.  A zeroed buffer makes the first unwritten byte the terminator,
     * so the extracted string is exactly what the page produced. */
    char *buf = calloc((size_t)n + 2, 1);
    if (buf == NULL) {
        snprintf(detail, detail_cap, "draw-oom");
        return NULL;
    }
    (void)sym->write_utf8((void *)str, vm, buf, (unsigned int)n + 1, false);
    buf[n + 1] = '\0';
    return buf;
}

static const char *frame_status_reason(HapsimFrameStatus st)
{
    switch (st) {
    case HAPSIM_FRAME_SIZE_INVALID:
        return "frame-size-invalid";
    case HAPSIM_FRAME_OPEN_FAILED:
        return "frame-sink-open-failed";
    case HAPSIM_FRAME_RASTER_FAILED:
        return "raster-failed";
    case HAPSIM_FRAME_PNG_FAILED:
        return "png-encode-failed";
    case HAPSIM_FRAME_OK:
    default:
        return "internal-error";
    }
}

/* P5-D2: route the frame write through the local libwm.z.so facade.
 *
 * The engine never calls Window directly (that is C++ ABI); it loads the
 * same-SONAME shim from the P5-A LD_LIBRARY_PATH prefix and calls the four
 * C entry points.  If the shim is absent the run fails closed as
 * wm-create-failed: no fallback to the D1 writer, no fake success.  The sink
 * callback is the engine's own hapsim_frame_sink_write, so there is still
 * exactly one sink implementation. */
typedef struct {
    HapsimWm *(*create)(const HapsimWmConfig *, HapsimWmResult *);
    HapsimWmStatus (*show)(HapsimWm *, const char *, HapsimWmResult *);
    HapsimWmStatus (*destroy)(HapsimWm *, HapsimWmResult *);
} WmApi;

static struct {
    int state; /* 0 unloaded, 1 ready, -1 failed */
    void *handle;
    WmApi api;
    char error[128];
} g_wm;

static HapsimFrameStatus wm_sink_write(const HapsimFrameConfig *cfg,
    const char *draw_list, char hash_hex[65], long *frame_out, char *detail,
    size_t detail_cap)
{
    return hapsim_frame_sink_write(cfg, draw_list, hash_hex, frame_out, detail,
        detail_cap);
}

static int wm_api_ready(void)
{
    if (g_wm.state != 0)
        return g_wm.state > 0;
    memset(&g_wm.api, 0, sizeof(g_wm.api));
    g_wm.handle = dlopen("libwm.z.so", RTLD_NOW | RTLD_LOCAL);
    if (g_wm.handle == NULL) {
        snprintf(g_wm.error, sizeof(g_wm.error), "%s", dlerror());
        g_wm.state = -1;
        return 0;
    }
    g_wm.api.create = (HapsimWm *(*)(const HapsimWmConfig *, HapsimWmResult *))
        dlsym(g_wm.handle, "hapsim_wm_create");
    g_wm.api.show = (HapsimWmStatus (*)(HapsimWm *, const char *, HapsimWmResult *))
        dlsym(g_wm.handle, "hapsim_wm_show");
    g_wm.api.destroy = (HapsimWmStatus (*)(HapsimWm *, HapsimWmResult *))
        dlsym(g_wm.handle, "hapsim_wm_destroy");
    if (g_wm.api.create == NULL || g_wm.api.show == NULL ||
        g_wm.api.destroy == NULL) {
        snprintf(g_wm.error, sizeof(g_wm.error), "missing hapsim_wm_* symbol");
        dlclose(g_wm.handle);
        g_wm.handle = NULL;
        g_wm.state = -1;
        return 0;
    }
    g_wm.state = 1;
    return 1;
}

static HapsimRuntimeResult wm_runtime_result(HapsimWmStatus status)
{
    switch (status) {
    case HAPSIM_WM_OK:
        return HAPSIM_RUNTIME_OK;
    case HAPSIM_WM_CREATE_FAILED:
        return HAPSIM_RUNTIME_WM_CREATE_FAILED;
    case HAPSIM_WM_SHOW_FAILED:
        return HAPSIM_RUNTIME_WM_SHOW_FAILED;
    case HAPSIM_WM_SURFACE_UNAVAILABLE:
        return HAPSIM_RUNTIME_WM_SURFACE_UNAVAILABLE;
    case HAPSIM_WM_DESTROY_FAILED:
    default:
        return HAPSIM_RUNTIME_WM_DESTROY_FAILED;
    }
}

static HapsimWm *wm_create_window(const HapsimRuntimeConfig *config,
    const HapsimFrameConfig *frame, char *detail, size_t detail_cap)
{
    if (!wm_api_ready()) {
        fprintf(stderr, "engine: local libwm.z.so unavailable: %s\n",
            g_wm.error[0] != '\0' ? g_wm.error : "unknown");
        printf("HAPSIM-WM-FAIL reason=wm-create-failed"
               " detail=library-unavailable appStarted=false\n");
        snprintf(detail, detail_cap, "library-unavailable");
        return NULL;
    }
    const char *instance =
        config->instance_name != NULL && config->instance_name[0] != '\0'
            ? config->instance_name
            : "?";
    char window_name[192];
    snprintf(window_name, sizeof(window_name), "hapsim-%s", instance);
    HapsimWmConfig wc = {
        .instance = instance,
        .window_name = window_name,
        .frame = frame,
        .sink = wm_sink_write,
    };
    HapsimWmResult result = {{0}, 0, {0}};
    HapsimWm *wm = g_wm.api.create(&wc, &result);
    if (wm == NULL) {
        snprintf(detail, detail_cap, "%s",
            result.detail[0] != '\0' ? result.detail : "create-failed");
    }
    return wm;
}

static HapsimWmStatus wm_show_window(HapsimWm *wm, const char *draw_list,
    char hash[65], long *frame, char *detail, size_t detail_cap)
{
    HapsimWmResult result = {{0}, 0, {0}};
    HapsimWmStatus status = g_wm.api.show(wm, draw_list, &result);
    if (status == HAPSIM_WM_OK) {
        memcpy(hash, result.hash, sizeof(result.hash));
        *frame = result.frame;
    }
    snprintf(detail, detail_cap, "%s", result.detail);
    return status;
}

static HapsimWmStatus wm_destroy_window(HapsimWm *wm, char *detail,
    size_t detail_cap)
{
    HapsimWmResult result = {{0}, 0, {0}};
    HapsimWmStatus status = g_wm.api.destroy(wm, &result);
    if (detail_cap > 0)
        snprintf(detail, detail_cap, "%s", result.detail);
    return status;
}

/* P5-D0 page execution (default off; only reached when the ON path supplies a
 * page entry).
 *
 * The page is an additional export of the same module record the bootstrap
 * was resolved from, not a second abc: this 1.1 JSNApi VM executes exactly one
 * abc, and a second ExecuteModuleBufferSecure fails for any buffer (proven in
 * spikes/p5d/README.md §8).  So the app abc is a merged record exporting both
 * `main` and the page entry; launcher.conf's arkui_page_abc points at it and
 * the engine executed it as the classpath abc.
 *
 * The bootstrap's main() already installed the ArkUI facade globals on this
 * VM.  Resolving and calling the page entry here builds the node tree through
 * the facade and calls the host frame sink.  Every failure prints one
 * HAPSIM-ARKUI-FAIL line with a distinct reason and returns a distinct result
 * code; the caller never reports these as success.
 *
 * P5-D1: when config->frame_out is set the entry's returned object also
 * carries a `draw` string (HAPSIMDRAW 1).  This extracts it and hands it to
 * the CPU frame sink, which writes the file.  On any frame failure the page
 * is NOT reported as PAGE-OK. */
static HapsimRuntimeResult run_page_entry(
    void *vm, GetExportFn get_export, IsFunctionFn is_function, CallFn call,
    HasPendingFn pending, PrintExceptionFn print_ex, GetAndClearFn clear_ex,
    const DrawSymbols *sym, const hstr *url_string, const char *module,
    const char *entry, const HapsimRuntimeConfig *config)
{
    if (pending == NULL) {
        /* Fail closed: without the pending-exception query a clean call is not
         * proof the page rendered. */
        printf("HAPSIM-ARKUI-FAIL reason=page-unverified"
               " detail=pending-symbol-missing appStarted=false\n");
        return HAPSIM_RUNTIME_ARKUI_PAGE_FAILED;
    }
    hstr entry_name;
    hstr_init(&entry_name, entry);
    uintptr_t fn = get_export(vm, url_string, &entry_name);
    if (fn == 0 || !is_function((void *)fn, vm)) {
        /* module/entry come from the conf and can carry spaces or control
         * characters; echo their display form so the line cannot gain a
         * second field. */
        HapsimEventValues ev = {0};
        printf("HAPSIM-ARKUI-FAIL reason=page-entry-missing module=%s entry=%s"
               " appStarted=false\n",
               hapsim_event_value(&ev, module),
               hapsim_event_value(&ev, entry));
        return HAPSIM_RUNTIME_ARKUI_ENTRY_MISSING;
    }
    uintptr_t ret = call((void *)fn, vm, fn, NULL, 0, false);
    if (pending(vm)) {
        if (print_ex)
            print_ex(vm);
        if (clear_ex)
            clear_ex(vm);
        HapsimEventValues ev = {0};
        printf("HAPSIM-ARKUI-FAIL reason=page-failed entry=%s appStarted=false\n",
               hapsim_event_value(&ev, entry));
        return HAPSIM_RUNTIME_ARKUI_PAGE_FAILED;
    }

    int frame_on = config->frame_out != NULL && config->frame_out[0] != '\0';
    if (frame_on) {
        char draw_detail[64] = "";
        char *draw = page_draw_list(vm, ret, sym, draw_detail, sizeof(draw_detail));
        if (draw == NULL || pending(vm)) {
            if (clear_ex)
                clear_ex(vm);
            if (draw != NULL)
                free(draw);
            printf("HAPSIM-FRAME-FAIL reason=raster-failed detail=%s"
                   " appStarted=false\n",
                   draw_detail[0] != '\0' ? draw_detail : "draw-pending");
            return HAPSIM_RUNTIME_FRAME_RASTER_FAILED;
        }
        HapsimFrameConfig fc = {
            .out_path = config->frame_out,
            .instance_dir = config->instance_dir,
            .width = config->frame_w,
            .height = config->frame_h,
            .format = config->frame_format,
            .force = config->frame_force,
        };
        /* Both FRAME-FAIL and FRAME-WRITE carry the path; print the sanitized
         * display form on both so neither line can gain a field. */
        char path_display[HAPSIM_EVENT_VALUE_CAP];
        hapsim_sanitize_event_value(config->frame_out, path_display,
                                    sizeof(path_display));
        char hash[65] = "";
        char detail[128] = "";
        long frame_no = 0;
        HapsimWm *wm = NULL;
        if (config->wm_on) {
            /* P5-D2: Show is the thing that writes the frame.  The local
             * libwm facade calls the same hapsim_frame_sink_write through the
             * callback above; a failure is typed as wm-* and the D1
             * FRAME-FAIL line is not printed, so the two cannot disagree. */
            wm = wm_create_window(config, &fc, detail, sizeof(detail));
            if (wm == NULL) {
                free(draw);
                return HAPSIM_RUNTIME_WM_CREATE_FAILED;
            }
            HapsimWmStatus wst = wm_show_window(wm, draw, hash, &frame_no,
                                                detail, sizeof(detail));
            free(draw);
            if (wst != HAPSIM_WM_OK) {
                char destroy_detail[128] = "";
                (void)wm_destroy_window(wm, destroy_detail,
                                        sizeof(destroy_detail));
                return wm_runtime_result(wst);
            }
        } else {
            HapsimFrameStatus st =
                hapsim_frame_sink_write(&fc, draw, hash, &frame_no, detail,
                                        sizeof(detail));
            free(draw);
            if (st != HAPSIM_FRAME_OK) {
                const char *why = frame_status_reason(st);
                if (detail[0] != '\0')
                    printf("HAPSIM-FRAME-FAIL reason=%s detail=%s path=%s w=%d h=%d"
                           " appStarted=false\n",
                           why, detail, path_display, config->frame_w,
                           config->frame_h);
                else
                    printf("HAPSIM-FRAME-FAIL reason=%s path=%s w=%d h=%d"
                           " appStarted=false\n",
                           why, path_display, config->frame_w, config->frame_h);
                switch (st) {
                case HAPSIM_FRAME_SIZE_INVALID:
                    return HAPSIM_RUNTIME_FRAME_SIZE_INVALID;
                case HAPSIM_FRAME_OPEN_FAILED:
                    return HAPSIM_RUNTIME_FRAME_SINK_OPEN_FAILED;
                case HAPSIM_FRAME_PNG_FAILED:
                    return HAPSIM_RUNTIME_FRAME_PNG_ENCODE_FAILED;
                default:
                    return HAPSIM_RUNTIME_FRAME_RASTER_FAILED;
                }
            }
        }
        const char *fmt = config->frame_format != NULL ? config->frame_format
                                                       : "rgba";
        const char *fmt_label = strcmp(fmt, "rgba") == 0 ? "rgba8" : fmt;
        printf("HAPSIM-FRAME-WRITE path=%s w=%d h=%d format=%s frame=%ld"
               " hash=%s appStarted=false\n",
               path_display, config->frame_w, config->frame_h, fmt_label,
               frame_no, hash);
        if (wm != NULL) {
            char destroy_detail[128] = "";
            if (wm_destroy_window(wm, destroy_detail, sizeof(destroy_detail))
                != HAPSIM_WM_OK) {
                /* Unreachable with today's local Destroy; kept typed. */
                return HAPSIM_RUNTIME_WM_DESTROY_FAILED;
            }
        }
    }

    HapsimEventValues ev = {0};
    printf("HAPSIM-ARKUI-PAGE-OK module=%s entry=%s appStarted=false\n",
           hapsim_event_value(&ev, module), hapsim_event_value(&ev, entry));
    return HAPSIM_RUNTIME_OK;
}

/* P8-C: read one string field from the cleared exception object (name or
 * message) into `out`, sanitized so a JS string cannot forge an event field
 * or split a line.  Returns 1 when a value was written, 0 otherwise. */
static int entry_exception_field(void *vm, uintptr_t ex, const char *field,
                                 const DrawSymbols *sym, char *out, size_t cap)
{
    if (cap == 0)
        return 0;
    out[0] = '\0';
    if (ex == 0 || sym->obj_get == NULL || sym->to_string == NULL ||
        sym->utf8_len == NULL || sym->write_utf8 == NULL)
        return 0;
    uintptr_t val = sym->obj_get((void *)ex, vm, field);
    if (val == 0)
        return 0;
    uintptr_t str = sym->to_string((void *)val, vm);
    if (str == 0)
        return 0;
    int n = sym->utf8_len((void *)str, vm, true);
    if (n <= 0)
        return 0;
    char buf[1024];
    if (n >= (int)sizeof(buf))
        n = (int)sizeof(buf) - 1;
    memset(buf, 0, (size_t)n + 2);
    (void)sym->write_utf8((void *)str, vm, buf, (unsigned int)n + 1, false);
    buf[n] = '\0';
    size_t o = 0;
    for (int i = 0; i < n && o + 1 < cap; i++) {
        unsigned char c = (unsigned char)buf[i];
        /* Utf8Length can report one byte more than the content; the zeroed
         * buffer makes the first unwritten byte a reliable terminator. */
        if (c == 0)
            break;
        if (c == '\n' || c == '\r' || c == '\t')
            c = ' ';
        else if (c < 0x20)
            c = '?';
        else if (c == '"')
            c = '\'';
        out[o++] = (char)c;
    }
    out[o] = '\0';
    return 1;
}

/* Execute the facade script abc on the same VM before the entry record.  A
 * missing/invalid/throwing preload is a hard failure: the run must never
 * continue to the record without the globals it provides. */
static HapsimRuntimeResult run_entry_preload(void *vm, ExecBuffer exec,
                                             HasPendingFn pending,
                                             GetAndClearFn clear_ex,
                                             PrintExceptionFn print_ex,
                                             const char *path)
{
    char path_display[512];
    hapsim_sanitize_event_path(path, path_display, sizeof(path_display));
    long size = 0;
    unsigned char *abc = read_file(path, &size);
    if (abc == NULL) {
        fprintf(stderr, "engine: entry preload abc not found: %s\n", path_display);
        return HAPSIM_RUNTIME_ENTRY_PRELOAD_MISSING;
    }
    if (size < 16 || memcmp(abc, "PANDA", 5) != 0) {
        fprintf(stderr, "engine: entry preload is not a panda abc: %s\n",
                path_display);
        free(abc);
        return HAPSIM_RUNTIME_ENTRY_PRELOAD_INVALID;
    }
    hstr entry_string, file_string;
    hstr_init(&entry_string, path);
    hstr_init(&file_string, path);
    bool ok = exec(vm, abc, (int)size, &entry_string, &file_string, 0, NULL);
    int has_pending = pending != NULL ? (pending(vm) ? 1 : 0) : 0;
    free(abc);
    if (!ok || has_pending) {
        fprintf(stderr, "engine: entry preload failed: %s\n", path_display);
        if (has_pending) {
            if (print_ex)
                print_ex(vm);
            if (clear_ex)
                clear_ex(vm);
        }
        return HAPSIM_RUNTIME_ENTRY_PRELOAD_FAILED;
    }
    return HAPSIM_RUNTIME_OK;
}

/* P8-E: copy one JS value's string form into `out`, neutralising control
 * characters and quotes so a reply cannot split or forge an event line.
 * Returns 1 when a value was written. */
static int chain_read_reply(void *vm, uintptr_t value, const DrawSymbols *sym,
                            char *out, size_t cap)
{
    if (cap == 0)
        return 0;
    out[0] = '\0';
    if (sym->to_string == NULL || sym->utf8_len == NULL ||
        sym->write_utf8 == NULL)
        return 0;
    uintptr_t str = sym->to_string((void *)value, vm);
    if (str == 0)
        return 0;
    int n = sym->utf8_len((void *)str, vm, true);
    if (n < 0)
        return 0;
    if (n > (int)cap - 1)
        n = (int)cap - 1;
    memset(out, 0, (size_t)n + 2);
    (void)sym->write_utf8((void *)str, vm, out, (unsigned int)n + 1, false);
    out[n] = '\0';
    for (int i = 0; out[i] != '\0'; i++) {
        unsigned char c = (unsigned char)out[i];
        if (c == '\n' || c == '\r' || c == '\t')
            out[i] = ' ';
        else if (c < 0x20 || c == 0x7f)
            out[i] = '?';
        else if (c == '"')
            out[i] = '\'';
    }
    return 1;
}

static int chain_ohm_ok(const char *ohm)
{
    size_t n = strlen(ohm);
    if (n == 0 || n > HAPSIM_CHAIN_MAX_OHM)
        return 0;
    if (strncmp(ohm, "@bundle:", 8) != 0)
        return 0;
    for (size_t i = 0; i < n; i++) {
        unsigned char c = (unsigned char)ohm[i];
        if (c <= 0x20 || c == 0x7f || c == '"' || c == '\'' || c == '\\')
            return 0;
    }
    return 1;
}

static int chain_token_ok(const char *token)
{
    size_t n = strlen(token);
    if (n == 0 || n > 64)
        return 0;
    for (size_t i = 0; i < n; i++) {
        char c = token[i];
        int ok = (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') ||
                 (c >= '0' && c <= '9') || c == '.' || c == '_' || c == '-';
        if (!ok)
            return 0;
    }
    return 1;
}

/* P8-E kit mocks: register SetBundleName + SetMockModuleList through the
 * runtime's own API, then execute the two mock records on this VM so the
 * app's imports resolve from the module cache.  No filesystem lookup, no
 * /data path, no symbol interposition. */
static HapsimRuntimeResult run_entry_mocks(
    void *vm, ExecModuleBufferFn exec_buffer, HasPendingFn pending,
    PrintExceptionFn print_ex, GetAndClearFn clear_ex,
    SetStringFn set_bundle_name, SetMockListFn set_mock_list,
    const HapsimRuntimeConfig *config)
{
    if (config->entry_bundle == NULL || config->entry_bundle[0] == '\0' ||
        config->entry_module == NULL || config->entry_module[0] == '\0') {
        fprintf(stderr, "engine: entry mocks require entry_bundle and entry_module\n");
        return HAPSIM_RUNTIME_ENTRY_MOCKS_FAILED;
    }
    if (hapsim_kit_register == NULL || set_bundle_name == NULL ||
        set_mock_list == NULL || exec_buffer == NULL) {
        printf("HAPSIM-P8-MOCKS-FAIL reason=symbols appStarted=false\n");
        fprintf(stderr,
                "engine: entry mocks need hapsim_kit_register and the JSNApi "
                "SetBundleName/SetMockModuleList/ExecuteModuleBuffer symbols\n");
        return HAPSIM_RUNTIME_ENTRY_MOCKS_FAILED;
    }
    long size = 0;
    unsigned char *abc = read_file(config->entry_mocks_abc, &size);
    if (abc == NULL) {
        fprintf(stderr, "engine: entry mocks abc not found: %s\n",
                config->entry_mocks_abc);
        return HAPSIM_RUNTIME_ENTRY_MOCKS_MISSING;
    }
    if (size < 16 || memcmp(abc, "PANDA", 5) != 0) {
        fprintf(stderr, "engine: entry mocks is not a panda abc: %s\n",
                config->entry_mocks_abc);
        free(abc);
        return HAPSIM_RUNTIME_ENTRY_MOCKS_INVALID;
    }
    char hilog_ohm[HAPSIM_P8_MOCK_OHM_CAP];
    char router_ohm[HAPSIM_P8_MOCK_OHM_CAP];
    int count = hapsim_kit_register(vm, (void (*)(void *, const void *))set_bundle_name,
                                    (void (*)(void *, const void *))set_mock_list,
                                    config->entry_bundle, config->entry_module,
                                    hilog_ohm, sizeof(hilog_ohm), router_ohm,
                                    sizeof(router_ohm));
    if (count != 2) {
        printf("HAPSIM-P8-MOCKS-FAIL reason=register appStarted=false\n");
        fprintf(stderr, "engine: kit mock registration failed\n");
        free(abc);
        return HAPSIM_RUNTIME_ENTRY_MOCKS_FAILED;
    }
    const char *ohms[2] = {hilog_ohm, router_ohm};
    const char *names[2] = {"mockhilog", "mockrouter"};
    for (int i = 0; i < 2; i++) {
        hstr record;
        hstr_init(&record, ohms[i]);
        bool ok = exec_buffer(vm, abc, (int)size, &record, false);
        int has_pending = pending != NULL ? (pending(vm) ? 1 : 0) : 0;
        if (!ok || has_pending) {
            printf("HAPSIM-P8-MOCKS-FAIL reason=preexec record=%s"
                   " appStarted=false\n",
                   names[i]);
            fprintf(stderr, "engine: mock record %s failed to execute\n",
                    names[i]);
            if (has_pending) {
                if (print_ex)
                    print_ex(vm);
                if (clear_ex)
                    clear_ex(vm);
            }
            free(abc);
            return HAPSIM_RUNTIME_ENTRY_MOCKS_FAILED;
        }
    }
    free(abc);
    printf("HAPSIM-P8-MOCKS-OK bundle=%s module=%s hilog=%s router=%s"
           " preexec=2 appStarted=false\n",
           config->entry_bundle, config->entry_module, hilog_ohm, router_ohm);
    return HAPSIM_RUNTIME_OK;
}

/* P8-E chain: call the driver's step function until it says done.  The only
 * thing the native side does for the driver is execute a sibling app record
 * (`nav:push:<ohm>`) on the same VM and abc buffer; everything else (taps,
 * snapshots, page stack, scroll offset) is facade/driver JS. */
static HapsimRuntimeResult run_entry_chain(
    void *vm, ExecModuleBufferFn exec_buffer, IsFunctionFn is_function,
    CallFn call, HasPendingFn pending, PrintExceptionFn print_ex,
    GetAndClearFn clear_ex, GetGlobalFn get_global, const DrawSymbols *sym,
    unsigned char *abc, long size)
{
    if (get_global == NULL || is_function == NULL || call == NULL ||
        exec_buffer == NULL ||
        sym->obj_get == NULL || sym->to_string == NULL ||
        sym->utf8_len == NULL || sym->write_utf8 == NULL) {
        printf("HAPSIM-P8-CHAIN-FAIL reason=symbols appStarted=false\n");
        fprintf(stderr, "engine: chain mode needs GetGlobalObject and the "
                        "string symbols\n");
        return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
    }
    uintptr_t global = get_global(vm);
    uintptr_t fn = global != 0
                       ? sym->obj_get((void *)global, vm, "__hapsimP8Step")
                       : 0;
    if (fn == 0 || !is_function((void *)fn, vm)) {
        printf("HAPSIM-P8-CHAIN-FAIL reason=step-missing appStarted=false\n");
        fprintf(stderr,
                "engine: chain mode needs globalThis.__hapsimP8Step from the "
                "preload\n");
        return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
    }
    int nav_count = 0;
    char reply[1024];
    for (int step = 1; step <= HAPSIM_CHAIN_MAX_STEPS; step++) {
        /* Call the function with no arguments and the function itself as
         * receiver; the driver closes over its own state. */
        uintptr_t out = call((void *)fn, vm, fn, NULL, 0, false);
        int has_pending = pending != NULL ? (pending(vm) ? 1 : 0) : 0;
        if (has_pending) {
            printf("HAPSIM-P8-CHAIN-FAIL reason=step-threw step=%d"
                   " appStarted=false\n", step);
            if (print_ex)
                print_ex(vm);
            if (clear_ex)
                clear_ex(vm);
            return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
        }
        if (!chain_read_reply(vm, out, sym, reply, sizeof(reply))) {
            printf("HAPSIM-P8-CHAIN-FAIL reason=step-reply step=%d"
                   " appStarted=false\n", step);
            return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
        }
        if (strcmp(reply, "done") == 0) {
            printf("HAPSIM-P8-CHAIN-OK steps=%d nav=%d appStarted=false\n",
                   step, nav_count);
            return HAPSIM_RUNTIME_ENTRY_OK;
        }
        if (strcmp(reply, "ok") == 0)
            continue;
        if (strncmp(reply, "nav:push:", 9) == 0) {
            const char *ohm = reply + 9;
            if (!chain_ohm_ok(ohm)) {
                printf("HAPSIM-P8-CHAIN-FAIL reason=nav-ohm step=%d"
                       " appStarted=false\n", step);
                return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
            }
            if (nav_count >= HAPSIM_CHAIN_MAX_NAV) {
                printf("HAPSIM-P8-CHAIN-FAIL reason=nav-limit step=%d"
                       " appStarted=false\n", step);
                return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
            }
            nav_count += 1;
            hstr record;
            hstr_init(&record, ohm);
            bool ok = exec_buffer(vm, abc, (int)size, &record, false);
            int nav_pending = pending != NULL ? (pending(vm) ? 1 : 0) : 0;
            if (!ok || nav_pending) {
                printf("HAPSIM-P8-CHAIN-FAIL reason=nav-record-failed step=%d"
                       " ohm=%s appStarted=false\n", step, ohm);
                if (nav_pending) {
                    if (print_ex)
                        print_ex(vm);
                    if (clear_ex)
                        clear_ex(vm);
                }
                return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
            }
            continue;
        }
        if (strncmp(reply, "error:", 6) == 0) {
            const char *token = reply + 6;
            if (!chain_token_ok(token)) {
                printf("HAPSIM-P8-CHAIN-FAIL reason=error-token step=%d"
                       " appStarted=false\n", step);
                return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
            }
            if (strcmp(token, "event-missing") == 0) {
                printf("HAPSIM-P8-CHAIN-EVENT-MISSING step=%d"
                       " appStarted=false\n", step);
            } else if (strcmp(token, "event-import-missing") == 0) {
                printf("HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING step=%d"
                       " appStarted=false\n", step);
            } else {
                printf("HAPSIM-P8-CHAIN-FAIL reason=%s step=%d"
                       " appStarted=false\n", token, step);
            }
            return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
        }
        printf("HAPSIM-P8-CHAIN-FAIL reason=step-reply-invalid reply=%s"
               " step=%d appStarted=false\n", reply, step);
        return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
    }
    printf("HAPSIM-P8-CHAIN-FAIL reason=step-limit appStarted=false\n");
    return HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED;
}

/* P8-C entry mode: preload script -> ExecuteModuleBufferSecure(exact ohm).
 * There is no main_module dot-to-slash rewrite and no main_function export
 * lookup: success is "the record executed and no exception is pending". */
static HapsimRuntimeResult run_entry_mode(
    void *vm, ExecBuffer exec, ExecModuleSecure exec_module,
    ExecModuleBufferFn exec_buffer, IsFunctionFn is_function, CallFn call,
    HasPendingFn pending, PrintExceptionFn print_ex, GetAndClearFn clear_ex,
    GetGlobalFn get_global, SetStringFn set_bundle_name,
    SetMockListFn set_mock_list, const DrawSymbols *sym,
    const HapsimRuntimeConfig *config, unsigned char *abc, long size,
    hstr *url_string)
{
    const char *preload = config->entry_preload_abc;
    if (preload == NULL || preload[0] == '\0') {
        fprintf(stderr, "engine: entry mode requires entry_preload_abc\n");
        return HAPSIM_RUNTIME_ENTRY_PRELOAD_MISSING;
    }
    if (exec == NULL) {
        fprintf(stderr,
                "engine: JSNApi::Execute missing; the entry preload cannot run\n");
        return HAPSIM_RUNTIME_ENTRY_PRELOAD_FAILED;
    }
    /* P8-E: registration and mock pre-execution happen before the preload and
     * the entry record.  The order is what makes the app's imports resolve:
     * the mock modules are already in the module cache when Index evaluates. */
    if (config->entry_mocks_abc != NULL && config->entry_mocks_abc[0] != '\0') {
        HapsimRuntimeResult mocks = run_entry_mocks(
            vm, exec_buffer, pending, print_ex, clear_ex, set_bundle_name,
            set_mock_list, config);
        if (mocks != HAPSIM_RUNTIME_OK)
            return mocks;
    }
    HapsimRuntimeResult pre =
        run_entry_preload(vm, exec, pending, clear_ex, print_ex, preload);
    if (pre != HAPSIM_RUNTIME_OK)
        return pre;

    bool ok = exec_module(vm, abc, (int)size, url_string, 0, NULL);
    int has_pending = pending != NULL ? (pending(vm) ? 1 : 0) : 0;
    if (has_pending) {
        uintptr_t ex = clear_ex != NULL ? clear_ex(vm) : 0;
        char name[128];
        char message[1024];
        int have_name =
            entry_exception_field(vm, ex, "name", sym, name, sizeof(name));
        entry_exception_field(vm, ex, "message", sym, message, sizeof(message));
        /* The gate parses this to tell a missing global (the page's own
         * ReferenceError) from a wrong ohm URL.  It is a diagnostic on
         * stderr; the typed verdict is the returned result code. */
        fprintf(stderr, "HAPSIM-ENTRY-EXCEPTION name=%s message=\"%s\"\n",
                have_name ? name : "", message);
        if (strstr(message, "Cannot find module") != NULL)
            return HAPSIM_RUNTIME_ENTRY_RECORD_MISSING;
        return HAPSIM_RUNTIME_ENTRY_MODULE_FAILED;
    }
    if (!ok) {
        fprintf(stderr, "engine: entry Execute reported failure for %s\n",
                config->classpath_abc);
        return HAPSIM_RUNTIME_ENTRY_MODULE_FAILED;
    }
    if (pending == NULL) {
        /* A clean Execute is not proof of success without the pending query. */
        fprintf(stderr,
                "engine: entry module ran but HasPendingException is missing;"
                " success is unprovable\n");
        return HAPSIM_RUNTIME_ENTRY_MODULE_FAILED;
    }
    /* P8-E chain: the entry record is the home page; the driver now drives
     * the rest of the interaction chain on this same VM/abc. */
    if (config->entry_chain) {
        return run_entry_chain(vm, exec_buffer, is_function, call, pending,
                               print_ex, clear_ex, get_global, sym, abc, size);
    }
    return HAPSIM_RUNTIME_ENTRY_OK;
}

/* Optional symbols keep the bootstrap running, but their absence narrows what
 * the engine can observe.  HasPendingException is the important one: it is the
 * only way to learn whether an uncaught JS exception is pending.  Without it
 * the engine cannot prove the bootstrap succeeded, so it must not report
 * reason=ok.  Say that on stderr; stdout is the machine-readable event stream. */
static void warn_missing_bootstrap_symbol(const char *symbol,
                                          const char *consequence)
{
    fprintf(stderr, "HAPSIM-WARN bootstrap-symbol-missing symbol=%s %s\n", symbol,
            consequence);
}

int hapsim_runtime_started(HapsimRuntimeResult result)
{
    /* The page-execution and frame-sink results mean the bootstrap did start;
     * only the optional page/frame that follows it failed. */
    return result == HAPSIM_RUNTIME_OK || result == HAPSIM_RUNTIME_UNVERIFIED ||
           result == HAPSIM_RUNTIME_BOOTSTRAP_FAILED ||
           result == HAPSIM_RUNTIME_ARKUI_ENTRY_MISSING ||
           result == HAPSIM_RUNTIME_ARKUI_PAGE_FAILED ||
           result == HAPSIM_RUNTIME_FRAME_SINK_OPEN_FAILED ||
           result == HAPSIM_RUNTIME_FRAME_RASTER_FAILED ||
           result == HAPSIM_RUNTIME_FRAME_PNG_ENCODE_FAILED ||
           result == HAPSIM_RUNTIME_WM_CREATE_FAILED ||
           result == HAPSIM_RUNTIME_WM_SHOW_FAILED ||
           result == HAPSIM_RUNTIME_WM_SURFACE_UNAVAILABLE ||
           result == HAPSIM_RUNTIME_WM_DESTROY_FAILED;
}

HapsimRuntimeResult hapsim_runtime_start(const HapsimRuntimeConfig *config)
{
    void *h = dlopen(config->ark_lib, RTLD_NOW | RTLD_GLOBAL);
    if (h == NULL) {
        fprintf(stderr, "engine: dlopen %s: %s\n", config->ark_lib, dlerror());
        return HAPSIM_RUNTIME_LIB;
    }
    CreateJSVM create = (CreateJSVM)dlsym(h, SYM_CREATE);
    ExecBuffer exec = (ExecBuffer)dlsym(h, SYM_EXEC);
    ExecModuleSecure exec_module = (ExecModuleSecure)dlsym(h, SYM_EXECM);
    GetExportFn get_export = (GetExportFn)dlsym(h, SYM_EXPORT);
    IsFunctionFn is_function = (IsFunctionFn)dlsym(h, SYM_ISFN);
    StringNewFn string_new = (StringNewFn)dlsym(h, SYM_STR);
    ArrayNewFn array_new = (ArrayNewFn)dlsym(h, SYM_ARR);
    ArraySetFn array_set = (ArraySetFn)dlsym(h, SYM_ARRSET);
    CallFn call = (CallFn)dlsym(h, SYM_CALL);
    HasPendingFn pending = (HasPendingFn)dlsym(h, SYM_PENDING);
    EnableUncaughtFn enable = (EnableUncaughtFn)dlsym(h, SYM_ENABLE_UNCAUGHT);
    PrintExceptionFn print_ex = (PrintExceptionFn)dlsym(h, SYM_PRINTEX);
    GetAndClearFn clear_ex = (GetAndClearFn)dlsym(h, SYM_CLEAREX);
    DestroyJSVM destroy = (DestroyJSVM)dlsym(h, SYM_DESTROY);
    /* Only needed when the P5-D1 frame sink is on; resolved independently so
     * the default path's symbol contract does not change. */
    DrawSymbols sym;
    sym.obj_get = (ObjGetFn)dlsym(h, SYM_OBJGET);
    sym.to_string = (ValueToStringFn)dlsym(h, SYM_TOSTRING);
    sym.utf8_len = (StrUtf8LenFn)dlsym(h, SYM_UTF8LEN);
    sym.write_utf8 = (StrWriteUtf8Fn)dlsym(h, SYM_WRITEUTF8);
    /* P8-E only.  Optional here: a missing one is a typed failure on the
     * mocks/chain paths and irrelevant everywhere else. */
    ExecModuleBufferFn exec_buffer =
        (ExecModuleBufferFn)dlsym(h, SYM_EXECMOD);
    SetStringFn set_bundle_name = (SetStringFn)dlsym(h, SYM_SETBUNDLE);
    SetMockListFn set_mock_list = (SetMockListFn)dlsym(h, SYM_SETMOCK);
    GetGlobalFn get_global = (GetGlobalFn)dlsym(h, SYM_GETGLOBAL);
    if (create == NULL || exec_module == NULL || get_export == NULL ||
        is_function == NULL || string_new == NULL || array_new == NULL ||
        array_set == NULL || call == NULL) {
        fprintf(stderr, "engine: missing JSNApi symbols in %s\n", config->ark_lib);
        return HAPSIM_RUNTIME_SYMBOLS;
    }
    /* Optional capabilities: warn instead of failing, but name what is lost. */
    if (pending == NULL)
        warn_missing_bootstrap_symbol("pending", "bootstrap-exception-undetectable");
    if (enable == NULL)
        warn_missing_bootstrap_symbol("enable", "uncaught-handler-unregistered");
    if (print_ex == NULL)
        warn_missing_bootstrap_symbol("print_ex", "exception-details-unavailable");
    if (clear_ex == NULL)
        warn_missing_bootstrap_symbol("clear_ex", "exception-not-cleared");
    if (destroy == NULL)
        warn_missing_bootstrap_symbol("destroy", "vm-not-destroyed");

    void *option = calloc(1, 64 * 1024);
    if (option == NULL)
        return HAPSIM_RUNTIME_JSVM;
    void *vm = create(option);
    if (vm == NULL) {
        fprintf(stderr, "engine: CreateJSVM failed\n");
        free(option);
        return HAPSIM_RUNTIME_JSVM;
    }

    long size = 0;
    unsigned char *abc = read_file(config->classpath_abc, &size);
    if (abc == NULL) {
        fprintf(stderr, "engine: cannot read %s\n", config->classpath_abc);
        if (destroy)
            destroy(vm);
        free(option);
        return HAPSIM_RUNTIME_ABC_MISSING;
    }
    if (size < 16 || memcmp(abc, "PANDA", 5) != 0) {
        fprintf(stderr, "engine: %s is not a panda abc file\n",
                config->classpath_abc);
        free(abc);
        if (destroy)
            destroy(vm);
        free(option);
        return HAPSIM_RUNTIME_ABC_INVALID;
    }

    int entry_mode =
        config->entry_ohm != NULL && config->entry_ohm[0] != '\0';
    char *ohm_url;
    if (entry_mode) {
        /* Verbatim: the committed modules.abc keys the record with the
         * ampersands, so dot-to-slash rewriting would not resolve it. */
        size_t n = strlen(config->entry_ohm);
        ohm_url = malloc(n + 1);
        if (ohm_url != NULL)
            memcpy(ohm_url, config->entry_ohm, n + 1);
    } else {
        ohm_url = bootstrap_ohm_url(config->main_module);
    }
    if (ohm_url == NULL) {
        free(abc);
        if (destroy)
            destroy(vm);
        free(option);
        return HAPSIM_RUNTIME_JSVM;
    }
    hstr function_name, url_string;
    hstr_init(&function_name, config->main_function);
    hstr_init(&url_string, ohm_url);

    if (enable)
        enable(vm);

    if (config->etsstdlib_abc != NULL && config->etsstdlib_abc[0] != '\0') {
        if (exec == NULL) {
            fprintf(stderr,
                    "HAPSIM-ETSSTDLIB-FAIL reason=missing-symbol symbol=Execute\n");
            free(ohm_url);
            free(abc);
            if (destroy)
                destroy(vm);
            free(option);
            return HAPSIM_RUNTIME_ETSSTDLIB;
        }
        HapsimRuntimeResult ets = run_etsstdlib(vm, exec, pending,
                                                config->etsstdlib_abc);
        if (ets != HAPSIM_RUNTIME_OK) {
            free(ohm_url);
            free(abc);
            if (destroy)
                destroy(vm);
            free(option);
            return ets;
        }
    }

    /* P8-C entry mode stops here: no bootstrap export lookup, no main(args).
     * run_entry_mode owns the preload and the record execution. */
    if (entry_mode) {
        HapsimRuntimeResult entry_result = run_entry_mode(
            vm, exec, exec_module, exec_buffer, is_function, call, pending,
            print_ex, clear_ex, get_global, set_bundle_name, set_mock_list,
            &sym, config, abc, size, &url_string);
        free(ohm_url);
        free(abc);
        if (destroy)
            destroy(vm);
        free(option);
        return entry_result;
    }

    bool exec_ok =
        exec_module(vm, abc, (int)size, &url_string, 0, NULL);

    /* Module record instantiation + export lookup + callability.  All of it
     * stays inside this function; launcher.c never sees a JSNApi symbol.
     * Entry check precedes the Execute verdict on purpose: a module top-level
     * throw (Execute false + pending + unresolvable export) is
     * indistinguishable from a missing record through these symbols, and
     * keeping both as entry-missing preserves "missing module -> exit 2".
     * Only a resolvable export plus Execute false reaches BOOTSTRAP_FAILED. */
    uintptr_t entry = get_export(vm, &url_string, &function_name);
    if (entry == 0 || !is_function((void *)entry, vm)) {
        fprintf(stderr,
                "engine: bootstrap entry not found: module=%s function=%s\n",
                config->main_module, config->main_function);
        free(ohm_url);
        free(abc);
        if (destroy)
            destroy(vm);
        free(option);
        return HAPSIM_RUNTIME_ENTRY_MISSING;
    }
    if (!exec_ok) {
        /* Execute reported a failure that did not leave the entry
         * unresolvable; it is still a failed bootstrap. */
        fprintf(stderr, "engine: Execute reported failure for %s\n",
                config->classpath_abc);
        if (pending != NULL && pending(vm)) {
            if (print_ex)
                print_ex(vm);
            if (clear_ex)
                clear_ex(vm);
        }
        free(ohm_url);
        free(abc);
        if (destroy)
            destroy(vm);
        free(option);
        return HAPSIM_RUNTIME_BOOTSTRAP_FAILED;
    }

    /* One JS string[] argument, element order preserved. */
    uintptr_t args = array_new(vm, (unsigned int)config->argc);
    int build_failed = args == 0;
    for (int i = 0; !build_failed && i < config->argc; i++) {
        uintptr_t value = string_new(vm, config->argv[i], -1);
        if (value == 0 || !array_set(vm, args, (unsigned int)i, value))
            build_failed = 1;
    }
    if (build_failed) {
        fprintf(stderr, "engine: cannot build the bootstrap argv array\n");
        free(ohm_url);
        free(abc);
        if (destroy)
            destroy(vm);
        free(option);
        return HAPSIM_RUNTIME_BOOTSTRAP_FAILED;
    }

    /* main(args).  The export object is the receiver; argv is one element
     * (the string array). */
    uintptr_t call_argv[1] = {args};
    call((void *)entry, vm, entry, call_argv, 1, false);

    HapsimRuntimeResult result;
    if (pending != NULL) {
        if (pending(vm)) {
            fprintf(stderr, "engine: uncaught exception in %s\n",
                    config->classpath_abc);
            if (print_ex)
                print_ex(vm);
            if (clear_ex)
                clear_ex(vm);
            result = HAPSIM_RUNTIME_BOOTSTRAP_FAILED;
        } else {
            result = HAPSIM_RUNTIME_OK;
        }
    } else {
        /* A clean call is not proof of success when the pending exception
         * query is missing.  Report an explicit degradation, never ok. */
        result = HAPSIM_RUNTIME_UNVERIFIED;
    }

    /* P5-D0: only a verified bootstrap may run the page entry.  It is an
     * export of the same record (the VM executes one abc), and the facade
     * globals were installed by main() above. */
    if (result == HAPSIM_RUNTIME_OK && config->arkui_page_entry != NULL &&
        config->arkui_page_entry[0] != '\0') {
        const char *page_module = config->arkui_page_module != NULL &&
                                          config->arkui_page_module[0] != '\0'
                                      ? config->arkui_page_module
                                      : config->main_module;
        result = run_page_entry(vm, get_export, is_function, call, pending,
                                print_ex, clear_ex, &sym, &url_string,
                                page_module, config->arkui_page_entry, config);
    }

    free(ohm_url);
    free(abc);
    if (destroy)
        destroy(vm);
    free(option);
    return result;
}
