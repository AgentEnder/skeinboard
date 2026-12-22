import type { PageContext } from 'vike/types';
import { DOCS_NAV } from '../../../docs.nav';
import { SITE_TAGLINE } from '../../../site';
import type { DocDetailData } from './+data';

/** The line the docs index has for the guide. */
export default function description(pageContext: PageContext): string {
  const { doc } = pageContext.data as DocDetailData;
  const guides = DOCS_NAV.flatMap((section) => section.docs);
  return guides.find((guide) => guide.slug === doc?.slug)?.about ?? SITE_TAGLINE;
}
