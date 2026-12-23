/*
 * P5-D4-O4 validation app.
 *
 * A deliberately small but real ArkTS UIAbility. The page exercises the parts
 * we need evidence for on a real HarmonyOS stack: text, a coloured box, a
 * button with a click handler, and a state update that rewrites a Text node.
 */

import { AbilityConstant, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';

const DOMAIN = 0xF001;
const TAG = 'HAPSIM_O4';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    try {
      this.context.getApplicationContext().setColorMode(ConfigurationConstant.ColorMode.COLOR_MODE_NOT_SET);
    } catch (err) {
      hilog.error(DOMAIN, TAG, 'setColorMode failed: %{public}s', JSON.stringify(err));
    }
    hilog.info(DOMAIN, TAG, 'HAPSIM-O4-ABILITY-CREATE');
  }

  onDestroy(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM-O4-ABILITY-DESTROY');
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM-O4-WINDOW-STAGE-CREATE');
    windowStage.loadContent('pages/Index', (err) => {
      if (err.code) {
        hilog.error(DOMAIN, TAG, 'loadContent failed: %{public}s', JSON.stringify(err));
        return;
      }
      hilog.info(DOMAIN, TAG, 'HAPSIM-O4-CONTENT-LOADED pages/Index');
    });
  }

  onWindowStageDestroy(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM-O4-WINDOW-STAGE-DESTROY');
  }

  onForeground(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM-O4-FOREGROUND');
  }

  onBackground(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM-O4-BACKGROUND');
  }
}
