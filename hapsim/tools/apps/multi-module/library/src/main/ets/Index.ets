/*
 * P6-2B shared library (packaged as an HSP). The entry HAP imports both the
 * constant and the function, so a missing HSP surfaces as a module-load
 * failure rather than a silently-blank label.
 */

export const MULTI_LABEL: string = 'FROM-HSP-LIBRARY';

export function buildLabel(source: string): string {
  return `P6-LIBRARY: ${source}`;
}
