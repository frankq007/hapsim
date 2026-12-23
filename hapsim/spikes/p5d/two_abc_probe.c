/*
 * P5-D spike probe: one EcmaVM, two abc buffers.
 *
 * Proves the D0 hard finding that the image's 1.1 ArkTS runtime
 * (libark_jsruntime.so, panda::JSNApi) executes exactly one abc per VM: after
 * a successful first ExecuteModuleBufferSecure, a second one fails with
 * ok=false and a pending exception, for any buffer and regardless of record
 * names or whether the first entry was called.
 *
 *   two_abc_probe <libark_jsruntime.so> \
 *                 <abc1> <module1> <fn1> <abc2> <module2> <fn2> [mode]
 *
 * mode selects the second-execution API (all fail on the image):
 *   secure     ExecuteModuleBufferSecure (default; what the engine uses)
 *   buffer     ExecuteModuleBuffer
 *   frombuffer ExecuteModuleFromBuffer
 *   ohm        ExecuteSecureWithOhmUrl
 *   script     Execute
 *
 * Output is line-oriented so a rerun is easy to eyeball:
 *   TWO-ABC first ok=1 pending=0
 *   TWO-ABC second mode=secure ok=0 pending=1
 *   TWO-ABC-OK first-executed second-rejected
 * Exit 0 when the first execute works and the second is rejected, 1 when the
 * second unexpectedly succeeds, 2 on usage/load failure.
 *
 * Build and run via spikes/p5d/run-two-abc-probe.sh.  Not part of any gate.
 */
#define _POSIX_C_SOURCE 200809L

#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdarg.h>

typedef void *(*CreateJSVM)(const void *);
typedef bool (*ExecSecure)(void *, unsigned char *, int, const void *, int, void *);
typedef bool (*ExecBuffer)(void *, const unsigned char *, int, const void *, bool);
typedef bool (*ExecFromBuffer)(void *, const void *, int, const void *, const void *);
typedef bool (*ExecOhm)(void *, unsigned char *, int, const void *, const void *);
typedef bool (*ExecScript)(void *, const unsigned char *, int, const void *, const void *, int, void *);
typedef uintptr_t (*GetExportFn)(void *, const void *, const void *);
typedef bool (*IsFunctionFn)(void *, const void *);
typedef uintptr_t (*CallFn)(void *, const void *, uintptr_t, const uintptr_t *, int, bool);
typedef bool (*HasPendingFn)(const void *);
typedef void (*EnableUncaughtFn)(void *);
typedef void (*PrintExceptionFn)(const void *);
typedef uintptr_t (*ArrayNewFn)(const void *, unsigned int);

/* panda's short-string representation: <= 22 bytes inline, else a heap form
 * with the length in the header.  This is the same layout the engine and the
 * earlier spike harnesses use. */
typedef struct { unsigned char b[24]; } hstr;

