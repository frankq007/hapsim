/*
 * hapsim P0.5: run the entry record of a HAP's merged `ets/modules.abc`
 * on the ArkTS runtime extracted from a HarmonyOS emulator image.
 *
 *   hap_host <hap-dir> [--entry @bundle:<bundle>/<module>/<path>]
 *                      [--bundle <bundleName>] [--module <moduleName>]
 *                      [--abc <modules.abc>] [--asset <sandbox abc path>]
 *
 * Without flags, bundle/module/srcEntry come from <hap-dir>/module.json,
 * the abc from <hap-dir>/ets/modules.abc, and the sandbox asset path is
 * /data/storage/el1/bundle/<module>/ets/modules.abc.
 *
 * P0.5 facts this program encodes (see docs/RUNTIME-FROM-IMAGE.md):
 *
 * - `SetAssetPath` is validated on device-like builds: the string must start
 *   with /data/storage/el1/bundle/ and end with a .abc path
 *   (ModulePathHelper::ValidateAbcPath).
 * - The runtime maps an ohm URL to a *record name* by exact match.  In a
 *   merged HAP abc the record name is the ohm URL body with slashes, e.g.
 *   `com.ohos.amsdialog/entry/ets/pages/PhonePage` (ark_disasm prints it with
 *   dots, but the bytes are slashes).  es2abc must therefore be given
 *   `--record-name <bundle>/<module>/<path without extension>`.
 * - ExecuteModuleBufferSecure(vm, buf, size, ohmUrl) executes that record.
 *   GetExportObjectFromOhmUrl is deliberately not used as an existence
 *   check: this runtime returns the module object for any name.
 *
 * Exit codes:
 *   0  entry record executed without an uncaught exception
 *   1  execution failed or an uncaught exception is pending
 *   2  usage/config error
 *   3  runtime symbol / ArkTS runtime creation failure
 */

#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* ---- reverse-engineered ABI (identical to arkvm_host.c) ---- */

typedef void *(*CreateJSVM)(const void *option);
typedef void (*SetBundleFn)(void *vm, int value);
typedef void (*SetStrFn)(void *vm, const void *str);
typedef int (*ExecModuleSecure)(void *vm, unsigned char *buf, int size,
                                const void *filename, int needUpdate,
                                void *fileMapper);
typedef int (*HasPendingFn)(const void *vm);
typedef void (*EnableUncaughtFn)(void *vm);
typedef void (*PrintExceptionFn)(const void *vm);
typedef void *(*GetAndClearFn)(const void *vm);
typedef void (*DestroyJSVM)(void *vm);

#define SYM_CREATE   "_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE"
#define SYM_BUNDLE   "_ZN5panda6JSNApi9SetBundleEPNS_10ecmascript6EcmaVMEb"
#define SYM_BUNDLEN  "_ZN5panda6JSNApi13SetBundleNameEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEE"
#define SYM_MODULEN  "_ZN5panda6JSNApi13SetModuleNameEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEE"
#define SYM_ASSET    "_ZN5panda6JSNApi12SetAssetPathEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEE"
#define SYM_EXECM    "_ZN5panda6JSNApi25ExecuteModuleBufferSecureEPNS_10ecmascript6EcmaVMEPhiRKNSt3__h12basic_stringIcNS5_11char_traitsIcEENS5_9allocatorIcEEEEbPv"
#define SYM_PENDING  "_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_ENABLE_UNCAUGHT "_ZN5panda6JSNApi30EnableUserUncaughtErrorHandlerEPNS_10ecmascript6EcmaVME"
#define SYM_PRINTEX  "_ZN5panda6JSNApi18PrintExceptionInfoEPKNS_10ecmascript6EcmaVME"
#define SYM_CLEAREX  "_ZN5panda6JSNApi28GetAndClearUncaughtExceptionEPKNS_10ecmascript6EcmaVME"
#define SYM_DESTROY  "_ZN5panda6JSNApi11DestroyJSVMEPNS_10ecmascript6EcmaVME"

/* 24-byte std::__h::basic_string, classic libc++ layout. */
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
    unsigned long long head = ((n + 1) << 1) | 1;
    memcpy(s->b + 0, &head, 8);
    memcpy(s->b + 8, &n, 8);
    memcpy(s->b + 16, &heap, 8);
  }
}

/* ---- tiny module.json reader (single JSON object, keys are ASCII) ----
 *
 * P0/P0.5 only: this is a heuristic key scan, not a module.json5 parser.
 * It is fine for fixtures and simple HAPs, but the product path must use a
 * real parser (crates/hapsim-hapinfo in DESIGN.md).
 */

static const char *find_key(const char *json, const char *key) {
  size_t klen = strlen(key);
  for (const char *p = json; (p = strchr(p, '"')) != NULL; p++) {
    if (strncmp(p + 1, key, klen) == 0 && p[1 + klen] == '"')
      return p;
  }
  return NULL;
}

