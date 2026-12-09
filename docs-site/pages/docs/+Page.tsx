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
        <p className="t-eyebrow mb-4">Documentation</p>
        <h1 className="t-title mb-4">Everything Skeinboard does</h1>
        <p className="t-lede max-w-[54ch]">
          Start with the install guide, then run a first sweep and open the board. The later
          sections cover putting agents on tasks, the review loop, and the reference for every
          command and setting.
        </p>
      </header>

      <div className="grid gap-10">
        {sections.map((section) => (
          <section
            key={section.section}
            id={sectionAnchor(section.section)}
            className="scroll-mt-24"
          >
            <SectionHeader title={section.section} tight />

            <ul className="grid gap-px bg-hairline border border-hairline rounded-lg overflow-hidden sm:grid-cols-2">
              {section.docs.map((doc) => (
                <li key={doc.slug} className="bg-panel">
                  <Link
                    href={`/docs/${doc.slug}`}
                    className="doc-card block no-underline p-5 h-full"
                  >
                    <span className="t-heading block mb-1.5">{doc.label}</span>
                    <span className="block text-sm leading-relaxed text-text-3">{doc.title}</span>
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
