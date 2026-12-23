/*
 * facade.cpp — the C entry points the engine calls (see wm_facade.h).
 *
 * Lifecycle: create -> show -> destroy.  Create builds a WindowOption and a
 * HapsimContext, then calls the one Window::Create overload.  Show is a
 * virtual call through the local Window's vtable; its override runs the D1
 * frame sink with the page draw list.  Destroy releases the object.
 *
 * Every failure is typed and emits ONE HAPSIM-WM-FAIL line; success emits
 * HAPSIM-WM-CREATE / -SHOW / -DESTROY.  Values that come from the conf are
 * printed in the shared sanitized display form, so the event line cannot gain
 * a second appStarted= (or any other) field.
 */
#include "wm_facade.h"

#include <cstdio>
#include <cstring>
#include <memory>
#include <new>
#include <string>

#include "context_stub.h"
#include "local_window.h"
#include "window.h"
#include "window_option.h"

#include "../engine/event_sanitize.h"

using OHOS::AbilityRuntime::HapsimContext;
using OHOS::Rosen::HapsimLocalWindow;
using OHOS::Rosen::HapsimWindowState;
using OHOS::Rosen::Window;
using OHOS::Rosen::WindowMode;
using OHOS::Rosen::WindowOption;
using OHOS::Rosen::WindowType;
using OHOS::Rosen::WMError;

struct HapsimWm {
    OHOS::sptr<Window> window;
    std::shared_ptr<OHOS::AbilityRuntime::Context> context;
    HapsimWindowState state;
    std::string instance;
    std::string windowName;
};

namespace {

void ClearResult(HapsimWmResult *out)
{
    if (out != nullptr) {
        std::memset(out, 0, sizeof(*out));
    }
}

void SetDetail(HapsimWmResult *out, const char *detail)
{
    if (out != nullptr) {
        std::snprintf(out->detail, sizeof(out->detail), "%s", detail);
    }
}

void PrintFail(const char *reason, const char *detail)
{
    char safe[HAPSIM_EVENT_VALUE_CAP];
    hapsim_sanitize_event_value(detail, safe, sizeof(safe));
    std::printf("HAPSIM-WM-FAIL reason=%s detail=%s appStarted=false\n", reason,
        safe);
}

const char *SinkDetail(const HapsimWindowState &state, char *scratch,
    size_t scratch_cap, const char *fallback)
{
    if (state.detail[0] != '\0') {
        return state.detail;
    }
    std::snprintf(scratch, scratch_cap, "%s", fallback);
    return scratch;
}

} // namespace

extern "C" HapsimWm *hapsim_wm_create(const HapsimWmConfig *cfg,
    HapsimWmResult *out)
{
    ClearResult(out);
    if (cfg == nullptr || cfg->instance == nullptr ||
        cfg->window_name == nullptr) {
        PrintFail("wm-create-failed", "null-config");
        SetDetail(out, "null-config");
        return nullptr;
    }
    if (cfg->sink == nullptr || cfg->frame == nullptr) {
        /* The D1 sink handle IS the surface.  Without it there is nothing to
         * draw into; never fall back to a fake RS surface. */
        PrintFail("surface-unavailable", "sink-handle-missing");
        SetDetail(out, "sink-handle-missing");
        return nullptr;
    }
    if (cfg->window_name[0] == '\0' || std::strlen(cfg->window_name) > 120) {
        PrintFail("wm-create-failed", "window-name-invalid");
        SetDetail(out, "window-name-invalid");
        return nullptr;
    }

    HapsimWm *wm = new (std::nothrow) HapsimWm();
    if (wm == nullptr) {
        PrintFail("wm-create-failed", "oom");
        SetDetail(out, "oom");
        return nullptr;
    }
    wm->instance = cfg->instance;
    wm->windowName = cfg->window_name;

    HapsimContext *rawContext = new (std::nothrow)
        HapsimContext(std::string("com.hapsim.bootstrap"));
    if (rawContext != nullptr) {
        wm->context.reset(rawContext);
    }

    OHOS::sptr<WindowOption> option = new (std::nothrow) WindowOption();
    if (option.GetRefPtr() == nullptr) {
        PrintFail("wm-create-failed", "option-oom");
        SetDetail(out, "option-oom");
        delete wm;
        return nullptr;
    }
    option->SetWindowName(wm->windowName);
    option->SetWindowType(WindowType::WINDOW_TYPE_APP_MAIN_WINDOW);
    option->SetWindowMode(WindowMode::WINDOW_MODE_FULLSCREEN);

    WMError errCode = WMError::WM_OK;
    wm->window = Window::Create(wm->windowName, option, wm->context, errCode,
        std::shared_ptr<OHOS::Rosen::RSUIContext>());
    if (wm->window.GetRefPtr() == nullptr || errCode != WMError::WM_OK) {
        char detail[64];
        std::snprintf(detail, sizeof(detail), "create-error-%d",
            static_cast<int>(errCode));
        PrintFail("wm-create-failed", detail);
        SetDetail(out, detail);
        delete wm;
        return nullptr;
    }

    wm->state.frame = cfg->frame;
    wm->state.sink = cfg->sink;
    static_cast<HapsimLocalWindow *>(wm->window.GetRefPtr())
        ->set_state(&wm->state);

    /* Surface semantics: ask the local object once, expect null, and let its
     * HAPSIM-WM-SURFACE line document that the sink is the surface. */
    (void)wm->window->GetSurfaceNode();

    char instance_display[HAPSIM_EVENT_VALUE_CAP];
    char window_display[HAPSIM_EVENT_VALUE_CAP];
    hapsim_sanitize_event_value(wm->instance.c_str(), instance_display,
        sizeof(instance_display));
    hapsim_sanitize_event_value(wm->windowName.c_str(), window_display,
        sizeof(window_display));
    std::printf("HAPSIM-WM-CREATE instance=%s window=%s surface=frame-sink"
                " appStarted=false\n",
        instance_display, window_display);
    return wm;
}

