/*
 * hapsim runtime-shim — the only place that knows the ArkVM JSNApi ABI.
 *
 * P1-P3 executed classpath_abc as a script (JSNApi::Execute).  P4 takes the
 * entry contract from launcher.conf instead: the abc is a merged module, its
 * record is named after main_module (`.` -> `/`, wrapped in `@bundle:`), and
 * main_function names the export to call with one string[] argument.
 *
 * The record instantiation, export lookup, callability check and the call
 * itself are all sealed in here.  launcher.c only passes strings and maps the
 * result code to a reason token (DESIGN §7.3, §7.13).
 */
#ifndef HAPSIM_RUNTIME_SHIM_H
#define HAPSIM_RUNTIME_SHIM_H

/* One argv element, verbatim.  No concatenation, escaping or reordering
 * happens here: argv[argc] is passed to main as a JS string[] in order. */
typedef struct {
    const char *ark_lib;
    const char *classpath_abc;
    const char *main_module;
    const char *main_function;
    const char *const *argv;
    int argc;
    const char *instance_dir;
    /* Experimental, default NULL/empty: when set, this abc is executed on the
     * same JSNApi before the bootstrap module.  Image etsstdlib.abc is ArkTS
     * static 1.2 and this 1.1 runtime rejects it; see DESIGN §18.1 P5-D
     * spike notes and docs/RUNTIME-FROM-IMAGE.md §4.5. */
    const char *etsstdlib_abc;
    /* Experimental, default NULL/empty (P5-D0 page execution).  The 1.1 VM
     * executes one abc, so the page is an extra export of the same record:
     * when arkui_page_entry is set, the bootstrap runs first (it installs the
     * ArkUI facade because launcher appended --hapsim-arkui to argv), then
     * that export is resolved and called on this VM.  arkui_page_abc is the
     * page-bearing abc the launcher preflights and executes as the effective
     * classpath; it is carried here for the diagnostics.  The image
     * etsstdlib.abc is never involved; see DESIGN §18.1 item 23. */
    const char *arkui_page_abc;
    const char *arkui_page_module;
    const char *arkui_page_entry;
    /* P5-D1 software frame sink (default NULL/0).  Only set together with
     * arkui_page_entry and only when the user passed --frame-out; the page
     * entry returns a HAPSIMDRAW 1 draw list and the engine writes it here.
     * out_path is absolute; instance_dir is the realpath containment root. */
    const char *frame_out;
    const char *frame_format; /* "rgba", "pam" or "png" */
    int frame_w;
    int frame_h;
    int frame_force;
    /* P5-D2 window path, default 0.  When wm_on is set the frame write is
     * routed through the local libwm.z.so facade (Window::Create -> Show ->
     * Destroy) instead of calling the D1 sink directly.  It requires frame_out
     * to be set; the launcher rejects wm without a frame sink before the
     * runtime starts.  instance_name names the instance in the WM events and
     * window identity. */
    int wm_on;
    const char *instance_name;
    /* P8-C entry productization, default NULL/empty.  When entry_ohm is set
     * the shim executes the HAP's own module record named by this exact ohm
     * URL (classpath_abc) instead of the bootstrap module: no main_module
     * dot-to-slash rewriting and no main_function export lookup/call.  When
     * entry_preload_abc is set, that script abc is executed with
     * JSNApi::Execute on the same VM first (the facade).  Only
     * `hapsim run --entry-ohm ... --entry-preload-abc ...` writes these keys;
     * the default path never reads them. */
    const char *entry_ohm;
    const char *entry_preload_abc;
    /* P8-E kit mocks, default NULL/false.  When entry_mocks_abc is set (only
     * `hapsim run --entry-mocks-abc ...` writes it) the shim registers
     * SetBundleName(entry_bundle) + SetMockModuleList(@ohos:hilog/@ohos:router
     * -> @bundle:<bundle>/<module>/ets/mocks/mockhilog|mockrouter), then
     * executes the two mock
     * records from this abc on the same VM before the preload/entry record.
     * entry_bundle/entry_module come from the plan (bundle argument and
     * module.json's module name) and are required together with the abc.
     * No symbol interposition and no file mapping is involved. */
    const char *entry_mocks_abc;
    const char *entry_bundle;
    const char *entry_module;
    /* P8-E interaction chain, default 0.  When set, after the entry record
     * the shim repeatedly calls globalThis.__hapsimP8Step (defined by the
     * gate-only chain preload) and executes sibling records on the same VM
     * for `nav:push:<ohm>` replies.  Only chain mode prints the CHAIN events.
     * Requires entry_mocks_abc: the chain's taps run real handlers whose kit
     * imports must resolve. */
    int entry_chain;
} HapsimRuntimeConfig;

