import { planLargeMarkdown as planJson } from 'libwenfolio_markdown_windowing.so';

/** All source ranges use zero-based UTF-16 offsets into the original string. */
export interface MarkdownTableSpan {
  readonly start: number;
  readonly headerEnd: number;
  /** Zero-based index of the first body row in this window. */
  readonly rowStart: number;
}

export interface MarkdownWindowRange {
  readonly start: number;
  readonly end: number;
  readonly weight: number;
  readonly table?: MarkdownTableSpan;
}

export interface MarkdownHeading {
  readonly window: number;
  readonly offset: number;
  readonly level: number;
  readonly nested: boolean;
  readonly text: string;
}

export interface MarkdownReferenceDefinition {
  readonly start: number;
  readonly end: number;
  readonly window: number;
  readonly referenceWindows: ReadonlyArray<number>;
  readonly contextMarkdown?: string;
}

export interface MarkdownFootnote {
  readonly label: string;
  readonly definitionWindow: number;
  readonly referenceWindows: ReadonlyArray<number>;
}

export interface MarkdownPlan {
  readonly windows: ReadonlyArray<MarkdownWindowRange>;
  readonly images: ReadonlyArray<string>;
  readonly headings: ReadonlyArray<MarkdownHeading>;
  readonly headingCount: number;
  readonly referenceDefinitions: ReadonlyArray<MarkdownReferenceDefinition>;
  readonly footnotes: ReadonlyArray<MarkdownFootnote>;
  readonly renderCost?: number;
}

/** Plan on a native worker. An empty window list means the caller must fall back. */
export async function planLargeMarkdown(markdown: string): Promise<MarkdownPlan> {
  const raw: string = await planJson(markdown);
  const plan: MarkdownPlan = JSON.parse(raw) as MarkdownPlan;
  if (!Array.isArray(plan.windows) || !Array.isArray(plan.images) || !Array.isArray(plan.headings) ||
    !Array.isArray(plan.referenceDefinitions) || !Array.isArray(plan.footnotes) ||
    !Number.isSafeInteger(plan.headingCount) || plan.headingCount < plan.headings.length) {
    throw new Error('markdown-plan-unavailable');
  }
  return plan;
}
