import { MarkdownExampleModel } from './MarkdownExampleModel';

@Entry
@ComponentV2
struct Index {
  @Local model: MarkdownExampleModel = new MarkdownExampleModel();

  aboutToAppear(): void {
    this.model.verify();
  }

  build() {
    Scroll() {
      Column({ space: 16 }) {
        Text('Markdown 分窗示例')
          .fontSize(30)
          .fontWeight(FontWeight.Bold)
        Text('使用本地 HAR 规划含中文与 emoji 的 Markdown，并检查窗口能否完整还原原文。')
          .fontSize(16)
          .lineHeight(24)

        Divider()
        Text(this.model.result)
          .fontSize(22)
          .fontWeight(FontWeight.Medium)
        if (this.model.detail.length > 0) {
          Text(this.model.detail)
            .fontSize(16)
            .lineHeight(24)
        }
        if (this.model.windows.length > 0) {
          Text('窗口示例（UTF-16 偏移）')
            .fontSize(16)
            .fontWeight(FontWeight.Medium)
          Column({ space: 8 }) {
            ForEach(this.model.windows, (example: string) => {
              Text(example)
                .fontSize(15)
            }, (example: string): string => example)
          }
          .alignItems(HorizontalAlign.Start)
        }
        Button('再次运行')
          .enabled(!this.model.running)
          .onClick((): void => {
            this.model.verify();
          })
      }
      .alignItems(HorizontalAlign.Start)
      .width('100%')
      .constraintSize({ maxWidth: 640 })
      .padding(24)
    }
    .width('100%')
    .height('100%')
  }
}
