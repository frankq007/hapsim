// P8-E option-B spike probe.
// Tests whether the image 1.1 ArkTS runtime can import-resolve @ohos:hilog and
// @ohos:router for a record by a registration path that is part of the runtime
// module machinery (mock module list + host resolve buffer tracker + bundle
// info), with no change to the committed HAP.
#include <dlfcn.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cstdint>
#include <string>
#include <vector>
#include <map>
#include <functional>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>
#include <cstdarg>

using std::string;
using std::map;
using std::vector;
using std::function;

typedef void *(*CreateJSVM)(const void *);
typedef bool (*ExecModuleSecure)(void *, unsigned char *, int, const string *, bool, void *);
typedef bool (*ExecModuleBuffer)(void *, const unsigned char *, int, const string *, bool);
typedef bool (*ExecScript)(void *, unsigned char *, int, const string *, const string *, bool, void *);
typedef uintptr_t (*GetExportFn)(void *, const string *, const string *);
typedef bool (*IsFunctionFn)(void *, const void *);
typedef uintptr_t (*CallFn)(void *, const void *, uintptr_t, const uintptr_t *, int, bool);
typedef bool (*HasPendingFn)(const void *);
typedef void (*PrintExceptionFn)(const void *);
typedef uintptr_t (*GetAndClearFn)(const void *);
typedef void (*SetMockFn)(void *, const map<string, string> *);
typedef void (*SetTrackerFn)(void *, function<bool(string, unsigned char **, unsigned long *, string &)>);
typedef void (*SetStrFn)(void *, const string *);
typedef void (*Set2StrFn)(void *, const string *, const string *);
typedef void (*SetBoolFn)(void *, bool);
typedef void (*RegisterAbcFn)(void *sret, void *self, unsigned char *, unsigned long, const string *);
typedef void *(*GetInstanceFn)();

extern "C" int HiLogPrint(int type, int level, unsigned int domain, const char *tag, const char *fmt, ...) {
    (void)type; (void)domain;
    // OpenHarmony fmt uses %{public}s / %{private}d; translate to plain printf.
    char clean[4096]; size_t o = 0;
    for (const char *p = fmt; *p && o + 2 < sizeof clean; p++) {
        if (p[0] == '%' && p[1] == '{') {
            const char *q = strchr(p, '}');
            if (q) { clean[o++] = '%'; p = q; continue; }
        }
        clean[o++] = *p;
    }
    clean[o] = 0;
    va_list ap; va_start(ap, fmt);
    fprintf(stderr, "P8E-HILOG lvl=%d tag=%s msg=", level, tag ? tag : "?");
    vfprintf(stderr, clean, ap);
    fprintf(stderr, "\n");
    va_end(ap);
    return 0;
}

template <class T> static T sym(void *h, const char *name) {
    T p = (T)dlsym(h, name);
    if (!p) fprintf(stderr, "P8E-PROBE-SYM-MISSING %s\n", name);
    return p;
}

static vector<unsigned char> read_file(const char *path) {
    vector<unsigned char> v;
    FILE *f = fopen(path, "rb");
    if (!f) return v;
    fseek(f, 0, SEEK_END);
    long n = ftell(f);
    fseek(f, 0, SEEK_SET);
    if (n > 0) { v.resize((size_t)n); if (fread(v.data(), 1, (size_t)n, f) != (size_t)n) v.clear(); }
    fclose(f);
    return v;
}

// Global mock buffers for the (non-capturing) tracker callback.
static vector<unsigned char> g_mock_hilog;
static vector<unsigned char> g_mock_router;
static int g_tracker_verbose = 1;

