// Display helpers for Windows shortcut (`.lnk`) file results. The real `.lnk` path stays on the
// item (`path`, metadata, preview, actions); only visible titles, type labels, location text, and
// highlight queries hide the extension the way Explorer does.

import type { SpotItem } from "./mock/data";

export const SHORTCUT_TYPE_LABEL = "Shortcut · Application";
export const SHORTCUT_KIND_LABEL = "Shortcut";
export const SHORTCUT_FORMAT_LABEL = "Application";

const LNK_SUFFIX = /\.lnk$/i;

export type ShortcutLike = Pick<SpotItem, "kind" | "title"> &
  Partial<Pick<SpotItem, "fileType" | "path">>;

export function stripShortcutExtension(name: string): string {
  const stripped = name.replace(LNK_SUFFIX, "");
  return stripped.length > 0 ? stripped : name;
}

export function isShortcutFile(item: ShortcutLike): boolean {
  if (item.kind === "folder") return false;
  const ext = (item.fileType || "").toLowerCase();
  if (ext === "lnk") return true;
  if (item.path && LNK_SUFFIX.test(item.path)) return true;
  return item.kind === "file" && LNK_SUFFIX.test(item.title || "");
}

/** Visible title: `rustyfiles.lnk` → `rustyfiles` (regular items are unchanged). */
export function shortcutDisplayTitle(item: ShortcutLike): string {
  return isShortcutFile(item) ? stripShortcutExtension(item.title) : item.title;
}

/** Friendly label replacing the raw `LNK` extension badge. */
export function fileTypeLabel(item: ShortcutLike): string {
  if (isShortcutFile(item)) return SHORTCUT_TYPE_LABEL;
  return (item.fileType || "File").toUpperCase();
}

/** Visible location text without the `.lnk` suffix; actions still use the real path. */
export function shortcutDisplayPath(path: string): string {
  return stripShortcutExtension(path);
}

/** Query aligned with the visible title so `name.lnk` queries still highlight `name`. */
export function shortcutHighlightQuery(item: ShortcutLike, q: string): string {
  if (!q || !isShortcutFile(item)) return q;
  return q.replace(/\.lnk(?=\s|$)/gi, "");
}
