/*
 * local_window.cpp — the local OHOS::Rosen::Window object behind the P5-D2
 * libwm.z.so shim (route A, DESIGN §18.1 item 25).
 *
 * This file is compiled against the OHOS source headers under OHOS_SRC, in
 * the same build as the facade that calls it.  That is the entire ABI
 * contract: the object and its only caller share one header and one
 * compiler.  It is NOT a drop-in for the image's Window: the image
 * (7.0.0.130) and this source tree (7.0.0.21) differ by ~20 virtual slots
 * before SetPrivacyMode, so an image-prebuilt ACE/AbilityRuntime must never
 * virtual-call this object.  See spikes/p5d/README.md §10 and
 * DESIGN §7.3.2.
 *
 * Only the one Window::Create overload D2 uses is implemented, and it is NOT
 * exported: the facade calls it inside this same DSO, so the call binds at
 * link time (PM 2026-12-24 decision A).  No Window export at all is in the
 * version script, so a consumer that imports any of them (the two other
 * Create overloads, Find, GetTopWindow*, ...) fails at load time instead of
 * getting a fake success.
 *
 * The explicit failures below are a closed list of the nine methods this
 * object actually overrides beyond the D2 path.  Every other Window virtual
 * is left to the base class default; those that return WM_OK are a known D2
 * deviation the D2 call path does not reach (DESIGN §18.3).
 */
#include "local_window.h"

#include <cstdio>
#include <new>

#include "window_option.h"

namespace OHOS {
namespace Rosen {
namespace {

WMError Unimplemented(const char *method)
{
    std::printf("HAPSIM-WM-UNIMPL method=%s result=unsupported appStarted=false\n",
        method);
    return WMError::WM_ERROR_DEVICE_NOT_SUPPORT;
}

} // namespace

WMError HapsimLocalWindow::Show(uint32_t reason, bool withAnimation, bool withFocus)
{
    (void)reason;
    (void)withAnimation;
    (void)withFocus;
    if (state_ == nullptr || state_->sink == nullptr || state_->frame == nullptr ||
        state_->draw == nullptr) {
        /* The surface check in hapsim_wm_create should have caught this; keep
         * the failure typed if a future caller bypasses it. */
        if (state_ != nullptr) {
            state_->sink_status = HAPSIM_FRAME_RASTER_FAILED;
            std::snprintf(state_->detail, sizeof(state_->detail),
                "surface-unavailable");
        }
        return WMError::WM_ERROR_DEVICE_NOT_SUPPORT;
    }
    state_->show_called = true;
    state_->hash[0] = '\0';
    state_->frame_no = 0;
    state_->detail[0] = '\0';
    state_->sink_status = state_->sink(state_->frame, state_->draw, state_->hash,
        &state_->frame_no, state_->detail, sizeof(state_->detail));
    if (state_->sink_status != HAPSIM_FRAME_OK) {
        return WMError::WM_ERROR_INVALID_OPERATION;
    }
    return WMError::WM_OK;
}

WMError HapsimLocalWindow::Destroy(uint32_t reason)
{
    (void)reason;
    if (state_ != nullptr) {
        state_->destroyed = true;
    }
    return WMError::WM_OK;
}

std::shared_ptr<RSSurfaceNode> HapsimLocalWindow::GetSurfaceNode() const
{
    /* D2's surface is the D1 frame sink handle, not an RS object.  Say so on
     * the event stream and return null; never fabricate an RSSurfaceNode. */
    std::printf("HAPSIM-WM-SURFACE surface=none detail=rs-surface-not-provided"
                " appStarted=false\n");
    return nullptr;
}

WMError HapsimLocalWindow::Hide(uint32_t reason, bool withAnimation,
    bool isFromInnerkits)
{
    (void)reason;
    (void)withAnimation;
    (void)isFromInnerkits;
    return Unimplemented("Hide");
}

WMError HapsimLocalWindow::MoveTo(int32_t x, int32_t y, bool isMoveToGlobal,
    MoveConfiguration moveConfiguration)
{
    (void)x;
    (void)y;
    (void)isMoveToGlobal;
    (void)moveConfiguration;
    return Unimplemented("MoveTo");
}

WMError HapsimLocalWindow::Resize(uint32_t width, uint32_t height)
{
    (void)width;
    (void)height;
    return Unimplemented("Resize");
}

WMError HapsimLocalWindow::RequestFocus() const
{
    return Unimplemented("RequestFocus");
}

WMError HapsimLocalWindow::Maximize()
{
    return Unimplemented("Maximize");
}

WMError HapsimLocalWindow::Minimize()
{
    return Unimplemented("Minimize");
}

WMError HapsimLocalWindow::Restore()
{
    return Unimplemented("Restore");
}

WMError HapsimLocalWindow::SetFullScreen(bool status)
{
    (void)status;
    return Unimplemented("SetFullScreen");
}

Ace::UIContent *HapsimLocalWindow::GetUIContent() const
{
    (void)Unimplemented("GetUIContent");
    return nullptr;
}

sptr<Window> Window::Create(const std::string& windowName,
    sptr<WindowOption>& option, const std::shared_ptr<AbilityRuntime::Context>& context,
    WMError& errCode, const std::shared_ptr<RSUIContext>& rsUiContext)
{
    (void)context;
    (void)rsUiContext;
    if (windowName.empty()) {
        errCode = WMError::WM_ERROR_INVALID_PARAM;
        return nullptr;
    }
    if (option.GetRefPtr() == nullptr) {
        errCode = WMError::WM_ERROR_INVALID_PARAM;
        return nullptr;
    }
    HapsimLocalWindow *window = new (std::nothrow) HapsimLocalWindow();
    if (window == nullptr) {
        errCode = WMError::WM_ERROR_NO_MEM;
        return nullptr;
    }
    errCode = WMError::WM_OK;
    return sptr<Window>(window);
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
