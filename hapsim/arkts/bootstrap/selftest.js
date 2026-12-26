#!/usr/bin/env node
/*
 * Node selftest for arkts/bootstrap/bootstrap.js.
 *
 * Runs the bootstrap ES module's main([]) (the source's `export` keyword is
 * rewritten for the vm harness) in an isolated vm context, then checks the
 * live SA table against an independent manifest (kept here, not derived from
 * the bootstrap) and asserts the invariants the reviewer cares about:
 *   - exact table shape and counts (2 hand-written + 51 stubs);
 *   - placeholder ids stay in the reserved 9000..9099 range and are disjoint
 *     from every constant in system_ability_definition.h;
 *   - one deliberately mutated table entry makes the assertion fail;
 *   - a stub is findable by both name and synthetic descriptor;
 *   - caller-supplied method names cannot inject control characters.
 *
 * Usage: node arkts/bootstrap/selftest.js
 * Header override: HAPSIM_SA_DEFINITION=<path>.  When it is set the header must
 * be readable and its id set must match the checked-in fallback table; when it
 * is unset the fallback table is used and the run states that.
 */
"use strict";

const assert = require("assert");
const fs = require("fs");
const path = require("path");
const vm = require("vm");

const HERE = __dirname;
const BOOTSTRAP = path.join(HERE, "bootstrap.js");
const FACADE = path.join(HERE, "..", "facade", "facade.js");
/* Only an explicitly configured header is read.  Without one the checked-in
 * fallback table below is authoritative, and the run says so.  An explicitly
 * configured but unreadable header is an error, never a silent fallback. */
const HEADER_PATH = process.env.HAPSIM_SA_DEFINITION || "";

const PLACEHOLDER_MIN = 9000;
const PLACEHOLDER_MAX = 9099;

/* Independent expected table.  Entry layout matches bootstrap.js: [id, name,
 * stub].  This list is intentionally a second copy: if the bootstrap table
 * drifts, validateTable() fails. */
