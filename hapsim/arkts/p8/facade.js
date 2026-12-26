/*
 * P8-B first-slice entry facade: a plain ArkTS 1.1 script that installs the
 * globals the committed complex HAP needs to build its Index first frame.
 *
 * Why a separate script (not bootstrap.js): the image 1.1 runtime executes
 * exactly one abc per VM through ExecuteModuleBufferSecure, but a script abc
 * can be executed first with JSNApi::Execute on the same VM.  The P8-B entry
 * host therefore runs this script, then executes the committed HAP's own
 * ets/modules.abc Index record.  bootstrap.js and the D0/D1 default path are
 * untouched, so `--with-arkui` output stays byte-for-byte identical.
 *
 * The host installs this file only when it is given the entry-gate token
 * (--hapsim-p8-facade <abc>).  Running the host without that token executes
 * the HAP record with no facade and fails at the first real ReferenceError.
 *
 * Anti-cheat: this file installs only the globals below.  There is no {}
 * or Proxy fallback for an unimplemented name: anything absent stays absent
 * and surfaces as the runtime's own ReferenceError.  After installing, a
 * REQUIRED list (used verbatim for the FACADE-OK roster) is checked against
 * globalThis, so an install line cannot silently disappear for a name the
 * first frame never calls.  Component modifier
 * methods record values but do not lay out; dynamic state updates, dynamic
 * ForEach, List virtualization/scroll, Detail/Settings and aboutToAppear /
 * setTimeout are out of scope for this batch.
 *
 * Globals and their real load sites (committed HAP disassembly, record
 * entry/src/main/ets/pages/Index):
 *   func_main_0: ViewPU, Reflect (runtime-provided), registerNamedRoute,
 *                ObservedPropertySimplePU, ObservedPropertyObjectPU
 *   initialRender: Column, Text, Row, Image, Button, List, ForEach,
 *                HorizontalAlign, FontWeight, ImageFit, ListItem,
 *                ViewStackProcessor
 *   SubscriberManager is loaded by the same record's aboutToBeDeleted; it is
 *   installed here because the batch covers the record, but the first frame
 *   does not call it.
 *
 * The compiled page's `this.forEachUpdateFunction(...)` is a ViewPU method:
 * ForEach.create() only opens a node; the ViewPU method then calls the item
 * builder once per array element, in array order.  ListItem.create(builder,
 * true) enters the item's deep render function, which re-enters
 * ListItem.create; the re-entry opens no second node (the compiled lazy
 * create and its paired pops cancel out), leaving one ListItem per item.
 */
