# Markdown 分窗示例

用 DevEco Studio 打开本目录。示例项目只包含 `entry` 模块，唯一业务依赖是预先构建的 `@wenfolio/markdown-windowing` 1.0.0 HAR。该文件应位于本目录旁的 `../markdown/build/default/outputs/default/markdown.har`。使用已有 HAR 时，示例的编译和运行只需要 HarmonyOS 开发环境。

`entry` 从 `@wenfolio/markdown-windowing` 导入 `planLargeMarkdown` 和 `MarkdownPlan`。调用 `await planLargeMarkdown(markdown)` 获取窗口、标题索引和图片地址。窗口的 `start`、`end` 是半开区间的 UTF-16 偏移，可直接用于 `markdown.slice(start, end)`。不适合分窗的文档可以返回空窗口，调用方可继续使用原始 Markdown。

启动 `org.wenfolio.markdownwindowing.example` 后，页面会自动运行验证。成功时显示原文长度、窗口和标题数量、前三个窗口及其权重，HiLog 的 `MarkdownWindowingExample` 标签下会出现 `PASS`。点击「再次运行」可以重复验证。
