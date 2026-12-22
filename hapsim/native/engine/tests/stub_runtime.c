/* Minimal ArkVM stand-in for the launcher's P4 runtime-shim paths.
 *
 * It implements every symbol runtime_shim.c resolves as required:
 *   CreateJSVM, ExecuteModuleBufferSecure, GetExportObjectFromOhmUrl,
 *   JSValueRef::IsFunction, StringRef::NewFromUtf8, ArrayRef::New,
 *   ArrayRef::SetValueAt, FunctionRef::Call.
 * The optional symbols (HasPendingException, EnableUserUncaughtErrorHandler,
 * PrintExceptionInfo, GetAndClearUncaughtException, DestroyJSVM) stay absent
 * by default so the engine has to warn and degrade; -DHAPSIM_STUB_HAS_PENDING
 * adds HasPendingException for the verified path.
 *
 * The fake records what it received to HAPSIM_STUB_TRACE_FILE, one element per
 * line, so the entry name and the argv array are assertable verbatim:
 *
 *   module<TAB><ohm url>
 *   function<TAB><main_function>
 *   argc<TAB><n>
 *   isnew<TAB><0|1>
 *   callargv0<TAB><match|other>
 *   callself<TAB><match|other>
 *   callthis<TAB><match|other>
 *   argv<TAB><element>
 *   ...
 *
 * An empty argv element is a line with nothing after the tab.  The file is
 * truncated by CreateJSVM, so one engine run leaves exactly one trace.
 * callargv0/callself/callthis compare the actual Call arguments against the
 * array and function object this stub handed out, so "built a different array"
 * or a wrong receiver fails the trace assertion.
 *
 * ABI note: this fake cannot prove the real ABI.  Its declarations mirror
 * runtime_shim.c by construction; the ArkVM symbol names and arity are pinned
 * by nm -D plus disassembly (docs/RUNTIME-FROM-IMAGE.md §4.7), and this stub
 * only locks the call contract between shim and engine.
 *
 * Fault injection (environment):
 *   HAPSIM_STUB_EXEC_RC=0          ExecuteModuleBufferSecure reports false
 *   HAPSIM_STUB_ENTRY_MISSING=1    the module/export lookup returns nothing
 *   HAPSIM_STUB_ENTRY_NOT_FUNCTION=1  the export exists but is not callable
 *   HAPSIM_STUB_MODULE_THROW=1     module eval fails (Execute false, pending
 *                                  set) and the export lookup returns nothing
 *   HAPSIM_STUB_MAIN_THROW=1       main() leaves an uncaught exception behind
 *                                  (only observable with HAS_PENDING)
 */
#define _POSIX_C_SOURCE 200809L

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int dummy_vm;
static int dummy_fn;
static int dummy_array;

/* Set by fault injection and read by HasPendingException (when built). */
static int g_pending;

#define MAX_ARGS 64
static struct {
    const char *values[MAX_ARGS];
    int len;
} g_args;

static void trace_line(const char *fmt, const char *a, const char *b)
{
    const char *path = getenv("HAPSIM_STUB_TRACE_FILE");
    if (path == NULL)
        return;
    FILE *fp = fopen(path, "a");
    if (fp == NULL)
        return;
    if (b != NULL)
        fprintf(fp, fmt, a, b);
    else
        fprintf(fp, fmt, a);
    fclose(fp);
}

/* std::__h::basic_string has a 24-byte layout: the low bit of byte 0 marks a
 * heap string, whose length and data pointer live at offsets 8 and 16. */
static void hstr_decode(const unsigned char *b, char *out, size_t cap)
{
    if (cap == 0)
        return;
    out[0] = '\0';
    if (b == NULL)
        return;
    if ((b[0] & 1) == 0) {
        size_t n = (size_t)b[0] >> 1;
        if (n >= cap)
            n = cap - 1;
        memcpy(out, b + 1, n);
        out[n] = '\0';
        return;
    }
    unsigned long long n = 0;
    char *data = NULL;
    memcpy(&n, b + 8, 8);
    memcpy(&data, b + 16, 8);
    if (data == NULL) {
        return;
    }
    if (n >= cap)
        n = cap - 1;
    memcpy(out, data, (size_t)n);
    out[n] = '\0';
}

