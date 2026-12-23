/*
 * P5-D0 minimal page: the decorator-free equivalent of
 *
 *   @Component
 *   struct Hello {
 *     build() {
 *       Column() { Text("hello") }
 *     }
 *   }
 *
 * es2abc (the only compiler this workspace has) rejects decorator syntax
 * outright:
 *
 *   $ es2abc --module --merge-abc --record-name com/hapsim/Hello hello.js
 *   SyntaxError: Decorators are not valid here. [hello.js:1:1]
 *
 * So this is the hand-written form the ArkUI compiler would have generated: a
 * ViewPU subclass whose build() runs observeComponentCreation2 with the
 * Column/Text component builders.  The facade in arkts/bootstrap/bootstrap.js
 * supplies those globals.  Nothing is faked: the same es2abc compiles it.
 *
 * Two runtime facts force the shape below (P5-D0 findings):
 *   1. The 1.1 JSNApi VM executes exactly one abc (a second
 *      ExecuteModuleBufferSecure fails with a pending exception), so the page
 *      cannot be a separate abc executed after the bootstrap.  build.sh merges
 *      this file into the same module record as bootstrap.js.
 *   2. Because the facade globals are installed by the bootstrap's main()
 *      after the module record is instantiated, a top-level
 *      `class Hello extends ViewPU` would throw during instantiation.  The
 *      class is therefore created inside arkuiRender(), on the call that
 *      happens after main() has installed the facade.
 *
 * arkts/page/README.md records both deviations; arkts/page/build.sh produces
 * the merged abc and verifies the record's exports.
 */
export function arkuiRender() {
    class Hello extends ViewPU {
        constructor(parent, params, __localStorage, elmtId) {
            super(parent, __localStorage, elmtId === undefined ? -1 : elmtId);
        }

        initialRender() {
            this.observeComponentCreation2(function (elmtId, isInitialRender) {
                Column.create();
                Text.create("hello");
                Text.pop();
                Column.pop();
            }, Column);
        }
    }

    var view = new Hello(null, {}, undefined, -1);
    view.initialRender();
    return globalThis.__hapsim_arkui.flush();
}
