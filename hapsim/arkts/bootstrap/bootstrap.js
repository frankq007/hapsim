/*
 * hapsim bootstrap (P3): the first ArkTS program the engine runs.
 *
 * P3 scope: install the in-process SystemAbility registry (SamgrHost), register
 * the SAs, then query them to prove the table is consistent.  Ability dispatch,
 * BundleDb and WindowHost arrive in P4/P5.
 *
 * Two SAs are hand-written because P3's bootstrap genuinely needs them to have
 * a stable identity: AbilityManager (180) and BundleManager (401).  Everything
 * else is an explicit stub.  The registry's per-SA `stub` flag is passed in by
 * the registrar, never derived from "impl is non-empty"; a stub may carry an
 * impl object while still being a stub.
 *
 * Plain JS on purpose: es2abc 1.1 accepts it and the image runtime only needs
 * `print` (no NAPI module is registered yet).
 */
(function () {
    "use strict";

    /*
     * Ids verified against the bundled OpenHarmony source:
     *   foundation/systemabilitymgr/samgr/interfaces/innerkits/samgr_proxy/
     *     include/system_ability_definition.h
     *     ABILITY_MGR_SERVICE_ID            = 180  (line 40)
     *     BUNDLE_MGR_SERVICE_SYS_ABILITY_ID = 401  (line 54)
     * Interface descriptors:
     *   foundation/ability/ability_runtime/interfaces/inner_api/ability_manager/
     *     include/ability_manager_interface.h:115  ohos.aafwk.AbilityManager
     *   foundation/bundlemanager/bundle_framework/interfaces/inner_api/
     *     appexecfwk_core/include/bundlemgr/bundle_mgr_interface.h:78
     *     ohos.appexecfwk.BundleMgr
     *
     * Entry layout: [id, name, stub].
     * The real SAs carry their OpenHarmony id.  The stub entries carry
     * placeholder ids (1..53 as before) because those SAs are not implemented;
     * the id is not a claim that the real SA lives at that id.  The table stays
     * 53 entries: 2 real + 51 stubs.
     */
    var SA_TABLE = [
        /* Real, hand-written SAs. */
        [180, "ability_manager", false],
        [401, "bundle_manager", false],

        /* Stubs; placeholder ids, all reported stub:true. */
        [3, "window_manager", true],
        [4, "display_manager", true],
        [5, "input_manager", true],
        [6, "accessibility_manager", true],
        [7, "storage_manager", true],
        [8, "power_manager", true],
        [9, "battery_stats", true],
        [10, "thermal_manager", true],
        [11, "device_standby", true],
        [12, "memory_manager", true],
        [13, "process_manager", true],
        [14, "app_manager", true],
        [15, "package_manager", true],
        [16, "account_manager", true],
        [17, "distributed_account", true],
        [18, "distributed_schedule", true],
        [19, "distributed_device_manager", true],
        [20, "device_profile", true],
        [21, "net_manager", true],
        [22, "telephony", true],
        [23, "wifi", true],
        [24, "bluetooth", true],
        [25, "nfc", true],
        [26, "location", true],
        [27, "sensor", true],
        [28, "vibrator", true],
        [29, "audio_policy", true],
        [30, "audio_manager", true],
        [31, "camera", true],
        [32, "media", true],
        [33, "media_library", true],
        [34, "player_framework", true],
        [35, "recorder", true],
        [36, "image_effect", true],
        [37, "graphics", true],
        [38, "render_service", true],
        [39, "surface", true],
        [40, "animation", true],
        [41, "screensaver", true],
        [42, "wallpaper", true],
        [43, "notification", true],
        [44, "common_event", true],
        [45, "permission_manager", true],
        [46, "privacy_manager", true],
        [47, "hilog", true],
        [48, "param", true],
        [49, "time", true],
        [50, "system_ability_manager", true],
        [51, "bundle_framework", true],
        [52, "hidumper", true],
        [53, "samgr", true]
    ];

    var registry = {};

    /* Uniform "not implemented" result.  code -1 is the only UNIMPL marker;
     * code 0 means the method was handled.  Both real and stub SAs use it. */
    function unimplemented(name, method) {
        return {
            code: -1,
            message: "UNIMPL " + name + "." + String(method || "")
        };
    }

    var samgr = {
        /*
         * `stub` is mandatory and must be a boolean.  This is the single source
         * of truth for the per-SA flag: a non-empty impl is allowed to be a
         * stub (every stub here has one), so presence of an impl says nothing.
         */
        register: function (id, name, impl, stub) {
            if (typeof stub !== "boolean") {
                throw new Error("SA " + id + " (" + name + ") must declare stub:true|false");
            }
            if (registry[id]) {
                throw new Error("SA " + id + " (" + name + ") registered twice");
            }
            if (!impl || typeof impl.call !== "function" ||
                typeof impl.queryInterface !== "function") {
                throw new Error("SA " + id + " (" + name + ") has no usable impl");
            }
            registry[id] = {
                id: id,
                name: name,
                stub: stub,
                impl: impl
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
        },
        /* Derived from registry flags, not from whether impl is non-empty. */
        capabilities: function () {
            var real = 0;
            var stub = 0;
            for (var i = 0; i < SA_TABLE.length; i++) {
                var sa = registry[SA_TABLE[i][0]];
                if (!sa) {
                    continue;
                }
                if (sa.stub) {
                    stub++;
                } else {
                    real++;
                }
            }
            return { real: real, stub: stub };
        }
    };

    var SamgrHost = {
        install: function () {
            globalThis.samgr = samgr;
            globalThis.__hapsim_samgr = samgr;
        }
    };

    /*
     * Hand-written SAs.  Each answers queryInterface with its descriptor and
     * implements a handful of read-only methods that P3 can answer truthfully
     * (nothing is running, nothing is installed).  Every other method falls
     * through to UNIMPL individually.
     */
    function makeRealSA(id, name, descriptor, methods) {
        var impl = {
            id: id,
            name: name,
            stub: false,
            descriptor: descriptor,
            queryInterface: function (want) {
                if (want !== name && want !== descriptor) {
                    return null;
                }
                return {
                    id: id,
                    name: name,
                    descriptor: descriptor,
                    asObject: function () {
                        return impl;
                    }
                };
            },
            call: function (method, args) {
                var key = String(method || "");
                if (Object.prototype.hasOwnProperty.call(methods, key)) {
                    return methods[key](args || {});
                }
                return unimplemented(name, method);
            }
        };
        return impl;
    }

    var RealSAs = {
        abilityManager: function () {
            return makeRealSA(180, "ability_manager", "ohos.aafwk.AbilityManager", {
                GetName: function () {
                    return { code: 0, value: "ability_manager" };
                },
                GetSystemAbilityId: function () {
                    return { code: 0, value: 180 };
                },
                GetDescriptor: function () {
                    return { code: 0, value: "ohos.aafwk.AbilityManager" };
                },
                /* P4 adds real dispatch; today nothing is running. */
                GetAbilityRunningInfos: function () {
                    return { code: 0, value: [] };
                },
                IsAbilityRunning: function () {
                    return { code: 0, value: false };
                }
            });
        },
        bundleManager: function () {
            return makeRealSA(401, "bundle_manager", "ohos.appexecfwk.BundleMgr", {
                GetName: function () {
                    return { code: 0, value: "bundle_manager" };
                },
                GetSystemAbilityId: function () {
                    return { code: 0, value: 401 };
                },
                GetDescriptor: function () {
                    return { code: 0, value: "ohos.appexecfwk.BundleMgr" };
                },
                /* P4 installs bundles; today the store is empty. */
                GetAllBundleNames: function () {
                    return { code: 0, value: [] };
                },
                IsBundleInstalled: function () {
                    return { code: 0, value: false };
                }
            });
        }
    };

    var Stubs = {
        /* P3 stubs: queryInterface answers; call() reports UNIMPL per method. */
        make: function (id, name) {
            return {
                id: id,
                name: name,
                stub: true,
                queryInterface: function (want) {
                    return want === name ? { asObject: function () { return null; } } : null;
                },
                call: function (method) {
                    return unimplemented(name, method);
                }
            };
        }
    };

    SamgrHost.install();

    for (var i = 0; i < SA_TABLE.length; i++) {
        var id = SA_TABLE[i][0];
        var name = SA_TABLE[i][1];
        var isStub = SA_TABLE[i][2];
        var impl;
        if (isStub) {
            impl = Stubs.make(id, name);
        } else if (id === 180) {
            impl = RealSAs.abilityManager();
        } else if (id === 401) {
            impl = RealSAs.bundleManager();
        } else {
            throw new Error("SA " + id + " (" + name + ") is real but has no implementation");
        }
        samgr.register(id, name, impl, isStub);
    }

    print("HAPSIM-BOOTSTRAP-OK sas=" + samgr.count());

    /*
     * Selftest.  Every entry is checked against its declared flag, so no path
     * can report a stub as stub:false (or vice versa).
     */
    var queried = 0;
    var realFound = 0;
    var stubFound = 0;
    for (var j = 0; j < SA_TABLE.length; j++) {
        var wantId = SA_TABLE[j][0];
        var wantName = SA_TABLE[j][1];
        var wantStub = SA_TABLE[j][2];
        var sa = samgr.query(wantId);
        if (!sa || sa.name !== wantName) {
            throw new Error("SA " + wantId + " query mismatch");
        }
        if (typeof sa.stub !== "boolean" || sa.stub !== wantStub) {
            throw new Error("SA " + wantId + " stub flag disagrees with the table");
        }
        if (sa.stub) {
            stubFound++;
            var stubRes = sa.impl.call("probe");
            if (stubRes.code !== -1 || stubRes.message.indexOf("UNIMPL") !== 0) {
                throw new Error("SA " + wantId + " stub did not report UNIMPL");
            }
        } else {
            realFound++;
            /* An implemented method must be handled... */
            var nameRes = sa.impl.call("GetName");
            if (nameRes.code !== 0 || nameRes.value !== wantName) {
                throw new Error("SA " + wantId + " real GetName failed");
            }
            /* ...and an unknown one must still be UNIMPL per method. */
            var missRes = sa.impl.call("NoSuchMethod");
            if (missRes.code !== -1 || missRes.message.indexOf("UNIMPL") !== 0) {
                throw new Error("SA " + wantId + " real SA lied about NoSuchMethod");
            }
        }
        queried++;
    }

    var am = samgr.query(180);
    if (!am || am.name !== "ability_manager" || am.stub !== false ||
        am.impl.queryInterface("ability_manager") === null ||
        am.impl.queryInterface("ohos.aafwk.AbilityManager") === null) {
        throw new Error("ability_manager (180) is not a real, queryable SA");
    }
    var amRuns = am.impl.call("GetAbilityRunningInfos");
    if (amRuns.code !== 0 || amRuns.value.length !== 0) {
        throw new Error("ability_manager claimed abilities that are not running");
    }
    print("HAPSIM-SA-REAL-OK id=180 name=ability_manager");

    var bm = samgr.query(401);
    if (!bm || bm.name !== "bundle_manager" || bm.stub !== false ||
        bm.impl.queryInterface("bundle_manager") === null ||
        bm.impl.queryInterface("ohos.appexecfwk.BundleMgr") === null) {
        throw new Error("bundle_manager (401) is not a real, queryable SA");
    }
    var bmNames = bm.impl.call("GetAllBundleNames");
    if (bmNames.code !== 0 || bmNames.value.length !== 0) {
        throw new Error("bundle_manager claimed bundles that are not installed");
    }
    print("HAPSIM-SA-REAL-OK id=401 name=bundle_manager");

    var wm = samgr.query(3);
    if (!wm || wm.name !== "window_manager" || wm.stub !== true) {
        throw new Error("window_manager (3) is not reported as a stub");
    }
    print("HAPSIM-SA-STUB-OK id=3 name=window_manager");

    var caps = samgr.capabilities();
    if (caps.real !== realFound || caps.stub !== stubFound ||
        caps.real !== 2 || caps.stub !== SA_TABLE.length - 2) {
        throw new Error("capabilities disagree with the table");
    }
    print("HAPSIM-SA-CAPS real=" + caps.real + " stub=" + caps.stub);
    print("HAPSIM-SA-QUERY-OK count=" + queried);
    print("HAPSIM-BOOTSTRAP-DONE");
})();
