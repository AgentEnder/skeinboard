/**
 * Collectibles, used as lane markers.
 *
 * Each column gets the object you would be looking for in a Nintendo HUD: a
 * jiggy you have not picked up, a star in motion, a fairy shouting at you, a
 * rupee sitting in someone else's hands.
 */

type P = { size?: number; className?: string; title?: string };

const box = (size: number) => ({ width: size, height: size, display: 'block' });

/** Banjo-Kazooie jigsaw piece. Unclaimed work. */
export function Jiggy({ size = 16, className, title }: P) {
  return (
    <svg viewBox="0 0 24 24" style={box(size)} className={className} aria-hidden={!title}>
      {title ? <title>{title}</title> : null}
      <path
        d="M4 4h5.2a2.4 2.4 0 014.8 0H20v5.2a2.4 2.4 0 010 4.8V20h-6.2a2.4 2.4 0 00-4.8 0H4v-6.2a2.4 2.4 0 000-4.8V4z"
        fill="currentColor"
        stroke="rgba(0,0,0,.55)"
        strokeWidth="1.3"
        strokeLinejoin="round"
      />
      <path d="M7 7.4h4.2" stroke="rgba(255,255,255,.5)" strokeWidth="1.5" strokeLinecap="round" />
    </svg>
  );
}

/** Super Mario 64 power star. Something is in motion. */
export function Star({ size = 16, className, title }: P) {
  return (
    <svg viewBox="0 0 24 24" style={box(size)} className={className} aria-hidden={!title}>
      {title ? <title>{title}</title> : null}
      <path
        d="M12 2.2l2.9 6.2 6.8.8-5 4.7 1.3 6.7L12 17.3l-6 3.3 1.3-6.7-5-4.7 6.8-.8z"
        fill="currentColor"
        stroke="rgba(0,0,0,.55)"
        strokeWidth="1.3"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/** Navi. The one that will not stop until you look at it. */
export function Navi({ size = 16, className, title }: P) {
  return (
    <svg viewBox="0 0 24 24" style={box(size)} className={className} aria-hidden={!title}>
      {title ? <title>{title}</title> : null}
      <g fill="currentColor" opacity=".45">
        <ellipse cx="7.4" cy="8.4" rx="4.6" ry="3.1" transform="rotate(-38 7.4 8.4)" />
        <ellipse cx="16.6" cy="8.4" rx="4.6" ry="3.1" transform="rotate(38 16.6 8.4)" />
        <ellipse cx="8.2" cy="16" rx="3.6" ry="2.4" transform="rotate(34 8.2 16)" />
        <ellipse cx="15.8" cy="16" rx="3.6" ry="2.4" transform="rotate(-34 15.8 16)" />
      </g>
      <circle cx="12" cy="12" r="3.9" fill="#fff" opacity=".92" />
      <circle cx="12" cy="12" r="2.6" fill="currentColor" />
      <circle cx="10.9" cy="10.9" r="1.1" fill="#fff" opacity=".85" />
    </svg>
  );
}

/** Rupee. Value that is not yours to spend yet. */
export function Rupee({ size = 16, className, title }: P) {
  return (
    <svg viewBox="0 0 24 24" style={box(size)} className={className} aria-hidden={!title}>
      {title ? <title>{title}</title> : null}
      <path
        d="M12 1.8l6.6 5.1v10.2L12 22.2l-6.6-5.1V6.9z"
        fill="currentColor"
        stroke="rgba(0,0,0,.5)"
        strokeWidth="1.2"
        strokeLinejoin="round"
      />
      <path d="M12 1.8L8.4 12 12 22.2 15.6 12z" fill="rgba(255,255,255,.26)" />
      <path d="M5.4 6.9L8.4 12l-3 5.1z" fill="rgba(0,0,0,.22)" />
    </svg>
  );
}

/** The chest you already opened. */
export function Chest({ size = 16, className, title }: P) {
  return (
    <svg viewBox="0 0 24 24" style={box(size)} className={className} aria-hidden={!title}>
      {title ? <title>{title}</title> : null}
      <path d="M3 10.5A5 5 0 0112 8a5 5 0 019 2.5V12H3z" fill="currentColor" opacity=".8" />
      <rect x="3" y="12" width="18" height="8.4" rx="1.4" fill="currentColor" />
      <rect x="10.6" y="10.6" width="2.8" height="5" rx="1" fill="rgba(0,0,0,.55)" />
    </svg>
  );
}

/** A Banjo note. The scan goes and collects. */
export function Note({ size = 16, className, title }: P) {
  return (
    <svg viewBox="0 0 24 24" style={box(size)} className={className} aria-hidden={!title}>
      {title ? <title>{title}</title> : null}
      <path d="M10 4.6l9-2v3.2l-9 2z" fill="currentColor" />
      <rect x="9" y="4.6" width="1.8" height="12.2" fill="currentColor" />
      <rect x="17.2" y="2.6" width="1.8" height="10.2" fill="currentColor" />
      <ellipse cx="6.8" cy="17.4" rx="3.4" ry="2.6" fill="currentColor" />
      <ellipse cx="15" cy="13.4" rx="3.4" ry="2.6" fill="currentColor" />
    </svg>
  );
}

export function Triforce({ size = 16, className, title }: P) {
  return (
    <svg viewBox="0 0 24 24" style={box(size)} className={className} aria-hidden={!title}>
      {title ? <title>{title}</title> : null}
      <path d="M12 2.4l5 8.6h-10z" fill="currentColor" />
      <path d="M6.6 12.2l5 8.6h-10z" fill="currentColor" />
      <path d="M17.4 12.2l5 8.6h-10z" fill="currentColor" />
    </svg>
  );
}

/** Z-target brackets, drawn over whatever card the cursor is on. */
export function Reticle() {
  const corner = 'M0 9V2a2 2 0 012-2h7';
  return (
    <svg className="reticle" viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden>
      <g stroke="currentColor" strokeWidth="2.4" fill="none" strokeLinecap="round" vectorEffect="non-scaling-stroke">
        <path d={corner} transform="translate(1,1)" />
        <path d={corner} transform="translate(99,1) rotate(90)" />
        <path d={corner} transform="translate(99,99) rotate(180)" />
        <path d={corner} transform="translate(1,99) rotate(270)" />
      </g>
    </svg>
  );
}

export const LANE_ICON = { todo: Jiggy, active: Star, mine: Navi, review: Rupee } as const;
