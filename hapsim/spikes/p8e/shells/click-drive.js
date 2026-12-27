/* P8-E spike drive: facade + invoke the REAL compiled onClick recorded by the
 * facade for one node id.  build.sh substitutes __P8E_TARGET__; the drive uses
 * only the facade's public return object, no second facade and no test-only
 * global. */
(function () {
    var TARGET = "__P8E_TARGET__";
    var H = globalThis.__p8eClick = {};
    function drive(instance, flush) {
        H.instance = instance;
        H.flush = flush;
        var nodes = H.api.collect();
        var target = null;
        for (var i = 0; i < nodes.length; i++) {
            if (nodes[i].id === TARGET) { target = nodes[i]; }
        }
        print('P8E-DRIVE targetId=' + TARGET +
              ' nodes=' + nodes.length +
              ' target=' + (target ? 'yes' : 'no') +
              ' click=' + (target ? typeof target.onClick : 'n/a'));
        if (target && typeof target.onClick === 'function') {
            try {
                var r = target.onClick();
                print('P8E-DRIVE click-returned r=' + (r && typeof r.then ? 'promise' : String(r)));
            } catch (e) {
                print('P8E-DRIVE click-threw name=' + (e && e.name) + ' message=' + (e && e.message));
            }
        }
        flush();
    }
    var api = hapsimFacadeInstall("p8", { drive: drive });
    H.api = api;
})();
