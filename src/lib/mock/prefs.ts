// Shared UI preferences stored in localStorage (same WebView2 origin for the overlay and
// Settings windows). Backend AppConfig carries hotkey/startup/theme; until the core config gains
// material/LookParams/quick-key/category fields, these live here and stay typed through UiPrefs.

import type { MaterialId, LookParams } from "../types";
import { DEFAULT_SETTINGS_TOGGLES, type ClipItem } from "./data";
import { DEFAULT_QUICK_KEYS, REAL_ACTIONS } from "../actions";
import { readUiStorage, writeUiStorage } from "../storage";

export { DEFAULT_QUICK_KEYS };

export const PREF_KEYS = {
  material: "sift.ui.material",
  adaptiveTone: "sift.ui.adaptiveTone",
  look: "sift.ui.look",
  quickKeys: "sift.ui.quickKeys",
  toggles: "sift.ui.toggles",
  clipboard: "sift.ui.clipboard",
  currentClipboardId: "sift.ui.currentClipboardId",
  clipboardRetention: "sift.ui.clipboardRetention",
  clipboardBackup: "sift.ui.clipboardBackup",
  disabledCategories: "sift.ui.disabledCategories",
  reduceMotion: "sift.ui.reduceMotion",
  highContrast: "sift.ui.highContrast",
  history: "sift.ui.history",
  settingsTab: "sift.ui.settingsTab",
} as const;

export const MATERIAL_LOOKS: Record<MaterialId, LookParams> = {
  clear: { frost: 10, tint: 12, refraction: 92, saturation: 72 },
  tinted: { frost: 52, tint: 50, refraction: 67, saturation: 62 },
  opaque: { frost: 90, tint: 100, refraction: 14, saturation: 48 },
};

export const MATERIAL_WASH: Record<MaterialId, { light: [number, number, number, number]; dark: [number, number, number, number] }> = {
  clear: { light: [1, 1, 1, 0.34], dark: [0.008, 0.01, 0.016, 0.54] },
  tinted: { light: [1, 1, 1, 0.1], dark: [0.012, 0.015, 0.022, 0.62] },
  opaque: { light: [1, 1, 1, 0.64], dark: [0.03, 0.034, 0.042, 0.84] },
};

export type ClipboardRetention = "30 min" | "8 hours" | "7 days";

export interface UiPrefs {
  material: MaterialId;
  adaptiveTone: boolean;
  look: LookParams;
  quickKeys: Record<string, string>;
  toggles: Record<string, boolean>;
  clipboard: ClipItem[];
  currentClipboardId: string | null;
  clipboardRetention: ClipboardRetention;
  clipboardBackup: ClipItem[] | null;
  disabledCategories: string[];
  reduceMotion: boolean | null;
  highContrast: boolean;
  history: string[];
}

function readJson<T>(key: string, fallback: T): T {
  try {
    const raw = readUiStorage(key);
    if (raw === null) return fallback;
    return JSON.parse(raw) as T;
  } catch {
    return fallback;
  }
}

function writeJson(key: string, value: unknown): void {
  writeUiStorage(key, JSON.stringify(value));
}

// The prototype seeded clipboard history with these demo entries. Drop them on load so they never
// surface in the release UI for people who ran an earlier build.
const LEGACY_CLIPBOARD_IDS = new Set(["c1", "c2", "c3", "c4", "c5", "c6", "c7", "c8", "c9", "c10"]);

function cleanClipboard(items: ClipItem[] | null | undefined): ClipItem[] {
  if (!Array.isArray(items)) return [];
  return items.filter((c) => c && typeof c.id === "string" && !LEGACY_CLIPBOARD_IDS.has(c.id));
}

function loadQuickKeys(): Record<string, string> {
  const stored = readJson<Record<string, string> | null>(PREF_KEYS.quickKeys, null);
  if (!stored || typeof stored !== "object") return { ...DEFAULT_QUICK_KEYS };
  const validIds = new Set(REAL_ACTIONS.map((a) => a.id));
  const entries = Object.entries(stored).filter(([id, key]) => validIds.has(id) && typeof key === "string");
  // Legacy prefs pointed at prototype-only actions; start fresh from the real defaults.
  if (!entries.length) return { ...DEFAULT_QUICK_KEYS };
  return { ...DEFAULT_QUICK_KEYS, ...Object.fromEntries(entries) };
}

