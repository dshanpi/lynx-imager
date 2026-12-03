import { genericCardReader, models, type TargetChoice } from './targetCatalog';
import type { RecentSingleTarget } from '../../Platform/IPC/contracts/Station';

const singleTargetsKey = 'lynx-imager.single-targets.v1';

export function mergeSingleTargets(targets: RecentSingleTarget[]): RecentSingleTarget[] {
  const latest = new Map<string, RecentSingleTarget>();
  for (const target of targets) {
    const key = JSON.stringify([target.binding || target.locationLabel, target.kind, target.name]);
    const previous = latest.get(key);
    if (!previous || target.finishedAt > previous.finishedAt) latest.set(key, target);
  }
  return [...latest.values()].sort((a, b) => b.finishedAt - a.finishedAt).slice(0, 50);
}

export function readSingleTargets(): RecentSingleTarget[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(singleTargetsKey) || '[]');
    if (!Array.isArray(saved)) return [];
    return mergeSingleTargets(
      saved.filter(
        (item): item is RecentSingleTarget =>
          !!item &&
          typeof item.name === 'string' &&
          typeof item.binding === 'string' &&
          typeof item.kind === 'string' &&
          Number.isSafeInteger(item.finishedAt) &&
          item.finishedAt >= 0 &&
          item.finishedAt <= 8.64e15 &&
          ['locationLabel', 'model', 'medium', 'image'].every(
            (field) => item[field] === undefined || typeof item[field] === 'string'
          )
      )
    );
  } catch {
    return [];
  }
}

export function writeSingleTargets(targets: RecentSingleTarget[]) {
  try {
    localStorage.setItem(singleTargetsKey, JSON.stringify(targets));
  } catch {
    /* Keep the current session's list even if local storage is unavailable. */
  }
}

export type RecentImage = {
  boardId: string;
  boardName: string;
  path: string;
  sizeBytes: number;
  scope?: string;
  loaderPath?: string;
};
const recentKey = 'lynx-imager.basic.local-files.v2';
export function readRecentImages(): RecentImage[] {
  try {
    const items: unknown = JSON.parse(localStorage.getItem(recentKey) || '[]');
    if (!Array.isArray(items)) return [];
    return items
      .filter(
        (i): i is RecentImage =>
          !!i &&
          typeof i.path === 'string' &&
          typeof i.boardId === 'string' &&
          typeof i.boardName === 'string' &&
          Number.isSafeInteger(i.sizeBytes) &&
          i.sizeBytes > 0
      )
      .slice(0, 10);
  } catch {
    return [];
  }
}
export function writeRecentImages(items: RecentImage[]) {
  try {
    localStorage.setItem(recentKey, JSON.stringify(items));
  } catch {
    /* History is optional in restricted profiles. */
  }
}

const lastFlashPrefix = 'lynx-imager.last-flash.v1.';
type FlashScope = [model: string, medium: string, boardName: string];
export type LastFlash = { route: string; path: string; loaderPath: string };

export function writeLastFlash(scope: FlashScope, flash: LastFlash) {
  try {
    localStorage.setItem(lastFlashPrefix + JSON.stringify(scope), JSON.stringify(flash));
  } catch {
    /* A storage error must not change the outcome of a completed flash. */
  }
}

export function readLastFlash(scope: FlashScope, routes: readonly string[]): LastFlash | null {
  try {
    const saved = JSON.parse(
      localStorage.getItem(lastFlashPrefix + JSON.stringify(scope)) ?? 'null'
    );
    if (
      saved &&
      routes.includes(saved.route) &&
      typeof saved.path === 'string' &&
      saved.path &&
      typeof saved.loaderPath === 'string'
    )
      return saved;
  } catch {
    /* Ignore an unreadable preference. */
  }
  // Older versions kept successful targets and their route-specific file paths separately.
  const [, medium, boardName] = scope;
  const last = readSingleTargets().find(
    (t) => t.model === boardName && t.medium === medium && t.image
  );
  if (!last?.image) return null;
  if (last.kind === 'card' && routes.includes('card'))
    return { route: 'card', path: last.image, loaderPath: '' };
  const matches = readRecentImages().filter(
    (f) => f.path === last.image && f.boardName === boardName
  );
  let restored: LastFlash | null = null;
  for (const route of routes) {
    const file = matches.find((f) => f.scope === JSON.stringify([...scope, route]));
    if (!file) continue;
    if (restored) return null;
    restored = { route, path: file.path, loaderPath: file.loaderPath ?? '' };
  }
  return restored;
}

export type FlashPlatform = TargetChoice & { boardVariant: string };
export type SavedPlatforms = { capacity: number; items: FlashPlatform[] };
const legacyPlatformKey = 'lynx-imager.recent-platforms.v1';
const savedPlatformKey = 'lynx-imager.saved-platforms.v1';
const defaultCapacity = 10;

