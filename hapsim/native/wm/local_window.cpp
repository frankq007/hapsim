/*
 * local_window.cpp — the local OHOS::Rosen::Window object behind the P5-D2
 * libwm.z.so shim (route A, DESIGN §18.1 item 25).
 *
 * This file is compiled against the OHOS source headers under OHOS_SRC, in
 * the same build as the facade that calls it.  That is the entire ABI
 * contract: the object and its only caller share one header and one
 * compiler.  It is NOT a drop-in for the image's Window: the image
 * (7.0.0.130) and this source tree (7.0.0.21) differ by ~15 virtual slots
 * before SetPrivacyMode, so an image-prebuilt ACE/AbilityRuntime must never
 * virtual-call this object.  See spikes/p5d/README.md §10 and
 * DESIGN §7.3.2.
 *
 * Only the one Window::Create overload D2 uses is implemented.  Every other
 * Window export (the two other Create overloads, Find, GetTopWindow*, ...) is
 * absent from the version script, so a consumer that imports it fails at
 * load time instead of getting a fake success.
 */
#include "window.h"

#include "window_option.h"

namespace OHOS {
namespace Rosen {

class HapsimLocalWindow : public Window {
public:
    HapsimLocalWindow() = default;
    ~HapsimLocalWindow() override = default;

    WMError Show(uint32_t reason, bool withAnimation, bool withFocus) override
    {
        (void)reason;
        (void)withAnimation;
        (void)withFocus;
        return WMError::WM_OK;
    }

    WMError Destroy(uint32_t reason) override
    {
        (void)reason;
        return WMError::WM_OK;
    }
};

sptr<Window> Window::Create(const std::string& windowName,
    sptr<WindowOption>& option, const std::shared_ptr<AbilityRuntime::Context>& context,
    WMError& errCode, const std::shared_ptr<RSUIContext>& rsUiContext)
{
    (void)option;
    (void)context;
    (void)rsUiContext;
    if (windowName.empty()) {
        errCode = WMError::WM_ERROR_INVALID_PARAM;
        return nullptr;
    }
    errCode = WMError::WM_OK;
    return sptr<Window>(new HapsimLocalWindow());
}

/* WindowOption is a data class whose methods live in the real libwm.  D2
 * needs only construction plus the name/type/mode setters, and the virtual
 * key function (GetParentWindowType) so the local vtable is emitted. */
WindowOption::WindowOption() = default;

void WindowOption::SetWindowName(const std::string& windowName)
{
    windowName_ = windowName;
}

void WindowOption::SetWindowType(WindowType type)
{
    type_ = type;
}

void WindowOption::SetWindowMode(WindowMode mode)
{
    mode_ = mode;
}

WindowType WindowOption::GetParentWindowType() const
{
    return parentWindowType_;
}

} // namespace Rosen
} // namespace OHOS
