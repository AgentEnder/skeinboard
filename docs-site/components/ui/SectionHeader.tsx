/** A section's label, set small with a rule running out from it. */
export function SectionHeader({ title }: { title: string }) {
  return (
    <div className="flex items-center gap-4 mb-4">
      <h2 className="t-eyebrow shrink-0">{title}</h2>
      <span className="section-rule" />
    </div>
  );
}
