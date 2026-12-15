import { UIAbility } from '@kit.AbilityKit';
import { window } from '@kit.ArkUI';
import { hilog } from '@kit.PerformanceAnalysisKit';

function reportLoadFailure(): void {
  hilog.error(0x0d21, 'MarkdownWindowingExample', 'FAIL loading pages/Index');
}

export default class EntryAbility extends UIAbility {
  onWindowStageCreate(windowStage: window.WindowStage): void {
    try {
      windowStage.loadContent('pages/Index').catch(reportLoadFailure);
    } catch {
      reportLoadFailure();
    }
  }
}
