# Markdown Windowing for HarmonyOS

`@wenfolio/markdown-windowing` 是基于 Rust 的 HarmonyOS NEXT 离线 Markdown 分窗与索引库。它在原生工作线程解析原文，按文档结构划分连续区间，方便阅读器和编辑器按需渲染大文档。

- 使用 UTF-16 偏移定位原文，可直接调用 ArkTS 的 `slice`。
- 按行拆分大型表格，保留表头范围和起始行号。
- 提供标题、本地图片、引用定义和脚注索引。

同一个 HAR 内含 `arm64-v8a` 和 `x86_64` 的原生库，支持手机、平板和二合一设备，最低 HarmonyOS API 23。应用使用预编译包时无需 Rust 工具链或联网权限。

## 接入

中心仓发布后，在应用模块目录运行 `ohpm install @wenfolio/markdown-windowing@1.0.0`。本地接入可直接使用[构建说明](BUILDING.md)中的 HAR。

```typescript
import { planLargeMarkdown } from '@wenfolio/markdown-windowing';

async function firstPage(source: string): Promise<string> {
  const plan = await planLargeMarkdown(source);
  if (plan.windows.length === 0) return source;
  const first = plan.windows[0];
  return source.slice(first.start, first.end);
}
```

无法分窗时保留原文。显示原文时建议采用纯文本控件。库不生成 HTML，也不访问链接、图片或本地文件。

[完整 API](markdown/README.md) · [示例应用](example/) · [源码构建与发布](BUILDING.md) · [更新记录](markdown/CHANGELOG.md)

## 许可

原创代码采用 [MPL-2.0](LICENSE)。Rust 依赖由 [Cargo.lock](engine/Cargo.lock) 锁定，见[第三方声明](markdown/THIRD_PARTY_NOTICES.txt)。
