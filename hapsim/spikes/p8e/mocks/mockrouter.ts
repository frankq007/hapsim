export default {
  pushUrl: function (o: any): Promise<void> { print('P8E-MOCK-ROUTER pushUrl ' + (o && o.url ? o.url : '?')); return Promise.resolve(); },
  replaceUrl: function (o: any): Promise<void> { print('P8E-MOCK-ROUTER replaceUrl ' + (o && o.url ? o.url : '?')); return Promise.resolve(); },
  back: function (): void { print('P8E-MOCK-ROUTER back'); },
  getParams: function (): any { print('P8E-MOCK-ROUTER getParams'); return {}; },
  clear: function (): void {},
};
