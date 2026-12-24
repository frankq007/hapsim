/*
 * P6-1B complex validation app.
 *
 * A real ArkTS UIAbility that is deliberately more app-shaped than the O4
 * demo: three pages (home / detail / settings) reached with real router
 * navigation, a List + ForEach feed, media and multi-locale string resources,
 * and an async setTimeout state update logged as a `HAPSIM_P6_*` hilog line.
 */

import { AbilityConstant, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';

const DOMAIN = 0xF002;
const TAG = 'HAPSIM_P6';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    try {
      this.context.getApplicationContext().setColorMode(ConfigurationConstant.ColorMode.COLOR_MODE_LIGHT);
    } catch (err) {
      hilog.error(DOMAIN, TAG, 'setColorMode failed: %{public}s', JSON.stringify(err));
    }
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_ABILITY_CREATE');
  }

  onDestroy(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_ABILITY_DESTROY');
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_WINDOW_STAGE_CREATE');
    windowStage.loadContent('pages/Index', (err) => {
      if (err.code) {
        hilog.error(DOMAIN, TAG, 'loadContent failed: %{public}s', JSON.stringify(err));
        return;
      }
      hilog.info(DOMAIN, TAG, 'HAPSIM_P6_CONTENT_LOADED pages/Index');
    });
  }

  onWindowStageDestroy(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_WINDOW_STAGE_DESTROY');
  }

  onForeground(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_FOREGROUND');
  }

  onBackground(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_BACKGROUND');
  }
}
