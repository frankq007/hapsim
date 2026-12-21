/*
 * hapsim bootstrap (P3): the first ArkTS program the engine runs.
 *
 * P3 scope: install the in-process SystemAbility registry (SamgrHost) and 53
 * fake SAs, then query every one to prove the table is consistent.  Ability
 * dispatch, BundleDb and WindowHost arrive in P4/P5.
 *
 * Plain JS on purpose: es2abc 1.1 accepts it and the image runtime only needs
 * `print` (no NAPI module is registered yet).
 */
(function () {
    "use strict";

    var SA_TABLE = [
        [1, "ability_manager"],
        [2, "bundle_manager"],
        [3, "window_manager"],
        [4, "display_manager"],
        [5, "input_manager"],
        [6, "accessibility_manager"],
        [7, "storage_manager"],
        [8, "power_manager"],
        [9, "battery_stats"],
        [10, "thermal_manager"],
        [11, "device_standby"],
        [12, "memory_manager"],
        [13, "process_manager"],
        [14, "app_manager"],
        [15, "package_manager"],
        [16, "account_manager"],
        [17, "distributed_account"],
        [18, "distributed_schedule"],
        [19, "distributed_device_manager"],
        [20, "device_profile"],
        [21, "net_manager"],
        [22, "telephony"],
        [23, "wifi"],
        [24, "bluetooth"],
        [25, "nfc"],
        [26, "location"],
        [27, "sensor"],
        [28, "vibrator"],
        [29, "audio_policy"],
        [30, "audio_manager"],
        [31, "camera"],
        [32, "media"],
        [33, "media_library"],
        [34, "player_framework"],
        [35, "recorder"],
        [36, "image_effect"],
        [37, "graphics"],
        [38, "render_service"],
        [39, "surface"],
        [40, "animation"],
        [41, "screensaver"],
        [42, "wallpaper"],
        [43, "notification"],
        [44, "common_event"],
        [45, "permission_manager"],
        [46, "privacy_manager"],
        [47, "hilog"],
        [48, "param"],
        [49, "time"],
        [50, "system_ability_manager"],
        [51, "bundle_framework"],
        [52, "hidumper"],
        [53, "samgr"]
    ];

    var registry = {};

    var samgr = {
        register: function (id, name, impl) {
            if (registry[id]) {
                throw new Error("SA " + id + " (" + name + ") registered twice");
            }
            registry[id] = {
                id: id,
                name: name,
                stub: impl ? false : true,
                impl: impl || null
            };
        },
        query: function (id) {
            return registry[id] || null;
        },
        list: function () {
            var out = [];
            for (var i = 0; i < SA_TABLE.length; i++) {
                out.push(registry[SA_TABLE[i][0]]);
            }
            return out;
        },
        count: function () {
            return SA_TABLE.length;
        }
    };

    var SamgrHost = {
        install: function () {
            globalThis.samgr = samgr;
            globalThis.__hapsim_samgr = samgr;
        }
    };

    var FakeSAs = {
        /* P3 stubs: every SA answers queryInterface; call() reports UNIMPL. */
        makeStub: function (id, name) {
            return {
                id: id,
                name: name,
                queryInterface: function (want) {
                    return want === name ? { asObject: function () { return null; } } : null;
                },
                call: function (method) {
                    return {
                        code: -1,
                        message: "UNIMPL " + name + "." + String(method || "")
                    };
                }
            };
        },
        install: function () {
            for (var i = 0; i < SA_TABLE.length; i++) {
                var id = SA_TABLE[i][0];
                var name = SA_TABLE[i][1];
                samgr.register(id, name, FakeSAs.makeStub(id, name));
            }
        }
    };

    SamgrHost.install();
    FakeSAs.install();

    print("HAPSIM-BOOTSTRAP-OK sas=" + samgr.count());

    var queried = 0;
    for (var i = 0; i < SA_TABLE.length; i++) {
        var id = SA_TABLE[i][0];
        var sa = samgr.query(id);
        if (!sa || sa.name !== SA_TABLE[i][1]) {
            throw new Error("SA " + id + " query mismatch");
        }
        var res = sa.impl.call("probe");
        if (res.code !== -1 || res.message.indexOf("UNIMPL") !== 0) {
            throw new Error("SA " + id + " stub did not report UNIMPL");
        }
        queried++;
    }
    print("HAPSIM-SA-QUERY-OK count=" + queried);
    print("HAPSIM-BOOTSTRAP-DONE");
})();
