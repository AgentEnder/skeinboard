'use strict';

/**
 * Theme packs.
 *
 * A pack is a directory holding `theme.json` and the images and sounds it
 * names. Packs are data, never code, so one can be installed from anywhere
 * without trusting it: the manifest is validated, and every asset path is
 * confined to the pack's own directory.
 */

const fs = require('fs');
const path = require('path');
const os = require('os');

const BUILTIN = path.join(__dirname, '..', '..', 'themes');
const USER =
  process.env.WORK_THEMES_DIR ??
  path.join(process.env.NX_WORK_DIR ?? path.join(os.homedir(), '.nx-work'), 'themes');

const LANES = ['todo', 'active', 'mine', 'review', 'community'];
const OPTIONAL_LANES = [...LANES, 'ready'];
const ICON_SLOTS = [...LANES, 'done', 'scan', 'logo'];
const SFX_SLOTS = ['move', 'lane', 'act', 'alert', 'scan', 'error', 'hover', 'press'];
const MOTIONS = ['spin', 'pulse', 'bob'];
const SELECTIONS = ['reticle', 'outline', 'glow'];
const DENSITIES = ['cozy', 'compact'];

const TYPES = {
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.webp': 'image/webp',
  '.gif': 'image/gif',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.wav': 'audio/wav',
  '.mp3': 'audio/mpeg',
  '.ogg': 'audio/ogg',
  '.mp4': 'video/mp4',
  '.webm': 'video/webm',
};
const IMAGE = ['.svg', '.png', '.webp', '.gif', '.jpg', '.jpeg'];
const AUDIO = ['.wav', '.mp3', '.ogg'];
const VIDEO = ['.mp4', '.webm'];

const ID = /^[a-z0-9][a-z0-9-]*$/;

/**
 * The absolute path of a pack's asset, or null when the path leaves the pack.
 *
 * A pack comes from someone else, so `../../.ssh/id_rsa` in a manifest or a
 * request has to resolve to nothing rather than to the file.
 */
function resolveAsset(dir, rel) {
  if (typeof rel !== 'string' || !rel || path.isAbsolute(rel)) return null;
  const full = path.resolve(dir, rel);
  if (!full.startsWith(path.resolve(dir) + path.sep)) return null;
  if (!TYPES[path.extname(full).toLowerCase()]) return null;
  return full;
}

