/*
 * Single source of the Hapsim ArkUI facade.
 *
 * This file is concatenated in front of both consumers and never executed on
 * its own:
 *
 *   arkts/bootstrap/build.sh, arkts/page/build.sh   D0/D1 page facade:
 *       hapsimFacadeInstall("d0", { fail: ... }) installs ViewPU, Column and
 *       Text, and returns the shared node-tree core.  bootstrap.js keeps the
 *       D0-only frame sink, layout and draw-list code on its side.
 *
 *   arkts/p8/build.sh                               P8 entry preload script:
 *       hapsimFacadeInstall("p8") installs the 17 globals the committed
 *       complex HAP's Index record loads, checks its own REQUIRED roster and
 *       prints HAPSIM-P8-FACADE-OK.
 *
 * There is exactly one implementation of component/tree/state semantics
 * below; the `mode` argument only selects which globals are installed and the
 * handful of behavioural differences the two callers really have.  Keeping
 * one file is the point: a second copy of these semantics is what the P8-C
 * review rejected.
 *
 * Anti-cheat (P8 mode): only the names listed in REQUIRED are installed.
 * There is no {} or Proxy fallback: an unimplemented name stays absent and
 * surfaces as the runtime's own ReferenceError.  After installing, the
 * REQUIRED list is checked against globalThis itself, so an install line for
 * a name the first frame never calls (SubscriberManager is loaded only by
 * aboutToBeDeleted) cannot silently disappear.
 *
 * The compiled page's `this.forEachUpdateFunction(...)` is a ViewPU method:
 * ForEach.create() only opens a node; the ViewPU method then calls the item
 * builder once per array element, in array order.  ListItem.create(builder,
 * true) enters the item's deep render function, which re-enters
 * ListItem.create; the re-entry opens no second node (the compiled lazy
 * create and its paired pops cancel out), leaving one ListItem per item.
 *
 * Dynamic state updates, dynamic ForEach, List virtualization/scroll,
 * Detail/Settings, aboutToAppear and setTimeout remain out of scope.
 */
function hapsimFacadeInstall(mode, options) {
    "use strict";

    var opts = options || {};
    var isP8 = mode === "p8";
    var failFn = typeof opts.fail === "function" ? opts.fail : function (reason, detail) {
        print("HAPSIM-P8-FACADE-FAIL reason=" + reason +
            (detail ? " detail=" + detail : ""));
        throw new Error("p8-facade: " + reason);
    };

    var root = { type: "root", children: [] };
    var stack = [root];
    var frames = 0;
    var nextElmtId = 1;

    function fail(reason, detail) {
        failFn(reason, detail);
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
    /* Modifiers both pages call.  They record the value on the node currently
     * being built; they deliberately do not measure or lay out.  Every
     * component object gets real methods, never {} fallback. */
    var MODIFIERS = ["id", "width", "height", "fontSize", "fontColor",
        "fontWeight", "backgroundColor", "onClick", "padding", "objectFit",
        "alignItems"];
    function component(type, flags) {
        var withLabel = !!(flags && flags.label);
        var textAlways = !!(flags && flags.textAlways);
        var obj = {};
        obj.create = function (a, b) {
            var node = push(type);
            if (!withLabel && (textAlways ||
                    typeof a === "string" || typeof a === "number")) {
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

    var Column = component("Column", null);
    var Row = component("Row", null);
    var Text = component("Text", { textAlways: mode === "d0" });
    var Button = component("Button", { label: true });
    var Image = component("Image", null);
    var imageCreate = Image.create;
    Image.create = function (a, b) {
        imageCreate(a, b);
        top().autoClose = true;
    };
    var List = component("List", null);
    var ForEach = component("ForEach", null);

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
        if (typeof callback !== "function") {
            return;
        }
        /* The real ArkUI frontend calls the update function once with
         * isInitialRender=true.  D0 hands the component a stable elmtId (the
         * page does not allocate ids); the P8 record is compiled to ignore the
         * id and renders once, so allocate the same monotonic ids ArkUI does. */
        if (isP8) {
            callback(nextElmtId++, this.isInitialRender_);
        } else {
            callback(this.elmtId_, this.isInitialRender_);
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

    /* Flatten the tree once, rejecting an unbalanced build the same way for
     * both modes.  D0 sanitizes the strings afterwards; P8 keeps the spaces. */
    function collect() {
        closeAuto();
        if (stack.length !== 1) {
            fail("open-tree", "depth=" + (stack.length - 1));
        }
        var nodes = [];
        function walk(node) {
            nodes.push(node);
            for (var i = 0; i < node.children.length; i++) {
                walk(node.children[i]);
            }
        }
        for (var i = 0; i < root.children.length; i++) {
            walk(root.children[i]);
        }
        if (nodes.length === 0) {
            fail("empty-tree", "n=0");
        }
        return nodes;
    }

    /* Same line shape as the D0 bootstrap tree, but P8 text values keep their
     * spaces (only line/quote characters are neutralised) so a gate can
     * assert the page's real strings. */
    function quote(text) {
        return "\"" + text.replace(/[\r\n\t]/g, " ").replace(/"/g, "'") + "\"";
    }
    function flush() {
        var nodes = collect();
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

    if (isP8) {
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
         * installs, check every REQUIRED name on globalThis itself.  Deleting
         * an install line for a name the first frame does not touch (for
         * example SubscriberManager, loaded only by aboutToBeDeleted) must
         * still make the facade fail here, otherwise FACADE-OK would claim a
         * global that is not there.  HAPSIM-P8-FACADE-OK reuses this same
         * list; there is no second hand-written roster to drift. */
        var REQUIRED = ["ViewPU", "Column", "Text", "Row", "Button", "Image",
            "List", "ForEach", "ListItem", "ObservedPropertySimplePU",
            "ObservedPropertyObjectPU", "SubscriberManager",
            "ViewStackProcessor", "FontWeight", "HorizontalAlign", "ImageFit",
            "registerNamedRoute"];
        for (var ri = 0; ri < REQUIRED.length; ri++) {
            if (typeof globalThis[REQUIRED[ri]] === "undefined") {
                print("HAPSIM-P8-FACADE-FAIL reason=missing-global name=" +
                    REQUIRED[ri]);
                throw new Error("p8-facade: missing-global " + REQUIRED[ri]);
            }
        }
        print("HAPSIM-P8-FACADE-OK globals=" + REQUIRED.join(",") +
            " appStarted=false");
    } else {
        /* D0 refuses to shadow a real ArkUI global and refuses to install
         * when it could not report the result. */
        if (globalThis.ViewPU !== undefined || globalThis.Column !== undefined ||
            globalThis.Text !== undefined) {
            fail("facade-init", "already-present");
        }
        if (typeof print !== "function") {
            fail("facade-init", "no-print");
        }
        globalThis.ViewPU = ViewPU;
        globalThis.Column = Column;
        globalThis.Text = Text;
    }

    return {
        root: root,
        collect: collect,
        ViewPU: ViewPU
    };
}
