/*
 * P7-B fidelity page for the D1 facade (host engine).
 *
 * This is the decorator-free facade form of entry/src/main/ets/pages/
 * Fidelity.ets: the same Column(space=10, padding=20) with five Text nodes and
 * the same font sizes.  Both files describe the same minimal page; the app
 * copy is compiled by hvigor for real ACE, this copy is merged with
 * arkts/bootstrap/bootstrap.js by arkts/page/build.sh (HAPSIM_PAGE_SOURCE) and
 * executed by hapsim run --with-arkui --frame-out.
 *
 * Only Column and Text are used because that is the entire D1 facade surface.
 * Building this file does not make the facade support anything else.
 */

export function arkuiRender() {
    class Fidelity extends ViewPU {
        constructor(parent, params, __localStorage, elmtId) {
            super(parent, __localStorage, elmtId === undefined ? -1 : elmtId);
        }

        initialRender() {
            this.observeComponentCreation2(function (elmtId, isInitialRender) {
                Column.create({ space: 10, padding: 20 });
                Text.create("HAPSIM FIDELITY", { fontSize: 24 });
                Text.pop();
                Text.create("COLUMN TEXT ONLY", { fontSize: 16 });
                Text.pop();
                Text.create("ROW A", { fontSize: 14 });
                Text.pop();
                Text.create("ROW B", { fontSize: 14 });
                Text.pop();
                Text.create("TAIL MARK", { fontSize: 14 });
                Text.pop();
                Column.pop();
            }, Column);
        }
    }

    var view = new Fidelity(null, {}, undefined, -1);
    view.initialRender();
    return globalThis.__hapsim_arkui.flush();
}
