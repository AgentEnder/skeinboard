import type { PageContext } from 'vike/types';
import { SITE_NAME } from '../../../site';
import type { DocDetailData } from './+data';

export default function title(pageContext: PageContext): string {
  const { doc } = pageContext.data as DocDetailData;
  return doc ? `${doc.title} | ${SITE_NAME}` : SITE_NAME;
}
