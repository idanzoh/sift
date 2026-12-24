// Real result view-model types + small pure helpers shared by the overlay. All rows originate from
// the Rust search providers / action registry; there is no local demo dataset.

import type { CalcResult, ClipItem, SpotItem } from "./mock/data";
import type { SearchFacet } from "./types";

export interface ResultGroup {
  key: string;
  label: string;
  items: SpotItem[];
  total: number;
  more: boolean;
  expanded: boolean;
}

export interface QueryHint {
  type: string;
  label?: string;
  item?: SpotItem;
  appId?: string;
  glyph?: string;
  calc?: CalcResult;
}

export interface UniversalResults {
  raw: string;
  q: string;
  calc: CalcResult | null;
  calcItem: SpotItem | null;
  quickKeyAction: { id: string; title: string } | null;
  dict: SpotItem["dict"] | null;
  wiki: SpotItem | null;
  topHit: SpotItem | null;
  topHitMode: string | null;
  groups: ResultGroup[];
  all: SpotItem[];
  hint: QueryHint | null;
  total: number;
  facets?: SearchFacet[];
}

export function emptyUniversalResults(raw = ""): UniversalResults {
  return {
    raw,
    q: raw.trim().toLowerCase(),
    calc: null,
    calcItem: null,
    quickKeyAction: null,
    dict: null,
    wiki: null,
    topHit: null,
    topHitMode: null,
    groups: [],
    all: [],
    hint: null,
    total: 0,
  };
}

export function canQuickLookItem(item: SpotItem | null | undefined): boolean {
  return !!item?.quickLookable && !!item.real;
}

export function clipboardPool(query: string, list: ClipItem[]): ClipItem[] {
  const q = query.trim().toLowerCase();
  if (!q) return list.slice();
  const qt = q.split(/\s+/).filter(Boolean);
  const out: Array<{ c: ClipItem; s: number }> = [];
  for (const c of list) {
    const hay = [c.title, c.text, c.url, c.pageTitle, c.source, c.typeLabel, c.host, c.meta, (c.keywords || []).join(" ")]
      .join(" ")
      .toLowerCase();
    if (!qt.every((t) => hay.includes(t))) continue;
    let s = 0;
    if ((c.title || "").toLowerCase().includes(q)) s += 60;
    if ((c.url || "").toLowerCase().includes(q)) s += 50;
    if ((c.source || "").toLowerCase().includes(q)) s += 30;
    if ((c.typeLabel || "").toLowerCase() === q) s += 45;
    out.push({ c, s });
  }
  return out.sort((a, b) => b.s - a.s).map((x) => x.c);
}

const IMAGE_EXT = new Set(["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "ico", "heic", "avif", "tif", "tiff", "psd"]);
const DOC_EXT = new Set(["doc", "docx", "rtf", "odt", "txt", "md", "markdown", "log", "xls", "xlsx", "csv", "tsv", "ppt", "pptx", "fig", "pages", "key", "numbers", "ods", "odp"]);
const MEDIA_EXT = new Set(["mp4", "mov", "mkv", "avi", "webm", "mp3", "wav", "flac", "m4a", "ogg", "wmv"]);

export function fileFamilyOf(item: SpotItem): "pdf" | "image" | "folder" | "media" | "doc" | "other" {
  if (item.kind === "folder") return "folder";
  const ext = (item.fileType || "").toLowerCase();
  if (ext === "pdf") return "pdf";
  if (IMAGE_EXT.has(ext)) return "image";
  if (MEDIA_EXT.has(ext)) return "media";
  if (DOC_EXT.has(ext)) return "doc";
  return "other";
}

export function realFilePasses(item: SpotItem, filter: string): boolean {
  if (filter === "all") return true;
  const family = fileFamilyOf(item);
  if (filter === "pdf") return family === "pdf";
  if (filter === "image") return family === "image";
  if (filter === "folder") return family === "folder";
  if (filter === "media") return family === "media";
  if (filter === "doc") return family === "doc";
  return true;
}
