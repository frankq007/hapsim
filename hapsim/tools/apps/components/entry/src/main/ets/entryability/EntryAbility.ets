/*
 * P6 components validation app.
 *
 * The second multi-step O5 target: deliberately a different component tree
 * from tools/apps/complex (Grid + Swiper + Image instead of List + Toggle),
 * with real `router.pushUrl` navigation and one scrollable Grid. Every node
 * the o5-steps.txt script touches or asserts carries a `cmp_*` inspector id,
 * so the recorder resolves coordinates from the live UITree and never uses a
 * hard-coded pixel.
 */

import { AbilityConstant, ConfigurationConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';

const DOMAIN = 0xF003;
const TAG = 'HAPSIM_CMP';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    try {
      this.context.getApplicationContext().setColorMode(ConfigurationConstant.ColorMode.COLOR_MODE_LIGHT);
    } catch (err) {
      hilog.error(DOMAIN, TAG, 'setColorMode failed: %{public}s', JSON.stringify(err));
    }
    hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_ABILITY_CREATE');
  }

  onDestroy(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_ABILITY_DESTROY');
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_WINDOW_STAGE_CREATE');
    windowStage.loadContent('pages/Index', (err) => {
      if (err.code) {
        hilog.error(DOMAIN, TAG, 'loadContent failed: %{public}s', JSON.stringify(err));
        return;
      }
      hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_CONTENT_LOADED pages/Index');
    });
  }

  onWindowStageDestroy(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_WINDOW_STAGE_DESTROY');
  }

  onForeground(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_FOREGROUND');
  }

  onBackground(): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_CMP_BACKGROUND');
  }
}
