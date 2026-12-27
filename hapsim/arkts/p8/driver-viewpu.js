/*
 * P8-D gate driver for the committed ViewPU fixture (tools/apps/viewpu).
 *
 * Like driver-complex.js this is only a shell: the shared facade comes from
 * arkts/facade/facade.js.  `lifecycle: true` is what makes the facade call
 * the page's aboutToAppear before the first frame and expose teardown (which
 * calls aboutToDisappear/aboutToBeDeleted); the production preload.js does not
 * opt in, because the complex Index's aboutToAppear needs hilog/setTimeout.
 *
 * The driver uses only the fixture page's real compiled setters and methods.
 * The gate parses the HAPSIM-VIEW-TREE frames and the lifecycle line.  The
 * extra ROWIDS / FOREACH lines are gate observations of node identity: each
 * row's compiled `.id('v_row_<key>')` is resolved back to its elmtId through
 * the facade, so the gate can assert that a keyed survivor keeps its node and
 * a removed key is gone (elmtId -1).
 */
(function () {
    /* The gate rebuilds this same shell with the literal true for the
     * update-fact run; the operations and the lifecycle option are identical.
     * A direct build keeps the production-shaped default (off). */
    var TRACE_UPDATES = false; /* P8_TRACE_UPDATES */
    var facade = hapsimFacadeInstall("p8", {
        drive: drive,
        lifecycle: true,
        updates: TRACE_UPDATES
    });
    function rowIds(label, keys) {
        var parts = [];
        for (var i = 0; i < keys.length; i++) {
            parts.push(keys[i] + ":" +
                facade.elmtIdForAppId("v_row_" + keys[i]));
        }
        print("HAPSIM-P8-VIEWPU-ROWIDS step=" + label +
            " ids=" + (parts.length === 0 ? "-" : parts.join(",")));
    }
    function drive(instance, flush, teardown) {
        print("HAPSIM-P8-VIEWPU-FOREACH elmtId=" +
            facade.elmtIdOfType("ForEach"));
        rowIds("initial", ["one", "two", "three"]);

        /* frame 2: if/else branch switch (Text branch -> Button branch). */
        instance.show = false;
        flush();

        /* frame 3: @Link update.  CHILD/LINK read the same parent backing
         * property through SynchedPropertySimpleTwoWayPU. */
        instance.value = 5;
        flush();

        /* frame 4: @Prop update.  The parent's Child elmtId update function
         * calls updateStateVarsOfChildByElmtId -> child.updateStateVars. */
        instance.label = 'beta';
        flush();

        /* frame 5: ForEach add (keyed: survivors keep their nodes). */
        instance.rows = instance.rows.concat(['four']);
        flush();
        rowIds("add", ["one", "two", "three", "four"]);

        /* frame 6: ForEach remove (keyed: three/four are deleted). */
        instance.rows = instance.rows.slice(0, 2);
        flush();
        rowIds("remove", ["one", "two", "three", "four"]);

        /* frame 7: ForEach reorder.  three was removed above, so this is a
         * reorder of the two survivors plus a re-add at the front; one/two
         * must keep their elmtIds and the tree order must be exactly
         * three, one, two. */
        instance.rows = ['three', 'one', 'two'];
        flush();
        rowIds("reorder", ["three", "one", "two"]);

        /* lifecycle: the facade's teardown calls the page's compiled
         * aboutToDisappear; `disappeared` is a plain field set there. */
        teardown();
        print("HAPSIM-P8-LIFECYCLE aboutToAppear=" + instance.phase +
            " aboutToDisappear=" + (instance.disappeared ? "1" : "0"));
    }
})();
