import { useData } from 'vike-react/useData';
import { Link } from '../../components/Link';
import { sectionAnchor } from '../../docs.nav';
import type { DocsData } from './+data';

export default function DocsPage() {
  const { sections } = useData<DocsData>();

  return (
    <div className="max-w-[54rem]">
      <h1 className="t-title mb-4">Documentation</h1>
      <p className="t-lede max-w-[60ch] mb-10">
        New here? <Link href="/docs/install">Install Skeinboard</Link>, then{' '}
        <Link href="/docs/getting-started">take one issue to a merged pull request</Link>.
      </p>

      {sections.map((section) => (
        <section
          key={section.section}
          id={sectionAnchor(section.section)}
          className="mb-10 scroll-mt-24"
        >
          <h2 className="t-heading mb-3">{section.section}</h2>
          {section.docs.map((doc) => (
            <Link key={doc.slug} href={`/docs/${doc.slug}`} className="guide-row">
              <span>{doc.label}</span>
              <span>{doc.about}</span>
            </Link>
          ))}
        </section>
      ))}
    </div>
  );
}
