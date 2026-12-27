/*
 * Keyed ForEach reorder observation page.
 *
 * Three rows in a keyed ForEach inside a List; the builder prints one hilog
 * line per execution (HAPSIM_FR_BUILDER key=<item>), and a real compiled
 * onClick assigns the same three keys in a new order. A device recording of
 * this page answers whether ArkUI moves or recreates the surviving rows:
 *
 *   - UITree hashcode per `.id('fr_row_<item>')` before vs after the reorder
 *     (same hashcode = moved, new hashcode = recreated);
 *   - whether the builder hilog line runs again for a surviving key.
 *
 * Deliberately minimal: one @State array, no timers, no other device modules.
 */

import { hilog } from '@kit.PerformanceAnalysisKit';

const DOMAIN = 0xF003;
const TAG = 'HAPSIM_FR';

@Entry
@Component
struct Index {
  @State items: string[] = ['one', 'two', 'three'];

  /* Called from inside the item builder, so it runs exactly once per builder
   * execution. The ArkTS UI syntax forbids a bare statement in the builder
   * body; an attribute argument is evaluated during the build. */
  private rowFontSize(item: string): number {
    hilog.info(DOMAIN, TAG, 'HAPSIM_FR_BUILDER key=%{public}s', item);
    return 18;
  }

  build() {
    Column({ space: 12 }) {
      List({ space: 4 }) {
        ForEach(this.items, (item: string) => {
          ListItem() {
            Text(`ROW ${item}`)
              .id(`fr_row_${item}`)
              .fontSize(this.rowFontSize(item))
          }
        }, (item: string) => item)
      }
      .id('fr_list')
      .height(240)

      Button('REORDER')
        .id('fr_reorder')
        .width(200)
        .height(44)
        .onClick(() => {
          this.items = ['three', 'one', 'two'];
        })
    }
    .width('100%')
    .padding(16)
  }
}
