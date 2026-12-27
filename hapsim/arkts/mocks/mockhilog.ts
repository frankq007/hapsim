/*
 * P8-E @ohos:hilog mock (observable sink only).
 *
 * The committed complex HAP imports hilog from @kit.PerformanceAnalysisKit
 * (compiled to @ohos:hilog).  This module is built into a mock package and
 * registered by the runtime's own SetMockModuleList; it is not a logging
 * system.  Every call prints one machine-readable line on stdout so the gate
 * can prove the real compiled handler ran:
 *
 *   HAPSIM-P8-CHAIN-HILOG <level> <tag> <formatted message>
 *
 * Formatting understands the %{public}s/d/i/f/j subset the committed app
 * uses (and bare %s/%d for convenience).  Unknown verbs are left verbatim.
 * No file, socket, or hilog service is touched: this is a sink, not a logging
 * system, and the boundary is recorded in docs/P8-FACADE-GAP.md.
 */
const G: any = globalThis as any;
if (G.__hapsimKitMocks === undefined) {
  G.__hapsimKitMocks = {};
}
G.__hapsimKitMocks.hilog = true;

function stringify(value: any): string {
  if (value === undefined) {
    return "undefined";
  }
  if (value === null) {
    return "null";
  }
  return String(value);
}

function render(fmt: string, args: any[], first: number): string {
  let index = first;
  return String(fmt).replace(/%\{(?:public|private)\}([sdifj])|%([sdifj])/g,
    (match: string, braced: string, bare: string): string => {
      const kind: string = braced !== undefined && braced !== null ? braced : bare;
      const value = index < args.length ? args[index] : undefined;
      index += 1;
      switch (kind) {
        case "d":
        case "i":
          return value === undefined ? match : Number(value).toString();
        case "f":
          return value === undefined ? match : Number(value).toString();
        case "j":
          return stringify(value);
        default:
          return stringify(value);
      }
    });
}

function requireRegistered(): void {
  if (G.__hapsimKitMocks === undefined || G.__hapsimKitMocks.hilog !== true) {
    throw new Error("hapsim kit shim not registered: @ohos:hilog");
  }
}

function sink(level: string, tag: string, fmt: string, args: any[]): void {
  requireRegistered();
  const message: string = render(stringify(fmt), args, 0);
  print("HAPSIM-P8-CHAIN-HILOG " + level + " " + stringify(tag) + " " + message);
}

export default {
  debug: function (domain: number, tag: string, fmt: string, ...args: any[]): void {
    sink("debug", tag, fmt, args);
  },
  info: function (domain: number, tag: string, fmt: string, ...args: any[]): void {
    sink("info", tag, fmt, args);
  },
  warn: function (domain: number, tag: string, fmt: string, ...args: any[]): void {
    sink("warn", tag, fmt, args);
  },
  error: function (domain: number, tag: string, fmt: string, ...args: any[]): void {
    sink("error", tag, fmt, args);
  },
  fatal: function (domain: number, tag: string, fmt: string, ...args: any[]): void {
    sink("fatal", tag, fmt, args);
  },
  isLoggable: function (domain: number, tag: string, level: number): boolean {
    return false;
  },
  setMinLogLevel: function (level: number): void {
  },
  setScopedMinLogLevel: function (level: number): void {
  },
  getMinLogLevel: function (): number {
    return 0;
  },
};
