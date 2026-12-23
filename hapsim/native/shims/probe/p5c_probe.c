/*
 * P5-C probe: prove the framework path reaches the local ISystemAbilityManager
 * proxy, that GetSystemAbility returns local stub objects for registered SAs
 * and NULL for unregistered ones, that refcounts are real, and that Unregister
 * removes the id.
 *
 * Invoked like p5_probe (argv[1] = launcher.conf) so hapsim-launch gives it
 * the shim-first LD_LIBRARY_PATH.  It dlopens ability_lib (libruntime) with
 * RTLD_GLOBAL, resolves the image's own
 * SystemAbilityManagerClient::GetSystemAbilityManager through the shim, then
 * calls GetSystemAbility/CheckSystemAbility/CheckSystemAbility(id,bool&)
 * through the *image* vtable layout (offsets 0x18/0x20/0x28/0x30/0x60 from
 * the vptr, derived from _ZTVN4OHOS25SystemAbilityManagerProxyE).  That is
 * exactly what framework code compiled against the image does, so a working
 * call here is evidence the vtable is ABI-correct, not just a C helper working.
 *
 * Output is line-oriented on stderr.  Exit: 0 all checks passed, 1 failed
 * check, 2 missing symbol / bad usage, 3 ability_lib missing.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "semantics.h"

#define say(...) fprintf(stderr, __VA_ARGS__)

#define SYM_GET_INSTANCE "_ZN4OHOS26SystemAbilityManagerClient11GetInstanceEv"
#define SYM_GET_MANAGER "_ZN4OHOS26SystemAbilityManagerClient23GetSystemAbilityManagerEv"
#define SYM_MP_CTOR "_ZN4OHOS13MessageParcelC1Ev"
#define SYM_MP_DTOR "_ZN4OHOS13MessageParcelD1Ev"

/* Vtable offsets read from the image's SystemAbilityManagerProxy table. */
#define VT_LIST 0x18
#define VT_GET 0x20
#define VT_CHECK 0x28
#define VT_REMOVE 0x30
/* CheckSystemAbility(int32_t, bool&) follows AddOnDemandSystemAbilityInfo in
 * the image's order: List,Get,Check,Remove,Subscribe,UnSubscribe,Get(device),
 * Check(device),AddOnDemandInfo,Check(id,bool&). */
#define VT_CHECK_EXIST 0x60

#define PARCEL_STORAGE 512

typedef void (*fn_get_mgr)(void *sret, void *self);
typedef void *(*fn_get_instance)(void);
typedef void (*fn_ability)(void *sret, void *self, int32_t id);
typedef void (*fn_ability_exist)(void *sret, void *self, int32_t id, bool *is_exist);
typedef int (*fn_remove)(void *self, int32_t id);
typedef void (*fn_list)(void *sret, void *self, unsigned int flags);
typedef void (*fn_ctor)(void *);
typedef void (*fn_dtor)(void *);
typedef int (*fn_sa_register)(uint32_t, const char *, void *, HapsimSaHandlerFn);
typedef int (*fn_sa_unregister)(uint32_t);
typedef size_t (*fn_sa_count)(void);
typedef int (*fn_get_ability)(uint32_t, void *);
typedef int (*fn_release)(void *);
typedef int (*fn_refcount)(uint32_t);
typedef int (*fn_manager_refcount)(void);
typedef int (*fn_stub_send)(uint32_t, uint32_t, void *, void *, void *);

static int g_checks;
static int g_failures;

static void check(int ok, const char *what)
{
    g_checks++;
    if (!ok) {
        g_failures++;
        say("P5C-PROBE-FAIL %s\n", what);
    }
}

static void *need(void *handle, const char *symbol)
{
    void *p = handle != NULL ? dlsym(handle, symbol) : NULL;
    if (p == NULL) {
        say("P5C-PROBE-FAIL missing-symbol %s error=%s\n", symbol, dlerror());
        exit(2);
    }
    return p;
}

