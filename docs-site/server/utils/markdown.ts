import { existsSync } from 'node:fs';
import { join } from 'node:path';
import rehypeShiki from '@shikijs/rehype';
import { rehypeGithubAlerts } from 'rehype-github-alerts';
import rehypeRaw from 'rehype-raw';
import rehypeSlug from 'rehype-slug';
import rehypeStringify from 'rehype-stringify';
import remarkGfm from 'remark-gfm';
import remarkParse from 'remark-parse';
import remarkRehype from 'remark-rehype';
import { unified } from 'unified';
import { DOC_SLUGS } from '../../docs.nav';
import { REPO_BRANCH, REPO_URL } from '../../site';
import { applyBaseUrl } from '../../utils/base-url';

// Minimal hast node types — avoids depending on the `hast` package directly
interface HastNode {
  type: string;
  tagName?: string;
  properties?: Record<string, unknown>;
  children?: HastNode[];
  value?: string;
}

/** Walk a hast tree depth-first, calling `fn` on every element node. */
function walkElements(node: HastNode, fn: (el: HastNode) => void) {
  if (node.type === 'element') fn(node);
  for (const child of node.children ?? []) walkElements(child, fn);
}

/**
 * Rehype plugin: counts the cells in the first <tr> of each <table> and
 * injects `style="--cols: N"` so CSS grid/subgrid knows how many column
 * tracks to create — no client-side JS required.
 */
function rehypeTableCols() {
  return (tree: HastNode) => {
    walkElements(tree, (node) => {
      if (node.tagName !== 'table') return;

      let colCount = 0;
      walkElements(node, (child) => {
        if (child.tagName === 'tr' && colCount === 0) {
          colCount =
            child.children?.filter(
              (c) => c.type === 'element' && (c.tagName === 'th' || c.tagName === 'td'),
            ).length ?? 0;
        }
      });

      if (colCount > 0) {
        node.properties ??= {};
        const existing = (node.properties.style as string) ?? '';
        node.properties.style = existing
          ? `${existing}; --cols: ${colCount}`
          : `--cols: ${colCount}`;
      }
    });
  };
}

/**
 * Rewrite one relative link from a guide's markdown into a URL this site serves.
 *
 * `../docs/*.md` is read verbatim and cross-references itself the way GitHub
 * wants, as `[agents](./agents.md)`. The site serves the same page at
 * `/docs/agents`, so three shapes each have one right answer:
 *
 * - `./agents.md#anchor` is a sibling guide and becomes `/docs/agents#anchor`.
 * - `../themes/README.md` is a repo file with no page here and goes to GitHub,
 *   `blob` for a file and `tree` for a directory.
 * - `#resume` is an in-page anchor and is already correct.
 *
 * A `.md` link into `docs/` that names no page in the nav manifest throws and
 * fails the build. A guide pointing at a page nobody publishes should not
 * publish either.
 */
