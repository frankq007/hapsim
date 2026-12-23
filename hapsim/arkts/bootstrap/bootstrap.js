/*
 * hapsim bootstrap (P3): the first ArkTS program the engine runs.
 *
 * P3 scope: install the in-process SystemAbility registry (SamgrHost), register
 * the SAs, then query them to prove the table is consistent.  Ability dispatch,
 * BundleDb and WindowHost arrive in P4/P5.
 *
 * Two SAs are hand-written because P3's bootstrap genuinely needs them to have
 * a stable identity: AbilityManager (180) and BundleManager (401).  They live
 * in this in-process registry only: the native samgr/ipc shims that would make
 * them framework-reachable are P5.  Everything else is an explicit stub.  The
 * registry's per-SA `stub` flag is passed in by the registrar, never derived
 * from "impl is non-empty"; a stub may carry an impl object while still being
 * a stub.
 *
 * Method names on the hand-written SAs are semantic shims for this registry,
 * not wire-compatible IPC method names (see makeRealSA).
 *
 * Plain JS on purpose: es2abc 1.1 accepts it and the image runtime only needs
 * `print` (no NAPI module is registered yet).
 *
 * P4 entry: this file is compiled as an ES module whose record is
 * `com/hapsim/Bootstrap`; launcher.conf's main_module/main_function resolve
 * to `export function main(args)` below.  `args` is the engine's Bootstrap
 * argv (Step 6) and is passed through untouched; P3's work does not depend on
 * it yet.
 */
