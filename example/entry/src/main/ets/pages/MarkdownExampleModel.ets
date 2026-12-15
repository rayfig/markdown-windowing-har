import { hilog } from '@kit.PerformanceAnalysisKit';
import { planLargeMarkdown, MarkdownPlan } from '@wenfolio/markdown-windowing';

const LOG_DOMAIN = 0x0d21;
const LOG_TAG = 'MarkdownWindowingExample';
const FIRST_HEADING = 'Markdown 分窗 🧪';
const SECOND_HEADING = 'UTF-16 边界 🐱';
const PARAGRAPH = '这是一段普通的 Markdown 中文正文。包含 emoji 🌊，用于验证窗口偏移和原文拼接。\r\n\r\n';
const MARKDOWN = `# ${FIRST_HEADING}\r\n\r\n${PARAGRAPH.repeat(96)}## ${SECOND_HEADING}\r\n\r\n${PARAGRAPH.repeat(96)}`;

function checkSample(markdown: string, plan: MarkdownPlan): string {
  if (plan.windows.length === 0) {
    return '未生成窗口。规划允许返回空窗口，本示例预期生成多个窗口。';
  }
  if (plan.windows.length === 1) {
    return '仅生成一个窗口，本示例预期生成多个窗口。';
  }

  const slices: string[] = [];
  let cursor = 0;
  for (const section of plan.windows) {
    if (!Number.isSafeInteger(section.start) || !Number.isSafeInteger(section.end) ||
      section.start !== cursor || section.end <= section.start || section.end > markdown.length ||
      !Number.isFinite(section.weight) || section.weight <= 0) {
      return '窗口范围或权重有误。';
    }
    const lastUnit = markdown.charCodeAt(section.end - 1);
    if (lastUnit >= 0xD800 && lastUnit <= 0xDBFF) {
      return '窗口边界拆开了 emoji 的 UTF-16 代理对。';
    }
    slices.push(markdown.slice(section.start, section.end));
    cursor = section.end;
  }
  if (cursor !== markdown.length || slices.join('') !== markdown) {
    return '按窗口拼接后，文本与原文不同。';
  }

  if (plan.headingCount !== 2 || plan.headings.length !== 2 ||
    plan.headings[0].text !== FIRST_HEADING || plan.headings[0].level !== 1 || plan.headings[0].offset !== 0 ||
    plan.headings[1].text !== SECOND_HEADING || plan.headings[1].level !== 2 ||
    plan.headings[1].offset !== markdown.indexOf(`## ${SECOND_HEADING}`)) {
    return '标题索引与样本不一致。';
  }
  return '';
}

@ObservedV2
export class MarkdownExampleModel {
  @Trace running: boolean = false;
  @Trace result: string = '正在准备验证';
  @Trace detail: string = '';
  @Trace windows: string[] = [];

  async verify(): Promise<void> {
    if (this.running) {
      return;
    }

    this.running = true;
    this.result = '正在验证';
    this.detail = '';
    this.windows = [];
    try {
      const plan: MarkdownPlan = await planLargeMarkdown(MARKDOWN);
      const problem = checkSample(MARKDOWN, plan);
      if (problem.length > 0) {
        this.result = '验证失败';
        this.detail = problem;
        hilog.error(LOG_DOMAIN, LOG_TAG, 'FAIL');
        return;
      }

      this.windows = plan.windows.slice(0, 3).map((section): string =>
        `[${section.start}, ${section.end})  ·  权重 ${section.weight}`);
      this.result = '验证通过';
      this.detail = `已按 UTF-16 拼回原文，共 ${MARKDOWN.length} 个代码单元。\n` +
        `${plan.windows.length} 个窗口 · ${plan.headingCount} 个标题 · ${plan.images.length} 张图片`;
      hilog.info(LOG_DOMAIN, LOG_TAG, 'PASS');
    } catch {
      this.result = '验证失败';
      this.detail = '调用 HAR 的分窗规划失败。';
      hilog.error(LOG_DOMAIN, LOG_TAG, 'FAIL');
    } finally {
      this.running = false;
    }
  }
}