extern "C" HapsimWmStatus hapsim_wm_show(HapsimWm *wm, const char *draw_list,
    HapsimWmResult *out)
{
    ClearResult(out);
    if (wm == nullptr) {
        PrintFail("wm-show-failed", "no-window");
        SetDetail(out, "no-window");
        return HAPSIM_WM_SHOW_FAILED;
    }
    if (draw_list == nullptr) {
        PrintFail("wm-show-failed", "draw-missing");
        SetDetail(out, "draw-missing");
        return HAPSIM_WM_SHOW_FAILED;
    }
    wm->state.draw = draw_list;
    WMError err = wm->window->Show(0, false, true);
    if (err != WMError::WM_OK || wm->state.sink_status != HAPSIM_FRAME_OK) {
        char scratch[32];
        char detail[HAPSIM_EVENT_VALUE_CAP];
        const char *why = SinkDetail(wm->state, scratch, sizeof(scratch),
            "show-error");
        hapsim_sanitize_event_value(why, detail, sizeof(detail));
        std::printf("HAPSIM-WM-FAIL reason=wm-show-failed detail=%s"
                    " appStarted=false\n",
            detail);
        SetDetail(out, why);
        return HAPSIM_WM_SHOW_FAILED;
    }

    char instance_display[HAPSIM_EVENT_VALUE_CAP];
    char window_display[HAPSIM_EVENT_VALUE_CAP];
    hapsim_sanitize_event_value(wm->instance.c_str(), instance_display,
        sizeof(instance_display));
    hapsim_sanitize_event_value(wm->windowName.c_str(), window_display,
        sizeof(window_display));
    std::printf("HAPSIM-WM-SHOW instance=%s window=%s frame=%ld"
                " appStarted=false\n",
        instance_display, window_display, wm->state.frame_no);
    if (out != nullptr) {
        std::memcpy(out->hash, wm->state.hash, sizeof(out->hash));
        out->frame = wm->state.frame_no;
        std::snprintf(out->detail, sizeof(out->detail), "%s", wm->state.detail);
    }
    return HAPSIM_WM_OK;
}

extern "C" HapsimWmStatus hapsim_wm_destroy(HapsimWm *wm, HapsimWmResult *out)
{
    ClearResult(out);
    if (wm == nullptr) {
        return HAPSIM_WM_OK;
    }
    HapsimLocalWindow *local = static_cast<HapsimLocalWindow *>(
        wm->window.GetRefPtr());
    WMError err = wm->window->Destroy(0);
    if (local != nullptr) {
        local->set_state(nullptr);
    }
    if (err != WMError::WM_OK) {
        char detail[64];
        std::snprintf(detail, sizeof(detail), "destroy-error-%d",
            static_cast<int>(err));
        PrintFail("wm-destroy-failed", detail);
        SetDetail(out, detail);
        delete wm;
        return HAPSIM_WM_DESTROY_FAILED;
    }

    char instance_display[HAPSIM_EVENT_VALUE_CAP];
    char window_display[HAPSIM_EVENT_VALUE_CAP];
    hapsim_sanitize_event_value(wm->instance.c_str(), instance_display,
        sizeof(instance_display));
    hapsim_sanitize_event_value(wm->windowName.c_str(), window_display,
        sizeof(window_display));
    std::printf("HAPSIM-WM-DESTROY instance=%s window=%s appStarted=false\n",
        instance_display, window_display);
    wm->window = nullptr;
    delete wm;
    return HAPSIM_WM_OK;
}

extern "C" const char *hapsim_wm_version(void)
{
    return "P5-D2 local-window 1.0";
}