static bool tracker(string filename, unsigned char **buf, unsigned long *size, string &file_path) {
    if (g_tracker_verbose)
        fprintf(stderr, "P8E-TRACKER-CALL filename=%s\n", filename.c_str());
    const vector<unsigned char> *hit = nullptr;
    if (filename.find("hilog") != string::npos && !g_mock_hilog.empty()) hit = &g_mock_hilog;
    else if (filename.find("router") != string::npos && !g_mock_router.empty()) hit = &g_mock_router;
    if (hit == nullptr) return false;
    *buf = const_cast<unsigned char *>(hit->data());
    *size = (unsigned long)hit->size();
    file_path = filename;
    fprintf(stderr, "P8E-TRACKER-HIT filename=%s size=%lu path=%s\n",
            filename.c_str(), *size, file_path.c_str());
    return true;
}


// --- in-engine bundle-root redirection (integration-surface proof) ---
// The engine is the executable and libark is dlopen'd; exporting these symbols
// with -rdynamic makes libark's calls bind here. Only /data/storage/el1/bundle/
// is redirected, and only when P8E_BUNDLE_ROOT is set.
extern "C" {
static const char *P8E_PREFIX = "/data/storage/el1/bundle/";
static const char *map_bundle(const char *p, char *b, size_t cap) {
    if (!p || strncmp(p, P8E_PREFIX, strlen(P8E_PREFIX)) != 0) return p;
    const char *root = getenv("P8E_BUNDLE_ROOT");
    if (!root) return p;
    snprintf(b, cap, "%s/%s", root, p + strlen(P8E_PREFIX));
    return b;
}
int open(const char *path, int flags, ...) {
    char b[4096]; const char *m = map_bundle(path, b, sizeof b);
    static int (*real)(const char*, int, ...) = 0;
    if (!real) real = (int(*)(const char*,int,...))dlsym(RTLD_NEXT, "open");
    mode_t mode = 0;
    if (flags & O_CREAT) { va_list ap; va_start(ap, flags); mode = va_arg(ap, mode_t); va_end(ap); }
    return real(m, flags, mode);
}
FILE *fopen(const char *path, const char *mode) {
    char b[4096]; const char *m = map_bundle(path, b, sizeof b);
    static FILE *(*real)(const char*, const char*) = 0;
    if (!real) real = (FILE*(*)(const char*,const char*))dlsym(RTLD_NEXT, "fopen");
    return real(m, mode);
}
int access(const char *path, int mode) {
    char b[4096]; const char *m = map_bundle(path, b, sizeof b);
    static int (*real)(const char*, int) = 0;
    if (!real) real = (int(*)(const char*,int))dlsym(RTLD_NEXT, "access");
    return real(m, mode);
}
int stat(const char *path, struct stat *st) {
    char b[4096]; const char *m = map_bundle(path, b, sizeof b);
    static int (*real)(const char*, struct stat*) = 0;
    if (!real) real = (int(*)(const char*,struct stat*))dlsym(RTLD_NEXT, "stat");
    return real(m, st);
}
}

