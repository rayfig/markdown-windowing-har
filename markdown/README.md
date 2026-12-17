# @wenfolio/markdown-windowing

基于 Rust 和 pulldown-cmark 的 HarmonyOS NEXT 离线 Markdown 分窗与索引库。最低 HarmonyOS API 23。HAR 包含 arm64-v8a 和 x86_64 原生库，应用无需编译 Rust。库只处理传入的字符串，无需文件或网络权限。

## 安装

中心仓发布后，在应用模块目录执行以下命令。

```sh
ohpm install @wenfolio/markdown-windowing@1.0.0
```

本地使用时，可将 HAR 放在模块的 vendor 目录，在 oh-package.json5 的 dependencies 中配置 `"@wenfolio/markdown-windowing": "file:./vendor/markdown.har"`，再运行 `ohpm install`。

## 异步分窗

```typescript
import { planLargeMarkdown, MarkdownPlan } from '@wenfolio/markdown-windowing';

async function readExample(): Promise<string> {
  const source = '# 序言 📖\r\n\r\n' + '一段正文。\r\n\r\n'.repeat(3000);
  const plan: MarkdownPlan = await planLargeMarkdown(source);
  if (plan.windows.length === 0) return source;
  const first = plan.windows[0];
  return source.slice(first.start, first.end);
}
```

`planLargeMarkdown(markdown: string): Promise<MarkdownPlan>` 在原生工作线程计算，返回值已解码。请让索引与传入的字符串保持配对。修改原文、转换换行符或规范化字符后，需重新规划。

### MarkdownPlan 字段

所有窗口编号和行号从 0 开始。字符位置统一按**全文 UTF-16 码元**计数，适用 ArkTS 的 `slice(start, end)`，包括起点，排除终点。换行符和 emoji 保持原样。

| 字段 | 含义 |
| --- | --- |
| `windows` | 连续、不重叠的 `MarkdownWindowRange` 数组。非空时按序拼接各区间可还原原文。每项含 `start`、`end` 和用于估算相对负载的 `weight`。 |
| `windows[i].table` | 分段表格可选的 `MarkdownTableSpan`。当 `rowStart > 0` 时，可在显示时补上 `source.slice(table.start, table.headerEnd)`。保存时不要写回重复表头。 |
| `headings`、`headingCount` | 标题数组和标题总数。每项含 `window`、`offset`、`level`、`nested`、`text`。最多保留 65,536 条标题，标题文本最多 512 个 UTF-16 码元。 |
| `images` | 去重的本地图片目标。HTTPS 图片不会作为本地附件返回。调用方自行校验路径、权限和实际文件。 |
| `referenceDefinitions` | 引用定义的 `start`、`end`、`window` 和 `referenceWindows`。可选 `contextMarkdown` 用于在其他窗口补充独立定义。 |
| `footnotes` | 脚注的 `label`、`definitionWindow` 和 `referenceWindows`。 |
| `renderCost` | 可选的渲染成本估算，适用于不超过 128 KiB 的小文档。数值不代表耗时。 |

### 边界与错误

- 单次输入上限为 5,373,952 个 UTF-8 字节（5 MiB 加 128 KiB）。超限、原生任务创建或执行失败时，Promise 以 `markdown-plan-unavailable` 错误拒绝。请用 `try/catch` 处理。
- 库按可独立显示的 Markdown 结构分窗。空文档、超出结构限制的块、不支持的 HTML 或链接等可能返回空的 `windows`。这表示无法提供分窗方案，调用方应保留原文并选择自己的回退方式。
- 链接引用定义与脚注的 `referenceWindows` 合计最多 65,536 项。同一定义在同一窗口内重复出现只计一次，跨窗重复显示的表头按实际窗口分别计数。超过上限时返回空窗口列表，不返回截断的索引。
- 带宽度的 `<img>` 后可紧接使用全文引用和脚注的正文。若下一行是链接、图片或脚注的定义，请在标签和定义之间留一个空行，否则定义会被归入 HTML 块，库会返回空的 `windows`。
- 可处理标题、段落、列表、引用、围栏代码、GFM 表格、部分数学公式和脚注等结构。解析结果用于原文定位，不能替代完整语法树、HTML 消毒或文件授权检查。多个大文档建议逐篇处理。

## 开源许可

原创代码采用 MPL-2.0。[1.0.0 对应源码](https://github.com/rayfig/markdown-windowing-har/tree/v1.0.0)提供 Rust 引擎、依赖锁文件、构建说明和示例应用。依赖及其版权声明见随包的 LICENSE 和 THIRD_PARTY_NOTICES.txt。
