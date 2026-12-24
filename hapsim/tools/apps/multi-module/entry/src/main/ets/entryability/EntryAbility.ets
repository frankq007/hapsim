/*
 * P6-2B multi-module entry ability.
 *
 * Logs to HAPSIM_P6MULTI through the whole lifecycle so the emulator evidence
 * distinguishes "the entry HAP started" from "the entry HAP started but the
 * HSP it depends on is missing". The home page imports a value from the
 * shared library HSP, which is what makes the bundle genuinely HSP-dependent.
 */

import { AbilityConstant, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';

const DOMAIN = 0xF003;
const TAG = 'HAPSIM_P6MULTI';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    try {
      this.context.getApplicationContext().setColorMode(ConfigurationConstant.ColorMode.COLOR_MODE_LIGHT);
    } catch (err) {
      hilog.error(DOMAIN, TAG, 'setColorMode failed: %{public}s', JSON.stringify(err));
    }
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6MULTI_ABILITY_CREATE');
  }

  onDestroy(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6MULTI_ABILITY_DESTROY');
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6MULTI_WINDOW_STAGE_CREATE');
    windowStage.loadContent('pages/Index', (err) => {
      if (err.code) {
        hilog.error(DOMAIN, TAG, 'loadContent failed: %{public}s', JSON.stringify(err));
        return;
      }
      hilog.info(DOMAIN, TAG, 'HAPSIM_P6MULTI_CONTENT_LOADED pages/Index');
    });
  }

  onForeground(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6MULTI_FOREGROUND');
  }
}