void *stub_create(const void *option);
void *stub_create(const void *option)
    __asm__("_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE");
void *stub_create(const void *option)
{
    (void)option;
    const char *path = getenv("HAPSIM_STUB_TRACE_FILE");
    if (path != NULL) {
        FILE *fp = fopen(path, "w"); /* one trace per engine run */
        if (fp != NULL)
            fclose(fp);
    }
    g_args.len = 0;
    return &dummy_vm;
}

int stub_exec_module(void *vm, unsigned char *buf, int size, const void *filename,
                     int needUpdate, void *fileMapper);
int stub_exec_module(void *vm, unsigned char *buf, int size, const void *filename,
                     int needUpdate, void *fileMapper)
    __asm__("_ZN5panda6JSNApi25ExecuteModuleBufferSecureEPNS_10ecmascript6EcmaVMEPhiRKNSt3__h12basic_stringIcNS5_11char_traitsIcEENS5_9allocatorIcEEEEbPv");
int stub_exec_module(void *vm, unsigned char *buf, int size, const void *filename,
                     int needUpdate, void *fileMapper)
{
    (void)vm;
    (void)buf;
    (void)size;
    (void)filename;
    (void)needUpdate;
    (void)fileMapper;
    /* Module top-level throw: the real runtime reports Execute false, leaves a
     * pending exception, and the named export then cannot be resolved.  This
     * is indistinguishable from a missing record through the public symbols,
     * which is exactly the priority the shim documents (entry-missing). */
    const char *top_throw = getenv("HAPSIM_STUB_MODULE_THROW");
    if (top_throw != NULL && atoi(top_throw) != 0) {
        g_pending = 1;
        return 0;
    }
    const char *rc = getenv("HAPSIM_STUB_EXEC_RC");
    return rc != NULL ? atoi(rc) : 1;
}

/* P1-P3's script path; kept so an older runtime engine still links. */
int stub_exec(void *vm, const unsigned char *buf, int size, const void *entry,
              const void *filename, int needUpdate, void *data);
int stub_exec(void *vm, const unsigned char *buf, int size, const void *entry,
              const void *filename, int needUpdate, void *data)
    __asm__("_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv");
int stub_exec(void *vm, const unsigned char *buf, int size, const void *entry,
              const void *filename, int needUpdate, void *data)
{
    (void)vm;
    (void)buf;
    (void)size;
    (void)entry;
    (void)filename;
    (void)needUpdate;
    (void)data;
    const char *rc = getenv("HAPSIM_STUB_EXEC_RC");
    return rc != NULL ? atoi(rc) : 1;
}

uintptr_t stub_get_export(void *vm, const void *ohm_url, const void *key);
uintptr_t stub_get_export(void *vm, const void *ohm_url, const void *key)
    __asm__("_ZN5panda6JSNApi25GetExportObjectFromOhmUrlEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEESC_");
uintptr_t stub_get_export(void *vm, const void *ohm_url, const void *key)
{
    (void)vm;
    char url[256], fn[128];
    hstr_decode((const unsigned char *)ohm_url, url, sizeof(url));
    hstr_decode((const unsigned char *)key, fn, sizeof(fn));
    trace_line("module\t%s\n", url, NULL);
    trace_line("function\t%s\n", fn, NULL);
    const char *top_throw = getenv("HAPSIM_STUB_MODULE_THROW");
    if (top_throw != NULL && atoi(top_throw) != 0)
        return 0;
    const char *missing = getenv("HAPSIM_STUB_ENTRY_MISSING");
    if (missing != NULL && atoi(missing) != 0)
        return 0;
    return (uintptr_t)&dummy_fn;
}

int stub_is_function(void *self, const void *vm);
int stub_is_function(void *self, const void *vm)
    __asm__("_ZN5panda10JSValueRef10IsFunctionEPKNS_10ecmascript6EcmaVME");
int stub_is_function(void *self, const void *vm)
{
    (void)self;
    (void)vm;
    const char *notfn = getenv("HAPSIM_STUB_ENTRY_NOT_FUNCTION");
    return notfn != NULL && atoi(notfn) != 0 ? 0 : 1;
}

typedef struct {
    char *text;
} StrNode;

