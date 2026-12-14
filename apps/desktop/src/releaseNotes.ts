/**
 * The notes of the version the app installed. The update file carries them
 * only while that version is the newest, so the page saves them when the
 * download succeeded and reads them back after the restart. Storage that
 * refuses a read or a write only means there are no notes.
 */

const NOTES_KEY = "hulahoop.releaseNotes";
const ANNOUNCED_KEY = "hulahoop.releaseNotes.announced";
/** The repository the updater's endpoint in `tauri.conf.json` reads releases from. */
const RELEASES = "https://github.com/theskilllab/hulahoop/releases/tag/v";

interface Saved {
  version: string;
  notes: string;
}

/** The release's page on GitHub. */
export function releaseUrl(version: string): string {
  return RELEASES + version;
}

/** Trimmed notes, or null for a non-string or blank value. */
export function asNotes(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const notes = value.trim();
  return notes ? notes : null;
}

/** Writes the entry, or removes it when notes is null. Never throws. */
export function saveNotes(version: string, notes: string | null): void {
  try {
    if (notes === null) localStorage.removeItem(NOTES_KEY);
    else localStorage.setItem(NOTES_KEY, JSON.stringify({ version, notes } satisfies Saved));
  } catch {
    // Without storage the menu falls back to the release page.
  }
}

function readSaved(): Saved | null {
  try {
    const value = JSON.parse(localStorage.getItem(NOTES_KEY) ?? "null") as Partial<Saved> | null;
    if (typeof value !== "object" || value === null) return null;
    const notes = asNotes(value.notes);
    return typeof value.version === "string" && notes ? { version: value.version, notes } : null;
  } catch {
    return null;
  }
}

/**
 * The saved notes when they belong to `installed`, else null: a download that
 * never installed leaves notes for another version. Never throws.
 */
export function installedNotes(installed: string): string | null {
  const saved = readSaved();
  return saved?.version === installed ? saved.notes : null;
}

/** True once per version: when notes are saved for `installed` and it was not announced; marks it announced. */
export function announceOnce(installed: string): boolean {
  if (installedNotes(installed) === null) return false;
  try {
    if (localStorage.getItem(ANNOUNCED_KEY) === installed) return false;
    localStorage.setItem(ANNOUNCED_KEY, installed);
    return true;
  } catch {
    return false;
  }
}
