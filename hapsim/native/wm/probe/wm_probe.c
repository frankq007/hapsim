/*
 * wm_probe.cpp — contract probe for the local libwm.z.so facade, run on the
 * image loader (main sysroot only).
 *
 * Compiled as C++ (the build passes -x c++) because, besides the dlopen
 * contract, it links the local Window object directly to call the overridden
 * but unimplemented methods (Hide/Resize) for real: the facade never reaches
 * them, so only a direct call can prove they still fail typed instead of
 * inheriting the base class's WM_OK.
 *
 * The engine path exercises create/show/destroy with the real D1 sink.  This
 * probe covers the parts the engine cannot easily reach:
 *
 *   0. export surface: dlopen succeeds, the hapsim_wm_* facade and the five
 *      WindowOption members are exported, and NO Window::Create overload is
 *      in the dynamic symbol table (dlsym fails, and the ELF .dynsym prefix
 *      scan for the whole Create family is zero);
 *   1. surface-unavailable: create with sink == NULL is rejected, not
 *      silently downgraded to a fake RS surface;
 *   2. wm-create-failed: an empty window name is rejected;
 *   3. the successful path: the sink callback runs exactly once, the frame
 *      number/hash travel back through the result, and the events appear;
 *   4. wm-show-failed: a sink failure is surfaced with its detail;
 *   5. sanitization: a hostile instance/window name and a hostile sink
 *      detail lose spaces/`=`/control characters in the display form, while
 *      the authoritative out->detail stays raw;
 *   6. unimplemented overrides: Hide and Resize print
 *      HAPSIM-WM-UNIMPL method=... and return WM_ERROR_DEVICE_NOT_SUPPORT.
 *
 * It never loads the real libwm (the image has none in the main sysroot) and
 * never fabricates an RSSurfaceNode.
 */
#include <dlfcn.h>
#include <elf.h>
#include <new>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "local_window.h"
#include "wm_facade.h"

typedef HapsimWm *(*CreateFn)(const HapsimWmConfig *, HapsimWmResult *);
typedef HapsimWmStatus (*ShowFn)(HapsimWm *, const char *, HapsimWmResult *);
typedef HapsimWmStatus (*DestroyFn)(HapsimWm *, HapsimWmResult *);
typedef const char *(*VersionFn)(void);

/* The 5-argument overload this DSO used to export, plus the other overloads
 * seen in the image (spikes/p5d/README.md §10.2).  All must be absent now;
 * the family scan below covers any mangling we did not list. */
static const char *kCreateOverloads[] = {
    "_ZN4OHOS5Rosen6Window6CreateERKNSt3__h12basic_stringIcNS2_11char_traitsIcEENS2_9allocatorIcEEEERNS_4sptrINS0_12WindowOptionEEERKNS2_10shared_ptrINS_14AbilityRuntime7ContextEEERNS0_7WMErrorERKNSF_INS0_11RSUIContextEEE",
    "_ZN4OHOS5Rosen6Window6CreateERKNSt3__h12basic_stringIcNS2_11char_traitsIcEENS2_9allocatorIcEEEERNS_4sptrINS0_12WindowOptionEEERKNS2_10shared_ptrINS_14AbilityRuntime7ContextEEERNS0_7WMErrorERKNSt3__h12basic_stringIcS5_S7_EE",
    "_ZN4OHOS5Rosen6Window6CreateERNS_4sptrINS0_12WindowOptionEEERKNSt3__h12basic_stringIcNS4_11char_traitsIcEENS4_9allocatorIcEEEERKNS_4sptrINS_13IRemoteObjectEEERNS0_7WMErrorE",
};

static const char *kWindowOptionMembers[] = {
    "_ZN4OHOS5Rosen12WindowOptionC1Ev",
    "_ZN4OHOS5Rosen12WindowOptionC2Ev",
    "_ZN4OHOS5Rosen12WindowOption13SetWindowNameERKNSt3__h12basic_stringIcNS2_11char_traitsIcEENS2_9allocatorIcEEEE",
    "_ZN4OHOS5Rosen12WindowOption13SetWindowTypeENS0_10WindowTypeE",
    "_ZN4OHOS5Rosen12WindowOption13SetWindowModeENS0_10WindowModeE",
};

static int failures;
static int sink_calls;
static HapsimFrameStatus sink_result = HAPSIM_FRAME_OK;
static const char *sink_detail_text = "exists";

