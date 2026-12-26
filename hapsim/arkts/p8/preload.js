/*
 * P8 entry preload script (thin shell).
 *
 *   arkts/p8/build.sh concatenates arkts/facade/facade.js ahead of this file
 *   and compiles the pair as a plain script abc.  The engine's entry path
 *   executes that script with JSNApi::Execute before it runs the committed
 *   HAP's own ets/modules.abc Index record on the same VM.
 *
 * All facade semantics live in arkts/facade/facade.js.  This file only
 * selects the P8 mode; there is deliberately no second implementation here.
 */
(function () {
    hapsimFacadeInstall("p8");
})();
