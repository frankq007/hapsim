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
 *       hapsimFacadeInstall("p8") installs the entry globals that all the
 *       records both committed apps load (the chain gate executes complex
 *       Index/Detail/Settings; the components gate Index/Detail), checks its
 *       own REQUIRED roster and prints HAPSIM-P8-FACADE-OK.  An optional
 *       `options.drive(instance, flush, teardown)` hook (used only by the
 *       gate driver shells; arkts/p8/preload.js passes none) runs after the
 *       first frame.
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
 * P8 ViewPU partial update (P8-D):
 *   - observeComponentCreation2 allocates a stable elmtId, registers the
 *     compiled update function, and wraps the call in ArkUI's dependency
 *     recording (ViewStackProcessor.StartGetAccessRecordingFor / Stop).
 *   - ObservedProperty* / SynchedProperty* get() records the currently
 *     rendering elmtId; set() marks those elmtIds dirty and runs the owning
 *     ViewPU's updateDirtyElements(), which runs each dirty update function
 *     once and nothing else (sibling nodes are not rebuilt).
 *   - A component create() called while an update function is running reuses
 *     the node registered for that elmtId and updates it in place; ForEach
 *     runs a keyed diff (reuse survivors, create new keys, delete removed
 *     keys, reorder to the new key list), If replaces its branch subtree.
 *   - The compiled Index record's own element id / partial-update shape wins
 *     over any assumption here; deviations are recorded in docs/P8-FACADE-GAP.
 *   - options.updates is a gate-only observer: it records the updateFn
 *     elmtIds that ran per flush (plus the drained dirty set and recorded
 *     dependents) and prints HAPSIM-P8-VIEWPU-UPDATES.  The production
 *     preload passes no option, so nothing is recorded or printed and the
 *     update order, dirty sets and call counts are unchanged.
 *
 * Detail/Settings pages, List virtualization/scroll, scroll events and real
 * layout/rendering remain out of scope.
 */
