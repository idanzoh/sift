// Resolve and cache real Windows shell icons for file/folder results.
//
// All `ItemIcon` file/folder/image instances request icons through this module. Requests are
// coalesced into one batched `get_file_icons` IPC call per pixel-size bucket, cached in memory for
// the session (including negative results so the fallback badge does not re-trigger extraction),
// and answered asynchronously. The overlay keeps its drawn fallback badge until the PNG data URL
// arrives, so there is no layout shift and web/harness previews keep the drawn badges.

import { useEffect, useState } from "react";
import { ipc, isTauriRuntime } from "./ipc";

export interface FileIconTarget {
  path?: string;
  fileType?: string;
  kind?: string;
}

type Resolver = (url: string | null) => void;

interface PendingEntry {
  key: string;
  path: string;
  ext?: string;
  kind?: string;
  waiters: Set<Resolver>;
}

/** Source sizes bucketed to match the backend cache (64 / 128 / 256 px). */
export function iconRequestSize(logicalSize: number): number {
  const dpr = typeof window !== "undefined" && Number.isFinite(window.devicePixelRatio) && window.devicePixelRatio > 0 ? window.devicePixelRatio : 1;
  const physical = Math.ceil(logicalSize * dpr);
  if (physical <= 64) return 64;
  if (physical <= 128) return 128;
  return 256;
}

function isFileBackedKind(kind?: string): boolean {
  return kind === "file" || kind === "folder" || kind === "image";
}

const iconCache = new Map<string, string | null>();
const pendingBySize = new Map<number, Map<string, PendingEntry>>();
let flushTimer: ReturnType<typeof setTimeout> | null = null;

function cacheKey(path: string, folder: boolean, size: number): string {
  return `${folder ? "d" : "f"}|${path.toLowerCase()}|${size}`;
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

async function flushPending() {
  if (pendingBySize.size === 0) return;
  const batches = Array.from(pendingBySize.entries());
  pendingBySize.clear();
  await Promise.allSettled(
    batches.map(async ([size, entries]) => {
      const active = Array.from(entries.values()).filter((entry) => entry.waiters.size > 0);
      if (active.length === 0) return;
      try {
        const response = await ipc.getFileIcons(
          active.map((entry) => ({ path: entry.path, ext: entry.ext, kind: entry.kind })),
          size,
        );
        for (const entry of active) {
          const url = response && typeof response[entry.path] === "string" ? response[entry.path] : null;
          iconCache.set(entry.key, url);
          for (const waiter of entry.waiters) waiter(url);
          entry.waiters.clear();
        }
      } catch {
        // IPC unavailable/failed: cache a miss so we do not hammer the backend; keep the badge.
        for (const entry of active) {
          iconCache.set(entry.key, null);
          for (const waiter of entry.waiters) waiter(null);
          entry.waiters.clear();
        }
      }
    }),
  );
}

function subscribeFileIcon(
  target: FileIconTarget,
  logicalSize: number,
  listener: Resolver,
): () => void {
  const path = (target.path || "").trim();
  if (!path || !isFileBackedKind(target.kind) || !isTauriRuntime()) {
    listener(null);
    return () => {};
  }
  const folder = target.kind === "folder";
  const ext = (target.fileType || "").trim().replace(/^\./, "").toLowerCase() || undefined;
  const size = iconRequestSize(logicalSize);
  const key = cacheKey(path, folder, size);
  if (iconCache.has(key)) {
    listener(iconCache.get(key) ?? null);
    return () => {};
  }
  let entries = pendingBySize.get(size);
  if (!entries) {
    entries = new Map();
    pendingBySize.set(size, entries);
  }
  let entry = entries.get(key);
  if (!entry) {
    entry = { key, path, ext, kind: folder ? "folder" : undefined, waiters: new Set() };
    entries.set(key, entry);
    scheduleFlush();
  }
  const current = entry;
  current.waiters.add(listener);
  return () => {
    current.waiters.delete(listener);
  };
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
  const eligible = !!path && isFileBackedKind(kind) && isTauriRuntime();
  const size = iconRequestSize(logicalSize);
  const key = eligible ? cacheKey(path, folder, size) : "";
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
    const unsubscribe = subscribeFileIcon(
      { path, fileType: ext || undefined, kind },
      logicalSize,
      (url) => {
        if (cancelled) return;
        setState((prev) => (prev.key === key && prev.url === url ? prev : { key, url }));
      },
    );
    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [key, path, kind, ext, logicalSize]);

  return state.key === key ? state.url : null;
}