/** Every problem with a manifest, so a broken pack is fixed in one pass. */
function validate(manifest, dir) {
  const problems = [];
  const bad = (msg) => problems.push(msg);
  const m = manifest;

  if (!m || typeof m !== 'object') return ['theme.json is not an object'];
  if (m.schema !== 1) bad(`schema must be 1, got ${JSON.stringify(m.schema)}`);
  if (!ID.test(m.id ?? '')) bad('id must be lowercase letters, digits and dashes');
  if (dir && m.id !== path.basename(dir)) bad(`id "${m.id}" does not match its directory`);
  if (typeof m.name !== 'string' || !m.name) bad('name is required');

  const tokens = m.tokens ?? {};
  for (const [key, value] of Object.entries(tokens)) {
    if (!/^--[a-z0-9-]+$/.test(key)) bad(`token ${key} is not a custom property`);
    if (typeof value !== 'string' || /[;{}<>]/.test(value)) bad(`token ${key} has an unsafe value`);
  }

  const asset = (label, rel, kinds) => {
    const full = dir ? resolveAsset(dir, rel) : rel;
    if (!full) return bad(`${label}: ${JSON.stringify(rel)} is not a path inside the pack`);
    if (!kinds.includes(path.extname(String(rel)).toLowerCase())) {
      return bad(`${label}: ${rel} is not one of ${kinds.join(' ')}`);
    }
    if (dir && !fs.existsSync(full)) bad(`${label}: ${rel} does not exist`);
  };

  for (const slot of ICON_SLOTS) {
    if (!m.icons?.[slot]) bad(`icons.${slot} is required`);
    else asset(`icons.${slot}`, m.icons[slot], IMAGE);
  }
  for (const [slot, rel] of Object.entries(m.sfx ?? {})) {
    if (!SFX_SLOTS.includes(slot)) bad(`sfx.${slot} is not a known sound`);
    else asset(`sfx.${slot}`, rel, AUDIO);
  }
  // `ready` is a column a pack may dress but does not have to; without it the
  // board borrows the pack's `done` icon.
  if (m.icons?.ready !== undefined) asset('icons.ready', m.icons.ready, IMAGE);
  if (m.hints?.ready !== undefined && typeof m.hints.ready !== 'string') bad('hints.ready must be text');
  for (const [lane, rel] of Object.entries(m.laneSfx ?? {})) {
    if (!OPTIONAL_LANES.includes(lane)) bad(`laneSfx.${lane} is not a column`);
    else asset(`laneSfx.${lane}`, rel, AUDIO);
  }
  for (const lane of LANES) {
    if (typeof m.hints?.[lane] !== 'string') bad(`hints.${lane} is required`);
  }
  for (const [lane, motion] of Object.entries(m.motion ?? {})) {
    if (!OPTIONAL_LANES.includes(lane) || !MOTIONS.includes(motion)) bad(`motion.${lane}: ${motion} is not valid`);
  }

  const layout = m.layout ?? {};
  // Column order is deliberately not a pack's to choose. Where a column sits is
  // muscle memory, and a theme picked at random must not move it.
  if (layout.columns) bad('layout.columns is not supported: column order is fixed');
  if (layout.selection && !SELECTIONS.includes(layout.selection)) {
    bad(`layout.selection must be one of ${SELECTIONS.join(', ')}`);
  }
  if (layout.pixelArt !== undefined && typeof layout.pixelArt !== 'boolean') {
    bad('layout.pixelArt must be true or false');
  }
  if (layout.density && !DENSITIES.includes(layout.density)) {
    bad(`layout.density must be one of ${DENSITIES.join(', ')}`);
  }
  if (m.volume !== undefined && !(m.volume >= 0 && m.volume <= 1)) bad('volume must be 0 to 1');
  if (m.music !== undefined && !Array.isArray(m.music)) bad('music must be a list of tracks');
  for (const [i, entry] of (Array.isArray(m.music) ? m.music : []).entries()) {
    const track = typeof entry === 'string' ? { src: entry } : entry;
    if (!track || typeof track !== 'object') {
      bad(`music[${i}] must be a path or an object with a src`);
      continue;
    }
    asset(`music[${i}].src`, track.src, AUDIO);
    if (track.volume !== undefined && !(track.volume >= 0 && track.volume <= 1)) {
      bad(`music[${i}].volume must be 0 to 1`);
    }
  }
  if (m.backdrop !== undefined) bad('backdrop is now a list: use backdrops');
  if (m.backdrops !== undefined && !Array.isArray(m.backdrops)) bad('backdrops must be a list');
  for (const [i, entry] of (Array.isArray(m.backdrops) ? m.backdrops : []).entries()) {
    const b = typeof entry === 'string' ? { src: entry } : entry;
    const at = `backdrops[${i}]`;
    if (!b || typeof b !== 'object') {
      bad(`${at} must be a path or an object with a src`);
      continue;
    }
    asset(`${at}.src`, b.src, [...IMAGE, ...VIDEO]);
    // What a video settles on has to be a still, or it would never settle.
    if (b.then !== undefined) asset(`${at}.then`, b.then, IMAGE);
    if (b.loop !== undefined && typeof b.loop !== 'boolean') bad(`${at}.loop must be true or false`);
    if (b.dim !== undefined && !(b.dim >= 0 && b.dim <= 1)) bad(`${at}.dim must be 0 to 1`);
  }
  if (m.backdropDim !== undefined && !(m.backdropDim >= 0 && m.backdropDim <= 1)) {
    bad('backdropDim must be 0 to 1');
  }
  if (m.musicVolume !== undefined && !(m.musicVolume >= 0 && m.musicVolume <= 1)) {
    bad('musicVolume must be 0 to 1');
  }

  return problems;
}

function readPack(dir) {
  let manifest;
  try {
    manifest = JSON.parse(fs.readFileSync(path.join(dir, 'theme.json'), 'utf-8'));
  } catch (err) {
    return { dir, id: path.basename(dir), problems: [`theme.json: ${err.message}`] };
  }
  return { dir, id: path.basename(dir), manifest, problems: validate(manifest, dir) };
}

/** Every pack on disk. A user pack replaces a built-in one with the same id. */
function discover(roots = [BUILTIN, USER]) {
  const byId = new Map();
  for (const root of roots) {
    if (!fs.existsSync(root)) continue;
    for (const name of fs.readdirSync(root).sort()) {
      const dir = path.join(root, name);
      if (!fs.existsSync(path.join(dir, 'theme.json'))) continue;
      byId.set(name, { ...readPack(dir), source: root === BUILTIN ? 'builtin' : 'user' });
    }
  }
  return [...byId.values()];
}

const usable = (roots) => discover(roots).filter((p) => !p.problems.length);

/** Copy a pack into the user directory, refusing one that does not validate. */
function install(from, root = USER) {
  const pack = readPack(path.resolve(from));
  if (pack.problems.length) return pack;
  const to = path.join(root, pack.manifest.id);
  fs.rmSync(to, { recursive: true, force: true });
  fs.cpSync(pack.dir, to, { recursive: true });
  return { ...pack, dir: to };
}

module.exports = {
  BUILTIN,
  USER,
  LANES,
  ICON_SLOTS,
  SFX_SLOTS,
  TYPES,
  resolveAsset,
  validate,
  readPack,
  discover,
  usable,
  install,
};