/* p points at the opening quote of "key".  Returns a malloc'd value. */
static char *value_at(const char *p) {
  p++;                              /* opening quote */
  while (*p && *p != '"') p++;      /* end of key */
  if (!*p) return NULL;
  p++;
  while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
  if (*p != ':') return NULL;
  p++;
  while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
  if (*p != '"') return NULL;
  p++;
  char *out = malloc(strlen(p) + 1);
  if (!out) return NULL;
  size_t o = 0;
  while (*p && *p != '"') {
    if (*p == '\\' && p[1]) {
      p++;                          /* keep escaped char verbatim */
    }
    out[o++] = *p++;
  }
  out[o] = 0;
  return out;
}

static char *json_string(const char *json, const char *key) {
  const char *p = find_key(json, key);
  return p ? value_at(p) : NULL;
}

static char *json_string_after(const char *json, const char *after,
                               const char *key) {
  const char *p = find_key(json, after);
  if (!p) return NULL;
  p = find_key(p, key);
  return p ? value_at(p) : NULL;
}

static char *read_text(const char *path) {
  FILE *f = fopen(path, "rb");
  if (!f) return NULL;
  fseek(f, 0, SEEK_END);
  long n = ftell(f);
  fseek(f, 0, SEEK_SET);
  if (n < 0) { fclose(f); return NULL; }
  char *buf = malloc((size_t)n + 1);
  if (!buf || fread(buf, 1, (size_t)n, f) != (size_t)n) {
    free(buf);
    fclose(f);
    return NULL;
  }
  buf[n] = 0;
  fclose(f);
  return buf;
}

