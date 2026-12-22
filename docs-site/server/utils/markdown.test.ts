import { describe, expect, it } from 'vitest';
import { DOC_SLUGS } from '../../docs.nav';
import { REPO_BRANCH, REPO_URL } from '../../site';
import { checkAnchors } from './docs';
import { extractH1, renderMarkdown, resolveDocHref, stripH1 } from './markdown';

describe('resolveDocHref', () => {
  it('sends a sibling guide to its page and keeps the anchor', () => {
    expect(resolveDocHref('./agents.md')).toBe('/docs/agents');
    expect(resolveDocHref('agents.md#resume')).toBe('/docs/agents#resume');
  });

  it('sends a repo file to GitHub', () => {
    expect(resolveDocHref('../themes/README.md')).toBe(
      `${REPO_URL}/blob/${REPO_BRANCH}/themes/README.md`,
    );
    expect(resolveDocHref('../themes/')).toBe(`${REPO_URL}/tree/${REPO_BRANCH}/themes/`);
  });

  it('leaves absolute links and anchors alone', () => {
    expect(resolveDocHref('https://example.com/a.md')).toBe('https://example.com/a.md');
    expect(resolveDocHref('#lanes')).toBe('#lanes');
  });

  it('refuses a guide the nav does not publish', () => {
    expect(() => resolveDocHref('./no-such-page.md')).toThrow(/does not publish/);
  });
});

describe('rendering', () => {
  it('takes the title from the H1 and drops it from the body', async () => {
    const md = '# The `skbd` board\n\nText with a [link](./board.md).\n\n## Lanes\n';
    expect(extractH1(md)).toBe('The skbd board');
    const html = stripH1(await renderMarkdown(md));
    expect(html).not.toContain('<h1');
    expect(html).toContain('href="/docs/board"');
    expect(html).toContain('<h2 id="lanes">');
  });

  it('refuses a placeholder that would vanish as a tag', async () => {
    await expect(renderMarkdown('made at <root>/<repo>\n')).rejects.toThrow('"<root>"');
    expect(await renderMarkdown('made at `<root>`\n')).toContain('&#x3C;root>');
  });

  it('serves a picture from the site, linked to its full size', async () => {
    const html = await renderMarkdown('![A board](../docs-site/public/pictures/board.jpg)\n');
    expect(html).toContain('<a href="/pictures/board.jpg"><img');
    await expect(renderMarkdown('![x](../docs-site/public/none.jpg)\n')).rejects.toThrow(/not in/);
  });

  it("counts a table's columns for the grid", async () => {
    const html = await renderMarkdown('| a | b | c |\n| --- | --- | --- |\n| 1 | 2 | 3 |\n');
    expect(html).toContain('--cols: 3');
  });
});

describe('the nav manifest', () => {
  it('names each page once', () => {
    expect(new Set(DOC_SLUGS).size).toBe(DOC_SLUGS.length);
  });
});

describe('checkAnchors', () => {
  const page = (slug: string, renderedHtml: string) => ({ slug, renderedHtml });
  const agents = page('agents', '<h2 id="states">States</h2>');

  it('allows a link to a heading on its own page or another', () => {
    const board = page(
      'board',
      '<h2 id="a">A</h2><a href="#a"></a><a href="/docs/agents#states"></a>',
    );
    expect(() => checkAnchors([agents, board])).not.toThrow();
  });

  it('names the page that holds a dead link', () => {
    const board = page('board', '<a href="/docs/agents#gone"></a>');
    expect(() => checkAnchors([agents, board])).toThrow('board.md links to agents.md#gone');
  });
});
