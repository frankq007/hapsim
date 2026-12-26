/*
 * P8-B entry host: run the committed complex HAP's Index record on the image
 * 1.1 ArkTS runtime, optionally after installing the P8-B facade script.
 *
 *   entry_host --lib <libark_jsruntime.so> --modules <modules.abc>
 *              --ohm <ohm-url> [--hapsim-p8-facade <facade.abc>]
 *
 * Steps (all on one EcmaVM):
 *   1. CreateJSVM;
 *   2. if --hapsim-p8-facade is given, read that script abc and execute it
 *      with JSNApi::Execute (a script, not a module; this is why it can run
 *      before the HAP module on the same VM);
 *   3. ExecuteModuleBufferSecure the HAP ets/modules.abc with the ohm URL of
 *      the Index record;
 *   4. report a pending exception as an exception line and exit nonzero.
 *
 * The ohm URL for the committed HAP is
 *   @bundle:&entry/src/main/ets/pages/Index&
 * The ampersands are part of the panda record key (`&entry/src/main/ets/
 * pages/Index&` in the committed modules.abc); without them the 1.1 runtime
 * returns execute=false with no pending exception.
 *
 * Without --hapsim-p8-facade no global is installed: the HAP record runs on a
 * bare 1.1 VM and fails at its first real ReferenceError.  This is the token
 * that gates the P8-B facade; the D0/D1 engine path never invokes this host.
 *
 * Output tokens (one physical line each):
 *   HAPSIM-P8-ENTRY-HOST START lib=... modules=... ohm=... facade=on|off
 *   HAPSIM-P8-ENTRY-HOST FACADE ok=1 pending=0
 *   HAPSIM-P8-ENTRY-HOST MODULE ok=1 pending=0
 *   HAPSIM-P8-ENTRY-EXCEPTION name=<n> message="<m>"
 *   HAPSIM-P8-ENTRY-HOST FAIL stage=<facade|module|setup> reason=<token>
 *   HAPSIM-P8-ENTRY-HOST OK facade=on|off modules=1 pending=0
 *
 * Exit codes: 0 the module executed and no exception is pending; 1 the
 * facade or module failed / an exception is pending; 2 usage or a missing
 * symbol/file (nothing is reported as success).
 *
 * Built for the image runtime by tools/p8/build-entry-host.sh; it is not part
 * of the default engine.  No panda/library policy lives here beyond the
 * JSNApi entry points listed below.
 */
#define _POSIX_C_SOURCE 200809L

#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef void *(*CreateJSVM)(const void *option);
typedef bool (*ExecScript)(void *vm, const unsigned char *buf, int size,
                           const void *entry, const void *filename,
                           int needUpdate, void *data);
typedef bool (*ExecModuleSecure)(void *vm, unsigned char *buf, int size,
                                 const void *filename, int needUpdate,
                                 void *fileMapper);
typedef bool (*HasPendingFn)(const void *vm);
typedef uintptr_t (*GetAndClearFn)(const void *vm);
typedef void (*EnableUncaughtFn)(void *vm);
typedef void (*DestroyFn)(void *vm);
typedef uintptr_t (*ObjGetFn)(void *self, const void *vm, const char *key);
typedef uintptr_t (*ToStringFn)(void *self, const void *vm);
typedef int (*Utf8LenFn)(void *self, const void *vm, bool);
typedef int (*WriteUtf8Fn)(void *self, const void *vm, char *buf,
                           unsigned int cap, bool);

#define SYM_CREATE \
    "_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE"
#define SYM_EXEC \
    "_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv"
#define SYM_EXECM \
    "_ZN5panda6JSNApi25ExecuteModuleBufferSecureEPNS_10ecmascript6EcmaVMEPhiRKNSt3__h12basic_stringIcNS5_11char_traitsIcEENS5_9allocatorIcEEEEbPv"
#define SYM_PENDING \
    "_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_CLEAREX \
    "_ZN5panda6JSNApi28GetAndClearUncaughtExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_ENABLE \
    "_ZN5panda6JSNApi30EnableUserUncaughtErrorHandlerEPNS_10ecmascript6EcmaVME"
