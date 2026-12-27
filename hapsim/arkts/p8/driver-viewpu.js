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
 * The gate parses the HAPSIM-VIEW-TREE frames and the lifecycle line.
 */
(function () {
    /* The gate rebuilds this same shell with the literal true for the
     * update-fact run; the operations and the lifecycle option are identical.
     * A direct build keeps the production-shaped default (off). */
    var TRACE_UPDATES = false; /* P8_TRACE_UPDATES */
    function drive(instance, flush, teardown) {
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

        /* frame 5: ForEach add. */
        instance.rows = instance.rows.concat(['four']);
        flush();

        /* frame 6: ForEach remove. */
        instance.rows = instance.rows.slice(0, 2);
        flush();

        /* lifecycle: the facade's teardown calls the page's compiled
         * aboutToDisappear; `disappeared` is a plain field set there. */
        teardown();
        print("HAPSIM-P8-LIFECYCLE aboutToAppear=" + instance.phase +
            " aboutToDisappear=" + (instance.disappeared ? "1" : "0"));
    }
    hapsimFacadeInstall("p8", {
        drive: drive,
        lifecycle: true,
        updates: TRACE_UPDATES
    });
})();
