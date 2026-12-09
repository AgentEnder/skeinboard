import { applyBaseUrl } from '../utils/base-url';
import './tailwind.css';

/**
 * Resolve the reader's theme before first paint.
 *
 * A stored choice wins, and otherwise the page follows the system. Running
 * synchronously in <head> keeps a light-mode reader from being flashed a
 * dark page.
 */
const THEME_INIT = `
(function () {
  var root = document.documentElement;
  try {
    var stored = localStorage.getItem('sk-theme');
    root.dataset.theme = stored || (matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark');
  } catch (e) {
    root.dataset.theme = 'dark';
  }
})();
`;

export function Head() {
  return (
    <>
      <link rel="icon" type="image/svg+xml" href={applyBaseUrl('/favicon.svg')} />
      <meta name="color-scheme" content="dark light" />
      <link rel="preconnect" href="https://fonts.googleapis.com" />
      <link rel="preconnect" href="https://fonts.gstatic.com" crossOrigin="" />
      <link
        href="https://fonts.googleapis.com/css2?family=Instrument+Sans:ital,wght@0,400..700;1,400..700&family=JetBrains+Mono:wght@400;500;600&family=Martian+Mono:wght@400..700&display=swap"
        rel="stylesheet"
      />
      <script dangerouslySetInnerHTML={{ __html: THEME_INIT }} />
    </>
  );
}
