/*
 * P8-F components-app driver (gate-only shell).
 *
 * arkts/p8/build.sh concatenates arkts/facade/facade.js ahead of this file
 * exactly like the production preload.js, so there is no second facade.  It
 * installs the facade in P8 mode and defines globalThis.__hapsimP8Step, which
 * the engine's chain loop calls until it returns "done" (the same protocol as
 * driver-chain.js).
 *
 * The committed HAP is com.hapsim.p6components / entry: its Index record is
 * the home page (Grid + ForEach over 60 cells + Image + a real pushUrl) and
 * its Detail record is a Swiper with two slides.  The driver proves the
 * facade's model of those components from the actual compiled records:
 *
 *   01-home-initial  first frame; asserts title/state/open/image, the Grid
 *                    node, the exact 60 GridItem cells under its ForEach, and
 *                    that every cell Text recorded TextAlign.Center (read
 *                    back from the node, the facade records attributes inert)
 *   02-detail        tap cmp_home_open through the compiled handler (mock
 *                    hilog + router), execute the real Detail record on the
 *                    same VM, assert Swiper + its two FlexAlign.Center slides
 *   03-home-back     tap cmp_detail_back (real router.back), restore the page
 *                    below and prove the home tree is byte-identical
 *
 * Failures are typed: a COMPONENTS-ASSERT-FAIL line plus an "error:<token>"
 * reply, which the engine prints as HAPSIM-P8-CHAIN-FAIL reason=<token>.
 *
 * The components app has no Toggle and no List; this driver never requires
 * them.  Nothing here is a second implementation: taps run the compiled
 * handlers unchanged and snapshots are facade.flush() output.
 */
