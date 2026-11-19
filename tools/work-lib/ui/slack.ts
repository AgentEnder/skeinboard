/**
 * The Slack message the board drafts for PRs waiting on a reviewer.
 *
 * The draft is HTML with real anchors, edited in place in a contenteditable
 * box. Slack keeps anchors from pasted HTML, so the links survive the paste.
 */

export type ReviewPr = { label: string; title: string | null; url: string };

const escape = (s: string) =>
  s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

export function reviewHtml(prs: ReviewPr[]): string {
  const ask = `Could I get some eyes on ${prs.length === 1 ? 'this PR' : 'these PRs'}?`;
  const lines = prs.map((p) => {
    const number = `#${p.label.split('#')[1] ?? p.label}`;
    const link = `<a href="${escape(p.url)}">${escape(number)}</a>`;
    return `<div>• ${link}${p.title ? ` ${escape(p.title)}` : ''}</div>`;
  });
  return [`<div>${escape(ask)}</div>`, ...lines].join('');
}
