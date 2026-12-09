import { readFile } from 'node:fs/promises';
import { join } from 'node:path';
import { DOCS_NAV } from '../../docs.nav';
import { extractH1, renderMarkdown, stripH1 } from './markdown';

export interface TocEntry {
  id: string;
  text: string;
  level: number;
}

export interface DocPage {
  slug: string;
  /** On-page title, derived from the doc's own `# H1`. */
  title: string;
  /** Short sidebar label, from the nav manifest. */
  label: string;
  /** Section this doc belongs to, from the nav manifest. */
  section: string;
  order: number;
  renderedHtml: string;
  headings: TocEntry[];
}

export interface NavigationItem {
  title: string;
  path?: string;
  children?: NavigationItem[];
}

/**
 * Extract h2 and h3 headings (with id attributes) from rendered HTML.
 */
export function extractHeadings(html: string): TocEntry[] {
  const headings: TocEntry[] = [];
  const regex = /<h([23])\s[^>]*id="([^"]*)"[^>]*>([\s\S]*?)<\/h\1>/gi;
  for (const match of html.matchAll(regex)) {
    const level = parseInt(match[1], 10);
    const id = match[2];
    const text = match[3].replace(/<[^>]+>/g, '').trim();
    headings.push({ id, text, level });
  }
  return headings;
}

/**
 * Read each doc named in the nav manifest from `docsDir`, render it, and derive
 * a page title from its `# H1`. Order + grouping + label all come from the
 * manifest. The markdown files themselves carry no metadata.
 */
export async function scanAndRenderDocs(docsDir: string): Promise<DocPage[]> {
  const pages: DocPage[] = [];
  let order = 0;

  for (const section of DOCS_NAV) {
    for (const navDoc of section.docs) {
      // Both failures below stop the build. These are static pages, so a
      // missing file or a broken link is knowable now, before it is published.
      const filePath = join(docsDir, `${navDoc.slug}.md`);
      let raw: string;
      try {
        raw = await readFile(filePath, 'utf-8');
      } catch (err) {
        throw new Error(
          `[docs-site] Missing doc for nav entry "${navDoc.slug}": expected ${filePath}.\n` +
            `Either add that file or remove the entry from docs.nav.ts.\n` +
            `Cause: ${(err as Error).message}`,
        );
      }

      const title = extractH1(raw) ?? navDoc.label;

      let renderedHtml: string;
      try {
        renderedHtml = stripH1(await renderMarkdown(raw));
      } catch (err) {
        throw new Error(
          `[docs-site] Markdown rendering failed for "${navDoc.slug}" (${filePath}).\n` +
            `Cause: ${(err as Error).message}`,
        );
      }

      pages.push({
        slug: navDoc.slug,
        title,
        label: navDoc.label,
        section: section.section,
        order: order++,
        renderedHtml,
        headings: extractHeadings(renderedHtml),
      });
    }
  }

  return pages;
}

/** Build the grouped sidebar navigation from the manifest. */
export function buildNavigation(docs: DocPage[]): NavigationItem[] {
  const bySlug = new Map(docs.map((d) => [d.slug, d]));

  return DOCS_NAV.map((section) => ({
    title: section.section,
    children: section.docs
      .filter((d) => bySlug.has(d.slug))
      .map((d) => ({
        title: d.label,
        path: `/docs/${d.slug}`,
      })),
  }));
}