export function resolveDocHref(href: string): string {
  // Absolute URLs, protocol-relative URLs and bare anchors are already final.
  if (/^[a-z][a-z0-9+.-]*:/i.test(href) || href.startsWith('//') || href.startsWith('#')) {
    return href;
  }

  const hashAt = href.indexOf('#');
  const path = hashAt === -1 ? href : href.slice(0, hashAt);
  const hash = hashAt === -1 ? '' : href.slice(hashAt);
  if (path === '') return href;

  // Anything above `docs/` is repo furniture the site does not publish.
  if (path.startsWith('../')) {
    const repoPath = path.replace(/^(\.\.\/)+/, '');
    return `${REPO_URL}/${path.endsWith('/') ? 'tree' : 'blob'}/${REPO_BRANCH}/${repoPath}${hash}`;
  }

  const relative = path.replace(/^\.\//, '');

  if (relative.endsWith('.md')) {
    const slug = relative.slice(0, -'.md'.length);
    if (!DOC_SLUGS.includes(slug)) {
      throw new Error(
        `[docs-site] "${href}" points at a doc the nav manifest does not publish. ` +
          `Add "${slug}" to docs.nav.ts, or link it on GitHub with a "../docs/" path.`,
      );
    }
    return applyBaseUrl(`/docs/${slug}`) + hash;
  }

  return href;
}

/** Rehype plugin: apply {@link resolveDocHref} to every link in a doc. */
function rehypeDocLinks() {
  return (tree: HastNode) => {
    walkElements(tree, (node) => {
      if (node.tagName !== 'a' || !node.properties) return;
      const href = node.properties.href;
      if (typeof href === 'string') node.properties.href = resolveDocHref(href);
    });
  };
}

/** The HTML a guide may hold. Any other tag is a `<placeholder>` missing its backticks. */
const ALLOWED_HTML = /^<(!--|\/?(br|kbd|details|summary|sup|sub)\b)/;

/** Stop the build on text the browser would swallow as an unknown tag. */
function remarkNoStrayTags() {
  return (tree: unknown) => {
    const visit = (node: { type?: string; value?: string; children?: unknown[] }) => {
      if (node.type === 'html' && !ALLOWED_HTML.test(node.value ?? '')) {
        throw new Error(`[docs-site] "${node.value}" is read as an HTML tag. Put it in backticks.`);
      }
      node.children?.forEach((child) => visit(child as typeof node));
    };
    visit(tree as Parameters<typeof visit>[0]);
  };
}

/** Where the guides' pictures are, as the guides link them. The site serves the same folder at its root. */
const PUBLIC = '../docs-site/public/';

/** The URL of a picture in a guide. One the site does not hold fails the build. */
export function resolvePicture(src: string): string {
  if (src.startsWith('https:')) return src;
  const path = src.startsWith(PUBLIC) ? src.slice(PUBLIC.length) : null;
  if (!path || !existsSync(join(process.cwd(), 'public', path))) {
    throw new Error(`[docs-site] the picture "${src}" is not in docs-site/public.`);
  }
  return applyBaseUrl(`/${path}`);
}

/** Rehype plugin: point each picture at the site, and link it to its full size. */
function rehypePictures() {
  return (tree: HastNode) => {
    walkElements(tree, (node) => {
      const picture = node.children?.length === 1 ? node.children[0] : undefined;
      if (node.tagName !== 'p' || picture?.tagName !== 'img') return;
      const src = resolvePicture(String(picture.properties?.src));
      picture.properties = { ...picture.properties, src, loading: 'lazy' };
      node.children = [
        { type: 'element', tagName: 'a', properties: { href: src }, children: [picture] },
      ];
    });
  };
}

/**
 * Convert a Markdown string to syntax-highlighted HTML.
 *
 * Pipeline: remarkParse -> remarkGfm -> remarkRehype -> rehypeRaw -> rehypeSlug
 *   -> rehypeDocLinks -> rehypePictures -> rehypeGithubAlerts -> @shikijs/rehype
 *   -> rehypeTableCols -> rehypeStringify
 */
export async function renderMarkdown(md: string): Promise<string> {
  const processor = unified()
    .use(remarkParse)
    .use(remarkGfm)
    .use(remarkNoStrayTags)
    .use(remarkRehype, { allowDangerousHtml: true })
    .use(rehypeRaw)
    .use(rehypeSlug)
    .use(rehypeDocLinks)
    .use(rehypePictures)
    .use(rehypeGithubAlerts, {})
    // Both palettes are emitted as CSS custom properties on every token, so
    // one build of the HTML serves light and dark. `defaultColor: false`
    // suppresses the inline `color:` that would otherwise pin one of them.
    .use(rehypeShiki, {
      themes: { light: 'github-light', dark: 'github-dark' },
      defaultColor: false,
    })
    .use(rehypeTableCols)
    .use(rehypeStringify);

  const file = await processor.process(md);
  return String(file);
}

/**
 * Strip top-level `<h1>` elements from rendered HTML.
 */
export function stripH1(html: string): string {
  return html.replace(/<h1\b[^>]*>[\s\S]*?<\/h1>\s*/gi, '');
}

/**
 * Extract the first Markdown `# H1` heading text (backticks/links stripped).
 * The guides carry no front matter, so the H1 is the source of the page title.
 */
export function extractH1(md: string): string | null {
  const match = md.match(/^#\s+(.+?)\s*$/m);
  if (!match) return null;
  return match[1]
    .replace(/`/g, '')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .trim();
}
