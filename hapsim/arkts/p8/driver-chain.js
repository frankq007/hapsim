/*
 * P8-E interaction-chain driver (gate-only shell).
 *
 * arkts/p8/build.sh concatenates arkts/facade/facade.js ahead of this file
 * exactly like the production preload.js, so there is no second facade.  It
 * installs the facade in P8 mode and defines
 * globalThis.__hapsimP8Step, which the engine's chain loop calls until it
 * returns "done".
 *
 * Step protocol (native only executes the sibling records):
 *   "ok"               keep calling
 *   "nav:push:<ohm>"   execute this module record on the same VM, then call
 *                      again; the facade's pageBegin already saved the page
 *                      below and opened a fresh root for the new page
 *   "error:<token>"    typed chain red; native prints the exact token line
 *   "done"             chain complete
 *
 * The seven steps are the P7-B six-step chain (docs/P7-B-NOTES.md §1.1) with
 * P6's 02-home-tap inserted after 01-home-initial.  All taps go through the
 * compiled handlers the facade recorded per elmtId; the router mock carries
 * the params, so Detail's own aboutToAppear reads the real item.
 *
 * The negative drills rebuild this same source with the NEGATIVE literal
 * flipped by the gate.  "event-missing" taps a text node that has no handler;
 * "event-import-missing" removes the kit registration marker before tapping a
 * real handler, whose first kit call then throws.
 *
 * Snapshots are HAPSIM-P8-CHAIN-BEGIN/NODE/END blocks.  Each NODE carries the
 * inspector id when the page set one, the component type and the text, which
 * is what the gate projects to the P6 canonical id|type|text sequence.
 *
 * List scroll is honest "full build + offset": every row stays built and the
 * List node's offset changes.  It is not virtualization and the SCROLL line
 * says so.
 */
