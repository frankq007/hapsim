/* Minimal ArkVM stand-in: CreateJSVM + Execute only.  Everything else is
 * deliberately absent so the launcher has to degrade and warn.  selftest.sh
 * compiles this into libark_jsruntime.so for the warning-path run. */
static int dummy_vm;
void *stub_create(const void *option);
void *stub_create(const void *option)
    __asm__("_ZN5panda6JSNApi10CreateJSVMERKNS_13RuntimeOptionE");
void *stub_create(const void *option)
{
    (void)option;
    return &dummy_vm;
}
void stub_exec(void *vm, const unsigned char *buf, int size, const void *filename,
               const void *entry, int needUpdate, void *data);
void stub_exec(void *vm, const unsigned char *buf, int size, const void *filename,
               const void *entry, int needUpdate, void *data)
    __asm__("_ZN5panda6JSNApi7ExecuteEPNS_10ecmascript6EcmaVMEPKhiRKNSt3__h12basic_stringIcNS6_11char_traitsIcEENS6_9allocatorIcEEEESE_bPv");
void stub_exec(void *vm, const unsigned char *buf, int size, const void *filename,
               const void *entry, int needUpdate, void *data)
{
    (void)vm;
    (void)buf;
    (void)size;
    (void)filename;
    (void)entry;
    (void)needUpdate;
    (void)data;
}
