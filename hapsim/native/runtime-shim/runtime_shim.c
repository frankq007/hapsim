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

#include "../framesink/framesink.h"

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
    long size = 0;
    unsigned char *abc = read_file(path, &size);
    if (abc == NULL) {
        fprintf(stderr, "HAPSIM-ETSSTDLIB-FAIL reason=missing path=%s\n", path);
        return HAPSIM_RUNTIME_ETSSTDLIB;
    }
    if (size < 16 || memcmp(abc, "PANDA", 5) != 0) {
        fprintf(stderr, "HAPSIM-ETSSTDLIB-FAIL reason=not-panda path=%s\n", path);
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
                version, path);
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
                path);
        return HAPSIM_RUNTIME_ETSSTDLIB;
    }
    fprintf(stderr, "HAPSIM-ETSSTDLIB-OK path=%s\n", path);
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

/* Decode one UTF-8 sequence, stopping at NUL.  An invalid or truncated
 * sequence yields U+FFFD and consumes one byte, matching how a JS string
 * would expose undecodable input (one replacement code unit). */
static size_t utf8_next(const unsigned char *s, unsigned int *cp)
{
    unsigned char b = s[0];
    if (b < 0x80) {
        *cp = b;
        return 1;
    }
    size_t need;
    unsigned int v;
    if ((b & 0xe0) == 0xc0) {
        need = 1;
        v = b & 0x1fu;
    } else if ((b & 0xf0) == 0xe0) {
        need = 2;
        v = b & 0x0fu;
    } else if ((b & 0xf8) == 0xf0) {
        need = 3;
        v = b & 0x07u;
    } else {
        *cp = 0xfffdu;
        return 1;
    }
    for (size_t k = 1; k <= need; k++) {
        unsigned char c = s[k];
        if (c == 0 || (c & 0xc0) != 0x80) {
            *cp = 0xfffdu;
            return 1;
        }
        v = (v << 6) | (c & 0x3fu);
    }
    *cp = v;
    return need + 1;
}

/* The safe set from bootstrap.js's TOKEN_UNSAFE: [^A-Za-z0-9._:@/+\-]. */
static int event_path_safe(unsigned int cp)
{
    return (cp >= 'A' && cp <= 'Z') || (cp >= 'a' && cp <= 'z') ||
           (cp >= '0' && cp <= '9') || cp == '.' || cp == '_' || cp == ':' ||
           cp == '@' || cp == '/' || cp == '+' || cp == '-';
}

/* The frame output path is the one caller-supplied value on a
 * HAPSIM-FRAME-* event line, and those lines are machine-parsed.  Apply the
 * same rules as the bootstrap's sanitizeToken (arkts/bootstrap/bootstrap.js):
 * drop C0/C1 (including CR/LF/ESC/TAB/BS) and U+2028/U+2029; replace every
 * other code unit outside the safe set with "_" (so a space or "=" cannot add
 * a second appStarted=/hash= field); cap at 64 UTF-16 code units plus "..."
 * without splitting a surrogate pair.  The result is a display form: the
 * authoritative on-disk path is the conf value and the realpath'd target.
 *
 * cap must be at least 4: the truncated form needs three dots plus the NUL.
 * A smaller cap still terminates safely and yields the empty string, so a
 * caller can never be written past its buffer. */
#define EVENT_PATH_MAX 64
static void sanitize_event_path(const char *in, char *out, size_t cap)
{
    const unsigned char *p = (const unsigned char *)(in != NULL ? in : "");
    size_t n = 0;
    unsigned int units = 0;
    int truncated = 0;
    if (cap < 4) {
        if (cap > 0)
            out[0] = '\0';
        return;
    }
    while (*p != 0) {
        unsigned int cp;
        p += utf8_next(p, &cp);
        if (cp <= 0x1f || (cp >= 0x7f && cp <= 0x9f) || cp == 0x2028 ||
            cp == 0x2029)
            continue;
        int safe = cp < 0x80 && event_path_safe(cp);
        unsigned int need = cp > 0xffff ? 2u : 1u;
        if (units + need > EVENT_PATH_MAX || n + need + 4 > cap) {
            truncated = 1;
            break;
        }
        for (unsigned int k = 0; k < need; k++)
            out[n++] = safe ? (char)cp : '_';
        units += need;
    }
    if (truncated) {
        out[n++] = '.';
        out[n++] = '.';
        out[n++] = '.';
    }
    out[n] = '\0';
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
        printf("HAPSIM-ARKUI-FAIL reason=page-entry-missing module=%s entry=%s"
               " appStarted=false\n",
               module, entry);
        return HAPSIM_RUNTIME_ARKUI_ENTRY_MISSING;
    }
    uintptr_t ret = call((void *)fn, vm, fn, NULL, 0, false);
    if (pending(vm)) {
        if (print_ex)
            print_ex(vm);
        if (clear_ex)
            clear_ex(vm);
        printf("HAPSIM-ARKUI-FAIL reason=page-failed entry=%s appStarted=false\n",
               entry);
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
        char path_display[80];
        sanitize_event_path(config->frame_out, path_display,
                            sizeof(path_display));
        char hash[65] = "";
        char detail[128] = "";
        long frame_no = 0;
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
        const char *fmt = config->frame_format != NULL ? config->frame_format
                                                       : "rgba";
        const char *fmt_label = strcmp(fmt, "rgba") == 0 ? "rgba8" : fmt;
        printf("HAPSIM-FRAME-WRITE path=%s w=%d h=%d format=%s frame=%ld"
               " hash=%s appStarted=false\n",
               path_display, config->frame_w, config->frame_h, fmt_label,
               frame_no, hash);
    }

    printf("HAPSIM-ARKUI-PAGE-OK module=%s entry=%s appStarted=false\n", module,
           entry);
    return HAPSIM_RUNTIME_OK;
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
           result == HAPSIM_RUNTIME_FRAME_PNG_ENCODE_FAILED;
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

    char *ohm_url = bootstrap_ohm_url(config->main_module);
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