typedef enum {
    /* The module and export were found, main() ran, and
     * HasPendingException was available to prove no exception is pending. */
    HAPSIM_RUNTIME_OK = 0,
    /* main() ran but success cannot be proven because HasPendingException
     * is missing.  The caller must report bootstrap-unverified, never ok. */
    HAPSIM_RUNTIME_UNVERIFIED,
    /* The named export stayed resolvable and callable, but Execute reported a
     * failure (or the argv array could not be built).  bootstrapOnly is true:
     * the bootstrap module started. */
    HAPSIM_RUNTIME_BOOTSTRAP_FAILED,
    /* The module record or the named export cannot be resolved, or the export
     * is not callable.  This also covers a module eval failure (top-level
     * throw): through the public symbols it is indistinguishable from a
     * missing record, so the entry check wins and it is reported here rather
     * than as BOOTSTRAP_FAILED.  bootstrapOnly stays false: main() never
     * started.  On the real image a missing named export falls back to the
     * default/first export, so this result is only provable with a fake VM. */
    HAPSIM_RUNTIME_ENTRY_MISSING,
    /* Pre-bootstrap runtime failures.  bootstrapOnly stays false. */
    HAPSIM_RUNTIME_LIB,
    HAPSIM_RUNTIME_SYMBOLS,
    HAPSIM_RUNTIME_JSVM,
    HAPSIM_RUNTIME_ABC_MISSING,
    HAPSIM_RUNTIME_ABC_INVALID,
    /* The optional experimental etsstdlib abc could not be executed (missing,
     * wrong magic, or a panda file version this runtime rejects).  Only
     * reachable when HapsimRuntimeConfig.etsstdlib_abc is set; the default
     * path never reads or loads it.  bootstrapOnly stays false. */
    HAPSIM_RUNTIME_ETSSTDLIB,
    /* P5-D0 page-execution failures.  Only reachable when
     * HapsimRuntimeConfig.arkui_page_entry is set.  The bootstrap already ran,
     * so bootstrapOnly stays true, but the run is a failure: appStarted is
     * false and no success event is emitted.  A missing or non-panda page abc
     * is rejected by the launcher before this shim runs, so the distinct
     * page-missing/page-invalid reasons never reach here. */
    HAPSIM_RUNTIME_ARKUI_ENTRY_MISSING,
    HAPSIM_RUNTIME_ARKUI_PAGE_FAILED,
    /* P5-D1 frame-sink failures.  Only reachable when frame_out is set (which
     * implies the page entry ran, so bootstrapOnly stays true) except
     * frame-size-invalid, which the launcher rejects before the runtime
     * starts.  All are appStarted=false, exit 2, and print no success event. */
    HAPSIM_RUNTIME_FRAME_SINK_OPEN_FAILED,
    HAPSIM_RUNTIME_FRAME_SIZE_INVALID,
    HAPSIM_RUNTIME_FRAME_RASTER_FAILED,
    HAPSIM_RUNTIME_FRAME_PNG_ENCODE_FAILED,
    /* P5-D2 window-facade failures.  Only reachable when wm_on is set (which
     * implies frame_out and a page entry, so bootstrapOnly stays true).  The
     * local shim either could not be loaded/did not expose the facade
     * (wm-create-failed), Window::Create returned null (wm-create-failed), the
     * sink failed inside Show (wm-show-failed) or the surface handle is
     * missing (surface-unavailable).  All are appStarted=false, exit 2, and
     * print no PAGE-OK/FRAME-WRITE. */
    HAPSIM_RUNTIME_WM_CREATE_FAILED,
    HAPSIM_RUNTIME_WM_SHOW_FAILED,
    HAPSIM_RUNTIME_WM_SURFACE_UNAVAILABLE,
    HAPSIM_RUNTIME_WM_DESTROY_FAILED,
    /* P8-C entry-mode results.  Only reachable when entry_ohm is set.
     * ENTRY_OK is not a bootstrap: `hapsim_runtime_started` stays false, so
     * the engine reports bootstrapOnly=false.  PRELOAD_* happen before the
     * record executes; RECORD_MISSING is the runtime's "Cannot find module"
     * error; MODULE_FAILED covers every other module-eval failure (including
     * an unprovable result when HasPendingException is unavailable).  All
     * failures are appStarted=false and print no success event. */
    HAPSIM_RUNTIME_ENTRY_OK,
    HAPSIM_RUNTIME_ENTRY_PRELOAD_MISSING,
    HAPSIM_RUNTIME_ENTRY_PRELOAD_INVALID,
    HAPSIM_RUNTIME_ENTRY_PRELOAD_FAILED,
    HAPSIM_RUNTIME_ENTRY_RECORD_MISSING,
    HAPSIM_RUNTIME_ENTRY_MODULE_FAILED,
    /* P8-E kit mocks.  MOCKS_MISSING/INVALID mean the mocks abc itself is
     * unusable; MOCKS_FAILED means registration or pre-execution of the two
     * mock records failed (missing JSNApi symbol, helper absent, wrong
     * bundle/module, or a thrown mock record).  All happen before the entry
     * record, so bootstrapOnly stays false. */
    HAPSIM_RUNTIME_ENTRY_MOCKS_MISSING,
    HAPSIM_RUNTIME_ENTRY_MOCKS_INVALID,
    HAPSIM_RUNTIME_ENTRY_MOCKS_FAILED,
    /* P8-E chain.  The entry record ran, but the driver's step protocol
     * failed: missing step function, invalid reply, sibling record execution
     * failure, typed event/nav red, or a cap.  bootstrapOnly stays false:
     * entry mode is not a bootstrap. */
    HAPSIM_RUNTIME_ENTRY_CHAIN_FAILED
} HapsimRuntimeResult;

/* Returns a HapsimRuntimeResult.  Diagnostics go to stderr; stdout is the
 * engine's machine-readable event stream. */
HapsimRuntimeResult hapsim_runtime_start(const HapsimRuntimeConfig *config);

/* True when the result means main() actually began (bootstrapOnly). */
int hapsim_runtime_started(HapsimRuntimeResult result);

#endif /* HAPSIM_RUNTIME_SHIM_H */