(function () {
    "use strict";

    var root = { type: "root", children: [] };
    var stack = [root];
    var frames = 0;
    var nextElmtId = 1;

    function fail(reason, detail) {
        print("HAPSIM-P8-FACADE-FAIL reason=" + reason +
            (detail ? " detail=" + detail : ""));
        throw new Error("p8-facade: " + reason);
    }
    function top() {
        if (stack.length <= 1) {
            fail("open-tree", "depth=0");
        }
        return stack[stack.length - 1];
    }
    /* Image is compiled without a matching Image.pop(): ArkUI closes a leaf
     * image when the next sibling is created or the parent closes.  Do the
     * same here so later siblings are not nested inside the image node. */
    function closeAuto() {
        while (stack.length > 1 && stack[stack.length - 1].autoClose) {
            stack.pop();
        }
    }
    function push(type) {
        closeAuto();
        var node = { type: type, children: [] };
        if (stack.length === 0) {
            fail("open-tree", "no-root");
        }
        stack[stack.length - 1].children.push(node);
        stack.push(node);
        return node;
    }
    function pop(type) {
        closeAuto();
        if (stack.length <= 1) {
            fail("unbalanced-pop", type);
        }
        var node = stack[stack.length - 1];
        if (node.type !== type) {
            fail("pop-mismatch", type + "!=" + node.type);
        }
        stack.pop();
    }
    function applyOptions(node, options) {
        if (options === null || typeof options !== "object") {
            return;
        }
        if (typeof options.space === "number") { node.space = options.space; }
        if (typeof options.padding === "number") { node.padding = options.padding; }
        if (typeof options.fontSize === "number") { node.fontSize = options.fontSize; }
    }
    function textOf(value) {
        if (value === undefined || value === null) {
            return "";
        }
        return String(value);
    }
    /* Modifiers the committed Index record calls.  They record the value on
     * the node currently being built; they deliberately do not measure or
     * lay out.  Every component object gets real methods, never {} fallback. */
    var MODIFIERS = ["id", "width", "height", "fontSize", "fontColor",
        "fontWeight", "backgroundColor", "onClick", "padding", "objectFit",
        "alignItems"];
    function component(type, withLabel) {
        var obj = {};
        obj.create = function (a, b) {
            var node = push(type);
            if (!withLabel && (typeof a === "string" || typeof a === "number")) {
                node.text = textOf(a);
            }
            applyOptions(node, a);
            applyOptions(node, b);
        };
        obj.createWithLabel = function (label, options) {
            var node = push(type);
            node.text = textOf(label);
            applyOptions(node, options);
        };
        obj.pop = function () { pop(type); };
        for (var i = 0; i < MODIFIERS.length; i++) {
            (function (name) {
                obj[name] = function (value) {
                    top()[name] = value;
                };
            })(MODIFIERS[i]);
        }
        return obj;
    }

    var Column = component("Column", false);
    var Row = component("Row", false);
    var Text = component("Text", false);
    var Button = component("Button", true);
    var Image = component("Image", false);
    var imageCreate = Image.create;
    Image.create = function (a, b) {
        imageCreate(a, b);
        top().autoClose = true;
    };
    var List = component("List", false);
    var ForEach = component("ForEach", false);

    /* The compiled item builder re-enters ListItem.create from inside the
     * item's own deep render (deepRender -> itemCreation -> ListItem.create).
     * Enter the builder once per item and ignore the re-entrant create; pops
     * emitted by the deep render pair with that ignored create. */
    var activeDeep = [];
    var itemCtx = { item: undefined, index: 0 };
    var ListItem = {
        create: function (builder, isLazy) {
            if (typeof builder === "function") {
                for (var i = 0; i < activeDeep.length; i++) {
                    if (activeDeep[i] === builder) {
                        return;
                    }
                }
            }
            push("ListItem");
            if (typeof builder !== "function") {
                return;
            }
            activeDeep.push(builder);
            try {
                builder(0, true, undefined, itemCtx.item, itemCtx.index);
            } finally {
                activeDeep.pop();
            }
        },
        pop: function () {
            if (activeDeep.length > 0) {
                return;
            }
            pop("ListItem");
        }
    };
    for (var mi = 0; mi < MODIFIERS.length; mi++) {
        (function (name) {
            ListItem[name] = function (value) { top()[name] = value; };
        })(MODIFIERS[mi]);
    }

    function ViewPU(parent, localStorage, elmtId) {
        this.parent_ = parent === undefined ? null : parent;
        this.localStorage_ = localStorage;
        this.elmtId_ = elmtId === undefined ? -1 : elmtId;
        this.isInitialRender_ = true;
    }
    ViewPU.prototype.observeComponentCreation2 = function (callback) {
        if (typeof callback === "function") {
            callback(nextElmtId++, this.isInitialRender_);
        }
    };
    /* Static first build only: walk the array once, in order.  Dynamic
     * add/remove/refresh and key-based diffing are the next batch. */
    ViewPU.prototype.forEachUpdateFunction = function (elmtId, array, itemGen) {
        if (!array || typeof itemGen !== "function") {
            return;
        }
        for (var i = 0; i < array.length; i++) {
            itemCtx.item = array[i];
            itemCtx.index = i;
            itemGen(array[i], i);
        }
        itemCtx.item = undefined;
        itemCtx.index = 0;
    };
    ViewPU.prototype.aboutToBeDeleted = function () {};

    function ObservedPropertySimplePU(value, owner, name) {
        this.value_ = value;
        this.owner_ = owner;
        this.name_ = name;
    }
    ObservedPropertySimplePU.prototype.get = function () { return this.value_; };
    ObservedPropertySimplePU.prototype.set = function (value) { this.value_ = value; };
    ObservedPropertySimplePU.prototype.notifyPropertyHasChangedPU = function () {};
    ObservedPropertySimplePU.prototype.aboutToBeDeleted = function () {};

    function ObservedPropertyObjectPU(value, owner, name) {
        this.value_ = value;
        this.owner_ = owner;
        this.name_ = name;
    }
    ObservedPropertyObjectPU.prototype.get = function () { return this.value_; };
    ObservedPropertyObjectPU.prototype.set = function (value) { this.value_ = value; };
    ObservedPropertyObjectPU.prototype.notifyPropertyHasChangedPU = function () {};
    ObservedPropertyObjectPU.prototype.aboutToBeDeleted = function () {};

    /* Not reached while building the first frame; installed because the same
     * record's aboutToBeDeleted loads it.  No observation bookkeeping. */
    var SubscriberManager = {
        Get: function () { return null; },
        delete: function () { return false; },
        id__: function () { return -1; },
        add: function () { return undefined; }
    };
    var ViewStackProcessor = {
        StartGetAccessRecordingFor: function () { return undefined; },
        StopGetAccessRecording: function () { return undefined; },
        GetElmtIdToAccountFor: function () { return -1; },
        AllocateNewElmetIdForNextComponent: function () { return nextElmtId++; }
    };
    var FontWeight = {
        Lighter: 0, Normal: 1, Regular: 2, Medium: 3, Bold: 4, Bolder: 5
    };
    var HorizontalAlign = { Start: 0, Center: 1, End: 2 };
    var ImageFit = {
        Contain: 0, Cover: 1, Auto: 2, Fill: 3, ScaleDown: 4, None: 5
    };

    /* Same line shape as the D0 bootstrap tree, but text values keep their
     * spaces (only line/quote characters are neutralised) so a gate can
     * assert the page's real strings. */
    function quote(text) {
        return "\"" + text.replace(/[\r\n\t]/g, " ").replace(/"/g, "'") + "\"";
    }
    function collect(node, out) {
        out.push(node);
        for (var i = 0; i < node.children.length; i++) {
            collect(node.children[i], out);
        }
    }
    function flush() {
        closeAuto();
        if (stack.length !== 1) {
            fail("open-tree", "depth=" + (stack.length - 1));
        }
        var nodes = [];
        for (var i = 0; i < root.children.length; i++) {
            collect(root.children[i], nodes);
        }
        if (nodes.length === 0) {
            fail("empty-tree", "n=0");
        }
        frames += 1;
        var types = [];
        var texts = [];
        for (var k = 0; k < nodes.length; k++) {
            types.push(nodes[k].type);
            if (nodes[k].text !== undefined) {
                texts.push(quote(nodes[k].text));
            }
        }
        print("HAPSIM-VIEW-TREE n=" + nodes.length +
            " types=" + types.join(">") +
            " text=" + (texts.length === 0 ? "-" : texts.join(",")) +
            " appStarted=false");
        print("HAPSIM-P8-ENTRY-FRAME frame=" + frames + " n=" + nodes.length);
    }

    function registerNamedRoute(builder, name, options) {
        var instance = builder();
        if (instance && typeof instance.initialRender === "function") {
            instance.initialRender();
        }
        flush();
    }

    globalThis.ViewPU = ViewPU;
    globalThis.Column = Column;
    globalThis.Text = Text;
    globalThis.Row = Row;
    globalThis.Button = Button;
    globalThis.Image = Image;
    globalThis.List = List;
    globalThis.ForEach = ForEach;
    globalThis.ListItem = ListItem;
    globalThis.ObservedPropertySimplePU = ObservedPropertySimplePU;
    globalThis.ObservedPropertyObjectPU = ObservedPropertyObjectPU;
    globalThis.SubscriberManager = SubscriberManager;
    globalThis.ViewStackProcessor = ViewStackProcessor;
    globalThis.FontWeight = FontWeight;
    globalThis.HorizontalAlign = HorizontalAlign;
    globalThis.ImageFit = ImageFit;
    globalThis.registerNamedRoute = registerNamedRoute;

    /* The ledger is this list, not the install statements above: after the
     * installs, check every REQUIRED name on globalThis itself.  Deleting an
     * install line for a name the first frame does not touch (for example
     * SubscriberManager, loaded only by aboutToBeDeleted) must still make the
     * facade fail here, otherwise FACADE-OK would claim a global that is not
     * there.  HAPSIM-P8-FACADE-OK reuses this same list; there is no second
     * hand-written roster to drift. */
    var REQUIRED = ["ViewPU", "Column", "Text", "Row", "Button", "Image",
        "List", "ForEach", "ListItem", "ObservedPropertySimplePU",
        "ObservedPropertyObjectPU", "SubscriberManager", "ViewStackProcessor",
        "FontWeight", "HorizontalAlign", "ImageFit", "registerNamedRoute"];
    for (var ri = 0; ri < REQUIRED.length; ri++) {
        if (typeof globalThis[REQUIRED[ri]] === "undefined") {
            print("HAPSIM-P8-FACADE-FAIL reason=missing-global name=" +
                REQUIRED[ri]);
            throw new Error("p8-facade: missing-global " + REQUIRED[ri]);
        }
    }
    print("HAPSIM-P8-FACADE-OK globals=" + REQUIRED.join(",") +
        " appStarted=false");
})();