int main(int argc, char **argv) {
    if (argc < 5) {
        fprintf(stderr, "usage: %s <libark.so> <probe.abc> <record> <entryfn> [opts]\n", argv[0]);
        return 2;
    }
    const char *lib = argv[1];
    const char *probe_abc = argv[2];
    const char *record = argv[3];
    const char *entryfn = argv[4];

    map<string, string> mock;
    bool use_tracker = false, set_bundle = false, verbose = false, use_buffer_api = false, empty_mock = false, hybrid_tracker = false;
    string bundle_name, module_name, module_info_a, module_info_b, asset_path, module_name_js;
    bool have_bundle_name = false, have_module_info = false, have_asset = false, have_modname = false;
    vector<string> preloads;
    // (registration name, abc path) pairs for JSPandaFileManager.
    vector<std::pair<string,string>> register_abcs;
    vector<string> seconds;

    for (int i = 5; i < argc; i++) {
        string a = argv[i];
        auto next = [&](void) -> string { return i + 1 < argc ? argv[++i] : string(); };
        if (a == "--mock") { string k = next(); string v = next(); mock[k] = v; }
        else if (a == "--hilog-abc") g_mock_hilog = read_file(next().c_str());
        else if (a == "--router-abc") g_mock_router = read_file(next().c_str());
        else if (a == "--tracker") use_tracker = true;
        else if (a == "--tracker-quiet") { use_tracker = true; g_tracker_verbose = 0; }
        else if (a == "--bundle") set_bundle = true;
        else if (a == "--bundle-name") { bundle_name = next(); have_bundle_name = true; }
        else if (a == "--module-info") { module_info_a = next(); module_info_b = next(); have_module_info = true; }
        else if (a == "--module-name") { module_name_js = next(); have_modname = true; }
        else if (a == "--asset-path") { asset_path = next(); have_asset = true; }
        else if (a == "--preload") preloads.push_back(next());
        else if (a == "--verbose") verbose = true;
        else if (a == "--exec-buffer") use_buffer_api = true;
        else if (a == "--empty-mock") empty_mock = true;
        else if (a == "--hybrid-tracker") hybrid_tracker = true;
        else if (a == "--register-abc") { string n = next(); string f = next(); register_abcs.push_back({n,f}); }
        else if (a == "--second") seconds.push_back(next());
        else { fprintf(stderr, "P8E-PROBE-BADOPT %s\n", a.c_str()); return 2; }
    }

    void *h = dlopen(lib, RTLD_NOW | RTLD_GLOBAL);
    if (!h) { fprintf(stderr, "P8E-PROBE-DLOPEN-FAIL %s\n", dlerror()); return 2; }

    auto create = sym<CreateJSVM>(h, "_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE");
    auto exec_secure = sym<ExecModuleSecure>(h, "_ZN5panda6JSNApi25ExecuteModuleBufferSecureEPNS_10ecmascript6EcmaVMEPhiRKNSt3__h12basic_stringIcNS5_11char_traitsIcEENS5_9allocatorIcEEEEbPv");
    auto exec_buffer = sym<ExecModuleBuffer>(h, "_ZN5panda6JSNApi19ExecuteModuleBufferEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEEb");
    auto exec_script = sym<ExecScript>(h, "_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv");
    auto get_export = sym<GetExportFn>(h, "_ZN5panda6JSNApi25GetExportObjectFromOhmUrlEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEESC_");
    auto is_fn = sym<IsFunctionFn>(h, "_ZN5panda10JSValueRef10IsFunctionEPKNS_10ecmascript6EcmaVME");
    auto call = sym<CallFn>(h, "_ZN5panda11FunctionRef4CallEPKNS_10ecmascript6EcmaVMENS_5LocalINS_10JSValueRefEEEPKS7_ib");
    auto pending = sym<HasPendingFn>(h, "_ZN5panda6JSNApi19HasPendingExceptionEPKNS_10ecmascript6EcmaVME");
    auto print_ex = sym<PrintExceptionFn>(h, "_ZN5panda6JSNApi18PrintExceptionInfoEPKNS_10ecmascript6EcmaVME");
    auto clear_ex = sym<GetAndClearFn>(h, "_ZN5panda6JSNApi28GetAndClearUncaughtExceptionEPKNS_10ecmascript6EcmaVME");
    auto set_mock = sym<SetMockFn>(h, "_ZN5panda6JSNApi17SetMockModuleListEPNS_10ecmascript6EcmaVMERKNSt3__h3mapINS4_12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEESB_NS4_4lessISB_EENS9_INS4_4pairIKSB_SB_EEEEEE");
    auto set_tracker = sym<SetTrackerFn>(h, "_ZN5panda6JSNApi27SetHostResolveBufferTrackerEPNS_10ecmascript6EcmaVMENSt3__h8functionIFbNS4_12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEEPPhPmRSB_EEE");
    auto set_bundle_fn = sym<SetBoolFn>(h, "_ZN5panda6JSNApi9SetBundleEPNS_10ecmascript6EcmaVMEb");
    auto set_bundle_name = sym<SetStrFn>(h, "_ZN5panda6JSNApi13SetBundleNameEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEE");
    auto set_module_info = sym<Set2StrFn>(h, "_ZN5panda6JSNApi13SetModuleInfoEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEESC_");
    auto set_module_name = sym<SetStrFn>(h, "_ZN5panda6JSNApi13SetModuleNameEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEE");
    auto set_asset = sym<SetStrFn>(h, "_ZN5panda6JSNApi12SetAssetPathEPNS_10ecmascript6EcmaVMERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEE");
    auto open_from_buffer = (RegisterAbcFn)dlsym(h, "_ZN5panda10ecmascript18JSPandaFileManager25OpenJSPandaFileFromBufferEPhmRKNSt3__h12basic_stringIcNS3_11char_traitsIcEENS0_17CAddressAllocatorIcEEEE");
    auto pf_manager = (GetInstanceFn)dlsym(h, "_ZN5panda10ecmascript18JSPandaFileManager11GetInstanceEv");
    auto set_tracker_hybrid = sym<SetTrackerFn>(h, "_ZN5panda6JSNApi39SetHostResolveBufferTrackerForHybridAppEPNS_10ecmascript6EcmaVMENSt3__h8functionIFbNS4_12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEEPPhPmRSB_EEE");

    if (!create || !exec_secure || !get_export || !is_fn || !call || !pending) {
        fprintf(stderr, "P8E-PROBE-REQUIRED-MISSING\n");
        return 2;
    }

    void *opt = calloc(1, 64 * 1024);
    void *vm = create(opt);
    if (!vm) { fprintf(stderr, "P8E-PROBE-VM-FAIL\n"); return 2; }

    if (set_bundle && set_bundle_fn) { set_bundle_fn(vm, true); fprintf(stderr, "P8E-PROBE-SET bundle=true\n"); }
    if (have_bundle_name && set_bundle_name) { set_bundle_name(vm, &bundle_name); fprintf(stderr, "P8E-PROBE-SET bundle-name=%s\n", bundle_name.c_str()); }
    if (have_module_info && set_module_info) { set_module_info(vm, &module_info_a, &module_info_b); fprintf(stderr, "P8E-PROBE-SET module-info=%s/%s\n", module_info_a.c_str(), module_info_b.c_str()); }
    if (have_modname && set_module_name) { set_module_name(vm, &module_name_js); fprintf(stderr, "P8E-PROBE-SET module-name=%s\n", module_name_js.c_str()); }
    if (have_asset && set_asset) { set_asset(vm, &asset_path); fprintf(stderr, "P8E-PROBE-SET asset-path=%s\n", asset_path.c_str()); }

    if (empty_mock) {
        map<string,string> em;
        if (set_mock) set_mock(vm, &em);
        fprintf(stderr, "P8E-PROBE-MOCK empty\n");
    }
    // Keep owned buffers alive for the VM.
    static vector<vector<unsigned char>> owned_abcs;
    for (auto &ra : register_abcs) {
        vector<unsigned char> b = read_file(ra.second.c_str());
        if (b.empty()) { fprintf(stderr, "P8E-PROBE-REGABC-MISSING %s\n", ra.second.c_str()); return 2; }
        owned_abcs.push_back(std::move(b));
        if (open_from_buffer == nullptr) { fprintf(stderr, "P8E-PROBE-REGABC-NOSYM\n"); return 2; }
        string name = ra.first;
        unsigned char sret[32] = {0};
        open_from_buffer(sret, pf_manager ? pf_manager() : nullptr,
                         owned_abcs.back().data(),
                         (unsigned long)owned_abcs.back().size(), &name);
        fprintf(stderr, "P8E-PROBE-REGABC name=%s size=%lu\n", name.c_str(), (unsigned long)owned_abcs.back().size());
    }

    if (!mock.empty()) {
        if (!set_mock) { fprintf(stderr, "P8E-PROBE-NO-SETMOCK\n"); return 2; }
        for (auto &kv : mock)
            fprintf(stderr, "P8E-PROBE-MOCK %s -> %s\n", kv.first.c_str(), kv.second.c_str());
        set_mock(vm, &mock);
    }
    if (use_tracker || hybrid_tracker) {
        auto tfn = function<bool(string, unsigned char **, unsigned long *, string &)>(tracker);
        if (use_tracker) {
            if (!set_tracker) { fprintf(stderr, "P8E-PROBE-NO-TRACKER\n"); return 2; }
            set_tracker(vm, tfn);
            fprintf(stderr, "P8E-PROBE-TRACKER-INSTALLED\n");
        }
        if (hybrid_tracker) {
            if (!set_tracker_hybrid) { fprintf(stderr, "P8E-PROBE-NO-HYBRID-TRACKER\n"); return 2; }
            set_tracker_hybrid(vm, tfn);
            fprintf(stderr, "P8E-PROBE-HYBRID-TRACKER-INSTALLED\n");
        }
    }

    for (auto &p : preloads) {
        vector<unsigned char> b = read_file(p.c_str());
        if (b.empty()) { fprintf(stderr, "P8E-PROBE-PRELOAD-MISSING %s\n", p.c_str()); return 2; }
        bool ok = exec_script(vm, b.data(), (int)b.size(), &p, &p, false, nullptr);
        int pe = pending(vm) ? 1 : 0;
        fprintf(stderr, "P8E-PROBE-PRELOAD ok=%d pending=%d path=%s\n", (int)ok, pe, p.c_str());
        if (pe && print_ex) print_ex(vm);
        if (pe && clear_ex) clear_ex(vm);
    }

    vector<unsigned char> body = read_file(probe_abc);
    if (body.empty()) { fprintf(stderr, "P8E-PROBE-ABC-MISSING %s\n", probe_abc); return 2; }
    string rec = record;
    bool ok = use_buffer_api && exec_buffer
                  ? exec_buffer(vm, body.data(), (int)body.size(), &rec, false)
                  : exec_secure(vm, body.data(), (int)body.size(), &rec, false, nullptr);
    int pe = pending(vm) ? 1 : 0;
    fprintf(stderr, "P8E-PROBE-EXEC ok=%d pending=%d record=%s\n", (int)ok, pe, record);
    if (pe && print_ex) print_ex(vm);
    if (pe && clear_ex) clear_ex(vm);

    for (auto &so : seconds) {
        if (!exec_buffer) { fprintf(stderr, "P8E-PROBE-NO-BUFFER-API\n"); break; }
        string r2 = so;
        bool ok2 = exec_buffer(vm, body.data(), (int)body.size(), &r2, false);
        int p2 = pending(vm) ? 1 : 0;
        fprintf(stderr, "P8E-PROBE-SECOND ohm=%s ok=%d pending=%d\n", so.c_str(), (int)ok2, p2);
        if (p2 && print_ex) print_ex(vm);
        if (p2 && clear_ex) clear_ex(vm);
    }
    if (string(entryfn) == "-") {
        fprintf(stderr, "P8E-PROBE-DONE\n");
        return 0;
    }
    string r = record, e = entryfn;
    uintptr_t fn = get_export(vm, &r, &e);
    int fn_ok = fn != 0 && is_fn((void *)fn, vm);
    fprintf(stderr, "P8E-PROBE-EXPORT fn=%d isfn=%d\n", fn != 0, fn_ok);
    if (fn_ok) {
        call((void *)fn, vm, fn, nullptr, 0, false);
        int pe2 = pending(vm) ? 1 : 0;
        fprintf(stderr, "P8E-PROBE-CALL pending=%d\n", pe2);
        if (pe2 && print_ex) print_ex(vm);
        if (pe2 && clear_ex) clear_ex(vm);
    }
    fprintf(stderr, "P8E-PROBE-DONE\n");
    return 0;
}
