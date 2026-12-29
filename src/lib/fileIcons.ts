// Resolve and cache real Windows shell icons for file/folder and application results.
//
// All `ItemIcon` file/folder/image/app instances request icons through this module. Requests are
// coalesced into one batched IPC call per kind and pixel-size bucket (`get_file_icons` for files,
// `get_app_icons` for applications), cached in memory for the session (including negative results
// so the fallback badge/tile does not re-trigger extraction), and answered asynchronously. The
// overlay keeps its drawn fallback until the PNG data URL arrives, so there is no layout shift
// and web/harness previews keep the drawn badges.

import { useEffect, useState } from "react";
import { ipc, isTauriRuntime } from "./ipc";

export interface FileIconTarget {
  path?: string;
  fileType?: string;
  kind?: string;
}

type Resolver = (url: string | null) => void;

type ResolvedTarget =
  | { kind: "file"; path: string; ext?: string; folder?: boolean }
  | { kind: "app"; path: string };

interface PendingEntry {
  key: string;
  kind: "file" | "app";
  path: string;
  ext?: string;
  folder?: boolean;
  waiters: Set<Resolver>;
}

/**
 * Backend source-size bucket for `logicalSize` CSS px. Requests 64 / 128 / 256 px buckets with at
 * least ~1.35x pixel coverage (rows land on 64, the 52 px list and 86 px preview tile on 128)
 * so shell icons stay crisp at 100%, 125% and 150% display scaling.
 */
export function iconRequestSize(logicalSize: number): number {
  const dpr = typeof window !== "undefined" && Number.isFinite(window.devicePixelRatio) && window.devicePixelRatio > 0 ? window.devicePixelRatio : 1;
  const physical = Math.ceil(logicalSize * dpr);
  const target = Math.ceil(physical * 1.35);
  if (target <= 64) return 64;
  if (target <= 128) return 128;
  return 256;
}

function isFileBackedKind(kind?: string): boolean {
  return kind === "file" || kind === "folder" || kind === "image";
}

const iconCache = new Map<string, string | null>();
const pendingBySize = new Map<number, Map<string, PendingEntry>>();
let flushTimer: ReturnType<typeof setTimeout> | null = null;

function targetKey(target: ResolvedTarget, size: number): string {
  if (target.kind === "app") return `a|${target.path.toLowerCase()}|${size}`;
  return `${target.folder ? "d" : "f"}|${target.path.toLowerCase()}|${size}`;
}

function scheduleFlush() {
  if (flushTimer !== null) return;
  flushTimer = setTimeout(() => {
    flushTimer = null;
    void flushPending();
  }, 0);
}

export function __resetFileIconCacheForTests() {
  iconCache.clear();
  pendingBySize.clear();
  if (flushTimer !== null) {
    clearTimeout(flushTimer);
    flushTimer = null;
  }
}

function settle(entries: PendingEntry[], response: Record<string, string> | null | undefined) {
  for (const entry of entries) {
    const url = response && typeof response[entry.path] === "string" ? response[entry.path] : null;
    iconCache.set(entry.key, url);
    for (const waiter of entry.waiters) waiter(url);
    entry.waiters.clear();
  }
}

async function flushPending() {
  if (pendingBySize.size === 0) return;
  const batches = Array.from(pendingBySize.entries());
  pendingBySize.clear();
  await Promise.allSettled(
    batches.map(async ([size, entries]) => {
      const active = Array.from(entries.values()).filter((entry) => entry.waiters.size > 0);
      if (active.length === 0) return;
      const fileEntries = active.filter((entry) => entry.kind === "file");
      const appEntries = active.filter((entry) => entry.kind === "app");
      const jobs: Array<Promise<void>> = [];
      if (fileEntries.length) {
        jobs.push(
          (async () => {
            try {
              const response = await ipc.getFileIcons(
                fileEntries.map((entry) => ({
                  path: entry.path,
                  ext: entry.ext,
                  kind: entry.folder ? "folder" : undefined,
                })),
                size,
              );
              settle(fileEntries, response);
            } catch {
              // IPC unavailable/failed: cache a miss so we do not hammer the backend.
              settle(fileEntries, null);
            }
          })(),
        );
      }
      if (appEntries.length) {
        jobs.push(
          (async () => {
            try {
              const response = await ipc.getAppIcons(
                appEntries.map((entry) => ({ path: entry.path })),
                size,
              );
              settle(appEntries, response);
            } catch {
              settle(appEntries, null);
            }
          })(),
        );
      }
      await Promise.allSettled(jobs);
    }),
  );
}