(function () {
    var facade = hapsimFacadeInstall("p8");
    var NEGATIVE = "none"; /* P8_CHAIN_NEGATIVE */

    /* The committed HAP's sibling record keys (tools/apps/complex).  The
     * ampersand record names are verbatim: the archive keys them that way. */
    var DETAIL_OHM = "@bundle:&entry/src/main/ets/pages/Detail&";
    var SETTINGS_OHM = "@bundle:&entry/src/main/ets/pages/Settings&";

    var stepNo = 0;
    var scrollBuilt = -1;

    function sanitize(value) {
        return String(value)
            .replace(/[\r\n\t]/g, " ")
            .replace(/"/g, "'");
    }
    function stepFail(label, reason, detail) {
        print("HAPSIM-P8-CHAIN-STEP-FAIL step=" + label + " reason=" + reason +
            (detail === undefined ? "" : " detail=" + sanitize(detail)));
    }
    function snapshot(label, app) {
        var nodes = facade.flush();
        print("HAPSIM-P8-CHAIN-BEGIN step=" + label + " app=" + app +
            " appStarted=false");
        for (var i = 0; i < nodes.length; i++) {
            var node = nodes[i];
            var id = node.id === undefined ? "-" : node.id;
            var text = node.text === undefined ? "" : node.text;
            print("HAPSIM-P8-CHAIN-NODE step=" + label + " i=" + i +
                " id=" + sanitize(id) + " type=" + node.type +
                " text=\"" + sanitize(text) + "\"");
        }
        print("HAPSIM-P8-CHAIN-END step=" + label + " n=" + nodes.length +
            " appStarted=false");
    }
    function navEvent() {
        var s = globalThis.__hapsimP8Router;
        return s !== undefined && s.nav !== null && s.nav !== undefined
            ? s.nav : null;
    }
    function clearNav() {
        var s = globalThis.__hapsimP8Router;
        if (s !== undefined) {
            s.nav = null;
        }
    }
    function tapAppId(appId) {
        var elmtId = facade.elmtIdForAppId(appId);
        if (elmtId < 0) {
            return "no-node";
        }
        return facade.tap(elmtId);
    }
    /* Map a facade tap result to a typed driver error, or null on success. */
    function tapError(label, result) {
        if (result === "ok") {
            return null;
        }
        if (result === "missing") {
            stepFail(label, "event-missing", "no-handler");
            return "error:event-missing";
        }
        if (result.indexOf("import-missing:") === 0) {
            stepFail(label, "event-import-missing", result);
            return "error:event-import-missing";
        }
        stepFail(label, "event-failed", result);
        return "error:event-failed";
    }
    function expectPush(label, url) {
        var nav = navEvent();
        if (nav === null || nav.kind !== "pushUrl" || nav.url !== url) {
            stepFail(label, "nav-missing",
                nav === null ? "no-nav" : nav.kind + ":" + nav.url);
            return "error:nav-missing";
        }
        clearNav();
        return null;
    }
    function expectBack(label) {
        var nav = navEvent();
        if (nav === null || nav.kind !== "back") {
            stepFail(label, "nav-missing",
                nav === null ? "no-nav" : nav.kind + ":" + nav.url);
            return "error:nav-missing";
        }
        clearNav();
        return null;
    }

    globalThis.__hapsimP8Step = function () {
        stepNo += 1;
        if (NEGATIVE === "event-missing" && stepNo === 3) {
            var missing = tapAppId("p6_home_title");
            return tapError("03-detail", missing);
        }
        if (NEGATIVE === "event-import-missing" && stepNo === 3) {
            /* Simulate the kit shim not being registered at call time: the
             * compiled handler's first hilog call throws, and the facade
             * classifies the failure as an unresolved kit import. */
            globalThis.__hapsimKitMocks = undefined;
            var unregistered = tapAppId("p6_item_0");
            return tapError("03-detail", unregistered);
        }
        switch (stepNo) {
            case 1:
                /* The entry record already ran with lifecycle OFF: Index's
                 * aboutToAppear imports hilog and calls setTimeout, which this
                 * host facade cannot provide (docs/P8-FACADE-GAP §11).  From
                 * here on, sibling records run their own aboutToAppear, which
                 * is where Detail reads router.getParams(). */
                facade.setPageLifecycle(true);
                snapshot("01-home-initial", "Index");
                return "ok";
            case 2: {
                /* The P6 short script tapped the counter before opening
                 * Detail; this step makes the chain's home state match the
                 * canonical 02-home-tap and 04-home-return trees. */
                var homeTap = tapAppId("p6_home_tap");
                var homeTapErr = tapError("02-home-tap", homeTap);
                if (homeTapErr !== null) {
                    return homeTapErr;
                }
                snapshot("02-home-tap", "Index");
                return "ok";
            }
            case 3: {
                var tapped = tapAppId("p6_item_0");
                var tapErr = tapError("03-detail", tapped);
                if (tapErr !== null) {
                    return tapErr;
                }
                var pushErr = expectPush("03-detail", "pages/Detail");
                if (pushErr !== null) {
                    return pushErr;
                }
                facade.pageBegin();
                return "nav:push:" + DETAIL_OHM;
            }
            case 4:
                snapshot("03-detail", "Detail");
                return "ok";
            case 5: {
                var backTap = tapAppId("p6_detail_back");
                var backTapErr = tapError("04-home-back", backTap);
                if (backTapErr !== null) {
                    return backTapErr;
                }
                var backErr = expectBack("04-home-back");
                if (backErr !== null) {
                    return backErr;
                }
                facade.pageBack();
                snapshot("04-home-back", "Index");
                return "ok";
            }
            case 6: {
                var settingsTap = tapAppId("p6_home_settings");
                var settingsTapErr = tapError("05-settings", settingsTap);
                if (settingsTapErr !== null) {
                    return settingsTapErr;
                }
                var settingsPush =
                    expectPush("05-settings", "pages/Settings");
                if (settingsPush !== null) {
                    return settingsPush;
                }
                facade.pageBegin();
                return "nav:push:" + SETTINGS_OHM;
            }
            case 7:
                snapshot("05-settings", "Settings");
                return "ok";
            case 8: {
                var toggleTap = tapAppId("p6_settings_toggle");
                var toggleErr = tapError("06-settings-toggle", toggleTap);
                if (toggleErr !== null) {
                    return toggleErr;
                }
                snapshot("06-settings-toggle", "Settings");
                return "ok";
            }
            case 9:
                scrollBuilt = facade.scrollList("p6_settings_rows", 13);
                if (scrollBuilt < 0) {
                    stepFail("07-settings-scrolled", "scroll-target-missing",
                        "p6_settings_rows");
                    return "error:scroll-target-missing";
                }
                print("HAPSIM-P8-CHAIN-SCROLL app=p6_settings_rows offset=13" +
                    " built=" + scrollBuilt +
                    " mode=full-build-offset virtualization=none" +
                    " appStarted=false");
                snapshot("07-settings-scrolled", "Settings");
                return "ok";
            default:
                return "done";
        }
    };
})();
