/*
 * P8-D ViewPU semantics fixture app.
 *
 * A real, minimal ArkTS UIAbility whose only page (pages/Index) exercises the
 * ViewPU features the P8-D facade must own: @State, @Prop, @Link, if/else,
 * ForEach add/remove and aboutToAppear/aboutToDisappear.  The page imports no
 * modules so the committed HAP record can be executed by the host facade
 * without the device's hilog/router/storage services.
 */

import { AbilityConstant, UIAbility, Want } from '@kit.AbilityKit';
import { window } from '@kit.ArkUI';

export default class EntryAbility extends UIAbility {
  onCreate(want: Want, launchParam: AbilityConstant.LaunchParam): void {}

  onWindowStageCreate(windowStage: window.WindowStage): void {
    windowStage.loadContent('pages/Index');
  }
}
