/*
 * Minimal host hooks exported to the image's ArkUI/Ark runtime libraries.
 *
 * libarktarget_options.z.so resolves ark::ohos_device::GetHardwareModelString()
 * by calling GetHardwareModel(); the device build declares it as a plain C
 * function supplied by the emulator host.  Without a definition the call is
 * NULL and libace crashes in its constructors while taking strlen() of it.
 *
 * The P0.6 probe exports the same two functions directly
 * (-Wl,--export-dynamic); this shared object exists for dlopen-probe style
 * experiments (LD_PRELOAD).
 */
const char *GetHardwareModel(void)
{
    return "hapsim";
}

const char *GetProductModel(void)
{
    return "hapsim";
}
