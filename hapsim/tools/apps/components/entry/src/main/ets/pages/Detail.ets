/*
 * P6 components detail page.
 *
 * Reached by a real `router.pushUrl` from the home page. Hosts a Swiper with
 * two slides (a component type the complex app does not use) so the canonical
 * UITree of this page is structurally different from the home page; `key:Back`
 * in the script returns to the home page.
 */

import { hilog } from '@kit.PerformanceAnalysisKit';
import { router } from '@kit.ArkUI';

const DOMAIN = 0xF003;
const TAG = 'HAPSIM_CMP';

@Entry
@Component
struct Detail {
  aboutToAppear(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_DETAIL_APPEAR');
  }

  build() {
    Column({ space: 12 }) {
      Text('CMP DETAIL')
        .id('cmp_detail_title')
        .fontSize(24)
        .fontWeight(FontWeight.Bold)
        .fontColor('#101010')

      Text('CMP-DETAIL: swiper')
        .id('cmp_detail_note')
        .fontSize(15)
        .fontColor('#334455')

      Swiper() {
        Column() {
          Text('CMP-SLIDE-ONE')
            .id('cmp_slide_0')
            .fontSize(18)
            .fontColor('#0A6B2D')
        }
        .width('100%')
        .height('100%')
        .justifyContent(FlexAlign.Center)

        Column() {
          Text('CMP-SLIDE-TWO')
            .id('cmp_slide_1')
            .fontSize(18)
            .fontColor('#B00020')
        }
        .width('100%')
        .height('100%')
        .justifyContent(FlexAlign.Center)
      }
      .id('cmp_swiper')
      .index(0)
      .autoPlay(false)
      .loop(false)
      .indicator(true)
      .width('100%')
      .height(160)

      Button('BACK')
        .id('cmp_detail_back')
        .width(220)
        .height(44)
        .fontSize(16)
        .onClick(() => {
          hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_BACK_DETAIL');
          router.back();
        })
    }
    .width('100%')
    .height('100%')
    .padding({ top: 40, left: 16, right: 16 })
    .backgroundColor('#F2F4F8')
    .alignItems(HorizontalAlign.Start)
  }
}