uintptr_t stub_string_new(const void *vm, const char *utf8, int length);
uintptr_t stub_string_new(const void *vm, const char *utf8, int length)
    __asm__("_ZN5panda9StringRef11NewFromUtf8EPKNS_10ecmascript6EcmaVMEPKci");
uintptr_t stub_string_new(const void *vm, const char *utf8, int length)
{
    (void)vm;
    (void)length;
    StrNode *node = malloc(sizeof(*node));
    if (node == NULL)
        return 0;
    node->text = strdup(utf8 != NULL ? utf8 : "");
    if (node->text == NULL) {
        free(node);
        return 0;
    }
    return (uintptr_t)node;
}

uintptr_t stub_array_new(const void *vm, unsigned int length);
uintptr_t stub_array_new(const void *vm, unsigned int length)
    __asm__("_ZN5panda8ArrayRef3NewEPKNS_10ecmascript6EcmaVMEj");
uintptr_t stub_array_new(const void *vm, unsigned int length)
{
    (void)vm;
    g_args.len = (int)length;
    if (g_args.len > MAX_ARGS)
        g_args.len = MAX_ARGS;
    for (int i = 0; i < MAX_ARGS; i++)
        g_args.values[i] = NULL;
    return (uintptr_t)&dummy_array;
}

int stub_array_set(const void *vm, uintptr_t array, unsigned int index,
                   uintptr_t value);
int stub_array_set(const void *vm, uintptr_t array, unsigned int index,
                   uintptr_t value)
    __asm__("_ZN5panda8ArrayRef10SetValueAtEPKNS_10ecmascript6EcmaVMENS_5LocalINS_10JSValueRefEEEjS7_");
int stub_array_set(const void *vm, uintptr_t array, unsigned int index,
                   uintptr_t value)
{
    (void)vm;
    (void)array;
    if (index < MAX_ARGS) {
        StrNode *node = (StrNode *)value;
        g_args.values[index] = node != NULL ? node->text : "";
    }
    return 1;
}

uintptr_t stub_call(void *self, const void *vm, uintptr_t this_obj,
                    const uintptr_t *argv, int argc, bool is_new);
uintptr_t stub_call(void *self, const void *vm, uintptr_t this_obj,
                    const uintptr_t *argv, int argc, bool is_new)
    __asm__("_ZN5panda11FunctionRef4CallEPKNS_10ecmascript6EcmaVMENS_5LocalINS_10JSValueRefEEEPKS7_ib");
uintptr_t stub_call(void *self, const void *vm, uintptr_t this_obj,
                    const uintptr_t *argv, int argc, bool is_new)
{
    (void)vm;
    char count[32];
    snprintf(count, sizeof(count), "%d", argc);
    trace_line("argc\t%s\n", count, NULL);
    /* FunctionRef::Call's sixth parameter is isNew; a wrong caller signature
     * leaves this register undefined, so the trace makes the value visible. */
    trace_line("isnew\t%s\n", is_new ? "1" : "0", NULL);
    /* The Call arguments must be the ones this stub handed out: argv[0] is
     * the JS array from ArrayRef::New, and both the receiver and thisObj are
     * the export object from GetExportObjectFromOhmUrl.  A shim that builds
     * the array but passes another one (or the wrong receiver) is caught. */
    int argv0_ok = argv != NULL && argv[0] == (uintptr_t)&dummy_array;
    trace_line("callargv0\t%s\n", argv0_ok ? "match" : "other", NULL);
    trace_line("callself\t%s\n",
               self == (const void *)&dummy_fn ? "match" : "other", NULL);
    trace_line("callthis\t%s\n",
               this_obj == (uintptr_t)&dummy_fn ? "match" : "other", NULL);
    for (int i = 0; i < g_args.len; i++)
        trace_line("argv\t%s\n", g_args.values[i] != NULL ? g_args.values[i] : "",
                   NULL);
    const char *thr = getenv("HAPSIM_STUB_MAIN_THROW");
    if (thr != NULL && atoi(thr) != 0)
        g_pending = 1;
    return (uintptr_t)&dummy_vm;
}

#ifdef HAPSIM_STUB_HAS_PENDING
int stub_pending(const void *vm);
int stub_pending(const void *vm)
    __asm__("_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME");
int stub_pending(const void *vm)
{
    (void)vm;
    return g_pending;
}
#endif