export function main(args) {
    "use strict";
    if (!Array.isArray(args)) {
        throw new Error("Bootstrap.main expects a string[] argument");
    }

    /* P5-D0 page-execution switch.  The engine appends this exact token to the
     * Bootstrap argv only when launcher.conf carries an `arkui_page_abc` key
     * (i.e. the user passed --with-arkui).  With the switch off nothing below
     * runs: no globals are installed and no line is printed, so the default
     * output stays byte-for-byte identical. */
    var ARKUI_TOKEN = "--hapsim-arkui";
    var FRAME_TOKEN = "--hapsim-frame-size";
    var arkuiRequested = false;
    var frameSizeText = null;
    for (var ai = 0; ai < args.length; ai++) {
        if (args[ai] === ARKUI_TOKEN) {
            arkuiRequested = true;
        } else if (args[ai] === FRAME_TOKEN && ai + 1 < args.length) {
            /* P5-D1: the engine appends WxH after --hapsim-frame-size only
             * when --frame-out is set.  The facade needs it to lay out the
             * draw list; without it the page only builds a node tree. */
            frameSizeText = args[ai + 1];
            ai += 1;
        }
    }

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
     *
     * The two hand-written entries carry their real OpenHarmony ids (180, 401).
     * Stub entries use ids in the reserved simulation range 9000..9099; they are
     * NOT OpenHarmony ids and are disjoint from every constant in
     * system_ability_definition.h.  The table stays 53 entries:
     * 2 hand-written + 51 stubs.
     */
    var SA_TABLE = [
        /* Hand-written SAs (real OpenHarmony ids, registry-local). */
        [180, "ability_manager", false],
        [401, "bundle_manager", false],

        /* Stubs; ids in the reserved 9000..9099 range, all stub:true. */
        [9000, "window_manager", true],
        [9001, "display_manager", true],
        [9002, "input_manager", true],
        [9003, "accessibility_manager", true],
        [9004, "storage_manager", true],
        [9005, "power_manager", true],
        [9006, "battery_stats", true],
        [9007, "thermal_manager", true],
        [9008, "device_standby", true],
        [9009, "memory_manager", true],
        [9010, "process_manager", true],
        [9011, "app_manager", true],
        [9012, "package_manager", true],
        [9013, "account_manager", true],
        [9014, "distributed_account", true],
        [9015, "distributed_schedule", true],
        [9016, "distributed_device_manager", true],
        [9017, "device_profile", true],
        [9018, "net_manager", true],
        [9019, "telephony", true],
        [9020, "wifi", true],
        [9021, "bluetooth", true],
        [9022, "nfc", true],
        [9023, "location", true],
        [9024, "sensor", true],
        [9025, "vibrator", true],
        [9026, "audio_policy", true],
        [9027, "audio_manager", true],
        [9028, "camera", true],
        [9029, "media", true],
        [9030, "media_library", true],
        [9031, "player_framework", true],
        [9032, "recorder", true],
        [9033, "image_effect", true],
        [9034, "graphics", true],
        [9035, "render_service", true],
        [9036, "surface", true],
        [9037, "animation", true],
        [9038, "screensaver", true],
        [9039, "wallpaper", true],
        [9040, "notification", true],
        [9041, "common_event", true],
        [9042, "permission_manager", true],
        [9043, "privacy_manager", true],
        [9044, "hilog", true],
        [9045, "param", true],
        [9046, "time", true],
        [9047, "system_ability_manager", true],
        [9048, "bundle_framework", true],
        [9049, "hidumper", true],
        [9050, "samgr", true]
    ];

    /*
     * Read-only snapshot for arkts/bootstrap/selftest.js (Node).  It is a copy,
     * so a test that mutates it cannot change the live registry.  Not an API.
     */
    globalThis.__hapsim_sa_table = SA_TABLE.map(function (row) {
        return row.slice();
    });

    var registry = {};

    /* Caller-supplied ids/names/method names reach log and event lines, so strip
     * C0/C1 control characters (including CR/LF) and U+2028/U+2029, replace every
     * other character outside the safe set with "_", then cap the result so a
     * huge name cannot flood a line.  A capped token ends in "...".
     *
     * The replacement is deliberately not reversible: a token is for logging and
     * events only, and characters such as whitespace, "=", quotes and "#" are
     * exactly what a forged name would use to add a field to the line
     * ("evil appStarted=true" must not become a second appStarted field).  Real
     * registry names (`bundle_manager`, `com.hapsim.bootstrap.SelfCheck`) are
     * entirely inside the safe set and come through unchanged. */
    var TOKEN_MAX = 64;
    var TOKEN_UNSAFE = /[^A-Za-z0-9._:@/+\-]/g;
    /* Longest prefix no longer than `max` UTF-16 code units, without splitting
     * a surrogate pair.  This mirrors crates/hapsim-run/src/lib.rs str_prefix:
     * cutting after a high surrogate would emit a lone half (ill-formed UTF-8
     * once the line is encoded). */
    function tokenPrefix(text, max) {
        if (text.length <= max) {
            return text;
        }
        var end = max;
        var code = text.charCodeAt(end - 1);
        if (code >= 0xd800 && code <= 0xdbff) {
            end -= 1;
        }
        return text.slice(0, end);
    }
    function sanitizeToken(value) {
        var text = String(value === undefined || value === null ? "" : value)
            .replace(/[\u0000-\u001f\u007f-\u009f\u2028\u2029]/g, "")
            .replace(TOKEN_UNSAFE, "_");
        if (text.length > TOKEN_MAX) {
            text = tokenPrefix(text, TOKEN_MAX) + "...";
        }
        return text;
    }

    /* Uniform "not implemented" result.  code -1 is the only UNIMPL marker;
     * code 0 means the method was handled.  Both hand-written and stub SAs use
     * it. */
    function unimplemented(name, method) {
        return {
            code: -1,
            message: "UNIMPL " + sanitizeToken(name) + "." + sanitizeToken(method)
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
                throw new Error("SA " + sanitizeToken(id) + " (" +
                    sanitizeToken(name) + ") must declare stub:true|false");
            }
            if (registry[id]) {
                throw new Error("SA " + sanitizeToken(id) + " (" +
                    sanitizeToken(name) + ") registered twice");
            }
            if (!impl || typeof impl.call !== "function" ||
                typeof impl.queryInterface !== "function") {
                throw new Error("SA " + sanitizeToken(id) + " (" +
                    sanitizeToken(name) + ") has no usable impl");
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
     * Hand-written SAs.  Each answers queryInterface with its real descriptor
     * and implements a handful of read-only methods that P3 can answer
     * truthfully (nothing is running, nothing is installed).  Every other
     * method falls through to UNIMPL individually.
     *
     * The method names (GetName, GetSystemAbilityId, GetDescriptor, ...) are
     * semantic hand-written, not wire-compatible: they are shims for this
     * registry, no IPC is performed, and the native samgr/ipc shims are P5.
     */
    function makeRealSA(id, name, descriptor, methods) {
        var impl = {
            id: id,
            name: name,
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
            /* Semantic method names; see makeRealSA. */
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
                /* Simulator convenience only: there is no IsAbilityRunning in
                 * the OHOS tree.  Semantic, not wire-compatible. */
                IsAbilityRunning: function () {
                    return { code: 0, value: false };
                }
            });
        },
        bundleManager: function () {
            /* Semantic method names; see makeRealSA. */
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
        /*
         * P3 stubs: queryInterface answers; call() reports UNIMPL per method.
         * A stub has no real interface descriptor, so it gets a synthetic,
         * registry-local one and accepts either the name or that descriptor,
         * mirroring makeRealSA.  This keeps a P5 descriptor-based lookup from
         * silently missing every stub.  The synthetic descriptor is not an
         * OpenHarmony wire descriptor.
         */
        make: function (id, name) {
            var descriptor = "hapsim.stub." + name;
            return {
                id: id,
                name: name,
                descriptor: descriptor,
                queryInterface: function (want) {
                    if (want !== name && want !== descriptor) {
                        return null;
                    }
                    return { asObject: function () { return null; } };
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
            throw new Error("SA " + sanitizeToken(id) + " (" +
                sanitizeToken(name) + ") is real but has no implementation");
        }
        samgr.register(id, name, impl, isStub);
    }

    print("HAPSIM-SA-REGISTRY-OK sas=" + samgr.count());

    /*
     * P5-C minimal AbilityHost skeleton.  This is the lifecycle entry point an
     * AppRunner will call (DESIGN Step 8: onCreate -> ... -> onDestroy); it is
     * deliberately only the lifecycle shell: no HAP/abc loading, no ArkUI,
     * no window, no first frame.  `appStarted` stays false on every event; when
     * the real AppRunner/Windowing lands that becomes a separate decision.
     *
     * Failure paths are typed so a caller never has to guess:
     *   missing-ability  - launch/destroy was called without an ability name
     *   unregistered     - the name was never registered with the host
     *   callback-throw   - an onCreate/onDestroy callback threw
     *   missing-callback - the registered entry has no onCreate
     *   not-created      - destroy of an ability that was not launched
     * Every path emits one HAPSIM-ABILITY-* line; callbacks cannot forge lines
     * because names go through sanitizeToken.
     */
    var AbilityHost = (function () {
        var abilities = {};
        var created = {};
        var initialized = false;

        function emit(line) {
            print(line);
        }

        function fail(reason, name, extra) {
            emit("HAPSIM-ABILITY-FAIL reason=" + sanitizeToken(reason) +
                " ability=" + sanitizeToken(name) +
                (extra ? " " + extra : "") + " appStarted=false");
            return { code: -1, reason: reason };
        }

        function managerReady() {
            var sa = samgr.query(180);
            return !!(sa && sa.stub === false);
        }

        function keyOf(name) {
            if (name === undefined || name === null) {
                return "";
            }
            return String(name);
        }

        return {
            init: function () {
                initialized = managerReady();
                if (!initialized) {
                    return fail("unregistered", "-", "sa=180 phase=init");
                }
                emit("HAPSIM-ABILITY-HOST init=ok samgr=180" +
                    " capabilities=\"onCreate,onDestroy\" presentation=none appStarted=false");
                return { code: 0 };
            },
            register: function (name, callbacks) {
                var key = keyOf(name);
                if (!initialized) {
                    return fail("unregistered", key, "sa=180 phase=register");
                }
                if (key === "") {
                    return fail("missing-ability", key, "phase=register");
                }
                if (Object.prototype.hasOwnProperty.call(abilities, key)) {
                    return fail("duplicate-ability", key, "phase=register");
                }
                abilities[key] = callbacks || {};
                return { code: 0 };
            },
            launch: function (name) {
                var key = keyOf(name);
                if (!initialized || !managerReady()) {
                    return fail("unregistered", key, "sa=180 phase=launch");
                }
                if (key === "") {
                    return fail("missing-ability", key, "phase=launch");
                }
                if (!Object.prototype.hasOwnProperty.call(abilities, key)) {
                    return fail("unregistered", key, "phase=launch");
                }
                if (typeof abilities[key].onCreate !== "function") {
                    return fail("missing-callback", key, "phase=onCreate");
                }
                if (created[key]) {
                    return fail("already-created", key, "phase=onCreate");
                }
                try {
                    abilities[key].onCreate();
                } catch (err) {
                    return fail("callback-throw", key, "phase=onCreate");
                }
                created[key] = true;
                emit("HAPSIM-ABILITY-CREATE ability=" + sanitizeToken(key) +
                    " phase=onCreate presentation=none appStarted=false");
                return { code: 0 };
            },
            destroy: function (name) {
                var key = keyOf(name);
                if (!initialized) {
                    return fail("unregistered", key, "sa=180 phase=destroy");
                }
                if (key === "") {
                    return fail("missing-ability", key, "phase=destroy");
                }
                if (!created[key]) {
                    return fail("not-created", key, "phase=onDestroy");
                }
                var callbacks = abilities[key] || {};
                try {
                    if (typeof callbacks.onDestroy === "function") {
                        callbacks.onDestroy();
                    }
                } catch (err) {
                    /* The lifecycle is over even though the callback failed. */
                    delete created[key];
                    return fail("callback-throw", key, "phase=onDestroy");
                }
                delete created[key];
                emit("HAPSIM-ABILITY-DESTROY ability=" + sanitizeToken(key) +
                    " phase=onDestroy appStarted=false");
                return { code: 0 };
            },
            state: function () {
                var names = [];
                for (var name in created) {
                    if (Object.prototype.hasOwnProperty.call(created, name)) {
                        names.push(name);
                    }
                }
                return { initialized: initialized, created: names, appStarted: false };
            }
        };
    })();

    /* Not an API: the Node selftest drives the typed failure paths through it. */
    globalThis.__hapsim_abilityHost = AbilityHost;

    AbilityHost.init();
    AbilityHost.register("com.hapsim.bootstrap.SelfCheck", {
        onCreate: function () {},
        onDestroy: function () {}
    });
    AbilityHost.launch("com.hapsim.bootstrap.SelfCheck");
    AbilityHost.destroy("com.hapsim.bootstrap.SelfCheck");
    if (AbilityHost.state().created.length !== 0) {
        throw new Error("AbilityHost left an ability created after destroy");
    }
    print("HAPSIM-ABILITY-SELFTEST-OK created=1 destroyed=1 appStarted=false");

    /*
     * P5-D0 ArkUI page facade (default off; installed only when the engine
     * passes --hapsim-arkui).
     *
     * This is a small declarative-node facade, not ArkUI: it implements the
     * globals a decorator-compiled page actually loads (ViewPU, and the
     * Column/Text component builders) and records a node tree.  The page abc
     * is executed by the engine on the same 1.1 ArkTS runtime after this
     * bootstrap returns, so these globals must already be present.
     *
     * The real ams page abc also loads ViewStackProcessor, Flex, Image,
     * Button, If, ForEach, Row, ListItem and the state classes; those are the
     * P5-D1+ surface (see arkts/page/README.md and spikes/p5d/README.md
     * §8).  A page that needs them fails closed at execution, not silently.
     *
     * Typed failure paths (all appStarted=false, never reported as success):
     *   HAPSIM-ARKUI-FAIL reason=facade-init detail=already-present
     *       a real ArkUI global is already installed; refuse to shadow it
     *   HAPSIM-ARKUI-FAIL reason=facade-init detail=no-print
     *   HAPSIM-ARKUI-FAIL reason=unbalanced-pop|pop-mismatch|open-tree
     *   HAPSIM-ARKUI-FAIL reason=empty-tree
     *   HAPSIM-ARKUI-FAIL reason=sink-call detail=missing|throw
     */
    var ArkUI = (function () {
        var rootNode = null;
        var stack = null;
        var frameCount = 0;
        var installed = false;
        /* P5-D1 frame mode: requested only through --frame-out, which the
         * engine signals with --hapsim-frame-size WxH.  Off by default, so
         * the D0 output is byte-identical. */
        var frameOn = false;
        var frameW = 0;
        var frameH = 0;
        if (typeof frameSizeText === "string") {
            var m = /^([0-9]+)x([0-9]+)$/.exec(frameSizeText);
            if (m) {
                frameW = parseInt(m[1], 10);
                frameH = parseInt(m[2], 10);
                frameOn = true;
            }
        }
        /* Minimal layout constants: a white page, black text, 8 px padding and
         * 4 px spacing.  Column({space,padding}) and Text(v,{fontSize}) can
         * override them; see arkts/page/README.md for the D1 layout rule. */
        var BG_COLOR = "ffffffff";
        var FG_COLOR = "000000ff";
        var DEFAULT_PADDING = 8;
        var DEFAULT_SPACING = 4;
        var DEFAULT_FONT = 16;

        function arkuiFail(reason, detail) {
            emitArkuiFail(reason, detail);
            var err = new Error("arkui: " + reason);
            err.hapsimReason = reason;
            throw err;
        }
        function emitArkuiFail(reason, detail) {
            print("HAPSIM-ARKUI-FAIL reason=" + sanitizeToken(reason) +
                (detail ? " detail=" + sanitizeToken(detail) : "") +
                " appStarted=false");
        }

        function pushNode(type, text, options) {
            if (stack === null || stack.length === 0) {
                arkuiFail("open-tree", type);
            }
            var node = { type: type, children: [] };
            if (text !== undefined) {
                node.text = text;
            }
            if (options !== null && typeof options === "object") {
                if (typeof options.space === "number") {
                    node.space = options.space;
                }
                if (typeof options.padding === "number") {
                    node.padding = options.padding;
                }
                if (typeof options.fontSize === "number") {
                    node.fontSize = options.fontSize;
                }
            }
            stack[stack.length - 1].children.push(node);
            stack.push(node);
        }
        function popNode(type) {
            if (stack === null || stack.length <= 1) {
                arkuiFail("unbalanced-pop", type);
            }
            var top = stack[stack.length - 1];
            if (top.type !== type) {
                arkuiFail("pop-mismatch", type + "!=" + top.type);
            }
            stack.pop();
        }

        function collect(node, out) {
            out.push(node);
            for (var i = 0; i < node.children.length; i++) {
                collect(node.children[i], out);
            }
        }

        /* Default host sink: it only records the call.  In D0 that is the
         * evidence; with --frame-out (D1) the same call names sink=file and
         * the C side writes the pixels from flush()'s draw list. */
        function defaultSink(frame) {
            print("HAPSIM-FRAME-SINK-CALL frame=" + frame.frame +
                " nodes=" + frame.n +
                " types=" + frame.types +
                " sink=" + (frameOn ? "file" : "log") + " appStarted=false");
            return { code: 0 };
        }

        /* UTF-8 hex of a JS string.  The page text is encoded on this side
         * because the C sink must not guess a text encoding; non-ASCII is
         * drawn as a placeholder and reported by the sink. */
        function utf8Hex(str) {
            var out = "";
            for (var i = 0; i < str.length; i++) {
                var c = str.charCodeAt(i);
                if (c >= 0xd800 && c <= 0xdbff && i + 1 < str.length) {
                    var d = str.charCodeAt(i + 1);
                    if (d >= 0xdc00 && d <= 0xdfff) {
                        c = 0x10000 + ((c - 0xd800) << 10) + (d - 0xdc00);
                        i += 1;
                    }
                }
                var bytes;
                if (c < 0x80) {
                    bytes = [c];
                } else if (c < 0x800) {
                    bytes = [0xc0 | (c >> 6), 0x80 | (c & 0x3f)];
                } else if (c < 0x10000) {
                    bytes = [0xe0 | (c >> 12), 0x80 | ((c >> 6) & 0x3f),
                        0x80 | (c & 0x3f)];
                } else {
                    bytes = [0xf0 | (c >> 18), 0x80 | ((c >> 12) & 0x3f),
                        0x80 | ((c >> 6) & 0x3f), 0x80 | (c & 0x3f)];
                }
                for (var k = 0; k < bytes.length; k++) {
                    out += ("0" + bytes[k].toString(16)).slice(-2);
                }
            }
            return out;
        }

        /* Vertical Column layout.  Returns the height the node consumed so the
         * parent can advance.  This is the D1 layout rule (design doc §18.1
         * item 24); it is a deliberate simplification, not ArkUI layout. */
        function layoutNode(node, x, y, lines) {
            if (node.type === "Text") {
                var px = typeof node.fontSize === "number" ? node.fontSize
                                                           : DEFAULT_FONT;
                if (px < 1) {
                    px = 1;
                }
                var scale = Math.floor(px / 8);
                if (scale < 1) {
                    scale = 1;
                }
                lines.push("text " + x + " " + y + " " + px + " " + FG_COLOR +
                    " " + utf8Hex(node.text === undefined ? "" : node.text));
                return 8 * scale;
            }
            if (node.type !== "Column") {
                return 0;
            }
            var padding = typeof node.padding === "number" ? node.padding
                                                          : DEFAULT_PADDING;
            var space = typeof node.space === "number" ? node.space
                                                       : DEFAULT_SPACING;
            var cy = y + padding;
            var placed = 0;
            for (var i = 0; i < node.children.length; i++) {
                if (placed > 0) {
                    cy += space;
                }
                cy += layoutNode(node.children[i], x + padding, cy, lines);
                placed += 1;
            }
            return (cy - y) + (placed > 0 ? padding : 0);
        }

        /* The compact draw list the C frame sink parses.  It is a function of
         * the node tree and the requested frame size only, so the same page
         * always produces the same bytes. */
        function buildDrawList() {
            var lines = ["HAPSIMDRAW 1"];
            lines.push("frame=" + frameCount);
            lines.push("size=" + frameW + "x" + frameH);
            lines.push("bg=" + BG_COLOR);
            var y = 0;
            for (var i = 0; i < rootNode.children.length; i++) {
                y += layoutNode(rootNode.children[i], 0, y, lines);
            }
            /* Build with repeated += so the value is a real ConsString rope,
             * not an already-flat join result.  Measured on this image: the
             * shim's first call, Utf8Length, flattens via EcmaString::Flatten,
             * and WriteUtf8 serializes a TreeString too (a fixed-size
             * diagnostic with no Utf8Length call still received every byte);
             * older 1.1 runtimes reportedly wrote only the first slice.
             * Rebuild through fromCharCode as a portable guard; p5d1 builds
             * the page this way and asserts the whole string arrives (the
             * last text line has to reach the pixels). */
            var text = "";
            for (var j = 0; j < lines.length; j++) {
                text += lines[j] + "\n";
            }
            /* Rebuild it through fromCharCode so the value handed to the shim
             * is a flat SeqString even on a runtime that would truncate. */
            var codes = [];
            for (var i = 0; i < text.length; i++) {
                codes.push(text.charCodeAt(i));
            }
            return String.fromCharCode.apply(null, codes);
        }

        function flush() {
            if (rootNode === null || stack === null) {
                arkuiFail("empty-tree", "no-build");
            }
            if (stack.length !== 1) {
                arkuiFail("open-tree", "depth=" + (stack.length - 1));
            }
            var nodes = [];
            for (var i = 0; i < rootNode.children.length; i++) {
                collect(rootNode.children[i], nodes);
            }
            if (nodes.length === 0) {
                arkuiFail("empty-tree", "n=0");
            }
            var types = [];
            var texts = [];
            for (var k = 0; k < nodes.length; k++) {
                types.push(sanitizeToken(nodes[k].type));
                if (nodes[k].text !== undefined) {
                    texts.push("\"" + sanitizeToken(nodes[k].text) + "\"");
                }
            }
            var typePath = types.join(">");
            var textField = texts.length === 0 ? "text=-" : "text=" + texts.join(",");
            print("HAPSIM-VIEW-TREE n=" + nodes.length + " types=" + typePath +
                " " + textField + " appStarted=false");
            frameCount += 1;
            var sink = globalThis.__hapsim_frameSink;
            if (typeof sink !== "function") {
                arkuiFail("sink-call", "missing");
            }
            try {
                sink({ frame: frameCount, n: nodes.length, types: typePath });
            } catch (err2) {
                arkuiFail("sink-call", "throw");
            }
            var res = { code: 0, n: nodes.length, frame: frameCount };
            /* Frame mode hands the draw list back to the engine, which owns
             * the file: the ArkTS runtime has no filesystem.  D0 stays
             * byte-identical because `draw` is only added here. */
            if (frameOn) {
                res.draw = buildDrawList();
            }
            return res;
        }

        var api = {
            flush: flush,
            /* Test hook; not used by a page. */
            frameCount: function () { return frameCount; }
        };

        var ViewPU = function (parent, localStorage, elmtId) {
            this.parent_ = parent === undefined ? null : parent;
            this.localStorage_ = localStorage;
            this.elmtId_ = elmtId === undefined ? -1 : elmtId;
            this.isInitialRender_ = true;
        };
        ViewPU.prototype.observeComponentCreation2 = function (callback) {
            /* The real ArkUI frontend calls the update function once with
             * isInitialRender=true and then on state changes.  D0 is a single
             * build, so exactly once. */
            callback(this.elmtId_, this.isInitialRender_);
        };
        ViewPU.prototype.aboutToBeDeleted = function () {};

        var Column = {
            create: function (options) { pushNode("Column", undefined, options); },
            pop: function () { popNode("Column"); }
        };
        var Text = {
            create: function (value, options) {
                pushNode("Text", String(value === undefined || value === null ? "" : value),
                    options);
            },
            pop: function () { popNode("Text"); }
        };

        return {
            install: function () {
                if (installed) {
                    return { code: 0 };
                }
                if (globalThis.ViewPU !== undefined || globalThis.Column !== undefined ||
                    globalThis.Text !== undefined) {
                    arkuiFail("facade-init", "already-present");
                }
                if (typeof print !== "function") {
                    arkuiFail("facade-init", "no-print");
                }
                rootNode = { type: "root", children: [] };
                stack = [rootNode];
                globalThis.ViewPU = ViewPU;
                globalThis.Column = Column;
                globalThis.Text = Text;
                globalThis.__hapsim_frameSink = defaultSink;
                globalThis.__hapsim_arkui = api;
                installed = true;
                print("HAPSIM-ARKUI-FACADE-OK globals=ViewPU,Column,Text sink=" +
                    (frameOn ? "file" : "log") +
                    " scope=simulated appStarted=false");
                return { code: 0 };
            },
            /* Not an API: the Node selftest drives the failure paths. */
            emitFail: emitArkuiFail,
            ViewPU: ViewPU
        };
    })();

    /* Installing the facade is the only side effect of the switch; when the
     * token is absent no global is added and no line is printed. */
    if (arkuiRequested) {
        ArkUI.install();
    }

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
    print("HAPSIM-SA-HANDWRITTEN-OK id=180 name=ability_manager" +
        " scope=registry-local methods=\"semantic hand-written, not wire-compatible\"");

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
    print("HAPSIM-SA-HANDWRITTEN-OK id=401 name=bundle_manager" +
        " scope=registry-local methods=\"semantic hand-written, not wire-compatible\"");

    /* 9000 is the first stub id in the reserved 9000..9099 range. */
    var wm = samgr.query(9000);
    if (!wm || wm.name !== "window_manager" || wm.stub !== true) {
        throw new Error("window_manager (9000) is not reported as a stub");
    }
    /* A stub must be findable by name and by its synthetic descriptor. */
    if (wm.impl.queryInterface("window_manager") === null ||
        wm.impl.queryInterface(wm.impl.descriptor) === null) {
        throw new Error("window_manager stub is not queryable by name and descriptor");
    }
    /* Caller-controlled method names must not forge extra lines. */
    var dirtyRes = wm.impl.call("probe\nHAPSIM-FORGED\r\u0007");
    if (/[\u0000-\u001f\u007f-\u009f]/.test(dirtyRes.message)) {
        throw new Error("UNIMPL message leaked control characters");
    }
    print("HAPSIM-SA-STUB-OK id=9000 name=window_manager scope=registry-local");

    var caps = samgr.capabilities();
    if (caps.real !== realFound || caps.stub !== stubFound ||
        caps.real + caps.stub !== SA_TABLE.length) {
        throw new Error("capabilities disagree with the table");
    }
    print("HAPSIM-SA-CAPS real=" + caps.real + " stub=" + caps.stub +
        " scope=registry-local methods=\"semantic hand-written, not wire-compatible\"");
    print("HAPSIM-SA-QUERY-OK count=" + queried);
    print("HAPSIM-BOOTSTRAP-DONE");
}