#define SYM_DESTROY \
    "_ZN5panda6JSNApi11DestroyJSVMEPNS_10ecmascript6EcmaVME"
#define SYM_OBJGET "_ZN5panda9ObjectRef3GetEPKNS_10ecmascript6EcmaVMEPKc"
#define SYM_TOSTRING \
    "_ZN5panda10JSValueRef8ToStringEPKNS_10ecmascript6EcmaVME"
#define SYM_UTF8LEN \
    "_ZN5panda9StringRef10Utf8LengthEPKNS_10ecmascript6EcmaVMEb"
#define SYM_WRITEUTF8 \
    "_ZN5panda9StringRef9WriteUtf8EPKNS_10ecmascript6EcmaVMEPcjb"

/* 24-byte std::__h::basic_string, classic libc++ layout (same as the engine
 * runtime shim). */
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
        unsigned long long head = ((unsigned long long)n + 1) * 2 + 1;
        if (heap == NULL)
            abort();
        memcpy(heap, str, n + 1);
        memcpy(s->b, &head, 8);
        memcpy(s->b + 8, &n, 8);
        memcpy(s->b + 16, &heap, 8);
    }
}

static unsigned char *read_file(const char *path, long *size)
{
    FILE *fp = fopen(path, "rb");
    if (fp == NULL)
        return NULL;
    if (fseek(fp, 0, SEEK_END) != 0) {
        fclose(fp);
        return NULL;
    }
    long n = ftell(fp);
    if (n <= 0 || fseek(fp, 0, SEEK_SET) != 0) {
        fclose(fp);
        return NULL;
    }
    unsigned char *buf = malloc((size_t)n);
    if (buf == NULL || fread(buf, 1, (size_t)n, fp) != (size_t)n) {
        free(buf);
        fclose(fp);
        return NULL;
    }
    fclose(fp);
    *size = n;
    return buf;
}

/* The runtime references HiLogPrint.  The engine links the image libhilog;
 * this host keeps its own empty definition so it needs only libark. */
int HiLogPrint(int type, int level, unsigned int domain, const char *tag,
               const char *fmt, ...)
{
    (void)type;
    (void)level;
    (void)domain;
    (void)tag;
    (void)fmt;
    return 0;
}

static void safe_copy(char *dst, size_t cap, const char *src)
{
    size_t out = 0;
    for (size_t i = 0; src[i] != '\0' && out + 1 < cap; i++) {
        unsigned char c = (unsigned char)src[i];
        if (c < 0x20 || c == 0x7f) {
            dst[out++] = ' ';
        } else if (c == '"') {
            dst[out++] = '\'';
        } else {
            dst[out++] = (char)c;
        }
    }
    dst[out] = '\0';
}

static const char *pending_text(void *vm, uintptr_t ex,
                                ObjGetFn objget, ToStringFn tostr,
                                Utf8LenFn ulen, WriteUtf8Fn wutf8)
{
    static char out[512];
    out[0] = '\0';
    if (!objget || !tostr || !ulen || !wutf8 || ex == 0)
        return out;
    uintptr_t value = objget((void *)ex, vm, "message");
    if (value == 0)
        return out;
    uintptr_t str = tostr((void *)value, vm);
    if (str == 0)
        return out;
    int len = ulen((void *)str, vm, false);
    if (len < 0)
        return out;
    unsigned int cap = (unsigned int)(len < (int)sizeof(out) - 1
                                          ? len
                                          : (int)sizeof(out) - 1);
    wutf8((void *)str, vm, out, cap, false);
    out[cap] = '\0';
    return out;
}

