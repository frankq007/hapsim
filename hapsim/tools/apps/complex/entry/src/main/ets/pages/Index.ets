/*
 * P6-1B home page.
 *
 * Real app shape: a title, a resource-backed locale line, an async setTimeout
 * state update, a media image, a counter driven by @State, a List + ForEach
 * feed (each row a Button with a stable inspector id) and a settings entry.
 * Every interactive node carries a `p6_*` id so uitest can locate it without
 * hard-coded coordinates.
 */

import { hilog } from '@kit.PerformanceAnalysisKit';
import { router } from '@kit.ArkUI';

const DOMAIN = 0xF002;
const TAG = 'HAPSIM_P6';

@Entry
@Component
struct Index {
  @State count: number = 0;
  @State asyncValue: string = 'pending';
  @State items: string[] = ['alpha', 'bravo', 'charlie', 'delta', 'echo'];

  aboutToAppear(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_HOME_APPEAR');
    // Async state update: the page renders "pending" first, then "done" after
    // one second. The hilog marker proves the timer actually fired on device.
    setTimeout(() => {
      this.asyncValue = 'done';
      hilog.info(DOMAIN, TAG, 'HAPSIM_P6_ASYNC_DONE ticks=1 count=%{public}d', this.count);
    }, 1000);
  }

  build() {
    Column({ space: 10 }) {
      Text('P6 COMPLEX HOME')
        .id('p6_home_title')
        .fontSize(26)
        .fontWeight(FontWeight.Bold)
        .fontColor('#101010')

      Row({ space: 6 }) {
        Text('P6-LOCALE:')
          .id('p6_home_locale_label')
          .fontSize(14)
          .fontColor('#334455')
        Text($r('app.string.p6_locale_greeting'))
          .id('p6_home_locale')
          .fontSize(14)
          .fontColor('#0A6B2D')
      }

      Text(`P6-ASYNC: ${this.asyncValue}`)
        .id('p6_home_async')
        .fontSize(16)
        .fontColor('#663300')

      Image($r('app.media.p6_badge'))
        .id('p6_home_image')
        .width(96)
        .height(96)
        .objectFit(ImageFit.Contain)

      Text(`P6-COUNT: ${this.count}`)
        .id('p6_home_count')
        .fontSize(18)
        .fontColor('#0A6B2D')

      Button(`TAP (${this.count})`)
        .id('p6_home_tap')
        .width(220)
        .height(46)
        .fontSize(16)
        .onClick(() => {
          this.count += 1;
          hilog.info(DOMAIN, TAG, 'HAPSIM_P6_TAP count=%{public}d', this.count);
        })

      List({ space: 6 }) {
        ForEach(this.items, (item: string, index: number) => {
          ListItem() {
            Button(`OPEN ${item}`)
              .id(`p6_item_${index}`)
              .width('100%')
              .height(42)
              .fontSize(15)
              .onClick(() => {
                hilog.info(DOMAIN, TAG, 'HAPSIM_P6_NAV_DETAIL item=%{public}s', item);
                router.pushUrl({ url: 'pages/Detail', params: { item: item } })
                  .catch((err: Error) => {
                    hilog.error(DOMAIN, TAG, 'pushUrl Detail failed: %{public}s', JSON.stringify(err));
                  });
              })
          }
        }, (item: string) => item)
      }
      .id('p6_home_list')
      .width('100%')
      .height(236)

      Button('SETTINGS')
        .id('p6_home_settings')
        .width(220)
        .height(46)
        .fontSize(16)
        .onClick(() => {
          hilog.info(DOMAIN, TAG, 'HAPSIM_P6_NAV_SETTINGS');
          router.pushUrl({ url: 'pages/Settings' })
            .catch((err: Error) => {
              hilog.error(DOMAIN, TAG, 'pushUrl Settings failed: %{public}s', JSON.stringify(err));
            });
        })
    }
    .width('100%')
    .height('100%')
    .padding({ top: 48, left: 20, right: 20, bottom: 16 })
    .backgroundColor('#F2F4F8')
    .alignItems(HorizontalAlign.Start)
  }
}
