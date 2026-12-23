/*
 * P5-D4-O4 validation page.
 *
 * Every element below has a stable inspector id (`o4_*`) so the UITree dump
 * can be asserted without relying on coordinates. `o4_swatch` is a solid
 * colour region used for a coarse pixel check; `o4_button` proves that a real
 * click reaches ArkUI and mutates state.
 */

import { hilog } from '@kit.PerformanceAnalysisKit';

const DOMAIN = 0xF001;
const TAG = 'HAPSIM_O4';

@Entry
@Component
struct Index {
  @State count: number = 0;
  @State lastAction: string = 'none';

  build() {
    Column({ space: 14 }) {
      Text('HAPSIM O4 DEMO')
        .id('o4_title')
        .fontSize(30)
        .fontWeight(FontWeight.Bold)
        .fontColor('#101010')

      Text('bundle: com.hapsim.o4demo')
        .id('o4_bundle')
        .fontSize(16)
        .fontColor('#334455')

      Row()
        .id('o4_swatch')
        .width('80%')
        .height(72)
        .backgroundColor('#FF3366')
        .borderRadius(8)

      Text(`HAPSIM-O4-COUNT: ${this.count}`)
        .id('o4_count')
        .fontSize(24)
        .fontColor('#0A6B2D')

      Button(`TAP ME (${this.count})`)
        .id('o4_button')
        .width('60%')
        .height(56)
        .fontSize(20)
        .onClick(() => {
          this.count += 1;
          this.lastAction = `tap-${this.count}`;
          hilog.info(DOMAIN, TAG, 'HAPSIM-O4-TAP count=%{public}d', this.count);
        })

      Text(`HAPSIM-O4-LAST: ${this.lastAction}`)
        .id('o4_last')
        .fontSize(16)
        .fontColor('#663300')
    }
    .width('100%')
    .height('100%')
    .padding({ top: 96, left: 24, right: 24 })
    .backgroundColor('#F2F4F8')
    .alignItems(HorizontalAlign.Center)
  }
}
