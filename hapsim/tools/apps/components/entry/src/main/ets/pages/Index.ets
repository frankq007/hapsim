/*
 * P6 components home page.
 *
 * A title, an Image, a state line, a button that performs a real
 * `router.pushUrl` to the second page, and a scrollable Grid whose 60 cells
 * overflow the viewport: `swipe:cmp_grid` at the scripted velocity flings it
 * to the scroll clamp, so the last cell becomes visible and the frame/canonical
 * text changes for a reason the script can assert.
 */

import { hilog } from '@kit.PerformanceAnalysisKit';
import { router } from '@kit.ArkUI';

const DOMAIN = 0xF003;
const TAG = 'HAPSIM_CMP';

@Entry
@Component
struct Index {
  @State cells: number[] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9,
    10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
    20, 21, 22, 23, 24, 25, 26, 27, 28, 29,
    30, 31, 32, 33, 34, 35, 36, 37, 38, 39,
    40, 41, 42, 43, 44, 45, 46, 47, 48, 49,
    50, 51, 52, 53, 54, 55, 56, 57, 58, 59
  ];

  aboutToAppear(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_HOME_APPEAR');
  }

  build() {
    Column({ space: 8 }) {
      Text('P6 COMPONENTS HOME')
        .id('cmp_home_title')
        .fontSize(24)
        .fontWeight(FontWeight.Bold)
        .fontColor('#101010')

      Image($r('app.media.cmp_badge'))
        .id('cmp_home_image')
        .width(56)
        .height(56)
        .objectFit(ImageFit.Contain)

      Text('CMP-STATE: ready')
        .id('cmp_home_state')
        .fontSize(15)
        .fontColor('#0A6B2D')

      Button('OPEN DETAIL')
        .id('cmp_home_open')
        .width(220)
        .height(44)
        .fontSize(16)
        .onClick(() => {
          hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_NAV_DETAIL');
          router.pushUrl({ url: 'pages/Detail' })
            .catch((err: Error) => {
              hilog.error(DOMAIN, TAG, 'pushUrl Detail failed: %{public}s', JSON.stringify(err));
            });
        })

      Grid() {
        ForEach(this.cells, (n: number) => {
          GridItem() {
            Text(`CMP-CELL-${n}`)
              .id(`cmp_cell_${n}`)
              .width('100%')
              .height(40)
              .fontSize(14)
              .fontColor('#223344')
              .textAlign(TextAlign.Center)
              .backgroundColor('#FFFFFF')
          }
        }, (n: number) => n.toString())
      }
      .id('cmp_grid')
      .columnsTemplate('1fr 1fr 1fr')
      .columnsGap(6)
      .rowsGap(6)
      .width('100%')
      .layoutWeight(1)
    }
    .width('100%')
    .height('100%')
    .padding({ top: 32, left: 16, right: 16, bottom: 12 })
    .backgroundColor('#F2F4F8')
    .alignItems(HorizontalAlign.Start)
  }
}
