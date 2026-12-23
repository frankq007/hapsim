/*
 * P5-D spike probe: can the image's window client (libwm.z.so) be driven
 * without the WindowManager SA (4606)?
 *
 * This is a spike, not part of the product.  It dlopens the image's
 * libwm.z.so with the P5 samgr/ipc shims first on LD_LIBRARY_PATH and asks
 * Rosen::WindowManager for a value that goes through WindowAdapter ->
 * WMSSystemAbilityHelper -> SystemAbilityManager::GetSystemAbility(4606).
 *
 * Observed evidence is on stderr:
 *   - the shim's HAPSIM-SHIM-SA-GET line (saId=4606 result=miss)
 *   - WindowManager/WindowAdapter behaviour (value or crash)
 *
 * Exit: 0 if both symbols resolved and the call returned; 2 if a symbol is
 * missing or the library cannot be loaded.  A crash inside the image library
 * is a result, not an error of the probe.
 */
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>

/* libarktarget_options resolves these host hooks by name. */
__attribute__((visibility("default"))) const char *GetHardwareModel(void)
{
    return "hapsim";
}
__attribute__((visibility("default"))) const char *GetProductModel(void)
{
    return "hapsim";
}

#define SYM_GETINSTANCE "_ZN4OHOS5Rosen13WindowManager11GetInstanceEv"
#define SYM_STYLETYPE "_ZN4OHOS5Rosen13WindowManager18GetWindowStyleTypeEv"

typedef void *(*get_instance_fn)(void);
typedef int (*style_type_fn)(void *self);

int main(void)
{
    const char *lib = getenv("HAPSIM_WM_LIB");
    if (lib == NULL || lib[0] == '\0') {
        fprintf(stderr, "window_probe: HAPSIM_WM_LIB must point at libwm.z.so\n");
        return 2;
    }
    void *h = dlopen(lib, RTLD_NOW | RTLD_GLOBAL);
    if (h == NULL) {
        fprintf(stderr, "window_probe: dlopen %s: %s\n", lib, dlerror());
        return 2;
    }
    get_instance_fn get_instance = (get_instance_fn)dlsym(h, SYM_GETINSTANCE);
    style_type_fn style_type = (style_type_fn)dlsym(h, SYM_STYLETYPE);
    if (get_instance == NULL || style_type == NULL) {
        fprintf(stderr, "window_probe: missing symbols get=%p style=%p: %s\n",
                (void *)get_instance, (void *)style_type, dlerror());
        return 2;
    }
    void *wm = get_instance();
    fprintf(stderr, "window_probe: WindowManager=%p\n", wm);
    if (wm == NULL)
        return 2;
    /* Reads WindowManager+0x10 (instance id) and goes through WindowAdapter,
     * which initialises the WMS proxy from SystemAbilityManager. */
    int style = style_type(wm);
    fprintf(stderr, "window_probe: GetWindowStyleType=%d\n", style);
    return 0;
}