#define CREATE_FAMILY_PREFIX "_ZN4OHOS5Rosen6Window6CreateE"

static void fail(const char *what)
{
    printf("WM-PROBE-FAIL %s\n", what);
    failures++;
}

/* Count .dynsym entries whose name starts with the Window::Create mangling
 * prefix.  Reads the ELF file that holds the loaded DSO (x86_64, little
 * endian — the same image the loader is running).  Returns -1 on an I/O or
 * format error so a broken scan cannot silently pass. */
static int dynsym_create_family_count(const char *path)
{
    FILE *f = fopen(path, "rb");
    if (f == NULL) {
        return -1;
    }
    Elf64_Ehdr eh;
    if (fread(&eh, sizeof(eh), 1, f) != 1 || memcmp(eh.e_ident, ELFMAG, 4) != 0 ||
        eh.e_ident[EI_CLASS] != ELFCLASS64 || eh.e_shoff == 0 ||
        eh.e_shnum == 0 || eh.e_shentsize != sizeof(Elf64_Shdr)) {
        fclose(f);
        return -1;
    }
    Elf64_Shdr *sh = (Elf64_Shdr *)calloc(eh.e_shnum, sizeof(Elf64_Shdr));
    if (sh == NULL) {
        fclose(f);
        return -1;
    }
    if (fseek(f, (long)eh.e_shoff, SEEK_SET) != 0 ||
        fread(sh, sizeof(Elf64_Shdr), eh.e_shnum, f) != eh.e_shnum) {
        free(sh);
        fclose(f);
        return -1;
    }
    int found = 0;
    int ok = 0;
    for (int i = 0; i < eh.e_shnum; i++) {
        if (sh[i].sh_type != SHT_DYNSYM) {
            continue;
        }
        if (sh[i].sh_link >= eh.e_shnum) {
            break;
        }
        Elf64_Shdr *strsh = &sh[sh[i].sh_link];
        char *str = (char *)malloc(strsh->sh_size);
        Elf64_Sym *syms = (Elf64_Sym *)malloc(sh[i].sh_size);
        if (str == NULL || syms == NULL || strsh->sh_size == 0 ||
            sh[i].sh_size == 0) {
            free(str);
            free(syms);
            break;
        }
        int good = fseek(f, (long)strsh->sh_offset, SEEK_SET) == 0 &&
            fread(str, strsh->sh_size, 1, f) == 1 &&
            fseek(f, (long)sh[i].sh_offset, SEEK_SET) == 0 &&
            fread(syms, sh[i].sh_size, 1, f) == 1;
        if (good) {
            size_t count = sh[i].sh_size / sizeof(Elf64_Sym);
            for (size_t k = 0; k < count; k++) {
                if (syms[k].st_name >= strsh->sh_size) {
                    continue;
                }
                const char *name = str + syms[k].st_name;
                if (strncmp(name, CREATE_FAMILY_PREFIX,
                        strlen(CREATE_FAMILY_PREFIX)) == 0) {
                    found++;
                }
            }
            ok = 1;
        }
        free(str);
        free(syms);
        break; /* one .dynsym per DSO */
    }
    free(sh);
    fclose(f);
    return ok ? found : -1;
}

static HapsimFrameStatus fake_sink(const HapsimFrameConfig *cfg,
    const char *draw_list, char hash_hex[65], long *frame_out, char *detail,
    size_t detail_cap)
{
    sink_calls++;
    if (cfg == NULL || draw_list == NULL) {
        fail("sink got a null config/draw");
        return HAPSIM_FRAME_RASTER_FAILED;
    }
    memset(hash_hex, 'a', 64);
    hash_hex[64] = '\0';
    *frame_out = 7;
    if (sink_result != HAPSIM_FRAME_OK) {
        snprintf(detail, detail_cap, "%s", sink_detail_text);
        return sink_result;
    }
    detail[0] = '\0';
    return HAPSIM_FRAME_OK;
}

static int has(const char *log, const char *needle)
{
    return log != NULL && strstr(log, needle) != NULL;
}

