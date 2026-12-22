import { useData } from 'vike-react/useData';
import { Link } from '../../components/Link';
import { SectionHeader } from '../../components/ui/SectionHeader';
import { sectionAnchor } from '../../docs.nav';
import type { DocsData } from './+data';

export default function DocsPage() {
  const { sections } = useData<DocsData>();

  return (
    <div>
      <header className="mb-12">
        <h1 className="t-title mb-4">Documentation</h1>
        <p className="t-lede max-w-[54ch]">
          Install it, then follow one task through the board in Getting started.
        </p>
      </header>

      <div className="grid gap-10">
        {sections.map((section) => (
          <section
            key={section.section}
            id={sectionAnchor(section.section)}
            className="scroll-mt-24"
          >
            <SectionHeader title={section.section} />

            <ul className="grid gap-px bg-hairline border border-hairline rounded-lg overflow-hidden sm:grid-cols-2">
              {section.docs.map((doc) => (
                <li key={doc.slug} className="bg-panel sm:last:odd:col-span-2">
                  <Link
                    href={`/docs/${doc.slug}`}
                    className="doc-card block no-underline p-5 h-full"
                  >
                    <span className="t-heading block mb-1.5">{doc.label}</span>
                    <span className="block text-sm leading-relaxed text-text-3">{doc.about}</span>
                  </Link>
                </li>
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  );
}
