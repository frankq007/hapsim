/*
 * P8-E @ohos:router mock (page-stack state only).
 *
 * The committed complex HAP imports router from @kit.ArkUI (compiled to
 * @ohos:router).  This module is built into the mock package registered by
 * SetMockModuleList.  Supported surface, and nothing else:
 *
 *   pushUrl(options)    -> Promise<void>, pushes {url, params}
 *   back()              -> void, pops the top entry (empty stack: no-op)
 *   getParams()         -> the top entry's params ({} when empty)
 *
 * replaceUrl, clear, push, pop, getLength, getState and every other API are
 * deliberately absent: a call gets the runtime's own TypeError (a typed red at
 * the gate), never a silent {} or no-op pretending to work.  This boundary is
 * recorded in docs/P8-FACADE-GAP.md.  No page record is executed here; the
 * mock only records the request in globalThis.__hapsimP8Router.nav for the
 * engine/chain driver, which executes the sibling record on the same VM.
 *
 * Every call re-checks the registration marker the module sets at evaluation
 * time.  If a kit import is unresolved at call time (or the mock module was
 * never executed by the runtime's registration path), the call throws instead
 * of serving a stack from an unregistered shim; the facade classifies that as
 * HAPSIM-P8-CHAIN-EVENT-IMPORT-MISSING.
 */
const G: any = globalThis as any;
if (G.__hapsimKitMocks === undefined) {
  G.__hapsimKitMocks = {};
}
G.__hapsimKitMocks.router = true;

interface RouteEntry {
  url: string;
  params: Record<string, any>;
}

interface NavEvent {
  kind: string;
  url: string;
  params: Record<string, any>;
}

interface RouterState {
  stack: RouteEntry[];
  nav: NavEvent | null;
}

function requireRegistered(): void {
  if (G.__hapsimKitMocks === undefined || G.__hapsimKitMocks.router !== true) {
    throw new Error("hapsim kit shim not registered: @ohos:router");
  }
}

function state(): RouterState {
  if (G.__hapsimP8Router === undefined) {
    G.__hapsimP8Router = { stack: [], nav: null };
  }
  return G.__hapsimP8Router as RouterState;
}

function paramsOf(options: any): Record<string, any> {
  if (options && typeof options === "object" && options.params &&
      typeof options.params === "object") {
    return options.params;
  }
  return {};
}

function urlOf(options: any): string {
  if (options && typeof options === "object" && typeof options.url === "string") {
    return options.url;
  }
  return "";
}

function record(kind: string, url: string, params: Record<string, any>): void {
  const s: RouterState = state();
  s.nav = { kind: kind, url: url, params: params };
  print("HAPSIM-P8-CHAIN-ROUTER " + kind +
    " url=" + (url.length === 0 ? "-" : url));
}

export default {
  pushUrl: function (options: any): Promise<void> {
    requireRegistered();
    const s: RouterState = state();
    const params: Record<string, any> = paramsOf(options);
    s.stack.push({ url: urlOf(options), params: params });
    record("pushUrl", urlOf(options), params);
    return Promise.resolve();
  },
  back: function (): void {
    requireRegistered();
    const s: RouterState = state();
    if (s.stack.length > 0) {
      s.stack.pop();
    }
    record("back", "", {});
  },
  getParams: function (): Record<string, any> {
    requireRegistered();
    const s: RouterState = state();
    if (s.stack.length === 0) {
      return {};
    }
    return s.stack[s.stack.length - 1].params;
  },
};
