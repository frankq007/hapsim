/*
 * P8-D gate driver for the committed P6 complex app (pages/Index).
 *
 * This file is a *shell*, not a second facade: arkts/p8/build.sh concatenates
 * arkts/facade/facade.js ahead of it exactly like the production preload.js.
 * It only adds an `options.drive` callback, so the driver is not a global and
 * the production path stays byte-for-byte the same.
 *
 * The driver uses the page's real compiled setters (@State count/items) and
 * flush() after each change.  The gate parses the HAPSIM-VIEW-TREE frames; the
 * driver asserts nothing itself.
 *
 * It deliberately does not touch aboutToAppear/onClick: the committed Index's
 * aboutToAppear imports hilog and calls setTimeout, which this host facade
 * cannot provide (docs/P8-FACADE-GAP §11).  Lifecycle is exercised on the
 * committed ViewPU fixture instead.
 */
(function () {
    function drive(instance, flush) {
        /* frame 2: one real @State change through the compiled setter. */
        instance.count = 1;
        flush();

        /* frame 3: ForEach array add. */
        instance.items = instance.items.concat(['foxtrot']);
        flush();

        /* frame 4: ForEach array remove. */
        instance.items = instance.items.slice(0, 4);
        flush();
    }
    hapsimFacadeInstall("p8", { drive: drive });
})();
