/*
 * local_window.h — the local Window subclass and the state the facade hands it.
 *
 * Internal C++ header shared by local_window.cpp and facade.cpp.  The only
 * caller of this object is our facade, built from the same headers; an
 * image-prebuilt consumer must not virtual-call it (DESIGN §7.3.2).
 */
#ifndef HAPSIM_LOCAL_WINDOW_H
#define HAPSIM_LOCAL_WINDOW_H

#include <memory>

#include "window.h"

#include "wm_facade.h"

namespace OHOS {
namespace Rosen {

struct HapsimWindowState {
    const HapsimFrameConfig *frame = nullptr;
    HapsimWmSinkFn sink = nullptr;
    const char *draw = nullptr;
    char hash[65] = {0};
    long frame_no = 0;
    char detail[HAPSIM_WM_DETAIL_MAX] = {0};
    HapsimFrameStatus sink_status = HAPSIM_FRAME_OK;
    bool show_called = false;
    bool destroyed = false;
};

class HapsimLocalWindow : public Window {
public:
    HapsimLocalWindow() = default;
    ~HapsimLocalWindow() override = default;

    /* Set by the facade once Window::Create returned; cleared before the
     * handle is deleted.  The object is single-threaded. */
    void set_state(HapsimWindowState *state)
    {
        state_ = state;
    }

    WMError Show(uint32_t reason, bool withAnimation, bool withFocus) override;
    WMError Destroy(uint32_t reason) override;
    std::shared_ptr<RSSurfaceNode> GetSurfaceNode() const override;

    /* The D2 path never calls these.  They are overridden so a stray call is
     * a typed failure plus a visible HAPSIM-WM-UNIMPL event, not the base
     * class's silent WM_OK. */
    WMError Hide(uint32_t reason, bool withAnimation, bool isFromInnerkits) override;
    WMError MoveTo(int32_t x, int32_t y, bool isMoveToGlobal,
        MoveConfiguration moveConfiguration) override;
    WMError Resize(uint32_t width, uint32_t height) override;
    WMError RequestFocus() const override;
    WMError Maximize() override;
    WMError Minimize() override;
    WMError Restore() override;
    WMError SetFullScreen(bool status) override;
    Ace::UIContent *GetUIContent() const override;

private:
    HapsimWindowState *state_ = nullptr;
};

} // namespace Rosen
} // namespace OHOS

#endif /* HAPSIM_LOCAL_WINDOW_H */