static void hs(hstr *s, const char *str)
{
    size_t n = strlen(str);
    memset(s, 0, sizeof *s);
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

/* Keep the probe self-contained: the runtime references HiLogPrint. */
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

static unsigned char *read_file(const char *path, long *size)
{
    FILE *f = fopen(path, "rb");
    if (f == NULL)
        return NULL;
    if (fseek(f, 0, SEEK_END) != 0) {
        fclose(f);
        return NULL;
    }
    long n = ftell(f);
    if (n <= 0 || fseek(f, 0, SEEK_SET) != 0) {
        fclose(f);
        return NULL;
    }
    unsigned char *b = malloc((size_t)n);
    if (b == NULL || fread(b, 1, (size_t)n, f) != (size_t)n) {
        free(b);
        fclose(f);
        return NULL;
    }
    fclose(f);
    *size = n;
    return b;
}

#define SYM(h, name) dlsym((h), name)

int main(int argc, char **argv)
{
    if (argc < 8) {
        fprintf(stderr,
                "usage: %s <libark_jsruntime.so> <abc1> <module1> <fn1>"
                " <abc2> <module2> <fn2> [secure|buffer|frombuffer|ohm|script]\n",
                argv[0]);
        return 2;
    }
    const char *lib = argv[1];
    const char *abc1 = argv[2];
    const char *mod1 = argv[3];
    const char *fn1 = argv[4];
    const char *abc2 = argv[5];
    const char *mod2 = argv[6];
    const char *mode = argc > 8 ? argv[8] : "secure";

    void *h = dlopen(lib, RTLD_NOW | RTLD_GLOBAL);
    if (h == NULL) {
        fprintf(stderr, "two_abc_probe: dlopen %s: %s\n", lib, dlerror());
        return 2;
    }
    CreateJSVM create = (CreateJSVM)SYM(h, "_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE");
    ExecSecure exsecure = (ExecSecure)SYM(h, "_ZN5panda6JSNApi25ExecuteModuleBufferSecureEPNS_10ecmascript6EcmaVMEPhiRKNSt3__h12basic_stringIcNS5_11char_traitsIcEENS5_9allocatorIcEEEEbPv");
    ExecBuffer exbuffer = (ExecBuffer)SYM(h, "_ZN5panda6JSNApi19ExecuteModuleBufferEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEEb");
    ExecFromBuffer exfrom = (ExecFromBuffer)SYM(h, "_ZN5panda6JSNApi23ExecuteModuleFromBufferEPNS_10ecmascript6EcmaVMEPKviRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_");
    ExecOhm exohm = (ExecOhm)SYM(h, "_ZN5panda6JSNApi23ExecuteSecureWithOhmUrlEPNS_10ecmascript6EcmaVMEPhiRKNSt3__h12basic_stringIcNS5_11char_traitsIcEENS5_9allocatorIcEEEESD_");
    ExecScript exscript = (ExecScript)SYM(h, "_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv");
    GetExportFn get_export = (GetExportFn)SYM(h, "_ZN5panda6JSNApi25GetExportObjectFromOhmUrlEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEESC_");
    IsFunctionFn is_function = (IsFunctionFn)SYM(h, "_ZN5panda10JSValueRef10IsFunctionEPKNS_10ecmascript6EcmaVME");
    CallFn call = (CallFn)SYM(h, "_ZN5panda11FunctionRef4CallEPKNS_10ecmascript6EcmaVMENS_5LocalINS_10JSValueRefEEEPKS7_ib");
    HasPendingFn pending = (HasPendingFn)SYM(h, "_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME");
    EnableUncaughtFn enable_uncaught = (EnableUncaughtFn)SYM(h, "_ZN5panda6JSNApi30EnableUserUncaughtErrorHandlerEPNS_10ecmascript6EcmaVME");
    PrintExceptionFn print_ex = (PrintExceptionFn)SYM(h, "_ZN5panda6JSNApi18PrintExceptionInfoEPKNS_10ecmascript6EcmaVME");
    ArrayNewFn array_new = (ArrayNewFn)SYM(h, "_ZN5panda8ArrayRef3NewEPKNS_10ecmascript6EcmaVMEj");

    if (create == NULL || exsecure == NULL || get_export == NULL ||
        is_function == NULL || call == NULL || pending == NULL) {
        fprintf(stderr, "two_abc_probe: required JSNApi symbols missing\n");
        return 2;
    }

    void *opt = calloc(1, 64 * 1024);
    void *vm = opt == NULL ? NULL : create(opt);
    if (vm == NULL) {
        fprintf(stderr, "two_abc_probe: CreateJSVM failed\n");
        free(opt);
        return 2;
    }
    if (enable_uncaught != NULL)
        enable_uncaught(vm);

    long size1 = 0;
    unsigned char *buf1 = read_file(abc1, &size1);
    if (buf1 == NULL) {
        fprintf(stderr, "two_abc_probe: cannot read %s\n", abc1);
        return 2;
    }
    hstr url1, entry1;
    hs(&url1, mod1);
    hs(&entry1, fn1);
    bool ok1 = exsecure(vm, buf1, (int)size1, &url1, 0, NULL);
    uintptr_t fn = get_export(vm, &url1, &entry1);
    int fn_ok = fn != 0 && is_function((void *)fn, vm);
    printf("TWO-ABC first ok=%d pending=%d isfn=%d\n", (int)ok1,
           pending != NULL ? (int)pending(vm) : -1, fn_ok);
    if (fn_ok) {
        uintptr_t arr = array_new != NULL ? array_new(vm, 0) : 0;
        uintptr_t args[1] = {arr};
        call((void *)fn, vm, fn, args, 1, false);
        printf("TWO-ABC first-after-call pending=%d\n",
               pending != NULL ? (int)pending(vm) : -1);
        if (pending != NULL && pending(vm) && print_ex != NULL)
            print_ex(vm);
    }

    long size2 = 0;
    unsigned char *buf2 = read_file(abc2, &size2);
    if (buf2 == NULL) {
        fprintf(stderr, "two_abc_probe: cannot read %s\n", abc2);
        return 2;
    }
    hstr url2;
    hs(&url2, mod2);
    bool ok2 = false;
    if (strcmp(mode, "buffer") == 0 && exbuffer != NULL) {
        ok2 = exbuffer(vm, buf2, (int)size2, &url2, false);
    } else if (strcmp(mode, "frombuffer") == 0 && exfrom != NULL) {
        ok2 = exfrom(vm, buf2, (int)size2, &url2, &url2);
    } else if (strcmp(mode, "ohm") == 0 && exohm != NULL) {
        ok2 = exohm(vm, buf2, (int)size2, &url2, &url2);
    } else if (strcmp(mode, "script") == 0 && exscript != NULL) {
        ok2 = exscript(vm, buf2, (int)size2, &url2, &url2, false, NULL);
    } else {
        ok2 = exsecure(vm, buf2, (int)size2, &url2, 0, NULL);
        mode = "secure";
    }
    printf("TWO-ABC second mode=%s ok=%d pending=%d\n", mode, (int)ok2,
           pending != NULL ? (int)pending(vm) : -1);
    if (pending != NULL && pending(vm) && print_ex != NULL)
        print_ex(vm);

    int rejected = !ok2 && (pending == NULL || pending(vm));
    if (ok1 && rejected) {
        printf("TWO-ABC-OK first-executed second-rejected\n");
        return 0;
    }
    printf("TWO-ABC-UNEXPECTED first ok=%d second ok=%d\n", (int)ok1,
           (int)ok2);
    return 1;
}