static char *read_conf_value(const char *path, const char *key, char *out, size_t out_size)
{
    FILE *file = fopen(path, "re");
    if (file == NULL)
        return NULL;
    char line[4096];
    size_t key_len = strlen(key);
    char *found = NULL;
    while (fgets(line, sizeof line, file) != NULL) {
        char *p = line;
        while (*p == ' ' || *p == '\t')
            p++;
        if (strncmp(p, key, key_len) != 0)
            continue;
        p += key_len;
        while (*p == ' ' || *p == '\t')
            p++;
        if (*p != '=')
            continue;
        p++;
        while (*p == ' ' || *p == '\t')
            p++;
        char *end = p + strlen(p);
        while (end > p && (end[-1] == '\n' || end[-1] == '\r' || end[-1] == ' ' ||
                           end[-1] == '\t'))
            end--;
        *end = '\0';
        snprintf(out, out_size, "%s", p);
        found = out;
        break;
    }
    fclose(file);
    return found;
}

static void expand_vars(const char *host, const char *sysroot, const char *in, char *out,
                        size_t out_size)
{
    size_t used = 0;
    for (size_t i = 0; in[i] != '\0' && in[i] != ':'; i++) {
        const char *replacement = NULL;
        size_t skip = 0;
        if (strncmp(in + i, "${H}", 4) == 0) {
            replacement = host;
            skip = 4;
        } else if (strncmp(in + i, "${SYSROOT}", 10) == 0) {
            replacement = sysroot;
            skip = 10;
        }
        if (replacement != NULL) {
            int n = snprintf(out + used, out_size - used, "%s", replacement);
            if (n < 0 || (size_t)n >= out_size - used)
                return;
            used += (size_t)n;
            i += skip - 1;
        } else if (used + 1 < out_size) {
            out[used++] = in[i];
        }
    }
    out[used] = '\0';
}

/* Open the ipc shim by absolute path so the probe can call the P5-C hooks even
 * though they are not part of the image's import surface. */
static void *open_ipc_shim(void)
{
    const char *dir = getenv("HAPSIM_SHIM_DIR");
    if (dir == NULL || dir[0] == '\0')
        return NULL;
    char path[4096];
    snprintf(path, sizeof path, "%s/libipc_single.z.so", dir);
    return dlopen(path, RTLD_LAZY | RTLD_GLOBAL);
}

