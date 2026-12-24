/*
 * P7-B fidelity ability.
 *
 * Loads pages/Fidelity so the fidelity comparison can capture the real-ACE
 * frame of the same Column/Text-only page the D1 facade renders.  It is only
 * reachable by an explicit `aa start -a FidelityAbility -b com.hapsim.p6complex`;
 * the default launch (EntryAbility) and the existing pages are untouched.
 */

import { AbilityConstant, UIAbility, Want } from '@kit.AbilityKit';
import { hilog } from '@kit.PerformanceAnalysisKit';
import { window } from '@kit.ArkUI';

const DOMAIN = 0xF002;
const TAG = 'HAPSIM_P6';

export default class FidelityAbility extends UIAbility {
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {
    hilog.info(DOMAIN, TAG, 'HAPSIM_P6_FIDELITY_CREATE');
  }

  onWindowStageCreate(windowStage: window.WindowStage): void {
    windowStage.loadContent('pages/Fidelity', (err) => {
      if (err.code) {
        hilog.error(DOMAIN, TAG, 'fidelity loadContent failed: %{public}s', JSON.stringify(err));
        return;
      }
      hilog.info(DOMAIN, TAG, 'HAPSIM_P6_FIDELITY_LOADED pages/Fidelity');
    });
  }
}