function hapsimFacadeInstall(mode, options) {
    "use strict";

    var opts = options || {};
    var isP8 = mode === "p8";
    var lifecycleEnabled = opts.lifecycle === true;
    /* Opt-in observation for the gate: per-flush updateFn invocations that
     * are real partial updates (isInitialRender false), the dirty set that
     * was drained, and the dependents recorded on the properties.  Initial
     * node creation is counted separately (`created`) because it is not a
     * partial update.  The production preload passes no option, so nothing
     * is recorded or printed on that path; the facts cannot influence
     * update order, the dirty sets or call counts. */
    var traceUpdates = opts.updates === true;
    var failFn = typeof opts.fail === "function" ? opts.fail : function (reason, detail) {
        print("HAPSIM-P8-FACADE-FAIL reason=" + reason +
            (detail ? " detail=" + detail : ""));
        throw new Error("p8-facade: " + reason);
    };

    var root = { type: "root", children: [] };
    var stack = [root];
    var frames = 0;
    var nextElmtId = 1;

    function newUpdateEpoch() {
        return { runs: [], counts: {}, dirty: {}, dependents: {}, created: 0 };
    }
    var updateHistory = [];
    var updateEpoch = newUpdateEpoch();

    /* P8 partial-update bookkeeping.  elmtId -> record:
     *   { owner: ViewPU, type: string, node: node|undefined,
     *     updateFn: function, ifBranchId: number|undefined }
     * renderStack_ is the elmtId whose update/create function is running;
     * recording_ mirrors ViewStackProcessor's get-access recording stack. */
    var registry = {};
    var renderStack = [];
    var recording = [];
    /* P8-E chain support.  handlers maps an elmtId to the compiled onClick /
     * onChange it registered, so a gate can inject a tap by elmtId and run the
     * real handler.  pageStack saves the tree of the page below when a real
     * router.pushUrl starts a sibling record; pageBack restores it.  Nothing
     * is recorded or switched unless the chain driver calls these helpers. */
    var handlers = {};
    var pageStack = [];
    var pageLifecycle = false;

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
    /* Patch A: the elmtId whose update function is executing, or -1 outside a
     * P8 update/create.  D0 never sets it, so create() always pushes there. */
    function renderingElmtId() {
        return renderStack.length === 0 ? -1 : renderStack[renderStack.length - 1];
    }
    /* Create-on-first-render / reuse-on-update.  The compiled update function
     * calls exactly one <Type>.create(...) at its top level; nested components
     * get their own observeComponentCreation2/elmtId and are unaffected. */
    function createNode(type) {
        var elmtId = renderingElmtId();
        if (isP8 && elmtId >= 0 && registry[elmtId] !== undefined) {
            var rec = registry[elmtId];
            if (rec.node === undefined) {
                var created = push(type);
                created.elmtId = elmtId;
                rec.node = created;
                rec.type = type;
                return created;
            }
            if (rec.type !== type) {
                fail("update-type", type + "!=" + rec.type);
            }
            closeAuto();
            stack.push(rec.node);
            return rec.node;
        }
        return push(type);
    }
    /* Remove every descendant node and forget the elmtId registrations that
     * still point at them.  Used by ForEach (rows) and If (branch subtree). */
    function clearChildren(node) {
        if (!node || node.children === undefined) {
            return;
        }
        for (var i = 0; i < node.children.length; i++) {
            clearSubtree(node.children[i]);
        }
        node.children = [];
    }
    function clearSubtree(node) {
        if (!node) {
            return;
        }
        if (node.children !== undefined) {
            for (var i = 0; i < node.children.length; i++) {
                clearSubtree(node.children[i]);
            }
        }
        if (node.elmtId !== undefined) {
            var rec = registry[node.elmtId];
            if (rec !== undefined && rec.node === node) {
                delete registry[node.elmtId];
            }
            /* A removed key must leave nothing addressable behind, including
             * the compiled handler the tap path would otherwise find. */
            delete handlers[node.elmtId];
        }
        node.children = [];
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
     * component object gets real methods, never {} fallback.
     *
     * P8-F adds the attributes the committed components HAP calls.  They are
     * recorded inert on the node (the gate reads them back), not interpreted:
     *   Grid    columnsTemplate/columnsGap/rowsGap
     *   Swiper  index/autoPlay/loop/indicator
     *   Text    textAlign
     *   Column  justifyContent
     * See docs/P8-FACADE-GAP §13 for the per-global ledger. */
    var MODIFIERS = ["id", "width", "height", "fontSize", "fontColor",
        "fontWeight", "backgroundColor", "onClick", "onChange", "padding",
        "objectFit", "alignItems", "layoutWeight",
        "columnsTemplate", "columnsGap", "rowsGap", "textAlign",
        "justifyContent", "index", "autoPlay", "loop", "indicator"];
    /* Apply an attribute to the node currently being built and, for P8, keep
     * the compiled event handler addressable by elmtId.  The handler itself is
     * never wrapped: tapping calls the compiled function unchanged. */
    function applyModifier(obj, name) {
        obj[name] = function (value) {
            var node = top();
            node[name] = value;
            if (isP8 && (name === "onClick" || name === "onChange") &&
                    node.elmtId !== undefined) {
                if (handlers[node.elmtId] === undefined) {
                    handlers[node.elmtId] = {};
                }
                handlers[node.elmtId][name] = value;
            }
        };
    }
    function component(type, flags) {
        var withLabel = !!(flags && flags.label);
        var textAlways = !!(flags && flags.textAlways);
        var obj = {};
        obj.create = function (a, b) {
            var node = createNode(type);
            if (!withLabel && (textAlways ||
                    typeof a === "string" || typeof a === "number")) {
                node.text = textOf(a);
            }
            applyOptions(node, a);
            applyOptions(node, b);
        };
        obj.createWithLabel = function (label, options) {
            var node = createNode(type);
            node.text = textOf(label);
            applyOptions(node, options);
        };
        obj.pop = function () { pop(type); };
        for (var i = 0; i < MODIFIERS.length; i++) {
            applyModifier(obj, MODIFIERS[i]);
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
    /* Toggle: the committed Settings page calls Toggle.create({type,
     * isOn}) then .id()/.onChange() and emits no Toggle.pop(), so the node is
     * auto-closed like Image.  onChange is recorded through the shared
     * modifier path; a tap on this node feeds the opposite value, exactly as
     * the real switch does before the app's handler runs. */
    var ToggleType = { Switch: 0, Checkbox: 1, Button: 2 };
    var Toggle = component("Toggle", null);
    var toggleCreate = Toggle.create;
    Toggle.create = function (a, b) {
        toggleCreate(a, b);
        var node = top();
        if (a !== null && typeof a === "object") {
            if (a.isOn !== undefined) { node.isOn = a.isOn === true; }
            if (a.type !== undefined) { node.toggleType = a.type; }
        }
        node.autoClose = true;
    };
    /* The compiled Settings builder emits Toggle.pop() after the modifiers,
     * unlike Image.  The node is already closed by the same auto-close rule;
     * a type-checked pop would see the parent Row and fail. */
    Toggle.pop = function () { closeAuto(); };
    var List = component("List", null);
    var ForEach = component("ForEach", null);
    /* P8-F components-app containers.  The committed HAP compiles them as
     * ordinary create/pop containers:
     *   Grid.create(); ... ForEach.create(); ... Grid.pop();
     *   GridItem.create(() => {}, false); <children>; GridItem.pop();
     *   Swiper.create(); ... Swiper.pop();
     * GridItem's first argument is an empty builder, so create() ignores it
     * (it is neither a label nor an options object) and the child Text is
     * created under the GridItem by the next compiled update function.  No
     * auto-close and no re-entrant builder handling are needed: unlike
     * ListItem, GridItem.pop() is emitted by the compiled record. */
    var Grid = component("Grid", null);
    var GridItem = component("GridItem", null);
    var Swiper = component("Swiper", null);
    /* if/else: the compiled code opens an If node, calls
     * ifElseBranchUpdateFunction(branchId, build) and lets initialRender pop.
     * canRetake is the reuse fast path; this facade never retakes. */
    var If = component("If", null);
    If.canRetake = function () { return false; };

    /* The compiled item builder re-enters ListItem.create from inside the
     * item's own deep render (deepRender -> itemCreation -> ListItem.create).
     * Enter the builder once per item and ignore the re-entrant create; pops
     * emitted by the deep render pair with that ignored create. */
    var activeDeep = [];
    var ListItem = {
        create: function (builder, isLazy) {
            if (typeof builder === "function") {
                for (var i = 0; i < activeDeep.length; i++) {
                    if (activeDeep[i] === builder) {
                        return;
                    }
                }
            }
            var node = createNode("ListItem");
            if (typeof builder !== "function") {
                return;
            }
            activeDeep.push(builder);
            try {
                /* deepRenderFunction's real signature is (elmtId,
                 * isInitialRender); item/index come from its closure. */
                builder(renderingElmtId(), true);
            } finally {
                activeDeep.pop();
            }
            return node;
        },
        pop: function () {
            if (activeDeep.length > 0) {
                return;
            }
            pop("ListItem");
        }
    };
    for (var mi = 0; mi < MODIFIERS.length; mi++) {
        applyModifier(ListItem, MODIFIERS[mi]);
    }

    /* ---- dependency tracking -------------------------------------------
     * ArkUI records the reads made while an update function runs.  The
     * recording stack is process-wide (the compiled code also pushes/pops it
     * around ForEach item creation), exactly like ViewStackProcessor. */
    function recordDependency(property) {
        var elmtId = ViewStackProcessor.GetElmtIdToAccountFor();
        if (elmtId >= 0) {
            property.dependentElmtIds_[elmtId] = true;
        }
    }
    function markDependentsDirty(property) {
        var owner = property.owner_;
        if (!owner) {
            return;
        }
        for (var id in property.dependentElmtIds_) {
            if (Object.prototype.hasOwnProperty.call(property.dependentElmtIds_, id)) {
                if (traceUpdates) {
                    updateEpoch.dependents[id] = true;
                }
                owner.dirt_[id] = true;
            }
        }
    }
    function notifyPropertyChanged(property) {
        markDependentsDirty(property);
        var subs = property.subscribers_;
        for (var i = 0; i < subs.length; i++) {
            subs[i].syncPeerHasChanged(property);
        }
        if (property.owner_ &&
                typeof property.owner_.updateDirtyElements === "function") {
            property.owner_.updateDirtyElements();
        }
    }
    function setObservedValue(property, value) {
        if (property.value_ === value) {
            return;
        }
        property.value_ = value;
        notifyPropertyChanged(property);
    }
    function addSubscriber(property, subscriber) {
        for (var i = 0; i < property.subscribers_.length; i++) {
            if (property.subscribers_[i] === subscriber) {
                return;
            }
        }
        property.subscribers_.push(subscriber);
    }
    function removeSubscriber(property, subscriber) {
        for (var i = 0; i < property.subscribers_.length; i++) {
            if (property.subscribers_[i] === subscriber) {
                property.subscribers_.splice(i, 1);
                return;
            }
        }
    }
    function initProperty(property) {
        property.dependentElmtIds_ = {};
        property.subscribers_ = [];
    }

    /* @State: a plain observed value. */
    function ObservedPropertySimplePU(value, owner, name) {
        this.value_ = value;
        this.owner_ = owner;
        this.name_ = name;
        initProperty(this);
    }
    ObservedPropertySimplePU.prototype.get = function () {
        recordDependency(this);
        return this.value_;
    };
    ObservedPropertySimplePU.prototype.getUnmonitored = function () {
        return this.value_;
    };
    ObservedPropertySimplePU.prototype.set = function (value) {
        setObservedValue(this, value);
    };
    ObservedPropertySimplePU.prototype.notifyPropertyHasChangedPU = function () {
        notifyPropertyChanged(this);
    };
    ObservedPropertySimplePU.prototype.addSubscriber = function (subscriber) {
        addSubscriber(this, subscriber);
    };
    ObservedPropertySimplePU.prototype.removeSubscriber = function (subscriber) {
        removeSubscriber(this, subscriber);
    };
    ObservedPropertySimplePU.prototype.purgeDependencyOnElmtId = function (elmtId) {
        delete this.dependentElmtIds_[elmtId];
    };
    ObservedPropertySimplePU.prototype.aboutToBeDeleted = function () {
        initProperty(this);
    };

    /* @State for objects/arrays.  The page always assigns a new value
     * (`this.items = ...`), so reference inequality is the change signal. */
    function ObservedPropertyObjectPU(value, owner, name) {
        this.value_ = value;
        this.owner_ = owner;
        this.name_ = name;
        initProperty(this);
    }
    ObservedPropertyObjectPU.prototype.get = ObservedPropertySimplePU.prototype.get;
    ObservedPropertyObjectPU.prototype.getUnmonitored = ObservedPropertySimplePU.prototype.getUnmonitored;
    ObservedPropertyObjectPU.prototype.set = ObservedPropertySimplePU.prototype.set;
    ObservedPropertyObjectPU.prototype.notifyPropertyHasChangedPU = ObservedPropertySimplePU.prototype.notifyPropertyHasChangedPU;
    ObservedPropertyObjectPU.prototype.addSubscriber = ObservedPropertySimplePU.prototype.addSubscriber;
    ObservedPropertyObjectPU.prototype.removeSubscriber = ObservedPropertySimplePU.prototype.removeSubscriber;
    ObservedPropertyObjectPU.prototype.purgeDependencyOnElmtId = ObservedPropertySimplePU.prototype.purgeDependencyOnElmtId;
    ObservedPropertyObjectPU.prototype.aboutToBeDeleted = ObservedPropertySimplePU.prototype.aboutToBeDeleted;

    /* @Prop: one-way child copy, reset by the parent's updateStateVars. */
    function SynchedPropertySimpleOneWayPU(value, owner, name) {
        this.value_ = value;
        this.owner_ = owner;
        this.name_ = name;
        initProperty(this);
    }
    SynchedPropertySimpleOneWayPU.prototype.get = ObservedPropertySimplePU.prototype.get;
    SynchedPropertySimpleOneWayPU.prototype.getUnmonitored = ObservedPropertySimplePU.prototype.getUnmonitored;
    SynchedPropertySimpleOneWayPU.prototype.set = ObservedPropertySimplePU.prototype.set;
    SynchedPropertySimpleOneWayPU.prototype.notifyPropertyHasChangedPU = ObservedPropertySimplePU.prototype.notifyPropertyHasChangedPU;
    SynchedPropertySimpleOneWayPU.prototype.addSubscriber = ObservedPropertySimplePU.prototype.addSubscriber;
    SynchedPropertySimpleOneWayPU.prototype.removeSubscriber = ObservedPropertySimplePU.prototype.removeSubscriber;
    SynchedPropertySimpleOneWayPU.prototype.purgeDependencyOnElmtId = ObservedPropertySimplePU.prototype.purgeDependencyOnElmtId;
    SynchedPropertySimpleOneWayPU.prototype.aboutToBeDeleted = ObservedPropertySimplePU.prototype.aboutToBeDeleted;
    SynchedPropertySimpleOneWayPU.prototype.reset = function (value) {
        if (this.value_ !== value) {
            this.value_ = value;
            notifyPropertyChanged(this);
        }
    };
    SynchedPropertySimpleOneWayPU.prototype.syncPeerHasChanged = function () {
        notifyPropertyChanged(this);
    };

    /* @Link: two-way bridge to the parent's backing ObservedProperty.  The
     * child reads through getUnmonitored() so only the child's own elmtIds
     * are recorded here; the parent's property keeps its own dependents. */
    function SynchedPropertySimpleTwoWayPU(source, owner, name) {
        this.source_ = source;
        this.owner_ = owner;
        this.name_ = name;
        initProperty(this);
        if (source && typeof source.addSubscriber === "function") {
            source.addSubscriber(this);
        }
    }
    SynchedPropertySimpleTwoWayPU.prototype.get = function () {
        recordDependency(this);
        return this.source_ ? this.source_.getUnmonitored() : undefined;
    };
    SynchedPropertySimpleTwoWayPU.prototype.getUnmonitored = function () {
        return this.source_ ? this.source_.getUnmonitored() : undefined;
    };
    SynchedPropertySimpleTwoWayPU.prototype.set = function (value) {
        if (this.source_) {
            this.source_.set(value);
        }
    };
    SynchedPropertySimpleTwoWayPU.prototype.notifyPropertyHasChangedPU = function () {
        notifyPropertyChanged(this);
    };
    SynchedPropertySimpleTwoWayPU.prototype.syncPeerHasChanged = function () {
        notifyPropertyChanged(this);
    };
    SynchedPropertySimpleTwoWayPU.prototype.addSubscriber = function (subscriber) {
        addSubscriber(this, subscriber);
    };
    SynchedPropertySimpleTwoWayPU.prototype.removeSubscriber = function (subscriber) {
        removeSubscriber(this, subscriber);
    };
    SynchedPropertySimpleTwoWayPU.prototype.purgeDependencyOnElmtId = function (elmtId) {
        delete this.dependentElmtIds_[elmtId];
    };
    SynchedPropertySimpleTwoWayPU.prototype.resetSource = function (source) {
        if (this.source_ && typeof this.source_.removeSubscriber === "function") {
            this.source_.removeSubscriber(this);
        }
        this.source_ = source;
        if (source && typeof source.addSubscriber === "function") {
            source.addSubscriber(this);
        }
    };
    SynchedPropertySimpleTwoWayPU.prototype.aboutToBeDeleted = function () {
        if (this.source_ && typeof this.source_.removeSubscriber === "function") {
            this.source_.removeSubscriber(this);
        }
        this.source_ = undefined;
        initProperty(this);
    };

    function ViewPU(parent, localStorage, elmtId) {
        this.parent_ = parent === undefined ? null : parent;
        this.localStorage_ = localStorage;
        this.elmtId_ = elmtId === undefined ? -1 : elmtId;
        this.isInitialRender_ = true;
        this.paramsGenerator_ = undefined;
        this.childrenByElmtId_ = {};
        this.dirt_ = {};
        this.updating_ = false;
    }
    ViewPU.compareNumber = function (a, b) { return a - b; };
    ViewPU.prototype.id__ = function () { return this.elmtId_; };
    ViewPU.prototype.observeComponentCreation2 = function (callback, classObject) {
        if (typeof callback !== "function") {
            return;
        }
        if (!isP8) {
            /* D0: the hand-written page hands the component a stable id and
             * renders once; no update registry, no dependency recording. */
            var self0 = this;
            callback(self0.elmtId_, self0.isInitialRender_);
            return;
        }
        var owner = this;
        var elmtId = nextElmtId++;
        var popFn = null;
        if (classObject && typeof classObject.pop === "function") {
            popFn = function () { classObject.pop(); };
        }
        var updateFn = function (updateElmtId, isInitialRender) {
            if (traceUpdates) {
                if (isInitialRender) {
                    updateEpoch.created += 1;
                } else {
                    updateEpoch.runs.push(updateElmtId);
                    updateEpoch.counts[updateElmtId] =
                        (updateEpoch.counts[updateElmtId] || 0) + 1;
                }
            }
            renderStack.push(updateElmtId);
            ViewStackProcessor.StartGetAccessRecordingFor(updateElmtId);
            try {
                callback(updateElmtId, isInitialRender);
                /* On update the compiled code does not pop its component; the
                 * real framework does it after the update function returns. */
                if (!isInitialRender && popFn !== null) {
                    popFn();
                }
            } finally {
                ViewStackProcessor.StopGetAccessRecording();
                renderStack.pop();
            }
        };
        registry[elmtId] = {
            owner: owner,
            type: undefined,
            node: undefined,
            updateFn: updateFn,
            ifBranchId: undefined
        };
        updateFn(elmtId, true);
    };
    /* Mount a child @Component.  The child's elmtId is the parent's
     * component elmtId, so updateStateVarsOfChildByElmtId can find it. */
    ViewPU.create = function (view) {
        if (!view) {
            return;
        }
        if (view.parent_ && view.elmtId_ !== undefined && view.elmtId_ >= 0) {
            view.parent_.childrenByElmtId_[view.elmtId_] = view;
        }
        if ((lifecycleEnabled || pageLifecycle) &&
                typeof view.aboutToAppear === "function") {
            view.aboutToAppear();
        }
        if (typeof view.initialRender === "function") {
            view.initialRender();
        }
    };
    ViewPU.prototype.updateStateVarsOfChildByElmtId = function (elmtId, params) {
        var child = this.childrenByElmtId_[elmtId];
        if (!child) {
            return;
        }
        if (typeof child.updateStateVars === "function") {
            child.updateStateVars(params);
        }
        var captured = params;
        child.paramsGenerator_ = function () { return captured; };
        if (typeof child.updateDirtyElements === "function") {
            child.updateDirtyElements();
        }
    };
    ViewPU.prototype.updateDirtyElements = function () {
        if (this.updating_) {
            /* A state change during build is the app's bug; the outer loop
             * (below) still drains what it can without re-entering. */
            return;
        }
        this.updating_ = true;
        var rounds = 0;
        try {
            while (Object.keys(this.dirt_).length > 0) {
                var pending = this.dirt_;
                this.dirt_ = {};
                if (traceUpdates) {
                    for (var pk in pending) {
                        if (Object.prototype.hasOwnProperty.call(pending, pk)) {
                            updateEpoch.dirty[pk] = true;
                        }
                    }
                }
                var ids = Object.keys(pending).map(Number).sort(ViewPU.compareNumber);
                for (var i = 0; i < ids.length; i++) {
                    var elmtId = ids[i];
                    var rec = registry[elmtId];
                    if (rec === undefined || rec.owner !== this ||
                            typeof rec.updateFn !== "function") {
                        continue;
                    }
                    rec.updateFn(elmtId, false);
                }
                rounds += 1;
                if (rounds > 64) {
                    fail("update-loop", "elmtId rounds>64");
                }
            }
        } finally {
            this.updating_ = false;
        }
    };
    /* ForEach: initial render walks the array once and captures each row node;
     * an update (the ForEach elmtId was marked dirty by the @State array set)
     * runs a *keyed* diff against the previous key list:
     *
     *   - a key present before is reused: its node (and every elmtId under it)
     *     is kept untouched and never re-created, so survivors keep their
     *     identity and their update functions do not run;
     *   - a key absent before is created by re-running the compiled item
     *     builder, so it gets fresh elmtIds;
     *   - a key no longer present has its subtree removed and its elmtId
     *     registrations forgotten, so no node/text residue remains;
     *   - the ForEach's children are then ordered to match the new key list
     *     exactly (a pure move, no rebuild).
     *
     * This is the facade's documented model, not a device observation: the P6
     * recordings only cover static rows, so whether real ArkUI moves or
     * re-creates a reordered keyed child cannot be read off them.  See
     * docs/P8-FACADE-GAP §12.8.  One keyed set still yields one ForEach
     * updateFn invocation; creation of a new row is initial-render work
     * (`created`), not a partial-update run. */
    ViewPU.prototype.forEachUpdateFunction = function (elmtId, array, itemGen,
                                                      keyGen) {
        if (!array || typeof itemGen !== "function") {
            return;
        }
        if (!isP8) {
            for (var i0 = 0; i0 < array.length; i0++) {
                itemGen(array[i0], i0);
            }
            return;
        }
        var forEachElmtId = elmtId;
        var rec = registry[forEachElmtId];
        if (rec === undefined || rec.type !== "ForEach") {
            /* Defensive: the compiled call always passes the ForEach elmtId,
             * but fall back to the currently rendering id if a tool emits a
             * different shape. */
            forEachElmtId = renderingElmtId();
            rec = registry[forEachElmtId];
        }
        var keyOf = typeof keyGen === "function"
            ? keyGen
            : function (item, index) { return index; };
        var keys = [];
        var known = Object.create(null);
        for (var i = 0; i < array.length; i++) {
            var key = String(keyOf(array[i], i));
            if (known[key] === true) {
                fail("foreach-duplicate-key", key);
            }
            known[key] = true;
            keys.push(key);
        }
        if (rec === undefined || rec.node === undefined) {
            /* No container to key (defensive path): plain positional build. */
            for (var d = 0; d < array.length; d++) {
                itemGen(array[d], d);
            }
            return;
        }
        var prev = rec.forEachState;
        if (prev === undefined) {
            /* Initial render: the item builder appends exactly one child. */
            var firstKeys = [];
            var firstNodes = [];
            for (var n = 0; n < array.length; n++) {
                var beforeNew = rec.node.children.length;
                itemGen(array[n], n);
                var createdNode = rec.node.children[beforeNew];
                if (createdNode === undefined) {
                    fail("foreach-item-node", keys[n]);
                }
                firstKeys.push(keys[n]);
                firstNodes.push(createdNode);
            }
            rec.forEachState = { keys: firstKeys, nodes: firstNodes };
            return;
        }
        var oldIndex = Object.create(null);
        for (var o = 0; o < prev.keys.length; o++) {
            oldIndex[prev.keys[o]] = o;
        }
        var nextNodes = [];
        var nextKeys = [];
        for (var k = 0; k < keys.length; k++) {
            var old = oldIndex[keys[k]];
            if (old !== undefined) {
                nextNodes.push(prev.nodes[old]);
                nextKeys.push(keys[k]);
                continue;
            }
            var before = rec.node.children.length;
            itemGen(array[k], k);
            var fresh = rec.node.children[before];
            if (fresh === undefined) {
                fail("foreach-item-node", keys[k]);
            }
            nextNodes.push(fresh);
            nextKeys.push(keys[k]);
        }
        for (var r = 0; r < prev.keys.length; r++) {
            if (known[prev.keys[r]] !== true) {
                clearSubtree(prev.nodes[r]);
            }
        }
        rec.node.children = nextNodes;
        rec.forEachState = { keys: nextKeys, nodes: nextNodes };
    };
    ViewPU.prototype.ifElseBranchUpdateFunction = function (branchId, branchFunc) {
        var elmtId = renderingElmtId();
        var rec = registry[elmtId];
        if (rec !== undefined) {
            if (rec.ifBranchId === branchId) {
                return;
            }
            if (rec.node !== undefined) {
                clearChildren(rec.node);
            }
            rec.ifBranchId = branchId;
        }
        if (typeof branchFunc === "function") {
            branchFunc();
        }
    };
    ViewPU.prototype.purgeVariableDependenciesOnElmtId = function () {};
    ViewPU.prototype.purgeDependencyOnElmtId = function () {};
    ViewPU.prototype.aboutToBeDeletedInternal = function () {
        for (var key in registry) {
            if (Object.prototype.hasOwnProperty.call(registry, key) &&
                    registry[key].owner === this) {
                delete registry[key];
            }
        }
    };
    ViewPU.prototype.aboutToBeDeleted = function () {};

    /* Not reached while building the first frame; installed because the same
     * record's aboutToBeDeleted loads it.  delete() is needed by teardown. */
    var SubscriberManager = {
        Get: function () { return SubscriberManager; },
        delete: function () { return false; },
        id__: function () { return -1; },
        add: function () { return undefined; }
    };
    var ViewStackProcessor = {
        StartGetAccessRecordingFor: function (elmtId) {
            recording.push(elmtId);
        },
        StopGetAccessRecording: function () {
            recording.pop();
        },
        GetElmtIdToAccountFor: function () {
            return recording.length === 0 ? -1 : recording[recording.length - 1];
        },
        AllocateNewElmetIdForNextComponent: function () { return nextElmtId++; }
    };
    var FontWeight = {
        Lighter: 0, Normal: 1, Regular: 2, Medium: 3, Bold: 4, Bolder: 5
    };
    var HorizontalAlign = { Start: 0, Center: 1, End: 2 };
    var ImageFit = {
        Contain: 0, Cover: 1, Auto: 2, Fill: 3, ScaleDown: 4, None: 5
    };
    /* P8-F enums.  The committed components and multi-module apps only ever
     * read `.Center` (Detail/multi-module `justifyContent(FlexAlign.Center)`
     * and Index `textAlign(TextAlign.Center)`); no other member is loaded by
     * any committed record.  Expose exactly that member, with the runtime's
     * real numeric value, and leave the rest absent -- the same no-fallback
     * rule as the component globals.  See docs/P8-FACADE-GAP §13. */
    var FlexAlign = { Center: 1 };
    var TextAlign = { Center: 1 };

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
    /* Opt-in facts only.  `seq` is the invocation order (duplicates kept:
     * a single elmtId can legitimately run twice in one drain), `ids`/`counts`
     * are the unique invocation multiset, `dirty` is the union of the dirt_
     * sets drained this flush, and `dependents` is the union of property
     * dependents recorded by markDependentsDirty.  A partial update with no
     * structural rebuild has ids == dirty == dependents and every count 1. */
    function sortedIdList(map) {
        var ids = [];
        for (var key in map) {
            if (Object.prototype.hasOwnProperty.call(map, key)) {
                ids.push(Number(key));
            }
        }
        ids.sort(function (a, b) { return a - b; });
        return ids;
    }
    function fmtIds(list) {
        return list.length === 0 ? "-" : list.join(",");
    }
    function recordUpdateFacts(flushNo) {
        var ids = sortedIdList(updateEpoch.counts);
        var parts = [];
        for (var i = 0; i < ids.length; i++) {
            parts.push(ids[i] + ":" + updateEpoch.counts[ids[i]]);
        }
        var dirty = sortedIdList(updateEpoch.dirty);
        var deps = sortedIdList(updateEpoch.dependents);
        print("HAPSIM-P8-VIEWPU-UPDATES flush=" + flushNo +
            " seq=" + fmtIds(updateEpoch.runs) +
            " ids=" + fmtIds(ids) +
            " counts=" + (parts.length === 0 ? "-" : parts.join(",")) +
            " dirty=" + fmtIds(dirty) +
            " dependents=" + fmtIds(deps) +
            " created=" + updateEpoch.created);
        var counts = {};
        for (var j = 0; j < ids.length; j++) {
            counts[ids[j]] = updateEpoch.counts[ids[j]];
        }
        updateHistory.push({
            flush: flushNo,
            seq: updateEpoch.runs.slice(),
            ids: ids,
            counts: counts,
            dirty: dirty,
            dependents: deps,
            created: updateEpoch.created
        });
        updateEpoch = newUpdateEpoch();
    }
    function flush() {
        var nodes = collect();
        frames += 1;
        if (traceUpdates) {
            recordUpdateFacts(frames);
        }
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
        return nodes;
    }

    /* ---- P8-E page / event helpers (chain driver only) -----------------
     * These are ordinary facade helpers with no effect on the entry path:
     * the production preload never calls them.  pageBegin saves the current
     * page's tree before a sibling record is executed into a fresh root;
     * pageBack restores it, so the page below keeps its @State-derived text
     * (for example the home count).  A tap resolves the elmtId the driver
     * found through the node's own `id` attribute and calls the compiled
     * handler unchanged. */
    function walkTree(fn) {
        function walk(node) {
            for (var i = 0; i < node.children.length; i++) {
                fn(node.children[i]);
                walk(node.children[i]);
            }
        }
        walk(root);
    }
    function findNodeByAppId(appId) {
        var found;
        walkTree(function (node) {
            if (found === undefined && node.id === appId) {
                found = node;
            }
        });
        return found;
    }
    /* Lowest elmtId whose registered component type is `type`, or -1.  Used by
     * gate drivers to name the ForEach elmtId the update trace should contain;
     * nothing on the production path calls it. */
    function elmtIdOfType(type) {
        var ids = [];
        for (var key in registry) {
            if (Object.prototype.hasOwnProperty.call(registry, key) &&
                    registry[key].type === type &&
                    registry[key].node !== undefined) {
                ids.push(Number(key));
            }
        }
        ids.sort(ViewPU.compareNumber);
        return ids.length === 0 ? -1 : ids[0];
    }
    function pageNewRoot() {
        root = { type: "root", children: [] };
        stack = [root];
    }
    function pageBegin() {
        pageStack.push({ root: root, stack: stack });
        pageNewRoot();
    }
    function pageReplace() {
        pageNewRoot();
    }
    function pageBack() {
        if (pageStack.length === 0) {
            fail("page-back", "empty");
        }
        var prev = pageStack.pop();
        root = prev.root;
        stack = prev.stack;
    }
    function tapElmtId(elmtId) {
        var rec = registry[elmtId];
        var h = handlers[elmtId];
        if (h === undefined ||
                (typeof h.onClick !== "function" &&
                 typeof h.onChange !== "function")) {
            return "missing";
        }
        var node = rec !== undefined ? rec.node : undefined;
        try {
            if (node !== undefined && node.type === "Toggle" &&
                    typeof h.onChange === "function") {
                h.onChange(!node.isOn);
            } else if (typeof h.onClick === "function") {
                h.onClick({});
            } else {
                return "missing";
            }
        } catch (e) {
            var errorName = e && e.name ? String(e.name) : "Error";
            var message = e && e.message ? String(e.message) : String(e);
            if (globalThis.__hapsimKitMocks === undefined) {
                return "import-missing:" + errorName + ":" + message;
            }
            return "threw:" + errorName + ":" + message;
        }
        return "ok";
    }
    function listOffset(appId, offset) {
        var node = findNodeByAppId(appId);
        if (node === undefined || node.type !== "List") {
            return -1;
        }
        /* Honest P8-E scope: every row stays built; only the offset recorded
         * on the List node changes.  This is not virtualization and the gate
         * labels it as such.  The returned count is the ListItem descendants
         * actually in the tree, so the gate can prove the full build survived
         * the scroll. */
        node.scrollOffset = offset;
        var built = 0;
        (function walk(listNode) {
            for (var i = 0; i < listNode.children.length; i++) {
                if (listNode.children[i].type === "ListItem") {
                    built += 1;
                }
                walk(listNode.children[i]);
            }
        })(node);
        return built;
    }
    function frameNodes() {
        return collect();
    }

    function makeTeardown(instance) {
        return function () {
            if (instance && typeof instance.aboutToDisappear === "function") {
                instance.aboutToDisappear();
            }
            if (instance && typeof instance.aboutToBeDeleted === "function") {
                instance.aboutToBeDeleted();
            }
        };
    }

    function registerNamedRoute(builder, name, routeOptions) {
        var instance = builder();
        if ((lifecycleEnabled || pageLifecycle) && instance &&
                typeof instance.aboutToAppear === "function") {
            /* Only the fixture/gate driver opts in: the committed complex
             * Index's aboutToAppear imports hilog and calls setTimeout, which
             * this host facade cannot provide.  See docs/P8-FACADE-GAP §11. */
            instance.aboutToAppear();
        }
        if (instance && typeof instance.initialRender === "function") {
            instance.initialRender();
        }
        flush();
        if (typeof opts.drive === "function") {
            opts.drive(instance, flush, makeTeardown(instance));
        }
    }

    if (isP8) {
        globalThis.ViewPU = ViewPU;
        globalThis.Column = Column;
        globalThis.Text = Text;
        globalThis.Row = Row;
        globalThis.Button = Button;
        globalThis.Image = Image;
        globalThis.Toggle = Toggle;
        globalThis.ToggleType = ToggleType;
        globalThis.List = List;
        globalThis.ForEach = ForEach;
        globalThis.If = If;
        globalThis.ListItem = ListItem;
        globalThis.Grid = Grid;
        globalThis.GridItem = GridItem;
        globalThis.Swiper = Swiper;
        globalThis.ObservedPropertySimplePU = ObservedPropertySimplePU;
        globalThis.ObservedPropertyObjectPU = ObservedPropertyObjectPU;
        globalThis.SynchedPropertySimpleOneWayPU = SynchedPropertySimpleOneWayPU;
        globalThis.SynchedPropertySimpleTwoWayPU = SynchedPropertySimpleTwoWayPU;
        globalThis.SubscriberManager = SubscriberManager;
        globalThis.ViewStackProcessor = ViewStackProcessor;
        globalThis.FontWeight = FontWeight;
        globalThis.HorizontalAlign = HorizontalAlign;
        globalThis.ImageFit = ImageFit;
        globalThis.FlexAlign = FlexAlign;
        globalThis.TextAlign = TextAlign;
        globalThis.registerNamedRoute = registerNamedRoute;

        /* The ledger is this list, not the install statements above: after the
         * installs, check every REQUIRED name on globalThis itself.  Deleting
         * an install line for a name the first frame does not touch (for
         * example SubscriberManager, loaded only by aboutToBeDeleted) must
         * still make the facade fail here, otherwise FACADE-OK would claim a
         * global that is not there.  HAPSIM-P8-FACADE-OK reuses this same
         * list; there is no second hand-written roster to drift.  P8-D added
         * If and the two SynchedProperty*PU classes the fixture's compiled
         * if/else and @Prop/@Link require.  P8-F adds the five names the
         * committed components HAP's Index/Detail records load: Grid,
         * GridItem, Swiper, FlexAlign and TextAlign. */
        var REQUIRED = ["ViewPU", "Column", "Text", "Row", "Button", "Image",
            "Toggle", "ToggleType", "List", "ForEach", "If", "ListItem",
            "Grid", "GridItem", "Swiper",
            "ObservedPropertySimplePU",
            "ObservedPropertyObjectPU", "SynchedPropertySimpleOneWayPU",
            "SynchedPropertySimpleTwoWayPU", "SubscriberManager",
            "ViewStackProcessor", "FontWeight", "HorizontalAlign", "ImageFit",
            "FlexAlign", "TextAlign", "registerNamedRoute"];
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
        ViewPU: ViewPU,
        /* Empty unless options.updates was set; exposed so a gate driver can
         * read the same facts the typed line prints, without a second facade. */
        updateFacts: function () { return updateHistory; },
        /* P8-E chain-driver surface (unused by the production preload). */
        flush: flush,
        pageBegin: pageBegin,
        pageBack: pageBack,
        pageReplace: pageReplace,
        tap: tapElmtId,
        elmtIdForAppId: function (appId) {
            var node = findNodeByAppId(appId);
            return node !== undefined && node.elmtId !== undefined
                ? node.elmtId : -1;
        },
        elmtIdOfType: elmtIdOfType,
        scrollList: listOffset,
        setPageLifecycle: function (on) { pageLifecycle = on === true; }
    };
}
