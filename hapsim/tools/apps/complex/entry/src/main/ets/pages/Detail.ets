/*
 * P6-1B detail page.
 *
 * Reached by a real `router.pushUrl` from the home list. It reads the selected
 * item from the router params (not from shared page state), so the navigation
 * genuinely carries data across pages.
 */

import { hilog } from '@kit.PerformanceAnalysisKit';
import { router } from '@kit.ArkUI';

const DOMAIN = 0xF002;
const TAG = 'HAPSIM_P6';

@Entry
@Component
struct Detail {
  @State item: string = 'unknown';

  aboutToAppear(): void {
    const params: Record<string, string> = router.getParams() as Record<string, string>;
    if (params !== undefined && params !== null && params['item'] !== undefined) {
      this.item = params['item'];
    }
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_DETAIL_APPEAR item=%{public}s', this.item);
  }

  build() {
    Column({ space: 14 }) {
      Text('P6 DETAIL')
        .id('p6_detail_title')
        .fontSize(26)
        .fontWeight(FontWeight.Bold)
        .fontColor('#101010')

      Text(`P6-DETAIL-ITEM: ${this.item}`)
        .id('p6_detail_item')
        .fontSize(18)
        .fontColor('#0A6B2D')

      Text('P6-DETAIL-FIELD: region=east')
        .id('p6_detail_field')
        .fontSize(15)
        .fontColor('#334455')

      Text('P6-DETAIL-FIELD: status=ready')
        .id('p6_detail_field2')
        .fontSize(15)
        .fontColor('#334455')

      Button('BACK')
        .id('p6_detail_back')
        .width(220)
        .height(46)
        .fontSize(16)
        .onClick(() => {
          hilog.info(DOMAIN, TAG, 'HAPSIM_P6_BACK_DETAIL');
          router.back();
        })
    }
    .width('100%')
    .height('100%')
    .padding({ top: 56, left: 20, right: 20 })
    .backgroundColor('#F2F4F8')
    .alignItems(HorizontalAlign.Start)
  }
}