(function () {
    var facade = hapsimFacadeInstall("p8");
    var TextAlignGlobal = globalThis.TextAlign;
    var ImageFitGlobal = globalThis.ImageFit;
    var FlexAlignGlobal = globalThis.FlexAlign;

    /* The committed components HAP's sibling record key (see tools/apps/
     * components: main_pages pages/Detail; the archive keys records with the
     * ampersand form, like the complex app). */
    var DETAIL_OHM = "@bundle:&entry/src/main/ets/pages/Detail&";

    var CELLS = 60;
    var stepNo = 0;
    var homeProjection = null;

    function sanitize(value) {
        return String(value)
            .replace(/[\r\n\t]/g, " ")
            .replace(/"/g, "'");
    }
    function assertFail(label, reason, detail) {
        print("HAPSIM-P8-COMPONENTS-ASSERT-FAIL step=" + label +
            " reason=" + reason +
            (detail === undefined ? "" : " detail=" + sanitize(detail)));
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
        return nodes;
    }
    function projection(nodes) {
        var rows = [];
        for (var i = 0; i < nodes.length; i++) {
            var node = nodes[i];
            var id = node.id === undefined ? "-" : node.id;
            if (id === "-") {
                continue;
            }
            var text = node.text === undefined ? "" : node.text;
            rows.push(id + "|" + node.type + "|" + text);
        }
        return rows;
    }
    function sameRows(a, b) {
        if (a.length !== b.length) {
            return false;
        }
        for (var i = 0; i < a.length; i++) {
            if (a[i] !== b[i]) {
                return false;
            }
        }
        return true;
    }
    function findById(nodes, id) {
        for (var i = 0; i < nodes.length; i++) {
            if (nodes[i].id === id) {
                return nodes[i];
            }
        }
        return undefined;
    }
    function countDescendants(node, type) {
        var found = 0;
        for (var i = 0; i < node.children.length; i++) {
            if (node.children[i].type === type) {
                found += 1;
            }
            found += countDescendants(node.children[i], type);
        }
        return found;
    }
    function checkHome(label, nodes) {
        var title = findById(nodes, "cmp_home_title");
        if (title === undefined || title.type !== "Text" ||
                title.text !== "P6 COMPONENTS HOME") {
            assertFail(label, "home-title");
            return "error:home-title";
        }
        var state = findById(nodes, "cmp_home_state");
        if (state === undefined || state.type !== "Text" ||
                state.text !== "CMP-STATE: ready") {
            assertFail(label, "home-state");
            return "error:home-state";
        }
        var open = findById(nodes, "cmp_home_open");
        if (open === undefined || open.type !== "Button" ||
                open.text !== "OPEN DETAIL") {
            assertFail(label, "home-open");
            return "error:home-open";
        }
        var image = findById(nodes, "cmp_home_image");
        if (image === undefined || image.type !== "Image") {
            assertFail(label, "home-image");
            return "error:home-image";
        }
        if (image.width !== 56 || image.height !== 56 ||
                ImageFitGlobal === undefined ||
                image.objectFit !== ImageFitGlobal.Contain) {
            assertFail(label, "image-attrs",
                "w=" + image.width + " h=" + image.height +
                " fit=" + image.objectFit);
            return "error:image-attrs";
        }
        var grid = findById(nodes, "cmp_grid");
        if (grid === undefined || grid.type !== "Grid") {
            assertFail(label, "grid-missing");
            return "error:grid-missing";
        }
        /* The compiled record nests Grid > ForEach > GridItem > Text, so the
         * cell count is the number of GridItem descendants of the Grid. */
        var cells = countDescendants(grid, "GridItem");
        if (cells !== CELLS) {
            assertFail(label, "cell-count", "cells=" + cells +
                " want=" + CELLS);
            return "error:cell-count";
        }
        if (TextAlignGlobal === undefined ||
                TextAlignGlobal.Center === undefined) {
            assertFail(label, "textalign-global");
            return "error:textalign-global";
        }
        var seen = 0;
        for (var n = 0; n < CELLS; n++) {
            var cell = findById(nodes, "cmp_cell_" + n);
            if (cell === undefined || cell.type !== "Text" ||
                    cell.text !== "CMP-CELL-" + n) {
                assertFail(label, "cell-node", "n=" + n);
                return "error:cell-node";
            }
            if (cell.textAlign !== TextAlignGlobal.Center) {
                assertFail(label, "textalign", "n=" + n +
                    " value=" + cell.textAlign);
                return "error:textalign";
            }
            seen += 1;
        }
        if (seen !== CELLS) {
            assertFail(label, "cell-seen", "seen=" + seen);
            return "error:cell-seen";
        }
        if (grid.columnsTemplate !== "1fr 1fr 1fr" ||
                grid.columnsGap !== 6 || grid.rowsGap !== 6 ||
                grid.layoutWeight !== 1) {
            assertFail(label, "grid-attrs",
                "columns=" + grid.columnsTemplate + " cgap=" + grid.columnsGap +
                " rgap=" + grid.rowsGap + " weight=" + grid.layoutWeight);
            return "error:grid-attrs";
        }
        print("HAPSIM-P8-COMPONENTS-HOME step=" + label + " n=" + nodes.length +
            " grid=1 cells=" + cells + " textalign=" +
            TextAlignGlobal.Center + " image=1 appStarted=false");
        return null;
    }
    function checkDetail(label, nodes) {
        var title = findById(nodes, "cmp_detail_title");
        if (title === undefined || title.type !== "Text" ||
                title.text !== "CMP DETAIL") {
            assertFail(label, "detail-title");
            return "error:detail-title";
        }
        var note = findById(nodes, "cmp_detail_note");
        if (note === undefined || note.type !== "Text" ||
                note.text !== "CMP-DETAIL: swiper") {
            assertFail(label, "detail-note");
            return "error:detail-note";
        }
        var swiper = findById(nodes, "cmp_swiper");
        if (swiper === undefined || swiper.type !== "Swiper") {
            assertFail(label, "swiper-missing");
            return "error:swiper-missing";
        }
        if (swiper.index !== 0 || swiper.autoPlay !== false ||
                swiper.loop !== false || swiper.indicator !== true) {
            assertFail(label, "swiper-attrs",
                "index=" + swiper.index + " autoPlay=" + swiper.autoPlay +
                " loop=" + swiper.loop + " indicator=" + swiper.indicator);
            return "error:swiper-attrs";
        }
        var slide0 = findById(nodes, "cmp_slide_0");
        var slide1 = findById(nodes, "cmp_slide_1");
        if (slide0 === undefined || slide0.type !== "Text" ||
                slide0.text !== "CMP-SLIDE-ONE" ||
                slide1 === undefined || slide1.type !== "Text" ||
                slide1.text !== "CMP-SLIDE-TWO") {
            assertFail(label, "swiper-slides");
            return "error:swiper-slides";
        }
        if (FlexAlignGlobal === undefined ||
                FlexAlignGlobal.Center === undefined) {
            assertFail(label, "flexalign-global");
            return "error:flexalign-global";
        }
        var slides = 0;
        for (var i = 0; i < swiper.children.length; i++) {
            var child = swiper.children[i];
            if (child.type !== "Column" ||
                    child.justifyContent !== FlexAlignGlobal.Center) {
                assertFail(label, "slide-justify", "i=" + i +
                    " type=" + child.type + " justify=" + child.justifyContent);
                return "error:slide-justify";
            }
            slides += 1;
        }
        if (slides !== 2) {
            assertFail(label, "slide-count", "slides=" + slides);
            return "error:slide-count";
        }
        print("HAPSIM-P8-COMPONENTS-DETAIL step=" + label + " n=" +
            nodes.length + " swiper=1 slides=" + slides + " justify=" +
            FlexAlignGlobal.Center + " appStarted=false");
        return null;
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
        switch (stepNo) {
            case 1: {
                /* The entry record already ran with lifecycle OFF.  Turn it
                 * on here so Detail's own aboutToAppear (hilog) runs when the
                 * engine executes that sibling record, exactly like the
                 * complex chain does. */
                facade.setPageLifecycle(true);
                var home = snapshot("01-home-initial", "Index");
                homeProjection = projection(home);
                return checkHome("01-home-initial", home) || "ok";
            }
            case 2: {
                var tapped = tapAppId("cmp_home_open");
                var tapErr = tapError("02-detail", tapped);
                if (tapErr !== null) {
                    return tapErr;
                }
                var pushErr = expectPush("02-detail", "pages/Detail");
                if (pushErr !== null) {
                    return pushErr;
                }
                facade.pageBegin();
                return "nav:push:" + DETAIL_OHM;
            }
            case 3: {
                var detail = snapshot("02-detail", "Detail");
                return checkDetail("02-detail", detail) || "ok";
            }
            case 4: {
                var backTap = tapAppId("cmp_detail_back");
                var backTapErr = tapError("03-home-back", backTap);
                if (backTapErr !== null) {
                    return backTapErr;
                }
                var backErr = expectBack("03-home-back");
                if (backErr !== null) {
                    return backErr;
                }
                facade.pageBack();
                var homeBack = snapshot("03-home-back", "Index");
                var restored = sameRows(homeProjection !== null
                    ? homeProjection : [], projection(homeBack));
                if (!restored) {
                    assertFail("03-home-back", "home-not-restored");
                    return "error:home-not-restored";
                }
                print("HAPSIM-P8-COMPONENTS-BACK step=03-home-back n=" +
                    homeBack.length + " restored=1 appStarted=false");
                return "ok";
            }
            default:
                return "done";
        }
    };
})();
