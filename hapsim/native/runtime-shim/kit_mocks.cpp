// P8-E kit mock registration helper.
//
// SetBundleName and SetMockModuleList take C++ references (std::string and
// std::map<std::string, std::string>), so the runtime shim's C translation
// unit cannot call them directly.  This small helper builds the two arguments
// with the image runtime's own libc++ ABI (namespace std::__h) and forwards to
// the function pointers the C shim resolved with dlsym.
//
// The mechanism is entirely the runtime's: SetBundleName(bundle) followed by
// SetMockModuleList({ "@ohos:hilog" -> "@bundle:.../mockhilog", ... }).  The
// mock records themselves are executed by the shim on the same VM (see
// runtime_shim.c); that pre-execution is what puts them in the module cache,
// so the app's own import of @ohos:hilog/@ohos:router resolves to the read
// record without any filesystem lookup or symbol interposition.
//
// Compiled by native/engine/build-ohos.sh with the SDK's OHOS clang++ and a
// patched libc++ header tree whose ABI namespace is __h (the image libc++).
// The host selftest build (native/engine/selftest.sh) never links this TU; the
// C shim's symbol is a weak reference and the mocks path fails closed when it
// is absent.
#include <cstddef>
#include <map>
#include <string>

extern "C" int hapsim_kit_register(
    void *vm,
    void (*set_bundle_name)(void *vm, const void *value),
    void (*set_mock_list)(void *vm, const void *value),
    const char *bundle,
    const char *module,
    char *hilog_ohm, std::size_t hilog_cap,
    char *router_ohm, std::size_t router_cap)
{
    if (vm == nullptr || set_bundle_name == nullptr || set_mock_list == nullptr ||
        bundle == nullptr || bundle[0] == '\0' || module == nullptr ||
        module[0] == '\0') {
        return -1;
    }

    std::string bundle_name(bundle);
    set_bundle_name(vm, &bundle_name);

    std::string prefix = std::string("@bundle:") + bundle + "/" + module +
                         "/ets/mocks/";
    std::string hilog = prefix + "mockhilog";
    std::string router = prefix + "mockrouter";

    // Copy the ohm URLs back for the shim's ExecuteModuleBuffer calls.  A
    // short buffer is a hard failure, never a truncated URL.
    if (hilog_ohm == nullptr || router_ohm == nullptr ||
        hilog.size() + 1 > hilog_cap || router.size() + 1 > router_cap) {
        return -1;
    }
    std::string(hilog.c_str()).copy(hilog_ohm, hilog.size());
    hilog_ohm[hilog.size()] = '\0';
    std::string(router.c_str()).copy(router_ohm, router.size());
    router_ohm[router.size()] = '\0';

    std::map<std::string, std::string> list;
    list.emplace("@ohos:hilog", hilog);
    list.emplace("@ohos:router", router);
    set_mock_list(vm, &list);
    return static_cast<int>(list.size());
}
