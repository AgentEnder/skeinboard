import type { PageContextServer } from 'vike/types';
import { DOC_SLUGS } from '../../../docs.nav';
import type { DocPage } from '../../../server/utils/docs';

/** A guide next to this one, for the links at its foot. */
export interface Neighbour {
  slug: string;
  label: string;
}

export interface DocDetailData {
  doc: DocPage | null;
  previous: Neighbour | null;
  next: Neighbour | null;
}

export function data(pageContext: PageContextServer): DocDetailData {
  const slug = pageContext.routeParams.slug ?? '';
  const doc = pageContext.globalContext.docs[slug] ?? null;
  const at = DOC_SLUGS.indexOf(slug);
  const neighbour = (index: number): Neighbour | null => {
    const page = at < 0 ? undefined : pageContext.globalContext.docs[DOC_SLUGS[index] ?? ''];
    return page ? { slug: page.slug, label: page.label } : null;
  };
  return { doc, previous: neighbour(at - 1), next: neighbour(at + 1) };
}