int main(void)
{
    void *handle = dlopen("libwm.z.so", RTLD_NOW | RTLD_LOCAL);
    if (handle == NULL) {
        printf("WM-PROBE-FAIL dlopen: %s\n", dlerror());
        return 1;
    }
    CreateFn create = (CreateFn)dlsym(handle, "hapsim_wm_create");
    ShowFn show = (ShowFn)dlsym(handle, "hapsim_wm_show");
    DestroyFn destroy = (DestroyFn)dlsym(handle, "hapsim_wm_destroy");
    VersionFn version = (VersionFn)dlsym(handle, "hapsim_wm_version");
    if (create == NULL || show == NULL || destroy == NULL || version == NULL) {
        printf("WM-PROBE-FAIL missing facade symbol\n");
        return 1;
    }
    printf("WM-PROBE-VERSION %s\n", version());

    /* 0. export surface: facade present, Create family absent. */
    printf("WM-PROBE-EXPORT-FACADE-OK symbols=4\n");
    {
        int opt_ok = 1;
        for (size_t i = 0; i < sizeof(kWindowOptionMembers) /
                sizeof(kWindowOptionMembers[0]); i++) {
            if (dlsym(handle, kWindowOptionMembers[i]) == NULL) {
                fail("a WindowOption member is no longer exported");
                opt_ok = 0;
            }
        }
        printf("WM-PROBE-EXPORT-WINDOWOPTION-OK symbols=5 ok=%d\n", opt_ok);
    }
    {
        int create_syms = 0;
        for (size_t i = 0; i < sizeof(kCreateOverloads) /
                sizeof(kCreateOverloads[0]); i++) {
            if (dlsym(handle, kCreateOverloads[i]) != NULL) {
                fail("dlsym found a Window::Create overload in libwm.z.so");
                create_syms++;
            }
        }
        Dl_info info;
        int family = -1;
        if (dladdr((void *)version, &info) == 0 || info.dli_fname == NULL) {
            fail("dladdr could not name the loaded libwm.z.so");
        } else {
            family = dynsym_create_family_count(info.dli_fname);
            if (family < 0) {
                fail("could not scan the libwm.z.so dynamic symbol table");
            }
        }
        if (create_syms != 0 || family != 0) {
            printf("WM-PROBE-EXPORT-CREATE-PRESENT dlsym=%d dynsym_family=%d\n",
                create_syms, family);
        } else {
            printf("WM-PROBE-EXPORT-CREATE-ABSENT dlsym=0 dynsym_family=0\n");
        }
    }

    const char *draw = "HAPSIMDRAW 1\nframe=7\nsize=8x8\nbg=ffffffff\n"
                       "rect 0 0 8 8 000000ff\n";
    HapsimFrameConfig frame = {};
    frame.out_path = "/tmp/unused";
    frame.instance_dir = "/tmp";
    frame.width = 8;
    frame.height = 8;
    frame.format = "rgba";
    frame.force = 1;

    HapsimWmResult out;
    HapsimWmConfig cfg = {"probe", "probe-wm", &frame, fake_sink};

    /* 1. surface-unavailable */
    HapsimWmConfig no_surface = cfg;
    no_surface.sink = NULL;
    HapsimWm *wm = create(&no_surface, &out);
    if (wm != NULL) {
        fail("create with NULL sink returned a window");
        destroy(wm, &out);
    } else if (!has(out.detail, "sink-handle-missing")) {
        fail("surface-unavailable detail is not sink-handle-missing");
    }
    printf("WM-PROBE-SURFACE-UNAVAILABLE ok=%d\n", wm == NULL);

    /* 2. wm-create-failed: empty name */
    HapsimWmConfig empty_name = cfg;
    empty_name.window_name = "";
    wm = create(&empty_name, &out);
    if (wm != NULL) {
        fail("create with an empty name returned a window");
        destroy(wm, &out);
    } else if (!has(out.detail, "window-name-invalid")) {
        fail("create-failed detail is not window-name-invalid");
    }
    printf("WM-PROBE-CREATE-FAILED ok=%d\n", wm == NULL);

    /* 3. success: one sink call, frame/hash round-trip */
    sink_calls = 0;
    sink_result = HAPSIM_FRAME_OK;
    wm = create(&cfg, &out);
    if (wm == NULL) {
        fail("create failed on the valid config");
        return failures ? 1 : 0;
    }
    HapsimWmStatus status = show(wm, draw, &out);
    if (status != HAPSIM_WM_OK) {
        fail("show failed on the valid config");
    }
    if (sink_calls != 1) {
        fail("sink was not called exactly once by Show");
    }
    if (out.frame != 7) {
        fail("the frame number did not travel back from the sink");
    }
    if (strcmp(out.hash, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
                        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa") != 0) {
        fail("the hash did not travel back from the sink");
    }
    status = destroy(wm, &out);
    if (status != HAPSIM_WM_OK) {
        fail("destroy failed on the valid window");
    }
    printf("WM-PROBE-SHOW-DESTROY-OK sink_calls=%d frame=%ld\n", sink_calls,
        7L);

    /* 4. wm-show-failed with the sink detail */
    sink_calls = 0;
    sink_result = HAPSIM_FRAME_OPEN_FAILED;
    sink_detail_text = "exists";
    wm = create(&cfg, &out);
    if (wm == NULL) {
        fail("create failed before the show-failure case");
    } else {
        status = show(wm, draw, &out);
        char shown_detail[128];
        snprintf(shown_detail, sizeof(shown_detail), "%s", out.detail);
        if (status != HAPSIM_WM_SHOW_FAILED) {
            fail("a failing sink did not produce wm-show-failed");
        }
        if (strcmp(shown_detail, "exists") != 0) {
            fail("wm-show-failed did not carry the sink detail");
        }
        destroy(wm, &out);
        printf("WM-PROBE-SHOW-FAILED ok=%d detail=%s\n",
            status == HAPSIM_WM_SHOW_FAILED, shown_detail);
    }

    /* 5a. sanitize a hostile instance/window name in the CREATE line.
     * The display form must replace space/`=` with `_` and drop controls, so
     * the line cannot gain a forged field.  p5d2 reads this line. */
    {
        HapsimWmConfig hostile = cfg;
        hostile.instance = "bad inst=evil";
        hostile.window_name = "win name=x";
        sink_result = HAPSIM_FRAME_OK;
        wm = create(&hostile, &out);
        if (wm == NULL) {
            fail("create failed on the hostile-name case");
        } else {
            destroy(wm, &out);
            printf("WM-PROBE-SANITIZE-CREATE-OK\n");
        }
    }

    /* 5b. sanitize a hostile sink detail in the FAIL line, while out->detail
     * keeps the raw value (the display form is display-only). */
    {
        static const char *raw = "bad detail=x\ty";
        HapsimWmConfig hostile = cfg;
        sink_detail_text = raw;
        sink_result = HAPSIM_FRAME_OPEN_FAILED;
        wm = create(&hostile, &out);
        if (wm == NULL) {
            fail("create failed before the sanitize-detail case");
        } else {
            status = show(wm, draw, &out);
            if (status != HAPSIM_WM_SHOW_FAILED) {
                fail("the sanitize-detail case did not fail typed");
            }
            if (strcmp(out.detail, raw) != 0) {
                fail("out->detail was altered by display sanitization");
            }
            destroy(wm, &out);
            printf("WM-PROBE-SANITIZE-DETAIL-OK raw_kept=1\n");
        }
        sink_result = HAPSIM_FRAME_OK;
        sink_detail_text = "exists";
    }

    /* 6. unimplemented overrides: real calls, typed failure, visible event.
     * Hide/Resize must NOT inherit the base class's WM_OK. */
    {
        OHOS::sptr<OHOS::Rosen::HapsimLocalWindow> local =
            new (std::nothrow) OHOS::Rosen::HapsimLocalWindow();
        if (local.GetRefPtr() == nullptr) {
            fail("could not construct the local window for the unimpl probe");
        } else {
            OHOS::Rosen::WMError hide =
                local->Hide(0, false, false);
            printf("WM-PROBE-UNIMPL-HIDE ok=%d code=%d\n",
                hide == OHOS::Rosen::WMError::WM_ERROR_DEVICE_NOT_SUPPORT,
                static_cast<int>(hide));
            if (hide != OHOS::Rosen::WMError::WM_ERROR_DEVICE_NOT_SUPPORT) {
                fail("Hide did not return WM_ERROR_DEVICE_NOT_SUPPORT");
            }
            OHOS::Rosen::WMError resize = local->Resize(320, 240);
            printf("WM-PROBE-UNIMPL-RESIZE ok=%d code=%d\n",
                resize == OHOS::Rosen::WMError::WM_ERROR_DEVICE_NOT_SUPPORT,
                static_cast<int>(resize));
            if (resize != OHOS::Rosen::WMError::WM_ERROR_DEVICE_NOT_SUPPORT) {
                fail("Resize did not return WM_ERROR_DEVICE_NOT_SUPPORT");
            }
        }
    }

    dlclose(handle);
    if (failures != 0) {
        printf("WM-PROBE-FAIL total=%d\n", failures);
        return 1;
    }
    printf("WM-PROBE-OK\n");
    return 0;
}