export function loadPrefs(): UiPrefs {
  const materialRaw = readJson<string>(PREF_KEYS.material, "tinted");
  const material: MaterialId = materialRaw === "clear" || materialRaw === "opaque" ? materialRaw : "tinted";
  const look = readJson<LookParams | null>(PREF_KEYS.look, null);
  const retention = readJson<ClipboardRetention>(PREF_KEYS.clipboardRetention, "8 hours");
  const quickKeys = loadQuickKeys();
  const toggles = { ...DEFAULT_SETTINGS_TOGGLES, ...readJson<Record<string, boolean>>(PREF_KEYS.toggles, {}) };
  const clipboard = cleanClipboard(readJson<ClipItem[]>(PREF_KEYS.clipboard, []));
  const storedCurrent = readJson<string | null>(PREF_KEYS.currentClipboardId, null);
  const currentClipboardId = storedCurrent && clipboard.some((c) => c.id === storedCurrent) ? storedCurrent : clipboard[0]?.id ?? null;
  return {
    material,
    adaptiveTone: readJson<boolean>(PREF_KEYS.adaptiveTone, true),
    look: look && typeof look.frost === "number" ? look : { ...MATERIAL_LOOKS[material] },
    quickKeys,
    toggles,
    clipboard,
    currentClipboardId,
    clipboardRetention: retention === "30 min" || retention === "7 days" ? retention : "8 hours",
    clipboardBackup: cleanClipboard(readJson<ClipItem[] | null>(PREF_KEYS.clipboardBackup, null)).length ? cleanClipboard(readJson<ClipItem[] | null>(PREF_KEYS.clipboardBackup, null)) : null,
    disabledCategories: readJson<string[]>(PREF_KEYS.disabledCategories, []),
    reduceMotion: readJson<boolean | null>(PREF_KEYS.reduceMotion, null),
    highContrast: readJson<boolean>(PREF_KEYS.highContrast, false),
    history: readJson<string[]>(PREF_KEYS.history, []),
  };
}

export function savePrefs(p: UiPrefs): void {
  writeJson(PREF_KEYS.material, p.material);
  writeJson(PREF_KEYS.adaptiveTone, p.adaptiveTone);
  writeJson(PREF_KEYS.look, p.look);
  writeJson(PREF_KEYS.quickKeys, p.quickKeys);
  writeJson(PREF_KEYS.toggles, p.toggles);
  writeJson(PREF_KEYS.clipboard, p.clipboard);
  writeJson(PREF_KEYS.currentClipboardId, p.currentClipboardId);
  writeJson(PREF_KEYS.clipboardRetention, p.clipboardRetention);
  writeJson(PREF_KEYS.clipboardBackup, p.clipboardBackup);
  writeJson(PREF_KEYS.disabledCategories, p.disabledCategories);
  writeJson(PREF_KEYS.reduceMotion, p.reduceMotion);
  writeJson(PREF_KEYS.highContrast, p.highContrast);
  writeJson(PREF_KEYS.history, p.history);
}

export function savePrefPartial<K extends keyof UiPrefs>(key: K, value: UiPrefs[K]): void {
  const map: Record<keyof UiPrefs, string> = {
    material: PREF_KEYS.material,
    adaptiveTone: PREF_KEYS.adaptiveTone,
    look: PREF_KEYS.look,
    quickKeys: PREF_KEYS.quickKeys,
    toggles: PREF_KEYS.toggles,
    clipboard: PREF_KEYS.clipboard,
    currentClipboardId: PREF_KEYS.currentClipboardId,
    clipboardRetention: PREF_KEYS.clipboardRetention,
    clipboardBackup: PREF_KEYS.clipboardBackup,
    disabledCategories: PREF_KEYS.disabledCategories,
    reduceMotion: PREF_KEYS.reduceMotion,
    highContrast: PREF_KEYS.highContrast,
    history: PREF_KEYS.history,
  };
  writeJson(map[key], value);
}