// Only task evidence lives under this prefix. Image/Loader picks (including
// SD card paths) and saved platforms are separate preferences.
export function clearScheduledBootEvidence(clearedAtMs: number) {
  for (const key of Object.keys(localStorage)) {
    if (!key.startsWith('lynx.imager.bootEvidence.')) continue;
    let recordedAt: unknown;
    try {
      recordedAt = JSON.parse(localStorage.getItem(key) ?? 'null')?.recordedAt;
    } catch {
      // Legacy or malformed task evidence has no usable timestamp.
    }
    if (typeof recordedAt !== 'number' || recordedAt * 1000 <= clearedAtMs) {
      localStorage.removeItem(key);
    }
  }
}

export function clearImagerHistory(includePlatforms: boolean) {
  localStorage.removeItem(singleTargetsKey);
  localStorage.removeItem(recentKey);
  for (const key of Object.keys(localStorage)) {
    if (
      key.startsWith('lynx.imager.bootEvidence.') ||
      key.startsWith('imager.sd-image.') ||
      key.startsWith(lastFlashPrefix)
    ) {
      localStorage.removeItem(key);
    }
  }
  if (includePlatforms) {
    localStorage.removeItem(savedPlatformKey);
    localStorage.removeItem(legacyPlatformKey);
  }
}

export function platformId(platform: FlashPlatform) {
  return JSON.stringify([
    platform.model,
    platform.medium,
    !!platform.reader,
    platform.boardVariant.trim().toLowerCase(),
  ]);
}

export function platformLabels({ model, boardVariant, medium, reader }: FlashPlatform) {
  const name = boardVariant || model;
  const detail = [
    name !== model && model,
    medium === 'SD' ? 'TF / SD' : medium,
    medium === 'SD' && (reader ? '读卡器' : '下载口'),
  ]
    .filter(Boolean)
    .join(' · ');
  return { name, detail };
}

function isRetiredBoard(model: string | undefined, boardVariant: string) {
  return (
    model === 'RK3588S' && /^luban[\s_-]*cat[\s_-]*4(?:\s*\(rk3588s\))?$/i.test(boardVariant.trim())
  );
}

export function isSavablePlatform(value: unknown): value is FlashPlatform {
  if (!value || typeof value !== 'object') return false;
  const platform = value as Partial<FlashPlatform>;
  if (typeof platform.boardVariant !== 'string' || !platform.medium) return false;
  if (isRetiredBoard(platform.model, platform.boardVariant)) return false;
  if (platform.reader !== undefined && typeof platform.reader !== 'boolean') return false;
  const chip = models.find((item) => item.name === platform.model);
  if (platform.reader)
    return platform.medium === 'SD' && (!!chip || platform.model === genericCardReader.model);
  return !!chip?.profile?.media.includes(platform.medium);
}

// Older versions stored the model, medium and board name together in the image history.
function platformsFromImages(): FlashPlatform[] {
  return readRecentImages().flatMap(({ scope }) => {
    if (!scope) return [];
    try {
      const fields: unknown = JSON.parse(scope);
      if (!Array.isArray(fields)) return [];
      const [model, medium, name] = fields;
      const chip = models.find((item) => item.name === model);
      const boardVariant = chip?.vendor === 'allwinner' || name === model ? '' : name;
      return [{ model, medium, boardVariant }].filter(isSavablePlatform);
    } catch {
      return [];
    }
  });
}

function platformStorage(key: string): unknown {
  try {
    return JSON.parse(localStorage.getItem(key) ?? 'null');
  } catch {
    return null;
  }
}

export function readSavedPlatforms(): SavedPlatforms {
  const saved = platformStorage(savedPlatformKey) as Partial<SavedPlatforms> | null;
  const legacy = Array.isArray(saved?.items) ? null : platformStorage(legacyPlatformKey);
  const candidates = Array.isArray(saved?.items)
    ? saved.items
    : Array.isArray(legacy)
      ? legacy
      : platformsFromImages();
  const seen = new Set<string>();
  const items = candidates.filter(isSavablePlatform).filter((platform) => {
    const id = platformId(platform);
    if (seen.has(id)) return false;
    seen.add(id);
    return true;
  });
  const capacity =
    typeof saved?.capacity === 'number' &&
    Number.isSafeInteger(saved.capacity) &&
    saved.capacity > 0
      ? saved.capacity
      : defaultCapacity;
  return { items, capacity: Math.max(capacity, items.length) };
}

export function writeSavedPlatforms(saved: SavedPlatforms) {
  try {
    localStorage.setItem(savedPlatformKey, JSON.stringify(saved));
  } catch {
    /* The workbench keeps the in-memory selection if storage is unavailable. */
  }
}
