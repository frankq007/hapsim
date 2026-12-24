/*
 * P6-2B home page. The label comes from the shared library HSP; if the HSP is
 * not installed the module cannot load, which is exactly the failure mode this
 * demo exists to observe.
 */

import { hilog } from '@kit.PerformanceAnalysisKit';
import { MULTI_LABEL, buildLabel } from 'library';

const DOMAIN = 0xF003;
const TAG = 'HAPSIM_P6MULTI';

@Entry
@Component
struct Index {
  @State label: string = buildLabel(MULTI_LABEL);

  aboutToAppear(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6MULTI_HOME_APPEAR label=%{public}s', this.label);
  }

  build() {
    Column({ space: 12 }) {
      Text('P6 MULTI-MODULE HOME')
        .id('p6m_home_title')
        .fontSize(26)
        .fontWeight(FontWeight.Bold)
        .fontColor('#101010')

      Text(this.label)
        .id('p6m_home_library_text')
        .fontSize(18)
        .fontColor('#0A6B2D')
    }
    .width('100%')
    .height('100%')
    .justifyContent(FlexAlign.Center)
    .backgroundColor('#FFFFFF')
  }
}