function subscribeIcon(
  target: ResolvedTarget,
  size: number,
  listener: Resolver,
): () => void {
  const key = targetKey(target, size);
  let entries = pendingBySize.get(size);
  if (!entries) {
    entries = new Map();
    pendingBySize.set(size, entries);
  }
  let entry = entries.get(key);
  if (!entry) {
    entry = {
      key,
      kind: target.kind,
      path: target.path,
      ext: target.kind === "file" ? target.ext : undefined,
      folder: target.kind === "file" ? target.folder : undefined,
      waiters: new Set(),
    };
    entries.set(key, entry);
    scheduleFlush();
  }
  const current = entry;
  current.waiters.add(listener);
  return () => {
    current.waiters.delete(listener);
  };
}

const NO_TARGET: { kind: ""; path: ""; ext: ""; folder: false } = {
  kind: "",
  path: "",
  ext: "",
  folder: false,
};

function useOsIcon(target: ResolvedTarget | typeof NO_TARGET, logicalSize: number): string | null {
  const size = iconRequestSize(logicalSize);
  const eligible = target.kind !== "" && !!target.path && isTauriRuntime();
  const kind = target.kind;
  const path = target.path;
  const ext = target.kind === "file" ? target.ext || "" : "";
  const folder = target.kind === "file" ? !!target.folder : false;
  const key = eligible
    ? kind === "app"
      ? `a|${path.toLowerCase()}|${size}`
      : `${folder ? "d" : "f"}|${path.toLowerCase()}|${size}`
    : "";
  const [state, setState] = useState<{ key: string; url: string | null }>(() => {
    if (!key) return { key: "", url: null };
    return { key, url: iconCache.has(key) ? iconCache.get(key) ?? null : null };
  });

  useEffect(() => {
    if (!key) {
      setState((prev) => (prev.key === "" && prev.url === null ? prev : { key: "", url: null }));
      return;
    }
    if (iconCache.has(key)) {
      const cached = iconCache.get(key) ?? null;
      setState((prev) => (prev.key === key && prev.url === cached ? prev : { key, url: cached }));
      return;
    }
    let cancelled = false;
    const resolvedTarget: ResolvedTarget =
      kind === "app"
        ? { kind: "app", path }
        : { kind: "file", path, ext: ext || undefined, folder };
    const unsubscribe = subscribeIcon(resolvedTarget, size, (url) => {
      if (cancelled) return;
      setState((prev) => (prev.key === key && prev.url === url ? prev : { key, url }));
    });
    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [key, kind, path, ext, folder, size]);

  return state.key === key ? state.url : null;
}

/**
 * Resolve the OS shell icon for a file/folder/image result at `logicalSize` CSS px.
 * Returns a PNG data URL or null while loading, for non-file results, or when unavailable.
 */
export function useFileIcon(target: FileIconTarget, logicalSize: number): string | null {
  const path = (target.path || "").trim();
  const kind = target.kind || "";
  const folder = kind === "folder";
  const ext = (target.fileType || "").trim().replace(/^\./, "").toLowerCase();
  const eligible = !!path && isFileBackedKind(kind);
  return useOsIcon(
    eligible ? { kind: "file", path, ext: ext || undefined, folder } : NO_TARGET,
    logicalSize,
  );
}

/**
 * Resolve the OS icon for an application result (`IconRef::App { path }`: Start Menu `.lnk`,
 * `.exe`, or an AppUserModelID) at `logicalSize` CSS px. Returns null while loading/unavailable so
 * the caller keeps its drawn application tile.
 */
export function useAppIcon(path: string | undefined, logicalSize: number): string | null {
  const trimmed = (path || "").trim();
  return useOsIcon(trimmed ? { kind: "app", path: trimmed } : NO_TARGET, logicalSize);
}
