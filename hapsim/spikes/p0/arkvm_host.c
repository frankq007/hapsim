/*
 * hapsim P0: run an .abc on the ArkTS runtime extracted from a HarmonyOS
 * emulator image (libark_jsruntime.so), on a plain Linux kernel.
 *
 * This is NOT the previewer: every byte of the runtime, libc++ and musl
 * loader comes from the emulator image's /system.  The binary is built with
 * the OpenHarmony SDK's x86_64-unknown-linux-ohos clang and started with the
 * image's /system/lib/ld-musl-x86_64.so.1 as its interpreter.
 *
 *   arkvm_host <file.abc> [entry]
 *
 * Exit codes:
 *   0  script executed and completed without an uncaught exception
 *   1  uncaught exception / execution failed
 *   2  runtime symbol missing
 *   3  ArkTS runtime creation failed
 */

#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/*
 * Reverse-engineered ABI notes (HarmonyOS 7.0.0, x86_64):
 *
 * - panda::ecmascript::JSRuntimeOptions has an exported default ctor.
 * - panda::RuntimeOption does NOT export a ctor, but JSNApi::CreateJSVM
 *   only reads these offsets from it and treats zeroed strings as valid
 *   empty SSO strings:
 *       0x2c  int32    (api version, -1 ignored)
 *       0x30  std::__h::string
 *       0x48  std::__h::string
 *       0x60  int32
 *       0x68  int32
 *       0x70..0x73  bool/enum
 *       0x78  std::__h::string
 *   A zero-filled 64 KiB buffer is therefore a valid "default" option and
 *   CreateJSVM returns a working vm.
 *
 * - libc++ in the image is Huawei's fork with inline namespace std::__h and
 *   the classic (non-alternate) string layout, 24 bytes:
 *       long : word0 = (cap << 1) | 1, size @8, data ptr @16
 *       short: byte0 = size << 1      (even!), data @1
 *   (verified against JSRuntimeOptions::ParseInt's disassembly)
 */

typedef void *(*CreateJSVM)(const void *option);
typedef void (*ExecBuffer)(void *vm, const unsigned char *buf, int size,
                           const void *filename, const void *entry,
                           int needUpdate, void *data);
typedef int (*HasPendingFn)(const void *vm);
typedef void (*EnableUncaughtFn)(void *vm);
typedef void (*PrintExceptionFn)(const void *vm);
typedef void *(*GetAndClearFn)(const void *vm);
typedef void (*DestroyJSVM)(void *vm);

#define SYM_CREATE  "_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE"
#define SYM_EXEC    "_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv"
#define SYM_PENDING "_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_ENABLE_UNCAUGHT "_ZN5panda6JSNApi30EnableUserUncaughtErrorHandlerEPNS_10ecmascript6EcmaVME"
#define SYM_PRINTEX "_ZN5panda6JSNApi18PrintExceptionInfoEPKNS_10ecmascript6EcmaVME"
#define SYM_CLEAREX "_ZN5panda6JSNApi28GetAndClearUncaughtExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_DESTROY "_ZN5panda6JSNApi11DestroyJSVMEPNS_10ecmascript6EcmaVME"

/* 24-byte std::__h::basic_string. */
typedef struct {
  unsigned char b[24];
} hstr;

static void hstr_init(hstr *s, const char *str) {
  size_t n = strlen(str);
  memset(s, 0, sizeof(*s));
  if (n <= 22) {
    s->b[0] = (unsigned char)(n << 1); /* even -> short */
    memcpy(s->b + 1, str, n);
  } else {
    char *heap = strdup(str);          /* intentionally never freed */
    unsigned long long head = ((n + 1) << 1) | 1; /* cap, is_long=1 */
    memcpy(s->b + 0, &head, 8);
    memcpy(s->b + 8, &n, 8);
    memcpy(s->b + 16, &heap, 8);
  }
}

static unsigned char *read_file(const char *path, long *size) {
  FILE *f = fopen(path, "rb");
  if (!f) {
    perror(path);
    return NULL;
  }
  fseek(f, 0, SEEK_END);
  *size = ftell(f);
  fseek(f, 0, SEEK_SET);
  unsigned char *buf = malloc((size_t)*size);
  if (!buf || fread(buf, 1, (size_t)*size, f) != (size_t)*size) {
    perror("read");
    free(buf);
    fclose(f);
    return NULL;
  }
  fclose(f);
  return buf;
}

int main(int argc, char **argv) {
  if (argc < 2) {
    fprintf(stderr, "usage: %s <file.abc> [entry]\n", argv[0]);
    return 2;
  }
  const char *lib = getenv("ARK_LIB");
  if (!lib) {
    fprintf(stderr, "ARK_LIB must point at libark_jsruntime.so\n");
    return 2;
  }

  void *h = dlopen(lib, RTLD_NOW | RTLD_GLOBAL);
  if (!h) {
    fprintf(stderr, "dlopen %s: %s\n", lib, dlerror());
    return 2;
  }

  CreateJSVM create = (CreateJSVM)dlsym(h, SYM_CREATE);
  ExecBuffer exec = (ExecBuffer)dlsym(h, SYM_EXEC);
  HasPendingFn has_pending = (HasPendingFn)dlsym(h, SYM_PENDING);
  EnableUncaughtFn enable_uncaught = (EnableUncaughtFn)dlsym(h, SYM_ENABLE_UNCAUGHT);
  PrintExceptionFn print_exception = (PrintExceptionFn)dlsym(h, SYM_PRINTEX);
  GetAndClearFn clear_exception = (GetAndClearFn)dlsym(h, SYM_CLEAREX);
  DestroyJSVM destroy = (DestroyJSVM)dlsym(h, SYM_DESTROY);
  if (!create || !exec) {
    fprintf(stderr, "missing JSNApi symbols (create=%p exec=%p): %s\n",
            create, exec, dlerror());
    return 2;
  }

  /* Default RuntimeOption: see ABI notes above. */
  void *option = calloc(1, 64 * 1024);
  void *vm = create(option);
  if (!vm) {
    fprintf(stderr, "CreateJSVM failed\n");
    return 3;
  }

  long size = 0;
  unsigned char *abc = read_file(argv[1], &size);
  if (!abc) { if (destroy) destroy(vm); return 2; }

  /* Preflight: an empty/garbage file makes libpandafile abort.  Treat it as
     an input error (exit 2) per DESIGN.md §7.13.  Structurally corrupt but
     magic-valid abc files can still abort inside the runtime; that remains
     a P0 limitation. */
  if (size < 16 || memcmp(abc, "PANDA", 5) != 0) {
    fprintf(stderr, "error: %s is not a panda abc file\n", argv[1]);
    free(abc);
    if (destroy) destroy(vm);
    return 2;
  }

  const char *entry = argc > 2 ? argv[2] : argv[1];
  hstr filename, entry_h;
  hstr_init(&filename, argv[1]);
  hstr_init(&entry_h, entry);

  /* Without this the VM's default handler swallows top-level throws and
     HasPendingException() stays false. */
  if (enable_uncaught) enable_uncaught(vm);

  exec(vm, abc, (int)size, &filename, &entry_h, 0, NULL);

  /* An uncaught exception is a crash: DESIGN.md §7.13, exit 1. */
  int failed = 0;
  if (has_pending && has_pending(vm)) {
    fprintf(stderr, "uncaught exception\n");
    if (print_exception) print_exception(vm);
    if (clear_exception) clear_exception(vm);
    failed = 1;
  }

  if (destroy) destroy(vm);
  free(abc);
  return failed ? 1 : 0;
}
