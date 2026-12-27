export default {
  debug: function (d: number, t: string, f: string): void { print('P8E-MOCK-HILOG debug ' + t + ' ' + f); },
  info: function (d: number, t: string, f: string): void { print('P8E-MOCK-HILOG info ' + t + ' ' + f); },
  warn: function (d: number, t: string, f: string): void { print('P8E-MOCK-HILOG warn ' + t + ' ' + f); },
  error: function (d: number, t: string, f: string): void { print('P8E-MOCK-HILOG error ' + t + ' ' + f); },
  isLoggable: function (d: number, t: string, l: number): boolean { return false; },
  setMinLogLevel: function (l: number): void {},
};