const MANIFEST = [
    [180, "ability_manager", false],
    [401, "bundle_manager", false],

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
 * Checked-in copy of every numeric constant in system_ability_definition.h,
 * used only when the header is not readable.  Source path:
 *   foundation/systemabilitymgr/samgr/interfaces/innerkits/samgr_proxy/
 *     include/system_ability_definition.h
 */
const FALLBACK_REAL_IDS = [
    0, 1, 10, 100, 116, 179, 180, 181, 182, 183, 184, 185, 186, 199, 200,
    300, 310, 311, 312, 400, 401, 402, 403, 404, 500, 501, 511, 600, 700, 800,
    801, 899, 900, 901, 921, 931, 941, 942, 943, 944, 945, 1000, 1100, 1108,
    1109, 1110, 1114, 1115, 1116, 1117, 1118, 1119, 1120, 1121, 1122, 1123,
    1124, 1130, 1140, 1141, 1148, 1150, 1151, 1152, 1153, 1154, 1155, 1156,
    1157, 1158, 1160, 1161, 1162, 1163, 1170, 1180, 1190, 1200, 1201, 1202,
    1203, 1205, 1208, 1209, 1210, 1212, 1213, 1214, 1215, 1300, 1301, 1302,
    1303, 1304, 1400, 1401, 1402, 1403, 1404, 1490, 1491, 1492, 1493, 1494,
    1495, 1496, 1497, 1498, 1499, 1500, 1600, 1601, 1602, 1700, 1800, 1900,
    1901, 1902, 1903, 1904, 1905, 1906, 1907, 1909, 1910, 1911, 1912, 1913,
    1914, 1915, 1916, 1918, 2000, 2100, 2200, 2300, 2400, 2500, 2600, 2601,
    2602, 2603, 2604, 2700, 2800, 2801, 2802, 2803, 2804, 2805, 2806, 2900,
    2901, 2902, 2903, 2904, 2905, 2906, 2907, 2908, 3000, 3001, 3002, 3003,
    3004, 3006, 3007, 3008, 3009, 3010, 3011, 3012, 3013, 3014, 3100, 3101,
    3102, 3200, 3201, 3202, 3203, 3204, 3299, 3300, 3301, 3302, 3303, 3304,
    3308, 3309, 3400, 3500, 3503, 3504, 3505, 3506, 3507, 3508, 3511, 3512,
    3513, 3521, 3523, 3524, 3553, 3600, 3601, 3602, 3603, 3605, 3700, 3701,
    3702, 3703, 3704, 3705, 3706, 3707, 3708, 3800, 3900, 3901, 3902, 4000,
    4001, 4002, 4005, 4006, 4007, 4008, 4009, 4010, 4012, 4014, 4100, 4101,
    4102, 4103, 4200, 4201, 4300, 4400, 4500, 4501, 4502, 4503, 4600, 4601,
    4602, 4603, 4604, 4605, 4606, 4607, 4700, 4701, 4800, 4801, 4802, 4803,
    4804, 4805, 4806, 4807, 4808, 4809, 4810, 5000, 5001, 5002, 5003, 5010,
    5100, 5110, 5200, 5201, 5202, 5203, 5204, 5205, 5206, 5207, 5300, 5500,
    5501, 5502, 6001, 6104, 6105, 6200, 6201, 7001, 7002, 8001, 8002, 8003,
    8100, 8250, 8300, 8350, 8400, 8500, 8550, 8600, 8620, 8630, 8640, 65536,
    131072, 16777215
];

function loadBootstrap(args, seed) {
    /* bootstrap.js is an ES module exporting main(args).  vm.runInContext
     * evaluates a script, so strip the one `export` keyword and call main with
     * the requested argv in the same context; the module body's behaviour and
     * the exposed table are unchanged. */
    /* bootstrap and preload share arkts/facade/facade.js; the build scripts
     * concatenate it ahead of the consumer, so do the same here. */
    const source = fs
        .readFileSync(FACADE, "utf8")
        .concat("\n", fs.readFileSync(BOOTSTRAP, "utf8"))
        .replace(/^export\s+function\s+main\s*\(/m, "function main(");
    const printed = [];
    const context = {
        print: function (line) {
            printed.push(String(line));
        }
    };
    if (seed) {
        Object.keys(seed).forEach(function (key) {
            context[key] = seed[key];
        });
    }
    vm.createContext(context);
    const argv = JSON.stringify(args || []);
    let threw = null;
    try {
        vm.runInContext(source + "\nmain(" + argv + ");", context, { filename: BOOTSTRAP });
    } catch (err) {
        threw = err;
    }
    return { printed: printed, context: context, threw: threw };
}

function realIdsFromHeader(file) {
    const text = fs.readFileSync(file, "utf8");
    const ids = new Set();
    const re = /^\s*([A-Z][A-Z0-9_]*)\s*=\s*(0x[0-9a-fA-F]+|\d+)/gm;
    let match;
    while ((match = re.exec(text)) !== null) {
        ids.add(Number(match[2]));
    }
    return ids;
}

function fail(message) {
    console.error("HAPSIM-BOOTSTRAP-SELFTEST-FAIL " + message);
    process.exit(1);
}

/* Both directions, so a drifted fallback reports exactly what changed. */
function idDiff(expected, actual) {
    const missing = [];
    const extra = [];
    expected.forEach(function (id) {
        if (!actual.has(id)) {
            missing.push(id);
        }
    });
    actual.forEach(function (id) {
        if (!expected.has(id)) {
            extra.push(id);
        }
    });
    return {
        missing: missing.sort(function (a, b) { return a - b; }),
        extra: extra.sort(function (a, b) { return a - b; })
    };
}

function realIdSet() {
    if (HEADER_PATH === "") {
        return {
            ids: new Set(FALLBACK_REAL_IDS),
            source: "checked-in fallback id table " +
                "(HAPSIM_SA_DEFINITION is not set)"
        };
    }

    let ids;
    try {
        ids = realIdsFromHeader(HEADER_PATH);
    } catch (err) {
        fail("cannot read HAPSIM_SA_DEFINITION=" + HEADER_PATH + ": " +
            String(err && err.message ? err.message : err));
    }
    if (!ids.has(180) || !ids.has(401)) {
        fail("HAPSIM_SA_DEFINITION=" + HEADER_PATH +
            " parsed but does not contain both 180 and 401");
    }

    /* The fallback must be a faithful copy: if the header is readable, a
     * drifted fallback is a test bug, not a fallback opportunity. */
    const diff = idDiff(new Set(FALLBACK_REAL_IDS), ids);
    if (diff.missing.length !== 0 || diff.extra.length !== 0) {
        fail("checked-in fallback id table disagrees with " + HEADER_PATH +
            " (in fallback but not in header: [" + diff.missing.join(",") +
            "]; in header but not in fallback: [" + diff.extra.join(",") + "])");
    }
    return { ids: ids, source: HEADER_PATH };
}

/* validateTable is used on the live table and on a mutated copy below. */
function validateTable(rows) {
    assert.strictEqual(rows.length, MANIFEST.length, "SA table length");
    for (let i = 0; i < MANIFEST.length; i++) {
        const expected = MANIFEST[i];
        const actual = rows[i];
        assert.strictEqual(actual[0], expected[0],
            "SA table id at index " + i + " (" + expected[1] + ")");
        assert.strictEqual(actual[1], expected[1],
            "SA table name at index " + i + " (" + expected[1] + ")");
        assert.strictEqual(actual[2], expected[2],
            "SA table stub flag at index " + i + " (" + expected[1] + ")");
    }
}

/* Exact counts live here, not in the integration script. */
function checkExactCounts(rows) {
    const real = rows.filter(function (row) { return !row[2]; }).length;
    const stub = rows.filter(function (row) { return row[2]; }).length;
    assert.strictEqual(rows.length, 53, "total SA count");
    assert.strictEqual(real, 2, "hand-written SA count");
    assert.strictEqual(stub, 51, "stub count");
}

function checkPlaceholderIds(rows, realIds) {
    const seen = new Set();
    for (let i = 0; i < rows.length; i++) {
        const id = rows[i][0];
        const name = rows[i][1];
        const stub = rows[i][2];
        if (stub) {
            assert.ok(Number.isInteger(id),
                "placeholder id for " + name + " is not an integer");
            assert.ok(id >= PLACEHOLDER_MIN && id <= PLACEHOLDER_MAX,
                "placeholder id " + id + " (" + name + ") is outside the reserved " +
                PLACEHOLDER_MIN + ".." + PLACEHOLDER_MAX + " range");
            assert.ok(!seen.has(id), "duplicate placeholder id " + id);
            seen.add(id);
            assert.ok(!realIds.has(id),
                "placeholder id " + id + " (" + name + ") collides with a real " +
                "system_ability_definition.h constant");
        } else {
            assert.ok(realIds.has(id),
                "hand-written SA " + name + " id " + id +
                " is not a real system_ability_definition.h constant");
        }
    }
}

function main() {
    const loaded = loadBootstrap();
    const context = loaded.context;
    const printed = loaded.printed;
    const rows = context.__hapsim_sa_table;

    assert.ok(Array.isArray(rows), "bootstrap exposed its SA table snapshot");

    /* Table shape and exact counts against the independent manifest. */
    validateTable(rows);
    checkExactCounts(rows);

    /* Placeholder ids must be reserved and disjoint from real constants. */
    const real = realIdSet();
    checkPlaceholderIds(rows, real.ids);
    console.log("placeholder/real id source: " + real.source);

    /* M4: a deliberately mutated entry must make the assertion fail. */
    const mutated = rows.map(function (row) { return row.slice(); });
    const wmIndex = mutated.findIndex(function (row) { return row[1] === "window_manager"; });
    assert.ok(wmIndex >= 0, "window_manager is present");
    mutated[wmIndex][2] = false;
    assert.throws(function () { validateTable(mutated); }, /window_manager/,
        "validateTable must reject a mutated stub flag");

    /* The reserved-range check comes first: an id outside 9000..9099 is
     * rejected by the range assertion, independently of collisions. */
    const outOfRange = rows.map(function (row) { return row.slice(); });
    outOfRange[wmIndex][0] = 10; /* RENDER_SERVICE, a real id outside the range */
    assert.throws(function () { checkPlaceholderIds(outOfRange, real.ids); },
        /outside the reserved/,
        "checkPlaceholderIds must reject an id outside the reserved range");

    /* M2d: exercise the collision branch itself.  window_manager keeps its
     * reserved id (9000), so the range check passes and only a synthetic real
     * id 9000 in the header set can reject it.  Deleting the collision check
     * makes this assertion fail (no throw). */
    const collidedReal = new Set(real.ids);
    collidedReal.add(9000);
    assert.throws(function () { checkPlaceholderIds(rows, collidedReal); },
        /collides/,
        "checkPlaceholderIds must reject a placeholder id that collides");

    /* M5: a stub is findable by both name and descriptor. */
    const wm = context.samgr.query(9000);
    assert.ok(wm, "window_manager (9000) is registered");
    assert.strictEqual(wm.stub, true, "window_manager stays a stub");
    assert.ok(wm.impl.descriptor, "stub has a descriptor form");
    assert.ok(wm.impl.queryInterface("window_manager"),
        "stub findable by name");
    assert.ok(wm.impl.queryInterface(wm.impl.descriptor),
        "stub findable by descriptor");
    assert.strictEqual(wm.impl.queryInterface("no.such.interface"), null,
        "stub rejects an unknown interface");

    /* M10: caller-supplied method names cannot inject control characters. */
    const dirty = wm.impl.call("probe\nHAPSIM-FORGED\r\u0007tail\u009f");
    assert.strictEqual(dirty.code, -1, "unknown method reports UNIMPL");
    assert.ok(!/[\u0000-\u001f\u007f-\u009f]/.test(dirty.message),
        "UNIMPL message contains no control characters");
    assert.strictEqual(dirty.message, "UNIMPL window_manager.probeHAPSIM-FORGEDtail",
        "UNIMPL message strips CR/LF/C0/C1");
    assert.strictEqual(wm.impl.call(undefined).message, "UNIMPL window_manager.",
        "missing method name stays single-line");

    /* M10 residue: samgr.register errors also interpolate caller-supplied names
     * (and ids).  They must be sanitized like UNIMPL messages, including
     * U+2028/U+2029, and capped so a 100k-character name cannot flood a log or
     * an event line. */
    const longDirty = "evil\nname\r\u2028\u2029\u0000\u0007\u009f" +
        "A".repeat(100000);

    function capturedMessage(fn) {
        try {
            fn();
        } catch (err) {
            return String(err && err.message ? err.message : err);
        }
        return null;
    }

    function assertSafeLine(line, label) {
        assert.ok(line !== null, label + " must throw");
        assert.ok(!/[\u0000-\u001f\u007f-\u009f\u2028\u2029]/.test(line),
            label + " contains control or line-separator characters");
        assert.ok(line.indexOf("\u2028") === -1 && line.indexOf("\u2029") === -1,
            label + " contains a Unicode line separator");
        assert.ok(line.length <= 128,
            label + " is not length-capped (" + line.length + " chars)");
        assert.ok(line.indexOf("evilname") !== -1,
            label + " lost the sanitized name prefix");
        assert.ok(line.indexOf("...") !== -1,
            label + " did not ellipsize the capped name");
    }

    /* True when `s` contains a high or low surrogate with no partner.  A cut
     * made with slice(0, 64) can leave exactly one; the message is then
     * ill-formed UTF-8 once printed. */
    function hasLoneSurrogate(s) {
        for (let i = 0; i < s.length; i++) {
            const code = s.charCodeAt(i);
            if (code >= 0xd800 && code <= 0xdbff) {
                const next = s.charCodeAt(i + 1);
                if (!(next >= 0xdc00 && next <= 0xdfff)) {
                    return true;
                }
                i++;
            } else if (code >= 0xdc00 && code <= 0xdfff) {
                return true;
            }
        }
        return false;
    }

    const badFlag = capturedMessage(function () {
        context.samgr.register(9999, longDirty, wm.impl, "yes");
    });
    assertSafeLine(badFlag, "register(stub flag)");
    assert.ok(badFlag.indexOf("must declare stub") !== -1,
        "register(stub flag) keeps its diagnostic");

    const duplicate = capturedMessage(function () {
        context.samgr.register(9000, longDirty, wm.impl, true);
    });
    assertSafeLine(duplicate, "register(duplicate id)");
    assert.ok(duplicate.indexOf("registered twice") !== -1,
        "register(duplicate id) keeps its diagnostic");

    const noImpl = capturedMessage(function () {
        context.samgr.register(9998, longDirty, null, true);
    });
    assertSafeLine(noImpl, "register(missing impl)");
    assert.ok(noImpl.indexOf("has no usable impl") !== -1,
        "register(missing impl) keeps its diagnostic");

    /* The UNIMPL message is the other caller-controlled line; exercise the cap
     * there too.  Its prefix is "UNIMPL window_manager." (22 chars) + 64 + "...". */
    const longMethod = wm.impl.call("x".repeat(100000) + "\n\u2028\u2029z");
    assert.strictEqual(longMethod.code, -1, "long method name reports UNIMPL");
    assert.ok(!/[\u0000-\u001f\u007f-\u009f\u2028\u2029]/.test(longMethod.message),
        "long UNIMPL message contains no control or line-separator characters");
    assert.ok(longMethod.message.length <= 22 + 67,
        "long UNIMPL message was not length-capped (" +
        longMethod.message.length + " chars)");
    assert.ok(longMethod.message.indexOf("...") !== -1,
        "long UNIMPL message was not ellipsized");

    /* A cut that lands inside a surrogate pair must not emit half an emoji.
     * With TOKEN_MAX=64, "a".repeat(63) puts the emoji's high surrogate at
     * index 63, so a naive slice(0, 64) would end on it. */
    const emojiAtCut = "a".repeat(63) + String.fromCharCode(0xD83D, 0xDE00) + "tail";
    const emojiRes = wm.impl.call(emojiAtCut);
    assert.strictEqual(emojiRes.code, -1, "emoji-cut method reports UNIMPL");
    assert.ok(!hasLoneSurrogate(emojiRes.message),
        "emoji-cut UNIMPL message has no lone surrogate");
    assert.ok(emojiRes.message.indexOf("...") !== -1,
        "emoji-cut message was ellipsized");
    assert.ok(emojiRes.message.length <= 22 + 67,
        "emoji-cut message is not length-capped (" +
        emojiRes.message.length + " chars)");

    /* Emitted events: renamed, registry-scoped, explicitly non-wire.  Field
     * values and counts are checked against MANIFEST, the independent copy of
     * the intended table, so a bootstrap that reports its own registry back to
     * itself cannot satisfy these assertions by construction. */
    const handwritten = printed.filter(function (line) {
        return line.indexOf("HAPSIM-SA-HANDWRITTEN-OK ") === 0;
    });
    const manifestHandwritten = MANIFEST.filter(function (row) { return !row[2]; });
    const manifestStubs = MANIFEST.filter(function (row) { return row[2]; });
    assert.strictEqual(handwritten.length, manifestHandwritten.length,
        "one hand-written SA event per manifest entry");
    manifestHandwritten.forEach(function (row, i) {
        const line = handwritten[i];
        assert.ok(line.indexOf(" id=" + row[0] + " name=" + row[1] + " ") !== -1,
            "hand-written event " + i + " carries id/name " + row[0] + "/" + row[1]);
        assert.ok(line.indexOf(" scope=registry-local") !== -1,
            "hand-written event " + row[1] + " is registry-scoped");
        assert.ok(line.indexOf('methods="semantic hand-written, not wire-compatible"') !== -1,
            "hand-written event " + row[1] + " marks the methods as non-wire");
    });
    assert.ok(printed.every(function (line) {
        return line.indexOf("HAPSIM-SA-REAL-OK") === -1;
    }), "the overclaiming HAPSIM-SA-REAL-OK event is gone");
    const caps = printed.find(function (line) {
        return line.indexOf("HAPSIM-SA-CAPS ") === 0;
    });
    assert.ok(caps, "capabilities event emitted");
    assert.ok(caps.indexOf("scope=registry-local") !== -1,
        "capabilities event is registry-scoped");
    assert.ok(caps.indexOf('methods="semantic hand-written, not wire-compatible"') !== -1,
        "capabilities event marks the methods as non-wire");
    const capsCounts = /real=(\d+) stub=(\d+)/.exec(caps);
    assert.ok(capsCounts, "capabilities event reports real/stub counts");
    assert.strictEqual(Number(capsCounts[1]), manifestHandwritten.length,
        "capabilities real count matches the independent manifest");
    assert.strictEqual(Number(capsCounts[2]), manifestStubs.length,
        "capabilities stub count matches the independent manifest");
    assert.strictEqual(Number(capsCounts[1]) + Number(capsCounts[2]), MANIFEST.length,
        "capabilities counts sum to the independent manifest length");

    /* --- P5-C AbilityHost skeleton ------------------------------------- */
    const host = context.__hapsim_abilityHost;
    assert.ok(host, "bootstrap exposed its AbilityHost");
    assert.strictEqual(host.state().appStarted, false,
        "AbilityHost state reports appStarted=false");
    assert.strictEqual(host.state().created.length, 0,
        "the bootstrap's self-check ability was destroyed");

    function abilityEvent(prefix) {
        return printed.filter(function (line) { return line.indexOf(prefix) === 0; });
    }

    const hostInit = abilityEvent("HAPSIM-ABILITY-HOST ");
    assert.strictEqual(hostInit.length, 1, "one AbilityHost init event");
    assert.ok(hostInit[0].indexOf("init=ok samgr=180") !== -1,
        "AbilityHost binds the local ability_manager SA");
    assert.ok(hostInit[0].indexOf("presentation=none") !== -1,
        "AbilityHost init claims no presentation");
    const abilityCreates = abilityEvent("HAPSIM-ABILITY-CREATE ");
    const abilityDestroys = abilityEvent("HAPSIM-ABILITY-DESTROY ");
    assert.strictEqual(abilityCreates.length, 1, "one bootstrap ability created");
    assert.strictEqual(abilityDestroys.length, 1, "one bootstrap ability destroyed");
    assert.ok(abilityCreates[0].indexOf(
        "ability=com.hapsim.bootstrap.SelfCheck phase=onCreate presentation=none") !== -1,
        "create event names the ability and its phase");
    assert.ok(abilityDestroys[0].indexOf("phase=onDestroy") !== -1,
        "destroy event carries its phase");
    assert.ok(printed.some(function (line) {
        return line === "HAPSIM-ABILITY-SELFTEST-OK created=1 destroyed=1 appStarted=false";
    }), "AbilityHost self-check reported one create/destroy pair");

    /* Typed failure paths, driven through the same API an AppRunner will use.
     * The reasons are the contract; the callback error text must not leak. */
    assert.strictEqual(host.launch("").reason, "missing-ability",
        "empty ability name is missing-ability");
    assert.strictEqual(host.launch(undefined).reason, "missing-ability",
        "absent ability name is missing-ability");
    assert.strictEqual(host.launch("com.hapsim.selftest.unregistered").reason, "unregistered",
        "unregistered ability is reported as such");
    assert.strictEqual(host.destroy("com.hapsim.selftest.unregistered").reason, "not-created",
        "destroy of an unlaunched ability is not-created");
    assert.strictEqual(host.register("com.hapsim.selftest.throw", {
        onCreate: function () { throw new Error("create-boom"); },
        onDestroy: function () {}
    }).code, 0, "a throwing ability can be registered");
    assert.strictEqual(host.launch("com.hapsim.selftest.throw").reason, "callback-throw",
        "a throwing onCreate is callback-throw");
    assert.strictEqual(host.register("com.hapsim.selftest.throw", {
        onCreate: function () {}
    }).reason, "duplicate-ability", "duplicate registration is rejected");
    assert.strictEqual(host.register("com.hapsim.selftest.nocb", {}).code, 0,
        "an ability without callbacks can be registered");
    assert.strictEqual(host.launch("com.hapsim.selftest.nocb").reason, "missing-callback",
        "an ability without onCreate is missing-callback");
    host.register("com.hapsim.selftest.destroy-throw", {
        onCreate: function () {},
        onDestroy: function () { throw new Error("destroy-boom"); }
    });
    assert.strictEqual(host.launch("com.hapsim.selftest.destroy-throw").code, 0,
        "an ability with a throwing onDestroy still launches");
    assert.strictEqual(host.destroy("com.hapsim.selftest.destroy-throw").reason,
        "callback-throw", "a throwing onDestroy is callback-throw");
    assert.strictEqual(host.destroy("com.hapsim.selftest.destroy-throw").reason,
        "not-created", "a failed destroy still ends the lifecycle");

    const abilityFails = abilityEvent("HAPSIM-ABILITY-FAIL ");
    ["missing-ability", "unregistered", "callback-throw", "not-created",
        "missing-callback", "duplicate-ability"].forEach(function (reason) {
        assert.ok(abilityFails.some(function (line) {
            return line.indexOf("reason=" + reason + " ") !== -1;
        }), "typed failure " + reason + " was emitted");
    });
    assert.ok(abilityFails.every(function (line) {
        return line.indexOf("appStarted=false") !== -1;
    }), "every ability failure stays appStarted=false");
    assert.ok(printed.every(function (line) {
        return line.indexOf("create-boom") === -1 && line.indexOf("destroy-boom") === -1;
    }), "callback error text was not copied into an event line");
    assert.ok(printed.every(function (line) {
        return line.indexOf("appStarted=true") === -1;
    }), "no event claims appStarted=true (that decision is not P5-C)");

    assert.ok(printed.every(function (line) {
        return !/[\u0000-\u001f\u007f-\u009f]/.test(line);
    }), "no event line contains control characters");

    /* M11: a caller-supplied ability name must not be able to add a field to
     * an ability line.  Every ability event is split on whitespace and must
     * still carry exactly one appStarted=, at most one phase=, ability= and
     * reason= token.  Forged names use exactly the separators a naive
     * sanitiser leaves behind: space, "=" and quotes. */
    function fieldCount(line, prefix) {
        return line.split(" ").filter(function (token) {
            return token.indexOf(prefix) === 0;
        }).length;
    }
    function assertOneFieldPerKey(label) {
        abilityEvent("HAPSIM-ABILITY-").forEach(function (line) {
            assert.strictEqual(fieldCount(line, "appStarted="), 1,
                label + ": line has != 1 appStarted field: " + line);
            assert.ok(fieldCount(line, "phase=") <= 1,
                label + ": line has more than one phase field: " + line);
            assert.ok(fieldCount(line, "ability=") <= 1,
                label + ": line has more than one ability field: " + line);
            assert.ok(fieldCount(line, "reason=") <= 1,
                label + ": line has more than one reason field: " + line);
        });
    }

    const forgedSpace = "evil appStarted=true";
    assert.strictEqual(host.register(forgedSpace, {
        onCreate: function () {},
        onDestroy: function () {}
    }).code, 0, "a name with a space/equals can be registered");
    assert.strictEqual(host.launch(forgedSpace).code, 0,
        "a name with a space/equals can be launched");
    const forgedCreates = abilityEvent("HAPSIM-ABILITY-CREATE ").filter(function (line) {
        return line.indexOf("ability=evil_appStarted_true ") !== -1;
    });
    assert.strictEqual(forgedCreates.length, 1,
        "the forged create name is emitted as one sanitized token");
    assert.strictEqual(fieldCount(forgedCreates[0], "appStarted="), 1,
        "the forged name added a second appStarted field");
    assert.ok(forgedCreates[0].indexOf(
        "ability=evil_appStarted_true phase=onCreate presentation=none appStarted=false") !== -1,
        "the forged create line keeps its own fields at their fixed positions");

    const forgedFail = 'ghost phase=onCreate = "quoted"';
    assert.strictEqual(host.launch(forgedFail).reason, "unregistered",
        "a forged unregistered name still reports unregistered");
    const forgedFails = abilityEvent("HAPSIM-ABILITY-FAIL ").filter(function (line) {
        return line.indexOf("ability=ghost_phase_onCreate") !== -1;
    });
    assert.strictEqual(forgedFails.length, 1,
        "the forged failure name is emitted as one sanitized token");
    assertOneFieldPerKey("forged ability names");

    /* --- P5-D0 ArkUI page facade -------------------------------------- */
    /* Default off: no ArkUI line, no ArkUI global.  This is the switch
     * leakage check — if the facade installs without --hapsim-arkui, the
     * default process would gain globals and output lines it must not. */
    const off = loadBootstrap([]);
    assert.strictEqual(off.threw, null, "off path main must not throw");
    assert.ok(off.printed.every(function (line) {
        return line.indexOf("HAPSIM-ARKUI") === -1;
    }), "off path must not emit an ArkUI line");
    assert.strictEqual(off.context.ViewPU, undefined,
        "off path must not install ViewPU");
    assert.strictEqual(off.context.Column, undefined,
        "off path must not install Column");
    assert.strictEqual(off.context.Text, undefined,
        "off path must not install Text");
    assert.strictEqual(off.context.__hapsim_arkui, undefined,
        "off path must not install the ArkUI API");
    assert.strictEqual(off.context.__hapsim_frameSink, undefined,
        "off path must not install a frame sink");

    function arkuiLines(loaded, prefix) {
        return loaded.printed.filter(function (line) {
            return line.indexOf(prefix) === 0;
        });
    }
    function arkuiReason(err) {
        return err && err.hapsimReason ? err.hapsimReason : null;
    }
    /* Page tree exactly as arkts/page/hello.js builds it. */
    function buildPage(ctx) {
        ctx.Column.create();
        ctx.Text.create("hello");
        ctx.Text.pop();
        ctx.Column.pop();
    }

    const on = loadBootstrap(["--hapsim-arkui"]);
    assert.strictEqual(on.threw, null, "on path main must not throw");
    const facadeOk = arkuiLines(on, "HAPSIM-ARKUI-FACADE-OK ");
    assert.strictEqual(facadeOk.length, 1, "one facade install event");
    assert.ok(facadeOk[0].indexOf(
        "globals=ViewPU,Column,Text sink=log scope=simulated appStarted=false") !== -1,
        "facade event names the globals and stays appStarted=false");
    assert.strictEqual(typeof on.context.ViewPU, "function", "ViewPU installed");
    assert.strictEqual(typeof on.context.Column.create, "function", "Column.create installed");
    assert.strictEqual(typeof on.context.Text.create, "function", "Text.create installed");
    assert.strictEqual(typeof on.context.__hapsim_frameSink, "function",
        "default frame sink installed");
    assert.strictEqual(typeof on.context.__hapsim_arkui.flush, "function",
        "flush is exposed on the ArkUI API");

    buildPage(on.context);
    const flushed = on.context.__hapsim_arkui.flush();
    assert.strictEqual(flushed.code, 0, "flush succeeded");
    assert.strictEqual(flushed.n, 2, "two nodes were recorded");
    const tree = arkuiLines(on, "HAPSIM-VIEW-TREE ");
    assert.strictEqual(tree.length, 1, "exactly one node-tree event");
    assert.ok(tree[0].indexOf('n=2 types=Column>Text text="hello"') !== -1,
        "node tree carries count, types and text: " + tree[0]);
    assert.ok(tree[0].indexOf("appStarted=false") !== -1,
        "node-tree event stays appStarted=false");
    /* Mutation red: if the facade stops building a tree (or flush stops
     * emitting it), n/types/text above fail; if the sink stops being called,
     * this assertion fails. */
    const sinkCalls = arkuiLines(on, "HAPSIM-FRAME-SINK-CALL ");
    assert.strictEqual(sinkCalls.length, 1, "exactly one frame-sink call");
    assert.ok(sinkCalls[0].indexOf(
        "frame=1 nodes=2 types=Column>Text sink=log appStarted=false") !== -1,
        "frame-sink call carries the frame, node count and types: " + sinkCalls[0]);
    assert.strictEqual(on.context.__hapsim_arkui.frameCount(), 1,
        "the facade counted one frame");
    assert.ok(on.printed.every(function (line) {
        return line.indexOf("appStarted=true") === -1;
    }), "no ArkUI event claims appStarted=true");

    /* An empty build is not a frame. */
    const empty = loadBootstrap(["--hapsim-arkui"]);
    assert.strictEqual(arkuiReason((function () {
        try {
            return empty.context.__hapsim_arkui.flush();
        } catch (err) {
            return err;
        }
    })()), "empty-tree", "flush without a build is empty-tree");
    assert.ok(arkuiLines(empty, "HAPSIM-ARKUI-FAIL ").some(function (line) {
        return line.indexOf("reason=empty-tree ") !== -1;
    }), "empty-tree failure event emitted");

    /* Unbalanced builders are typed failures, not silent partial trees. */
    const badPop = loadBootstrap(["--hapsim-arkui"]);
    let popReason = null;
    try {
        badPop.context.Column.pop();
    } catch (err) {
        popReason = arkuiReason(err);
    }
    assert.strictEqual(popReason, "unbalanced-pop", "pop on an empty stack is unbalanced-pop");

    const mismatch = loadBootstrap(["--hapsim-arkui"]);
    let mismatchReason = null;
    try {
        mismatch.context.Column.create();
        mismatch.context.Text.pop();
    } catch (err) {
        mismatchReason = arkuiReason(err);
    }
    assert.strictEqual(mismatchReason, "pop-mismatch", "typed pop mismatch is reported");

    /* Sink failure: the page built a tree but the host sink is gone.  This
     * must fail closed (no PAGE-OK, no success), and the exception text must
     * not leak into an event line. */
    const noSink = loadBootstrap(["--hapsim-arkui"]);
    noSink.context.__hapsim_frameSink = undefined;
    buildPage(noSink.context);
    let noSinkReason = null;
    try {
        noSink.context.__hapsim_arkui.flush();
    } catch (err) {
        noSinkReason = arkuiReason(err);
    }
    assert.strictEqual(noSinkReason, "sink-call", "a missing sink is sink-call");
    assert.ok(arkuiLines(noSink, "HAPSIM-ARKUI-FAIL ").some(function (line) {
        return line.indexOf("reason=sink-call detail=missing ") !== -1;
    }), "missing sink failure event emitted");

    const throwSink = loadBootstrap(["--hapsim-arkui"]);
    throwSink.context.__hapsim_frameSink = function () {
        throw new Error("sink-boom");
    };
    buildPage(throwSink.context);
    let throwSinkReason = null;
    try {
        throwSink.context.__hapsim_arkui.flush();
    } catch (err) {
        throwSinkReason = arkuiReason(err);
    }
    assert.strictEqual(throwSinkReason, "sink-call", "a throwing sink is sink-call");
    assert.ok(throwSink.printed.every(function (line) {
        return line.indexOf("sink-boom") === -1;
    }), "sink exception text was not copied into an event line");

    /* --- P5-D1 frame mode --------------------------------------------- */
    /* A frame request (--hapsim-frame-size, emitted by the engine only when
     * --frame-out is set) flips the sink name and adds the draw list to the
     * flush result.  D0 (no request) must not gain a `draw` property. */
    assert.strictEqual(on.context.__hapsim_arkui.flush && flushed.draw, undefined,
        "the D0 flush result carries no draw list");

    const frame = loadBootstrap(["--hapsim-arkui", "--hapsim-frame-size", "320x240"]);
    assert.strictEqual(frame.threw, null, "frame-mode main must not throw");
    const frameOk = arkuiLines(frame, "HAPSIM-ARKUI-FACADE-OK ");
    assert.strictEqual(frameOk.length, 1, "frame mode installs the facade once");
    assert.ok(frameOk[0].indexOf("sink=file") !== -1,
        "frame mode names the file sink: " + frameOk[0]);
    buildPage(frame.context);
    const framed = frame.context.__hapsim_arkui.flush();
    assert.strictEqual(framed.code, 0, "frame flush succeeded");
    assert.strictEqual(typeof framed.draw, "string", "frame flush returns a draw list");
    const expectedDraw = [
        "HAPSIMDRAW 1",
        "frame=1",
        "size=320x240",
        "bg=ffffffff",
        "text 8 8 16 000000ff 68656c6c6f",
        ""
    ].join("\n");
    assert.strictEqual(framed.draw, expectedDraw,
        "draw list is the default layout: " + JSON.stringify(framed.draw));
    const frameSink = arkuiLines(frame, "HAPSIM-FRAME-SINK-CALL ");
    assert.strictEqual(frameSink.length, 1, "frame mode still calls the host sink");
    assert.ok(frameSink[0].indexOf("sink=file") !== -1,
        "frame-sink call names the file sink: " + frameSink[0]);

    /* Layout option overrides: Column({space,padding}) and Text(v,{fontSize})
     * reach the draw list verbatim.  This is the documented D1 layout rule. */
    const opts = loadBootstrap(["--hapsim-arkui", "--hapsim-frame-size", "64x32"]);
    opts.context.Column.create({ space: 3, padding: 5 });
    opts.context.Text.create("ab", { fontSize: 8 });
    opts.context.Text.pop();
    opts.context.Column.pop();
    const opted = opts.context.__hapsim_arkui.flush();
    assert.ok(opted.draw.indexOf("\ntext 5 5 8 000000ff 6162\n") !== -1,
        "option overrides move the glyph origin: " + JSON.stringify(opted.draw));

    /* Non-ASCII text is encoded to UTF-8 hex on this side; the sink owns the
     * visible placeholder and its WARN. */
    const uni = loadBootstrap(["--hapsim-arkui", "--hapsim-frame-size", "64x32"]);
    uni.context.Column.create();
    uni.context.Text.create("é");
    uni.context.Text.pop();
    uni.context.Column.pop();
    const unicodeDraw = uni.context.__hapsim_arkui.flush().draw;
    assert.ok(unicodeDraw.indexOf("\ntext 8 8 16 000000ff c3a9\n") !== -1,
        "non-ASCII text is UTF-8 hex encoded: " + JSON.stringify(unicodeDraw));
    assert.ok(uni.printed.every(function (line) {
        return line.indexOf("appStarted=true") === -1;
    }), "frame events stay appStarted=false");

    /* Facade init failure: refuse to shadow an existing ArkUI global. */
    const clash = loadBootstrap(["--hapsim-arkui"], { ViewPU: function () {} });
    assert.ok(clash.threw, "install with a pre-existing ViewPU must throw");
    assert.strictEqual(arkuiReason(clash.threw), "facade-init",
        "the install failure is facade-init");
    assert.ok(arkuiLines(clash, "HAPSIM-ARKUI-FAIL ").some(function (line) {
        return line.indexOf("reason=facade-init detail=already-present ") !== -1;
    }), "facade-init failure event emitted");
    assert.strictEqual(clash.context.Column, undefined,
        "facade-init failure must not install the other globals");

    console.log("HAPSIM-BOOTSTRAP-SELFTEST-OK sas=" + rows.length +
        " real=" + rows.filter(function (row) { return !row[2]; }).length +
        " stub=" + rows.filter(function (row) { return row[2]; }).length);
}

main();