static const char *pending_name(void *vm, uintptr_t ex,
                                ObjGetFn objget, ToStringFn tostr,
                                Utf8LenFn ulen, WriteUtf8Fn wutf8)
{
    static char out[128];
    out[0] = '\0';
    if (!objget || !tostr || !ulen || !wutf8 || ex == 0)
        return out;
    uintptr_t value = objget((void *)ex, vm, "name");
    if (value == 0)
        return out;
    uintptr_t str = tostr((void *)value, vm);
    if (str == 0)
        return out;
    int len = ulen((void *)str, vm, false);
    if (len <= 0)
        return out;
    unsigned int cap = (unsigned int)(len < (int)sizeof(out) - 1
                                          ? len
                                          : (int)sizeof(out) - 1);
    wutf8((void *)str, vm, out, cap, false);
    out[cap] = '\0';
    return out;
}

int main(int argc, char **argv)
{
    const char *lib = NULL;
    const char *modules = NULL;
    const char *ohm = NULL;
    const char *facade = NULL;

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--lib") == 0 && i + 1 < argc) {
            lib = argv[++i];
        } else if (strcmp(argv[i], "--modules") == 0 && i + 1 < argc) {
            modules = argv[++i];
        } else if (strcmp(argv[i], "--ohm") == 0 && i + 1 < argc) {
            ohm = argv[++i];
        } else if (strcmp(argv[i], "--hapsim-p8-facade") == 0 &&
                   i + 1 < argc) {
            facade = argv[++i];
        } else {
            fprintf(stderr,
                    "usage: %s --lib <libark> --modules <abc> --ohm <url>"
                    " [--hapsim-p8-facade <facade.abc>]\n",
                    argv[0]);
            return 2;
        }
    }
    if (lib == NULL || modules == NULL || ohm == NULL) {
        fprintf(stderr, "entry_host: --lib, --modules and --ohm are required\n");
        return 2;
    }

    char safe_lib[512], safe_modules[512], safe_ohm[512];
    safe_copy(safe_lib, sizeof(safe_lib), lib);
    safe_copy(safe_modules, sizeof(safe_modules), modules);
    safe_copy(safe_ohm, sizeof(safe_ohm), ohm);
    printf("HAPSIM-P8-ENTRY-HOST START lib=%s modules=%s ohm=%s facade=%s\n",
           safe_lib, safe_modules, safe_ohm, facade ? "on" : "off");

    void *handle = dlopen(lib, RTLD_NOW | RTLD_GLOBAL);
    if (handle == NULL) {
        fprintf(stderr, "entry_host: dlopen %s: %s\n", lib, dlerror());
        printf("HAPSIM-P8-ENTRY-HOST FAIL stage=setup reason=library\n");
        return 2;
    }
    CreateJSVM create = (CreateJSVM)dlsym(handle, SYM_CREATE);
    ExecScript exec = (ExecScript)dlsym(handle, SYM_EXEC);
    ExecModuleSecure exec_module =
        (ExecModuleSecure)dlsym(handle, SYM_EXECM);
    HasPendingFn pending = (HasPendingFn)dlsym(handle, SYM_PENDING);
    GetAndClearFn get_clear = (GetAndClearFn)dlsym(handle, SYM_CLEAREX);
    EnableUncaughtFn enable = (EnableUncaughtFn)dlsym(handle, SYM_ENABLE);
    DestroyFn destroy = (DestroyFn)dlsym(handle, SYM_DESTROY);
    ObjGetFn objget = (ObjGetFn)dlsym(handle, SYM_OBJGET);
    ToStringFn tostr = (ToStringFn)dlsym(handle, SYM_TOSTRING);
    Utf8LenFn ulen = (Utf8LenFn)dlsym(handle, SYM_UTF8LEN);
    WriteUtf8Fn wutf8 = (WriteUtf8Fn)dlsym(handle, SYM_WRITEUTF8);

    if (create == NULL || exec_module == NULL || pending == NULL) {
        fprintf(stderr, "entry_host: missing JSNApi symbols in %s\n", lib);
        printf("HAPSIM-P8-ENTRY-HOST FAIL stage=setup reason=symbols\n");
        return 2;
    }
    if (facade != NULL && exec == NULL) {
        fprintf(stderr, "entry_host: JSNApi::Execute missing; facade cannot run\n");
        printf("HAPSIM-P8-ENTRY-HOST FAIL stage=facade reason=missing-symbol\n");
        return 2;
    }

    void *option = calloc(1, 64 * 1024);
    if (option == NULL) {
        printf("HAPSIM-P8-ENTRY-HOST FAIL stage=setup reason=alloc\n");
        return 2;
    }
    void *vm = create(option);
    if (vm == NULL) {
        fprintf(stderr, "entry_host: CreateJSVM failed\n");
        printf("HAPSIM-P8-ENTRY-HOST FAIL stage=setup reason=jsvm\n");
        free(option);
        return 2;
    }
    if (enable != NULL)
        enable(vm);

    if (facade != NULL) {
        long size = 0;
        unsigned char *abc = read_file(facade, &size);
        if (abc == NULL || size < 16 || memcmp(abc, "PANDA", 5) != 0) {
            fprintf(stderr, "entry_host: cannot read facade abc %s\n", facade);
            printf("HAPSIM-P8-ENTRY-HOST FAIL stage=facade reason=abc\n");
            free(abc);
            if (destroy)
                destroy(vm);
            free(option);
            return 2;
        }
        hstr entry_name, file_name;
        hstr_init(&entry_name, facade);
        hstr_init(&file_name, facade);
        bool ok = exec(vm, abc, (int)size, &entry_name, &file_name, 0, NULL);
        int has_pending = pending(vm) ? 1 : 0;
        free(abc);
        printf("HAPSIM-P8-ENTRY-HOST FACADE ok=%d pending=%d\n",
               ok ? 1 : 0, has_pending);
        if (!ok || has_pending) {
            if (has_pending && get_clear) {
                uintptr_t ex = get_clear(vm);
                char name[128], message[512];
                safe_copy(name, sizeof(name),
                          pending_name(vm, ex, objget, tostr, ulen, wutf8));
                safe_copy(message, sizeof(message),
                          pending_text(vm, ex, objget, tostr, ulen, wutf8));
                printf("HAPSIM-P8-ENTRY-EXCEPTION name=%s message=\"%s\"\n",
                       name, message);
            }
            printf("HAPSIM-P8-ENTRY-HOST FAIL stage=facade reason=execute\n");
            if (destroy)
                destroy(vm);
            free(option);
            return 1;
        }
    }

    long size = 0;
    unsigned char *abc = read_file(modules, &size);
    if (abc == NULL || size < 16 || memcmp(abc, "PANDA", 5) != 0) {
        fprintf(stderr, "entry_host: cannot read modules abc %s\n", modules);
        printf("HAPSIM-P8-ENTRY-HOST FAIL stage=module reason=abc\n");
        free(abc);
        if (destroy)
            destroy(vm);
        free(option);
        return 2;
    }
    hstr url;
    hstr_init(&url, ohm);
    bool ok = exec_module(vm, abc, (int)size, &url, 0, NULL);
    int has_pending = pending(vm) ? 1 : 0;
    free(abc);
    printf("HAPSIM-P8-ENTRY-HOST MODULE ok=%d pending=%d\n",
           ok ? 1 : 0, has_pending);

    int rc = 0;
    if (has_pending) {
        if (get_clear) {
            uintptr_t ex = get_clear(vm);
            char name[128], message[512];
            safe_copy(name, sizeof(name),
                      pending_name(vm, ex, objget, tostr, ulen, wutf8));
            safe_copy(message, sizeof(message),
                      pending_text(vm, ex, objget, tostr, ulen, wutf8));
            printf("HAPSIM-P8-ENTRY-EXCEPTION name=%s message=\"%s\"\n",
                   name, message);
        }
        printf("HAPSIM-P8-ENTRY-HOST FAIL stage=module reason=exception\n");
        rc = 1;
    } else if (!ok) {
        /* A missing record returns false with no exception.  Never report
         * that as success. */
        printf("HAPSIM-P8-ENTRY-HOST FAIL stage=module reason=record-not-found\n");
        rc = 1;
    } else {
        printf("HAPSIM-P8-ENTRY-HOST OK facade=%s modules=1 pending=0\n",
               facade ? "on" : "off");
    }

    if (destroy)
        destroy(vm);
    free(option);
    return rc;
}