int main(int argc, char **argv)
{
    if (argc < 2) {
        say("usage: %s <launcher.conf>\n", argv[0]);
        return 2;
    }
    char host[4096] = "";
    char sysroot[4096] = "";
    char ability[4096] = "";
    if (read_conf_value(argv[1], "var.H", host, sizeof host) == NULL ||
        read_conf_value(argv[1], "var.SYSROOT", sysroot, sizeof sysroot) == NULL ||
        read_conf_value(argv[1], "ability_lib", ability, sizeof ability) == NULL) {
        say("P5C-PROBE-CONF-FAIL conf=%s\n", argv[1]);
        return 2;
    }
    char lib[8192];
    expand_vars(host, sysroot, ability, lib, sizeof lib);
    say("P5C-PROBE-LIB path=%s\n", lib);

    void *runtime = dlopen(lib, RTLD_LAZY | RTLD_GLOBAL);
    if (runtime == NULL) {
        say("P5C-PROBE-DLOPEN-FAIL error=%s\n", dlerror());
        return 3;
    }
    say("P5C-PROBE-DLOPEN-OK\n");

    void *ipc = open_ipc_shim();
    if (ipc == NULL) {
        say("P5C-PROBE-IPC-FAIL error=%s\n", dlerror());
        return 2;
    }

    fn_get_instance get_instance = (fn_get_instance)need(runtime, SYM_GET_INSTANCE);
    fn_get_mgr get_manager = (fn_get_mgr)need(runtime, SYM_GET_MANAGER);
    fn_get_ability get_ability = (fn_get_ability)need(ipc, "hapsim_local_get_ability");
    fn_release release = (fn_release)need(ipc, "hapsim_local_release_sptr");
    fn_refcount refcount = (fn_refcount)need(ipc, "hapsim_local_refcount");
    fn_manager_refcount manager_refcount =
        (fn_manager_refcount)need(ipc, "hapsim_local_manager_refcount");
    fn_stub_send stub_send = (fn_stub_send)need(ipc, "hapsim_local_stub_send");
    fn_sa_register sa_register = (fn_sa_register)need(ipc, "hapsim_sa_register");
    fn_sa_unregister sa_unregister = (fn_sa_unregister)need(ipc, "hapsim_sa_unregister");
    fn_sa_count sa_count = (fn_sa_count)need(ipc, "hapsim_sa_count");
    fn_ctor parcel_ctor = (fn_ctor)need(ipc, SYM_MP_CTOR);
    fn_dtor parcel_dtor = (fn_dtor)need(ipc, SYM_MP_DTOR);

    Dl_info info;
    const char *manager_impl = "unknown";
    if (dladdr((void *)get_manager, &info) != 0 && info.dli_fname != NULL)
        manager_impl = strstr(info.dli_fname, "libsamgr_proxy") != NULL ? "shim" : info.dli_fname;
    say("P5C-PROBE-IMPL manager=%s\n", manager_impl);
    check(strcmp(manager_impl, "shim") == 0, "GetSystemAbilityManager did not resolve to the shim");

    /* --- framework path: manager sptr through the image's sret ABI -------- */
    void *client = get_instance();
    unsigned char mgr_sret[8];
    memset(mgr_sret, 0xaa, sizeof mgr_sret);
    get_manager(mgr_sret, client);
    void *manager = *(void **)mgr_sret;
    say("P5C-PROBE-MANAGER nonnull=%d ptr=%p refcount=%d\n", manager != NULL, manager,
        manager_refcount());
    check(manager != NULL, "GetSystemAbilityManager returned NULL");
    if (manager == NULL)
        goto done;

    /* The image's caller layout: method table = *(void**)manager, offsets from
     * the addresses read out of the proxy vtable. */
    void *vptr = *(void **)manager;
    check(vptr != NULL, "manager has no vtable");
    if (vptr == NULL)
        goto done;
    fn_ability get = *(fn_ability *)((char *)vptr + VT_GET);
    fn_ability check_ability = *(fn_ability *)((char *)vptr + VT_CHECK);
    fn_ability_exist check_exist = *(fn_ability_exist *)((char *)vptr + VT_CHECK_EXIST);
    fn_remove remove_ability = *(fn_remove *)((char *)vptr + VT_REMOVE);
    fn_list list = *(fn_list *)((char *)vptr + VT_LIST);
    check(get != NULL, "vtable+0x20 (GetSystemAbility) is null");
    check(check_ability != NULL, "vtable+0x28 (CheckSystemAbility) is null");
    check(check_exist != NULL, "vtable+0x60 (CheckSystemAbility(id,isExist)) is null");
    check(remove_ability != NULL, "vtable+0x30 (RemoveSystemAbility) is null");
    check(list != NULL, "vtable+0x18 (ListSystemAbilities) is null");

    /* --- GetSystemAbility(401) is the same local stub, refcount moves ---- */
    int base401 = refcount(401);
    unsigned char got1[8];
    unsigned char got2[8];
    memset(got1, 0, sizeof got1);
    memset(got2, 0, sizeof got2);
    get(got1, manager, 401);
    int after1 = refcount(401);
    get(got2, manager, 401);
    int after2 = refcount(401);
    void *stub1 = *(void **)got1;
    void *stub2 = *(void **)got2;
    say("P5C-PROBE-GET saId=401 first=%p second=%p same=%d refs=%d->%d->%d\n", stub1, stub2,
        stub1 == stub2, base401, after1, after2);
    check(stub1 != NULL, "GetSystemAbility(401) returned NULL for a registered SA");
    check(stub1 == stub2, "GetSystemAbility(401) returned different objects");
    check(after1 == base401 + 1, "GetSystemAbility did not add exactly one reference");
    check(after2 == base401 + 2, "a second GetSystemAbility did not add exactly one reference");

    /* The hook must hand back the same object identity. */
    unsigned char direct[8];
    memset(direct, 0, sizeof direct);
    int direct_rc = get_ability(401, direct);
    say("P5C-PROBE-DIRECT rc=%d same=%d\n", direct_rc, *(void **)direct == stub1);
    check(direct_rc == 0, "hapsim_local_get_ability(401) failed");
    check(*(void **)direct == stub1, "the framework object and the direct hook differ");
    release(direct);

    /* Releasing the two framework sptrs must restore the baseline. */
    release(got2);
    release(got1);
    say("P5C-PROBE-RELEASE refs=%d baseline=%d\n", refcount(401), base401);
    check(refcount(401) == base401, "releasing the sptrs did not restore the refcount");

    /* --- unregistered / invalid ids ------------------------------------- */
    unsigned char miss[8];
    memset(miss, 0xaa, sizeof miss);
    get(miss, manager, 999999);
    say("P5C-PROBE-MISS saId=999999 nonnull=%d\n", *(void **)miss != NULL);
    check(*(void **)miss == NULL, "GetSystemAbility(unregistered) returned an object");

    memset(miss, 0xaa, sizeof miss);
    check_ability(miss, manager, 999999);
    check(*(void **)miss == NULL, "CheckSystemAbility(unregistered) returned an object");

    unsigned char neg[8];
    memset(neg, 0xaa, sizeof neg);
    get(neg, manager, -5);
    check(*(void **)neg == NULL, "GetSystemAbility(negative id) returned an object");

    /* --- CheckSystemAbility on a registered SA -------------------------- */
    unsigned char chk[8];
    memset(chk, 0, sizeof chk);
    check_ability(chk, manager, 401);
    say("P5C-PROBE-CHECK saId=401 nonnull=%d same=%d\n", *(void **)chk != NULL,
        *(void **)chk == stub1);
    check(*(void **)chk != NULL, "CheckSystemAbility(401) returned NULL");
    check(*(void **)chk == stub1, "CheckSystemAbility and GetSystemAbility disagree");
    release(chk);

    /* --- CheckSystemAbility(id, bool&): isExist mirrors the result ------- */
    /* Poison the out-parameter first: a "always true" or "always false"
     * implementation must show up as a failure on one of the two calls. */
    bool exists401 = false;
    unsigned char chk_exist[8];
    memset(chk_exist, 0, sizeof chk_exist);
    check_exist(chk_exist, manager, 401, &exists401);
    void *exist401 = *(void **)chk_exist;
    say("P5C-PROBE-CHECK-EXIST saId=401 nonnull=%d isExist=%d same=%d\n",
        exist401 != NULL, exists401 ? 1 : 0, exist401 == stub1);
    check(exist401 != NULL, "CheckSystemAbility(401, isExist) returned NULL");
    check(exist401 == stub1, "CheckSystemAbility(401, isExist) disagreed with GetSystemAbility");
    check(exists401, "CheckSystemAbility(401, isExist) did not set isExist=true");
    release(chk_exist);

    bool exists_miss = true; /* must be overwritten to false */
    unsigned char chk_exist_miss[8];
    memset(chk_exist_miss, 0xaa, sizeof chk_exist_miss);
    check_exist(chk_exist_miss, manager, 999999, &exists_miss);
    void *exist_miss = *(void **)chk_exist_miss;
    say("P5C-PROBE-CHECK-EXIST-MISS saId=999999 nonnull=%d isExist=%d\n",
        exist_miss != NULL, exists_miss ? 1 : 0);
    check(exist_miss == NULL, "CheckSystemAbility(unregistered, isExist) returned an object");
    check(!exists_miss, "CheckSystemAbility(unregistered, isExist) did not clear isExist");

    /* --- ListSystemAbilities: a zeroed 24-byte libc++ vector ------------- */
    unsigned char vec[24];
    memset(vec, 0xaa, sizeof vec);
    list(vec, manager, 0);
    int all_zero = 1;
    for (size_t i = 0; i < sizeof vec; i++)
        all_zero &= vec[i] == 0;
    say("P5C-PROBE-LIST all_zero=%d\n", all_zero);
    check(all_zero, "ListSystemAbilities did not return an empty libc++ vector");

    /* --- a probe-registered fake SA takes the same path ----------------- */
    static const char *fake_name = "p5c_fake_sa";
    int reg = sa_register(402, fake_name, (void *)0x51525354, NULL);
    say("P5C-PROBE-REGISTER saId=402 rc=%d\n", reg);
    check(reg == 0, "first registration of 402 failed");
    int dup = sa_register(402, fake_name, (void *)0x51525354, NULL);
    say("P5C-PROBE-DUPLICATE saId=402 rc=%d\n", dup);
    check(dup == HAPSIM_IPC_ERR_EXISTS, "duplicate registration was not rejected with -17");

    unsigned char fake[8];
    memset(fake, 0, sizeof fake);
    get(fake, manager, 402);
    say("P5C-PROBE-FAKE saId=402 nonnull=%d\n", *(void **)fake != NULL);
    check(*(void **)fake != NULL, "a probe-registered fake SA did not resolve");

    /* Dispatch by id reaches the local stub; NULL parcels are rejected with
     * the typed invalid-parcel error before any handler runs. */
    int send_null = stub_send(402, 7, NULL, NULL, NULL);
    say("P5C-PROBE-SEND saId=402 code=7 rc=%d\n", send_null);
    check(send_null == HAPSIM_IPC_ERR_INVALID_PARCEL,
          "local stub dispatch did not return invalid-parcel for NULL parcels");
    int send_unknown = stub_send(404, 7, NULL, NULL, NULL);
    check(send_unknown == HAPSIM_IPC_ERR_UNKNOWN_OBJECT,
          "dispatch for an unregistered id did not return -2");

    /* Registered parcels reach the local table, so dispatch proceeds (the
     * registered handler is NULL -> typed unimplemented). */
    static unsigned char data[PARCEL_STORAGE];
    static unsigned char reply[PARCEL_STORAGE];
    parcel_ctor(data);
    parcel_ctor(reply);
    int send_parcels = stub_send(402, 7, data, reply, NULL);
    say("P5C-PROBE-SEND2 saId=402 code=7 rc=%d\n", send_parcels);
    check(send_parcels == HAPSIM_IPC_ERR_UNIMPLEMENTED,
          "dispatch with registered parcels did not reach the local stub");

    /* --- RemoveSystemAbility unregisters --------------------------------- */
    size_t before_count = sa_count();
    int removed = remove_ability(manager, 402);
    size_t after_count = sa_count();
    say("P5C-PROBE-REMOVE saId=402 rc=%d count=%zu->%zu\n", removed, before_count, after_count);
    check(removed == 0, "RemoveSystemAbility(402) failed");
    check(after_count + 1 == before_count, "RemoveSystemAbility did not drop the registration");

    release(fake);
    unsigned char gone[8];
    memset(gone, 0, sizeof gone);
    get(gone, manager, 402);
    say("P5C-PROBE-GONE saId=402 nonnull=%d\n", *(void **)gone != NULL);
    check(*(void **)gone == NULL, "an unregistered SA still resolves");
    int removed_again = sa_unregister(402);
    check(removed_again == HAPSIM_IPC_ERR_UNKNOWN_OBJECT,
          "unregistering a removed id did not return -2");

    parcel_dtor(reply);
    parcel_dtor(data);

    /* --- release the manager sptr --------------------------------------- */
    release(mgr_sret);
    say("P5C-PROBE-MANAGER-RELEASE refcount=%d\n", manager_refcount());
    check(manager_refcount() == 1, "the manager singleton lost its permanent reference");

done:
    if (*(void **)mgr_sret != NULL)
        release(mgr_sret);
    say("P5C-PROBE-OK checks=%d failures=%d\n", g_checks, g_failures);
    return g_failures == 0 ? 0 : 1;
}
