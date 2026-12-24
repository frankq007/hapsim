/*
 * P6-1B settings page.
 *
 * Reached by real router navigation from the home page. The list is taller
 * than the viewport so `uitest uiInput swipe` has to scroll to reach the tail
 * marker; the switch is a second @State-driven control.
 */

import { hilog } from '@kit.PerformanceAnalysisKit';
import { router } from '@kit.ArkUI';

const DOMAIN = 0xF002;
const TAG = 'HAPSIM_P6';

@Entry
@Component
struct Settings {
  @State switchOn: boolean = false;
  @State rows: number[] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9,
    10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
    20, 21, 22, 23
  ];

  aboutToAppear(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_SETTINGS_APPEAR');
  }

  build() {
    Column({ space: 10 }) {
      Text('P6 SETTINGS')
        .id('p6_settings_title')
        .fontSize(26)
        .fontWeight(FontWeight.Bold)
        .fontColor('#101010')

      Row({ space: 10 }) {
        Text('P6-SETTINGS-TOGGLE:')
          .id('p6_settings_toggle_label')
          .fontSize(15)
          .fontColor('#334455')
        Toggle({ type: ToggleType.Switch, isOn: this.switchOn })
          .id('p6_settings_toggle')
          .onChange((isOn: boolean) => {
            this.switchOn = isOn;
            hilog.info(DOMAIN, TAG, 'HAPSIM_P6_TOGGLE on=%{public}s', isOn ? 'true' : 'false');
          })
      }

      Text(`P6-SETTINGS-STATE: ${this.switchOn ? 'on' : 'off'}`)
        .id('p6_settings_state')
        .fontSize(16)
        .fontColor('#0A6B2D')

      Text($r('app.string.p6_locale_greeting'))
        .id('p6_settings_locale')
        .fontSize(14)
        .fontColor('#0A6B2D')

      List({ space: 4 }) {
        ForEach(this.rows, (n: number) => {
          ListItem() {
            Text(`P6-SETTING-ROW-${n}`)
              .id(`p6_settings_row_${n}`)
              .width('100%')
              .height(38)
              .fontSize(15)
              .fontColor('#223344')
          }
        }, (n: number) => n.toString())
        ListItem() {
          Text('P6-SETTINGS-TAIL')
            .id('p6_settings_tail')
            .width('100%')
            .height(38)
            .fontSize(15)
            .fontWeight(FontWeight.Bold)
            .fontColor('#B00020')
        }
      }
      .id('p6_settings_rows')
      .width('100%')
      .layoutWeight(1)

      Button('BACK')
        .id('p6_settings_back')
        .width(220)
        .height(46)
        .fontSize(16)
        .onClick(() => {
          hilog.info(DOMAIN, TAG, 'HAPSIM_P6_BACK_SETTINGS');
          router.back();
        })
    }
    .width('100%')
    .height('100%')
    .padding({ top: 48, left: 20, right: 20, bottom: 16 })
    .backgroundColor('#F2F4F8')
    .alignItems(HorizontalAlign.Start)
  }
}
