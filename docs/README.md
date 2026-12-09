# Skeinboard documentation

The guides the site at `docs-site/` publishes. Each page is one flat markdown file with no front
matter. Its `# H1` is the page title, and `docs-site/docs.nav.ts` decides its order, its section and
its sidebar label.

- Link to another guide as `./slug.md`. The site rewrites it, and a link to a page the nav does not
  list fails the build.
- `cli-reference.md` and `settings.md` are generated. Change the usage text in
  `crates/skbd-cli/src/cli/mod.rs` or the settings table in `crates/skbd-config/src/config.rs`, then
  run `pnpm nx run docs:generate`. `docs:check` fails when either page is stale.
- `pnpm nx run docs:vale` lints the prose against `.vale/styles/Skeinboard/`.
