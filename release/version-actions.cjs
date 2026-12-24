// How `nx release` reads and writes the board's version. Every crate inherits it
// from the root Cargo.toml, so only that one line changes.

const { execFileSync } = require('node:child_process');
const { VersionActions } = require('nx/release');

const MANIFEST = 'Cargo.toml';
const VERSION = /(^\[workspace\.package\]\n(?:(?!\[).*\n)*?version = ")([^"]+)(?=")/m;

// The plugins are a workspace of their own, and their lock names the API crate's version.
const WORKSPACES = ['.', 'plugins'];

class CargoWorkspaceVersion extends VersionActions {
  validManifestFilenames = null;

  async readCurrentVersionFromSourceManifest(tree) {
    const [, , currentVersion] = VERSION.exec(tree.read(MANIFEST, 'utf-8')) ?? [];
    if (!currentVersion) throw new Error(`${MANIFEST} has no version under [workspace.package]`);
    return { manifestPath: MANIFEST, currentVersion };
  }

  async readCurrentVersionFromRegistry() {
    return null;
  }

  async readCurrentVersionOfDependency() {
    return { currentVersion: null, dependencyCollection: null };
  }

  async updateProjectVersion(tree, version) {
    await this.readCurrentVersionFromSourceManifest(tree);
    tree.write(MANIFEST, tree.read(MANIFEST, 'utf-8').replace(VERSION, `$1${version}`));
    return [`New version ${version} written to ${MANIFEST}`];
  }

  async updateProjectDependencies() {
    return [];
  }
}

exports.default = CargoWorkspaceVersion;

exports.afterAllProjectsVersioned = async (cwd, { dryRun }) => {
  if (dryRun) return { changedFiles: [], deletedFiles: [] };
  for (const workspace of WORKSPACES) {
    const manifest = `${workspace}/Cargo.toml`;
    execFileSync('cargo', ['update', '--workspace', '--offline', '--manifest-path', manifest], { cwd });
  }
  return { changedFiles: ['Cargo.lock', 'plugins/Cargo.lock'], deletedFiles: [] };
};