static unsigned char *read_file(const char *path, long *size) {
  FILE *f = fopen(path, "rb");
  if (!f) { perror(path); return NULL; }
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

/* "ets/entry.js" -> "@bundle:bundle/module/ets/entry" */
static char *make_ohm_url(const char *bundle, const char *module,
                          const char *src_entry) {
  const char *path = src_entry;
  while (path[0] == '.' && path[1] == '/') path += 2;
  size_t plen = strlen(path);
  const char *dot = strrchr(path, '.');
  if (dot) plen = (size_t)(dot - path);
  size_t n = strlen(bundle) + strlen(module) + plen + 16;
  char *url = malloc(n);
  if (!url) return NULL;
  snprintf(url, n, "@bundle:%s/%s/%.*s", bundle, module, (int)plen, path);
  return url;
}

static char *join_path(const char *dir, const char *rel) {
  size_t n = strlen(dir) + strlen(rel) + 2;
  char *p = malloc(n);
  if (!p) return NULL;
  snprintf(p, n, "%s/%s", dir, rel);
  return p;
}

static void usage(const char *argv0) {
  fprintf(stderr,
      "usage: %s <hap-dir> [--entry <@bundle:...>] [--bundle <name>]\n"
      "       [--module <name>] [--abc <modules.abc>] [--asset <path>]\n", argv0);
}

int main(int argc, char **argv) {
  if (argc < 2) { usage(argv[0]); return 2; }

  const char *hap_dir = argv[1];
  const char *opt_entry = NULL, *opt_bundle = NULL, *opt_module = NULL;
  const char *opt_abc = NULL, *opt_asset = NULL;

  for (int i = 2; i < argc; i++) {
    if (strcmp(argv[i], "--entry") == 0 && i + 1 < argc) opt_entry = argv[++i];
    else if (strcmp(argv[i], "--bundle") == 0 && i + 1 < argc) opt_bundle = argv[++i];
    else if (strcmp(argv[i], "--module") == 0 && i + 1 < argc) opt_module = argv[++i];
    else if (strcmp(argv[i], "--abc") == 0 && i + 1 < argc) opt_abc = argv[++i];
    else if (strcmp(argv[i], "--asset") == 0 && i + 1 < argc) opt_asset = argv[++i];
    else { fprintf(stderr, "unknown argument: %s\n", argv[i]); usage(argv[0]); return 2; }
  }

  char *module_json_path = join_path(hap_dir, "module.json");
  char *module_json = module_json_path ? read_text(module_json_path) : NULL;

  char *bundle = opt_bundle ? strdup(opt_bundle) : NULL;
  char *module = opt_module ? strdup(opt_module) : NULL;
  char *src_entry = NULL;
  if (module_json) {
    if (!bundle) bundle = json_string(module_json, "bundleName");
    /* Real HAPs put metadata/permission "name" keys before module.name;
       module.packageName is unambiguous and usually present. */
    if (!module) module = json_string_after(module_json, "module", "packageName");
    if (!module) module = json_string_after(module_json, "module", "name");
    src_entry = json_string(module_json, "srcEntry");
  }
  if (!bundle || !module) {
    fprintf(stderr, "error: need --bundle and --module (module.json not usable)\n");
    return 2;
  }

  char *entry = NULL;
  if (opt_entry) {
    entry = strdup(opt_entry);
  } else if (src_entry) {
    entry = make_ohm_url(bundle, module, src_entry);
  }
  if (!entry) {
    fprintf(stderr, "error: no --entry and module.json has no srcEntry\n");
    return 2;
  }

  char *abc_path = opt_abc ? strdup(opt_abc) : join_path(hap_dir, "ets/modules.abc");
  char asset_buf[512];
  const char *asset = opt_asset;
  if (!asset) {
    snprintf(asset_buf, sizeof(asset_buf),
             "/data/storage/el1/bundle/%s/ets/modules.abc", module);
    asset = asset_buf;
  }

  printf("hap:    %s\n", hap_dir);
  printf("bundle: %s\n", bundle);
  printf("module: %s\n", module);
  printf("abc:    %s\n", abc_path);
  printf("asset:  %s\n", asset);
  printf("entry:  %s\n", entry);
  fflush(stdout);

  const char *lib = getenv("ARK_LIB");
  if (!lib) { fprintf(stderr, "ARK_LIB must point at libark_jsruntime.so\n"); return 2; }

  void *h = dlopen(lib, RTLD_NOW | RTLD_GLOBAL);
  if (!h) { fprintf(stderr, "dlopen %s: %s\n", lib, dlerror()); return 2; }

  CreateJSVM create = (CreateJSVM)dlsym(h, SYM_CREATE);
  SetBundleFn set_bundle = (SetBundleFn)dlsym(h, SYM_BUNDLE);
  SetStrFn set_bundle_name = (SetStrFn)dlsym(h, SYM_BUNDLEN);
  SetStrFn set_module_name = (SetStrFn)dlsym(h, SYM_MODULEN);
  SetStrFn set_asset_path = (SetStrFn)dlsym(h, SYM_ASSET);
  ExecModuleSecure exec_module = (ExecModuleSecure)dlsym(h, SYM_EXECM);
  EnableUncaughtFn enable_uncaught = (EnableUncaughtFn)dlsym(h, SYM_ENABLE_UNCAUGHT);
  HasPendingFn has_pending = (HasPendingFn)dlsym(h, SYM_PENDING);
  PrintExceptionFn print_exception = (PrintExceptionFn)dlsym(h, SYM_PRINTEX);
  GetAndClearFn clear_exception = (GetAndClearFn)dlsym(h, SYM_CLEAREX);
  DestroyJSVM destroy = (DestroyJSVM)dlsym(h, SYM_DESTROY);

  if (!create || !exec_module) {
    fprintf(stderr, "missing JSNApi symbols: %s\n", dlerror());
    return 3;
  }

  void *option = calloc(1, 64 * 1024); /* zeroed RuntimeOption works */
  void *vm = create(option);
  if (!vm) { fprintf(stderr, "CreateJSVM failed\n"); return 3; }

  hstr b, m, a, e;
  hstr_init(&b, bundle);
  hstr_init(&m, module);
  hstr_init(&a, asset);
  hstr_init(&e, entry);
  set_bundle(vm, 0); /* not a bundle-pack file: module records are modules */
  set_bundle_name(vm, &b);
  set_module_name(vm, &m);
  set_asset_path(vm, &a);

  long size = 0;
  unsigned char *abc = read_file(abc_path, &size);
  if (!abc) { if (destroy) destroy(vm); return 2; }

  /* Preflight: an empty/garbage file makes libpandafile abort.  Treat it as
     an input error (exit 2) per DESIGN.md §7.13.  Structurally corrupt but
     magic-valid abc files can still abort inside the runtime (P0 limit). */
  if (size < 16 || memcmp(abc, "PANDA", 5) != 0) {
    fprintf(stderr, "error: %s is not a panda abc file\n", abc_path);
    free(abc);
    if (destroy) destroy(vm);
    return 2;
  }

  /* Without this the VM's default handler swallows top-level throws and
     HasPendingException() stays false. */
  if (enable_uncaught) enable_uncaught(vm);

  int ok = exec_module(vm, abc, (int)size, &e, 0, NULL);
  if (has_pending && has_pending(vm)) {
    fprintf(stderr, "uncaught exception while executing %s\n", entry);
    if (print_exception) print_exception(vm);
    if (clear_exception) clear_exception(vm);
    if (destroy) destroy(vm);
    return 1;
  }
  if (!ok) {
    fprintf(stderr, "FAIL: runtime could not execute %s\n", entry);
    if (destroy) destroy(vm);
    return 1;
  }

  printf("HAPSIM-EXEC-OK %s\n", entry);
  fflush(stdout);

  if (destroy) destroy(vm);
  free(abc);
  return 0;
}
