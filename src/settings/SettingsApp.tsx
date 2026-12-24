import React, { useCallback, useEffect, useRef, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { events, ipc, isTauriRuntime } from "../lib/ipc";
import { migrateLegacyStorage, readUiStorage, writeUiStorage } from "../lib/storage";
import { SETTINGS_CATEGORIES, SETTINGS_NAV } from "../lib/mock/data";
import { REAL_ACTIONS as ACTIONS } from "../lib/actions";
import {
  DEFAULT_QUICK_KEYS,
  MATERIAL_LOOKS,
  PREF_KEYS,
  loadPrefs,
  savePrefPartial,
  type ClipboardRetention,
  type UiPrefs,
} from "../lib/mock/prefs";
import { Glyph, AppIcon, Keycaps, EngineTile } from "../lib/icons";
import type { AppConfig, CustomSearchEngine, IndexStatus, IndexingConfig, LookParams, MaterialId, OpenAt, PluginInfo, RuntimeStatus, SearchEngineCatalog, SearchEngineInfo, SearchEnginesConfig, UserAccount } from "../lib/types";

type ResizeDirection = "East" | "North" | "NorthEast" | "NorthWest" | "South" | "SouthEast" | "SouthWest" | "West";

const KEY_THEME = "sift.ui.theme";
const KEY_REDUCED_TRANSPARENCY = "sift.ui.reducedTransparency";
const KEY_OPEN_AT = "sift.ui.openAt";
const KEY_SETTINGS_TAB = "sift.ui.settingsTab";

const OPEN_AT_OPTIONS: Array<{ value: OpenAt; label: string; subtitle: string }> = [
  { value: "activeDisplay", label: "Center of active display", subtitle: "Centered near the top of the display with your active window." },
  { value: "nearPointer", label: "Near pointer", subtitle: "Opens on the display under the pointer, right beside it." },
  { value: "lastPosition", label: "Last position", subtitle: "Reopens where you last had Sift." },
];

/** Accepts stored display labels (legacy localStorage), canonical values and loose spellings. */
function normalizeOpenAt(raw: string | null): OpenAt | null {
  if (!raw) return null;
  const key = raw.trim().toLowerCase().replace(/[\s_-]+/g, "");
  if (key === "nearpointer" || key === "near") return "nearPointer";
  if (key === "lastposition" || key === "last") return "lastPosition";
  if (key === "activedisplay" || key === "centerofactivedisplay" || key === "center" || key === "active") return "activeDisplay";
  return null;
}

const NON_TAURI_CONFIG: AppConfig = {
  version: 5,
  hotkey: "Alt+Space",
  startup: { startWithWindows: false },
  appearance: { theme: "system", panelWidth: 680, verticalAnchorPercent: 18, glassIntensity: 0.72, reduceTransparency: false, accent: null, openAt: "activeDisplay" },
  search: { maxResults: 12, debounceMs: 30, showWebFallback: true, fuzzyMatching: true, includeClipboardHistory: false },
  indexing: { enabled: true, indexApplications: true, indexContent: false, includeHiddenFiles: false, roots: [], excludedPaths: [], watchChanges: true, followLinks: false, debounceMs: 350, reconcileIntervalSecs: 900, maxContentFileMb: 64, maxTextKb: 4096 },
  preview: { quickLookEnabled: true, previewDelayMs: 250 },
  clipboard: { historyEnabled: false, maxItems: 30, captureImages: true },
  quickKeys: { enabled: true },
  plugins: { enabled: true, disabled: [] },
  searchEngines: {
    defaultEngine: "bing",
    suggestions: false,
    wikipedia: true,
    disabled: [],
    order: ["google", "bing", "duckduckgo", "brave", "startpage", "ecosia", "yahoo", "yandex", "wikipedia", "youtube", "github", "stackoverflow"],
    custom: [],
  },
};

const NON_TAURI_STATUS: RuntimeStatus = {
  version: "0.1.0",
  configuredHotkey: "Alt+Space",
  activeHotkey: "Alt+Space",
  hotkeyAttempts: [],
  startWithWindows: false,
  startWithWindowsRegistered: false,
  dataDir: "%APPDATA%\\Sift",
  configPath: "%APPDATA%\\Sift\\config.json",
  logPath: "%APPDATA%\\Sift\\logs\\sift.log",
  overlayVisible: false,
  providers: ["applications", "files", "system", "web"],
  lastBackdrop: null,
  warnings: [],
};

type ThemeChoice = "system" | "light" | "dark";

function readStoredString(key: string): string | null {
  try {
    const raw = readUiStorage(key);
    if (raw === null) return null;
    try {
      const parsed = JSON.parse(raw) as unknown;
      return typeof parsed === "string" ? parsed : raw;
    } catch {
      return raw;
    }
  } catch {
    return null;
  }
}

function writeStored(key: string, value: unknown): void {
  writeUiStorage(key, JSON.stringify(value));
}

migrateLegacyStorage();

function systemIsDark(): boolean {
  try {
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  } catch {
    return false;
  }
}

function systemPrefersReduceMotion(): boolean {
  try {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

function effectiveFor(theme: ThemeChoice): "light" | "dark" {
  return theme === "system" ? (systemIsDark() ? "dark" : "light") : theme;
}

function bindingKeycaps(binding: string): React.ReactNode {
  const tokens = binding.split("+").map((t) => t.trim()).filter(Boolean);
  return tokens.map((t, i) => <kbd key={i}>{t}</kbd>);
}

interface KeyCapture {
  actionId: string;
  buffer: string;
}

interface EngineFormState {
  mode: "add" | "edit";
  id: string;
  name: string;
  keyword: string;
  searchUrl: string;
  suggestUrl: string;
  color: string;
  initial: string;
  error: string | null;
}

function pickerHex(value: string): string {
  const v = (value || "").trim();
  if (/^#[0-9a-fA-F]{6}$/.test(v)) return v;
  if (/^#[0-9a-fA-F]{3}$/.test(v)) return "#" + v.slice(1).split("").map((c) => c + c).join("");
  return "#5B8DEF";
}

interface SettingsState {
  prefs: UiPrefs;
  config: AppConfig;
  status: RuntimeStatus;
  tab: string;
  nav: string;
  theme: ThemeChoice;
  reducedTransparency: boolean;
  openAt: OpenAt;
  hotkeyListening: boolean;
  hotkeyError: string | null;
  quickKeyCapture: KeyCapture | null;
  notice: { id: number; message: string; icon: string } | null;
  excludedPaths: string[];
  indexStatus: IndexStatus | null;
  user: UserAccount | null;
  plugins: PluginInfo[];
  enginesCatalog: SearchEngineCatalog | null;
  engineForm: EngineFormState | null;
}

function initialsFor(name: string): string {
  const parts = name.trim().split(/\s+/).filter(Boolean);
  if (!parts.length) return "?";
  if (parts.length === 1) return parts[0].slice(0, 2).toUpperCase();
  return (parts[0][0] + parts[parts.length - 1][0]).toUpperCase();
}

function formatBytes(n: number): string {
  if (!n) return "0 B";
  if (n < 1024) return n + " B";
  if (n < 1024 * 1024) return (n / 1024).toFixed(1) + " KB";
  if (n < 1024 * 1024 * 1024) return (n / (1024 * 1024)).toFixed(1) + " MB";
  return (n / (1024 * 1024 * 1024)).toFixed(2) + " GB";
}

function indexStateLabel(s: IndexStatus | null): string {
  if (!s) return "Index status unavailable";
  if (s.state === "scanning" || s.state === "starting") return s.currentRoot ? `Scanning ${s.currentRoot}` : "Scanning files…";
  if (s.state === "paused" || s.paused) return "Indexing paused";
  if (s.state === "degraded") return s.message || "Indexer degraded";
  if (s.state === "stopped") return "Indexer stopped";
  if (s.state === "ready") return "Index is up to date";
  return s.state;
}

const PLUGIN_STATUS_LABEL: Record<string, string> = {
  running: "Running",
  starting: "Starting",
  stopped: "Stopped",
  failed: "Failed",
  disabled: "Disabled",
  invalid: "Invalid",
};

function pluginStatusLabel(p: PluginInfo): string {
  return PLUGIN_STATUS_LABEL[p.status] || p.status;
}

let noticeSeq = 0;

export function SettingsApp() {
  const stateRef = useRef<SettingsState | null>(null);
  if (!stateRef.current) {
    const prefs = loadPrefs();
    const storedTheme = readStoredString(KEY_THEME);
    const theme: ThemeChoice = storedTheme === "light" || storedTheme === "dark" || storedTheme === "system" ? storedTheme : "system";
    const storedReduced = readStoredString(KEY_REDUCED_TRANSPARENCY);
    const storedTab = readStoredString(KEY_SETTINGS_TAB);
    const tab = SETTINGS_NAV.some((n) => n.id === storedTab) ? (storedTab as string) : "sift";
    stateRef.current = {
      prefs,
      config: NON_TAURI_CONFIG,
      status: NON_TAURI_STATUS,
      tab,
      nav: "",
      theme,
      reducedTransparency: storedReduced === "true",
      openAt: normalizeOpenAt(readStoredString(KEY_OPEN_AT)) || "activeDisplay",
      hotkeyListening: false,
      hotkeyError: null,
      quickKeyCapture: null,
      notice: null,
      excludedPaths: [],
      indexStatus: null,
      user: null,
      plugins: [],
      enginesCatalog: null,
      engineForm: null,
    };
  }
  const S = stateRef.current;
  const [, setTick] = useState(0);
  const bump = useCallback(() => setTick((t) => t + 1), []);
  const navRef = useRef<HTMLInputElement>(null);
  const noticeTimerRef = useRef<number | null>(null);
  const openAtMigratedRef = useRef(false);

  const showNotice = useCallback((message: string, icon = "check", ms = 2400) => {
    const id = ++noticeSeq;
    S.notice = { id, message, icon };
    bump();
    if (noticeTimerRef.current !== null) window.clearTimeout(noticeTimerRef.current);
    noticeTimerRef.current = window.setTimeout(() => {
      if (S.notice && S.notice.id === id) {
        S.notice = null;
        bump();
      }
    }, ms);
  }, [S, bump]);

  useEffect(() => () => {
    if (noticeTimerRef.current !== null) window.clearTimeout(noticeTimerRef.current);
  }, []);

  const TAURI = isTauriRuntime();
  const [isMax, setIsMax] = useState(false);
  useEffect(() => {
    if (!TAURI) return;
    const w = getCurrentWindow();
    const refresh = () => {
      w.isMaximized().then(setIsMax).catch(() => {});
    };
    refresh();
    window.addEventListener("resize", refresh);
    window.addEventListener("focus", refresh);
    return () => {
      window.removeEventListener("resize", refresh);
      window.removeEventListener("focus", refresh);
    };
  }, [TAURI]);
  useEffect(() => {
    if (!TAURI) return;
    const onFocus = () => {
      const root = document.querySelector<HTMLElement>(".settings-root");
      const el = document.getElementById("settings");
      if (!el || !root || root.classList.contains("reduce-motion")) return;
      if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
      el.animate(
        [
          { opacity: 0, transform: "translateY(10px) scale(0.985)" },
          { opacity: 1, transform: "translateY(0) scale(1)" },
        ],
        { duration: 300, easing: "cubic-bezier(0.24, 0.86, 0.26, 1.02)" },
      );
    };
    window.addEventListener("focus", onFocus);
    return () => window.removeEventListener("focus", onFocus);
  }, [TAURI]);
  const applyConfig = useCallback((cfg: AppConfig) => {
    S.config = cfg;
    if (readStoredString(KEY_THEME) === null && (cfg.appearance.theme === "light" || cfg.appearance.theme === "dark" || cfg.appearance.theme === "system")) {
      if (readStoredString(KEY_THEME) === null && cfg.appearance.theme !== "system") S.theme = cfg.appearance.theme;
    }
    if (readStoredString(KEY_REDUCED_TRANSPARENCY) === null) S.reducedTransparency = cfg.appearance.reduceTransparency;
    S.excludedPaths = cfg.indexing.excludedPaths || [];
    // Open Sift at: config.json is the source of truth; a pre-wiring localStorage choice is
    // migrated into config.json once (only when the config still holds the default).
    const configured = normalizeOpenAt(cfg.appearance?.openAt) || "activeDisplay";
    const storedOpenAt = normalizeOpenAt(readStoredString(KEY_OPEN_AT));
    if (!openAtMigratedRef.current && storedOpenAt && storedOpenAt !== "activeDisplay" && configured === "activeDisplay") {
      openAtMigratedRef.current = true;
      S.openAt = storedOpenAt;
      if (TAURI) {
        ipc.setOpenAt(storedOpenAt).then((updated) => {
          S.config = updated;
          S.openAt = normalizeOpenAt(updated.appearance?.openAt) || storedOpenAt;
          writeStored(KEY_OPEN_AT, S.openAt);
          bump();
        }).catch(() => {
          S.openAt = configured;
          writeStored(KEY_OPEN_AT, configured);
          bump();
        });
      } else {
        writeStored(KEY_OPEN_AT, storedOpenAt);
      }
    } else {
      S.openAt = configured;
      if (TAURI) writeStored(KEY_OPEN_AT, configured);
    }
    if (S.enginesCatalog && cfg.searchEngines) {
      S.enginesCatalog = { ...S.enginesCatalog, config: cfg.searchEngines };
    }
  }, [S, TAURI, bump]);

  useEffect(() => {
    if (!TAURI) return;
    let disposed = false;
    const unlisteners: Array<() => void> = [];
    ipc.getConfig().then((cfg) => {
      if (disposed) return;
      applyConfig(cfg);
      bump();
    }).catch(() => {});
    ipc.getRuntimeStatus().then((st) => {
      if (disposed) return;
      S.status = st;
      bump();
    }).catch(() => {});
    ipc.getCurrentUser().then((u) => {
      if (disposed) return;
      S.user = u;
      bump();
    }).catch(() => {});
    ipc.getIndexStatus().then((st) => {
      if (disposed) return;
      S.indexStatus = st;
      bump();
    }).catch(() => {});
    ipc.listPlugins().then((plugins) => {
      if (disposed) return;
      S.plugins = plugins;
      bump();
    }).catch(() => {});
    ipc.listSearchEngines().then((cat) => {
      if (disposed) return;
      S.enginesCatalog = cat;
      S.config = { ...S.config, searchEngines: cat.config };
      bump();
    }).catch(() => {});
    events.onConfigChanged((cfg) => {
      applyConfig(cfg);
      bump();
    }).then((u) => {
      if (disposed) u();
      else unlisteners.push(u);
    }).catch(() => {});
    events.onIndexStatus((st) => {
      S.indexStatus = st;
      bump();
    }).then((u) => {
      if (disposed) u();
      else unlisteners.push(u);
    }).catch(() => {});
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const onMq = () => bump();
    mq.addEventListener("change", onMq);
    return () => {
      disposed = true;
      unlisteners.forEach((u) => u());
      mq.removeEventListener("change", onMq);
    };
  }, [TAURI, applyConfig, S, bump]);

  useEffect(() => {
    const refresh = () => {
      S.prefs = loadPrefs();
      const t = readStoredString(KEY_THEME);
      if (t === "light" || t === "dark" || t === "system") S.theme = t as ThemeChoice;
      const red = readStoredString(KEY_REDUCED_TRANSPARENCY);
      S.reducedTransparency = red === "true";
      bump();
    };
    const onVis = () => { if (document.visibilityState === "visible") refresh(); };
    window.addEventListener("focus", refresh);
    window.addEventListener("storage", refresh);
    document.addEventListener("visibilitychange", onVis);
    return () => {
      window.removeEventListener("focus", refresh);
      window.removeEventListener("storage", refresh);
      document.removeEventListener("visibilitychange", onVis);
    };
  }, [S, bump]);

  // Persist helpers ---------------------------------------------------------
  const setPref = useCallback(<K extends keyof UiPrefs>(key: K, value: UiPrefs[K]) => {
    S.prefs[key] = value;
    savePrefPartial(key, value);
    bump();
  }, [S, bump]);

  const setToggles = useCallback((updater: (t: Record<string, boolean>) => Record<string, boolean>) => {
    S.prefs.toggles = updater({ ...S.prefs.toggles });
    savePrefPartial("toggles", S.prefs.toggles);
    bump();
  }, [S, bump]);

  const saveIndexing = useCallback((patch: Partial<IndexingConfig>) => {
    const next: IndexingConfig = { ...NON_TAURI_CONFIG.indexing, ...S.config.indexing, ...patch };
    S.config = { ...S.config, indexing: next };
    bump();
    if (!TAURI) return;
    ipc.setIndexingConfig(next).then((st) => {
      S.indexStatus = st;
      bump();
    }).catch((err) => showNotice(String(err || "Could not save indexing settings"), "warning", 3200));
  }, [S, TAURI, bump, showNotice]);

  const toggle = useCallback((key: string) => {
    setToggles((t) => {
      t[key] = !t[key];
      if (key === "clipboardEnabled" && !t[key]) {
        S.prefs.clipboardBackup = S.prefs.clipboardBackup;
      }
      return t;
    });
  }, [S, setToggles]);

  const changeTab = useCallback((id: string) => {
    S.tab = id;
    S.nav = "";
    writeStored(KEY_SETTINGS_TAB, id);
    if (id === "engines" && isTauriRuntime()) {
      ipc.listSearchEngines().then((cat) => {
        S.enginesCatalog = cat;
        S.config = { ...S.config, searchEngines: cat.config };
        bump();
      }).catch(() => {});
    }
    bump();
  }, [S, bump]);

  const closeSettings = useCallback(() => {
    if (TAURI) {
      getCurrentWindow().close().catch(() => {});
    } else {
      window.close();
    }
  }, [TAURI]);

  const minimizeSettings = useCallback(() => {
    if (TAURI) getCurrentWindow().minimize().catch(() => {});
  }, [TAURI]);

  const toggleMaximizeSettings = useCallback(() => {
    if (TAURI) getCurrentWindow().toggleMaximize().catch(() => {});
  }, [TAURI]);

  const beginResize = useCallback(
    (dir: ResizeDirection) => (e: React.PointerEvent) => {
      if (!TAURI) return;
      e.preventDefault();
      e.stopPropagation();
      getCurrentWindow().startResizeDragging(dir).catch(() => {});
    },
    [TAURI],
  );

  const setMaterial = useCallback((id: MaterialId) => {
    const look = { ...MATERIAL_LOOKS[id] };
    S.prefs.material = id;
    S.prefs.look = look;
    savePrefPartial("material", id);
    savePrefPartial("look", look);
    if (TAURI) ipc.setGlassLook(look).catch(() => {});
    showNotice("Material set to " + id.charAt(0).toUpperCase() + id.slice(1), "sparkle", 1800);
    bump();
  }, [S, TAURI, showNotice, bump]);

  const setLookValue = useCallback((key: keyof LookParams, value: number) => {
    const look = { ...S.prefs.look, [key]: Math.max(0, Math.min(100, Math.round(value))) };
    S.prefs.look = look;
    savePrefPartial("look", look);
    if (TAURI) ipc.setGlassLook(look).catch(() => {});
    bump();
  }, [S, TAURI, bump]);

  const setTheme = useCallback((theme: ThemeChoice) => {
    S.theme = theme;
    writeStored(KEY_THEME, theme);
    if (!S.prefs.adaptiveTone && TAURI) ipc.setGlassDark(effectiveFor(theme) === "dark").catch(() => {});
    bump();
  }, [S, TAURI, bump]);

  const setAdaptiveTone = useCallback((v: boolean) => {
    S.prefs.adaptiveTone = v;
    savePrefPartial("adaptiveTone", v);
    if (!v && TAURI) ipc.setGlassDark(effectiveFor(S.theme) === "dark").catch(() => {});
    bump();
  }, [S, TAURI, bump]);

  const setReducedTransparency = useCallback((v: boolean) => {
    S.reducedTransparency = v;
    writeStored(KEY_REDUCED_TRANSPARENCY, v);
    bump();
  }, [S, bump]);

  const changeOpenAt = useCallback((raw: string) => {
    const mode = normalizeOpenAt(raw) || "activeDisplay";
    openAtMigratedRef.current = true;
    S.openAt = mode;
    writeStored(KEY_OPEN_AT, mode);
    bump();
    if (!TAURI) {
      S.config = { ...S.config, appearance: { ...S.config.appearance, openAt: mode } };
      bump();
      return;
    }
    ipc.setOpenAt(mode).then((cfg) => {
      S.config = cfg;
      S.openAt = normalizeOpenAt(cfg.appearance?.openAt) || mode;
      writeStored(KEY_OPEN_AT, S.openAt);
      const label = OPEN_AT_OPTIONS.find((o) => o.value === S.openAt)?.label || S.openAt;
      showNotice("Open Sift at: " + label, "check", 2000);
      bump();
    }).catch((err) => {
      S.openAt = normalizeOpenAt(S.config.appearance?.openAt) || "activeDisplay";
      writeStored(KEY_OPEN_AT, S.openAt);
      showNotice(String(err || "Could not save Open Sift at"), "warning", 3200);
      bump();
    });
  }, [S, TAURI, bump, showNotice]);

  const setThemeSelect = useCallback((v: string) => {
    const t: ThemeChoice = v === "light" || v === "dark" ? v : "system";
    setTheme(t);
  }, [setTheme]);

  const isReduceMotionOn = S.prefs.reduceMotion === null ? systemPrefersReduceMotion() : S.prefs.reduceMotion;
  const toggleReduceMotion = useCallback(() => {
    const cur = S.prefs.reduceMotion === null ? systemPrefersReduceMotion() : S.prefs.reduceMotion;
    setPref("reduceMotion", !cur);
  }, [S, setPref]);

  const toggleCategory = useCallback((id: string) => {
    const list = S.prefs.disabledCategories.slice();
    const i = list.indexOf(id);
    if (i >= 0) list.splice(i, 1);
    else list.push(id);
    setPref("disabledCategories", list);
  }, [S, setPref]);

  const setRetention = useCallback((value: ClipboardRetention) => {
    setPref("clipboardRetention", value);
    showNotice("Clipboard items kept for " + value, "clipboard", 1800);
  }, [setPref, showNotice]);

  const clearHistory = useCallback(() => {
    S.prefs.clipboardBackup = S.prefs.clipboard.map((c) => ({ ...c }));
    S.prefs.clipboard = [];
    S.prefs.currentClipboardId = null;
    savePrefPartial("clipboard", S.prefs.clipboard);
    savePrefPartial("clipboardBackup", S.prefs.clipboardBackup);
    savePrefPartial("currentClipboardId", null);
    showNotice("Clipboard history cleared", "trash", 2000);
    bump();
  }, [S, showNotice, bump]);

  const undoClear = useCallback(() => {
    if (!S.prefs.clipboardBackup) return;
    S.prefs.clipboard = S.prefs.clipboardBackup;
    S.prefs.clipboardBackup = null;
    S.prefs.currentClipboardId = S.prefs.clipboard[0] ? S.prefs.clipboard[0].id : null;
    savePrefPartial("clipboard", S.prefs.clipboard);
    savePrefPartial("clipboardBackup", null);
    savePrefPartial("currentClipboardId", S.prefs.currentClipboardId);
    showNotice("Clipboard history restored", "refresh", 1800);
    bump();
  }, [S, showNotice, bump]);

  const startQuickKeyCapture = useCallback((actionId: string) => {
    S.quickKeyCapture = { actionId, buffer: "" };
    S.hotkeyListening = false;
    bump();
  }, [S, bump]);

  const commitQuickKeyCapture = useCallback(() => {
    const cap = S.quickKeyCapture;
    if (!cap) return;
    S.quickKeyCapture = null;
    const key = cap.buffer.trim().toLowerCase();
    if (!key) {
      bump();
      return;
    }
    const keys = { ...S.prefs.quickKeys };
    for (const [id, k] of Object.entries(keys)) {
      if (id !== cap.actionId && k === key) keys[id] = "";
    }
    keys[cap.actionId] = key;
    S.prefs.quickKeys = keys;
    savePrefPartial("quickKeys", keys);
    const a = ACTIONS.find((x) => x.id === cap.actionId);
    showNotice("Quick key “" + key + "” assigned to " + (a ? a.title : "action"), "command", 2400);
    bump();
  }, [S, showNotice, bump]);

  const resetQuickKeys = useCallback(() => {
    S.prefs.quickKeys = { ...DEFAULT_QUICK_KEYS };
    S.quickKeyCapture = null;
    savePrefPartial("quickKeys", S.prefs.quickKeys);
    showNotice("Quick Keys reset to defaults", "refresh", 2000);
    bump();
  }, [S, showNotice, bump]);

  const toggleStartup = useCallback((enabled: boolean) => {
    if (TAURI) {
      ipc.setStartWithWindows(enabled).then((status) => {
        S.status = status;
        showNotice(enabled ? "Sift will start with Windows" : "Start with Windows turned off", "check", 2000);
        bump();
      }).catch((err) => {
        showNotice("Could not update startup: " + String(err), "warning", 3200);
      });
      return;
    }
    S.config.startup.startWithWindows = enabled;
    S.status.startWithWindows = enabled;
    showNotice(enabled ? "Sift will start with Windows" : "Start with Windows turned off", "check", 2000);
    bump();
  }, [S, TAURI, showNotice, bump]);

  const quickKeysShown = (): typeof ACTIONS => {
    const assigned = ACTIONS.filter((a) => S.prefs.quickKeys[a.id]);
    const extra = ACTIONS.filter((a) => !S.prefs.quickKeys[a.id]).slice(0, 2);
    const set = new Set([...assigned, ...extra].map((a) => a.id));
    if (S.quickKeyCapture) set.add(S.quickKeyCapture.actionId);
    return ACTIONS.filter((a) => set.has(a.id));
  };

  // Search engine providers --------------------------------------------------
  const currentEnginesConfig = useCallback((): SearchEnginesConfig => {
    return S.enginesCatalog?.config || S.config.searchEngines || NON_TAURI_CONFIG.searchEngines;
  }, [S]);

  const saveEngines = useCallback((next: SearchEnginesConfig, okMessage?: string) => {
    if (!TAURI) {
      showNotice("Search engines require the desktop app", "warning");
      return;
    }
    ipc.setSearchEngines(next).then((cat) => {
      S.enginesCatalog = cat;
      S.config = { ...S.config, searchEngines: cat.config };
      if (okMessage) showNotice(okMessage, "check", 2200);
      bump();
    }).catch((err) => showNotice(String(err || "Could not save search engines"), "warning", 3600));
  }, [S, TAURI, showNotice, bump]);

  const setDefaultEngine = useCallback((id: string) => {
    const cfg = currentEnginesConfig();
    const engine = S.enginesCatalog?.engines.find((e) => e.id === id);
    saveEngines({ ...cfg, defaultEngine: id }, `Default engine set to ${engine?.label || id}`);
  }, [currentEnginesConfig, saveEngines, S]);

  const moveEngine = useCallback((id: string, dir: -1 | 1) => {
    const cfg = currentEnginesConfig();
    const order = cfg.order.slice();
    const idx = order.indexOf(id);
    const target = idx + dir;
    if (idx < 0 || target < 0 || target >= order.length) return;
    [order[idx], order[target]] = [order[target], order[idx]];
    saveEngines({ ...cfg, order });
  }, [currentEnginesConfig, saveEngines]);

  const toggleEngine = useCallback((engine: SearchEngineInfo) => {
    const cfg = currentEnginesConfig();
    let next: SearchEnginesConfig;
    if (engine.enabled) {
      const disabled = cfg.disabled.includes(engine.id) ? cfg.disabled : [...cfg.disabled, engine.id];
      let defaultEngine = cfg.defaultEngine;
      if (defaultEngine === engine.id) {
        const fallback = (S.enginesCatalog?.engines || []).find((e) => e.enabled && e.id !== engine.id && e.source !== "plugin");
        defaultEngine = fallback ? fallback.id : "bing";
      }
      next = { ...cfg, disabled, defaultEngine };
    } else {
      next = { ...cfg, disabled: cfg.disabled.filter((id) => id !== engine.id) };
    }
    saveEngines(next, `${engine.label} ${engine.enabled ? "disabled" : "enabled"}`);
  }, [currentEnginesConfig, saveEngines, S]);

  const resetEngines = useCallback(() => {
    S.engineForm = null;
    saveEngines({ defaultEngine: "bing", suggestions: false, wikipedia: true, disabled: [], order: [], custom: [] }, "Search engines reset to defaults");
    bump();
  }, [S, saveEngines, bump]);

  const openAddEngine = useCallback(() => {
    S.engineForm = { mode: "add", id: "", name: "", keyword: "", searchUrl: "", suggestUrl: "", color: "#5B8DEF", initial: "", error: null };
    bump();
  }, [S, bump]);

  const openEditEngine = useCallback((custom: CustomSearchEngine) => {
    S.engineForm = {
      mode: "edit",
      id: custom.id,
      name: custom.name,
      keyword: custom.keyword,
      searchUrl: custom.searchUrl,
      suggestUrl: custom.suggestUrl || "",
      color: custom.color || "#5B8DEF",
      initial: custom.initial || "",
      error: null,
    };
    bump();
  }, [S, bump]);

  const cancelEngineForm = useCallback(() => {
    S.engineForm = null;
    bump();
  }, [S, bump]);

  const updateEngineForm = useCallback((patch: Partial<EngineFormState>) => {
    if (!S.engineForm) return;
    Object.assign(S.engineForm, patch);
    bump();
  }, [S, bump]);

  const submitEngineForm = useCallback(() => {
    const form = S.engineForm;
    if (!form) return;
    if (!TAURI) {
      showNotice("Search engines require the desktop app", "warning");
      return;
    }
    const cfg = S.enginesCatalog?.config || S.config.searchEngines || NON_TAURI_CONFIG.searchEngines;
    const entry: CustomSearchEngine = {
      id: form.mode === "edit" ? form.id : "",
      name: form.name.trim(),
      keyword: form.keyword.trim().toLowerCase(),
      searchUrl: form.searchUrl.trim(),
      suggestUrl: form.suggestUrl.trim() || undefined,
      color: form.color.trim() || "#5B8DEF",
      initial: form.initial.trim() ? form.initial.trim().toUpperCase() : undefined,
    };
    const custom = form.mode === "edit" ? cfg.custom.map((c) => (c.id === entry.id ? entry : c)) : [...cfg.custom, entry];
    const next: SearchEnginesConfig = { ...cfg, custom };
    ipc.setSearchEngines(next).then((cat) => {
      S.enginesCatalog = cat;
      S.config = { ...S.config, searchEngines: cat.config };
      S.engineForm = null;
      showNotice(`${form.mode === "edit" ? "Saved" : "Added"} ${entry.name}`, "check", 2200);
      bump();
    }).catch((err) => {
      if (S.engineForm) S.engineForm.error = String(err || "Could not save engine");
      bump();
    });
  }, [S, TAURI, showNotice, bump]);

  const deleteCustomEngine = useCallback((custom: CustomSearchEngine) => {
    const cfg = currentEnginesConfig();
    const next: SearchEnginesConfig = {
      ...cfg,
      custom: cfg.custom.filter((c) => c.id !== custom.id),
      disabled: cfg.disabled.filter((id) => id !== custom.id),
      order: cfg.order.filter((id) => id !== custom.id),
      defaultEngine: cfg.defaultEngine === custom.id ? "" : cfg.defaultEngine,
    };
    if (S.engineForm?.id === custom.id) S.engineForm = null;
    saveEngines(next, `Deleted ${custom.name}`);
  }, [currentEnginesConfig, saveEngines, S]);

  // Keyboard handling: quick key capture / hotkey recorder / Esc closes the window.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (S.quickKeyCapture) {
        const cap = S.quickKeyCapture;
        if (e.key === "Escape") {
          e.preventDefault();
          S.quickKeyCapture = null;
          bump();
          return;
        }
        if (e.key === "Enter") {
          e.preventDefault();
          commitQuickKeyCapture();
          return;
        }
        if (e.key === "Backspace") {
          e.preventDefault();
          if (cap.buffer.length) {
            cap.buffer = cap.buffer.slice(0, -1);
            bump();
          }
          return;
        }
        if (/^[a-z0-9]$/i.test(e.key) && !e.ctrlKey && !e.metaKey && !e.altKey) {
          e.preventDefault();
          if (cap.buffer.length < 3) {
            cap.buffer = (cap.buffer + e.key.toLowerCase()).slice(0, 3);
            bump();
          }
          return;
        }
        return;
      }
      if (S.hotkeyListening) {
        if (e.key === "Escape") {
          e.preventDefault();
          S.hotkeyListening = false;
          S.hotkeyError = null;
          bump();
          return;
        }
        if (["Control", "Alt", "Shift", "Meta"].includes(e.key)) {
          e.preventDefault();
          return;
        }
        e.preventDefault();
        const mods: string[] = [];
        if (e.ctrlKey) mods.push("Ctrl");
        if (e.altKey) mods.push("Alt");
        if (e.shiftKey) mods.push("Shift");
        if (e.metaKey) mods.push("Win");
        if (!mods.length) {
          S.hotkeyListening = false;
          S.hotkeyError = "Include at least one modifier (Ctrl, Alt, Shift or Win).";
          bump();
          return;
        }
        const rawKey = e.key === " " ? "Space" : e.key.length === 1 ? e.key.toUpperCase() : e.key.replace(/^Arrow/, "");
        const binding = [...mods, rawKey].join("+");
        if (TAURI) {
          ipc.setHotkey(binding).then((status) => {
            S.status = status;
            S.hotkeyListening = false;
            S.hotkeyError = null;
            showNotice("Keyboard shortcut set to " + binding, "keyboard", 2400);
            bump();
          }).catch((err) => {
            S.hotkeyListening = false;
            S.hotkeyError = String(err);
            bump();
          });
        } else {
          S.status = { ...S.status, configuredHotkey: binding, activeHotkey: binding };
          S.config = { ...S.config, hotkey: binding };
          S.hotkeyListening = false;
          S.hotkeyError = null;
          showNotice("Keyboard shortcut set to " + binding, "keyboard", 2400);
          bump();
        }
        return;
      }
      if (e.key === "Escape") {
        if (document.activeElement === navRef.current && S.nav) {
          e.preventDefault();
          S.nav = "";
          if (navRef.current) navRef.current.value = "";
          bump();
          return;
        }
        e.preventDefault();
        closeSettings();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [S, TAURI, bump, commitQuickKeyCapture, closeSettings, showNotice]);

  const effectiveTheme = effectiveFor(S.theme);
  const material = S.prefs.material;
  const look = S.prefs.look;
  const retention = S.prefs.clipboardRetention;
  const toggles = S.prefs.toggles;

  const CardSwitch = ({ checked, label, onToggle }: { checked: boolean; label: string; onToggle: () => void }) => (
    <button type="button" className="st-switch" role="switch" aria-checked={checked} aria-label={label} onClick={onToggle} />
  );

  const cardHead = (glyphName: string, title: string, noteRight?: string) => (
    <div className="st-card-head">
      <span className="st-card-title"><Glyph name={glyphName} size={16} />{title}</span>
      {noteRight ? <span className="st-card-note">{noteRight}</span> : null}
    </div>
  );

  const retentionSeg = () => (
    <span className="st-seg" role="group" aria-label="Keep clipboard items for">
      {(["30 min", "8 hours", "7 days"] as ClipboardRetention[]).map((val) => (
        <button key={val} type="button" className={retention === val ? "is-active" : ""} onClick={() => setRetention(val)}>{val}</button>
      ))}
    </span>
  );

  const activeHotkey = S.status.activeHotkey || S.status.configuredHotkey || S.config.hotkey || "Alt+Space";
  const warnings = S.status.warnings || [];
  const catNote = S.prefs.disabledCategories.length
    ? S.prefs.disabledCategories.length + " " + (S.prefs.disabledCategories.length === 1 ? "category" : "categories") + " hidden"
    : "All categories on";

  const indexPill = (
    <span className="st-index-pill">
      <span className="status-dot" />{" "}
      {S.indexStatus
        ? `${S.indexStatus.indexedDocuments.toLocaleString()} items · ${indexStateLabel(S.indexStatus)}`
        : TAURI
          ? "Index status unavailable"
          : "Index available in the desktop app"}
    </span>
  );

  const renderTab = (): React.ReactNode => {
    const t = S.tab;
    if (t === "sift") {
      const openOpt = OPEN_AT_OPTIONS.find((o) => o.value === S.openAt) || OPEN_AT_OPTIONS[0];
      return (
        <>
          <div className="st-head">
            <div><h2 className="st-h1">Sift</h2><p className="st-lede">Search apps, files, actions and the web from one glass window. Choose what appears in results and how Sift behaves.</p></div>
            {indexPill}
          </div>
          {S.hotkeyError ? <div className="st-warning"><Glyph name="warning" size={16} /><div>{S.hotkeyError}</div></div> : null}
          <div className="st-card">
            {cardHead("search", "Search window", "Summon from any app")}
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Keyboard shortcut</div><div className="st-row-sub">Press anywhere to open Sift. Enter opens the top hit.</div></div>
              <div className="st-row-r">
                {S.hotkeyListening ? (
                  <span className="st-key-recorder is-listening"><span>Press shortcut…</span></span>
                ) : (
                  <span className="st-key-recorder">{bindingKeycaps(activeHotkey)}</span>
                )}
                <button type="button" className="btn" onClick={() => { S.hotkeyListening = !S.hotkeyListening; S.hotkeyError = null; bump(); }}>
                  {S.hotkeyListening ? "Cancel" : "Change"}
                </button>
              </div>
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Open Sift at</div><div className="st-row-sub">{openOpt.subtitle}</div></div>
              <div className="st-row-r">
                <select className="st-select" value={S.openAt} aria-label="Open Sift at" onChange={(e) => changeOpenAt(e.target.value)}>
                  {OPEN_AT_OPTIONS.map((o) => <option key={o.value} value={o.value}>{o.label}</option>)}
                </select>
              </div>
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Show mode buttons when idle</div><div className="st-row-sub">Four glass buttons for Applications, Files, Actions and Clipboard.</div></div>
              <CardSwitch checked={!!toggles.showModes} label="Show mode buttons when idle" onToggle={() => toggle("showModes")} />
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Include web suggestions</div><div className="st-row-sub">Adds “Search the web” and Wikipedia rows at the end of results.</div></div>
              <CardSwitch checked={!!toggles.webSuggestions} label="Include web suggestions" onToggle={() => toggle("webSuggestions")} />
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Start with Windows</div><div className="st-row-sub">Launch Sift at sign-in and keep Alt + Space ready.</div></div>
              <CardSwitch checked={S.status.startWithWindows} label="Start with Windows" onToggle={() => toggleStartup(!S.status.startWithWindows)} />
            </div>
          </div>
          <div className="st-card">
            {cardHead("sparkle", "Show in results", catNote)}
            <div className="st-cat-grid">
              {SETTINGS_CATEGORIES.map((c) => {
                const on = !S.prefs.disabledCategories.includes(c.id);
                return (
                  <div className="st-cat-row" key={c.id}>
                    <span className="st-cat-ic"><Glyph name={c.glyph} size={15} /></span>
                    <span className="st-cat-name" title={c.sub}>{c.label}</span>
                    <button type="button" className="st-switch" role="switch" aria-checked={on} aria-label={c.label} onClick={() => toggleCategory(c.id)} />
                  </div>
                );
              })}
            </div>
          </div>
          <div className="st-card">
            {cardHead("clipboard", "Clipboard history", "On-device only")}
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Keep a history of copied items</div><div className="st-row-sub">Text, links, images and files you copy appear in Clipboard mode (Ctrl 4).</div></div>
              <CardSwitch checked={!!toggles.clipboardEnabled} label="Clipboard history" onToggle={() => toggle("clipboardEnabled")} />
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Keep items for</div><div className="st-row-sub">Older items are removed automatically.</div></div>
              <div className="st-row-r">{retentionSeg()}</div>
            </div>
          </div>
          <div className="st-card">
            <div className="st-card-head">
              <span className="st-card-title"><Glyph name="command" size={16} />Quick Keys</span>
              <button type="button" className="group-action" onClick={() => changeTab("quickkeys")}>Manage Quick Keys…</button>
            </div>
            <div className="st-qk-chips">
              {ACTIONS.filter((a) => S.prefs.quickKeys[a.id]).slice(0, 8).map((a) => (
                <span className="st-qk-chip" key={a.id}><kbd>{S.prefs.quickKeys[a.id]}</kbd>{a.title}</span>
              ))}
            </div>
            <div className="st-row" style={{ borderTop: "1px solid var(--hair)" }}>
              <div className="st-row-l"><div className="st-row-sub" style={{ marginTop: 0 }}>Quick Keys jump straight to an action. Type one in Universal Search and press Enter.</div></div>
              <button type="button" className="btn" style={{ height: 29, fontSize: 11.5 }} onClick={resetQuickKeys}>Reset defaults</button>
            </div>
          </div>
        </>
      );
    }

    if (t === "appearance") {
      const matCards: Array<[MaterialId, string, string, string]> = [
        ["clear", "Clear", "Frost 10 · Tint 12 · Refr. 92 · Sat. 72", "sw-clear"],
        ["tinted", "Tinted", "Frost 52 · Tint 50 · Refr. 67 · Sat. 62", "sw-tinted"],
        ["opaque", "Opaque", "Frost 90 · Tint 100 · Refr. 14 · Sat. 48", "sw-opaque"],
      ];
      return (
        <>
          <div className="st-head">
            <div><h2 className="st-h1">Appearance &amp; material</h2><p className="st-lede">HyperGlass refracts the desktop behind Sift. Pick a LookParams preset, tune how the window samples its backdrop, and choose whether glass polarity follows the wallpaper or the Windows theme.</p></div>
          </div>
          <div className="st-card">
            {cardHead("sparkle", "HyperGlass material", "Changes apply live across Sift")}
            <div className="st-mat-grid">
              {matCards.map(([id, name, sub, sw]) => {
                const active = material === id;
                return (
                  <button key={id} type="button" className={"st-mat-card" + (active ? " is-active" : "")} aria-pressed={active} onClick={() => setMaterial(id)}>
                    <div className={"st-mat-swatch " + sw} />
                    <div className="st-mat-name"><span>{name}</span><span className="st-mat-check"><Glyph name="check" size={10} strokeWidth={2.4} /></span></div>
                    <div className="st-mat-sub">{sub}</div>
                  </button>
                );
              })}
            </div>
            <div className="st-material-desc">
              Clear, Tinted and Opaque are LookParams presets over one HyperGlass shader; Tinted is the rf-glass default Look (frost 52, tint 50, refraction 67, saturation 62). The selection pill is a clear lens (frost 4, depth 0.9, zoom 1.04) that refracts the live backdrop and slides on a four-edge spring.
            </div>
            <div className="st-row" style={{ borderTop: "1px solid var(--hair)" }}>
              <div className="st-row-l"><div className="st-row-title">LookParams · live fields</div><div className="st-row-sub">Direct control over the rf-glass shader: frost, tint, refraction and saturation (0–100).</div></div>
            </div>
            <div className="st-look-grid">
              {([["frost", "Frost"], ["tint", "Tint"], ["refraction", "Refraction"], ["saturation", "Saturation"]] as Array<[keyof LookParams, string]>).map(([key, label]) => (
                <label className="st-look-row" key={key}>
                  <span>{label}</span>
                  <input type="range" min={0} max={100} value={look[key]} aria-label={label} onChange={(e) => setLookValue(key, Number(e.target.value))} />
                  <output>{look[key]}</output>
                </label>
              ))}
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Match glass tone to backdrop</div><div className="st-row-sub">Samples raw backdrop brightness under the window: above 0.58 luma uses light glass with dark text, below 0.46 uses dark glass with light text, with hysteresis and a 300 ms ease. Off follows the chosen app theme.</div></div>
              <CardSwitch checked={S.prefs.adaptiveTone} label="Match glass tone to backdrop" onToggle={() => setAdaptiveTone(!S.prefs.adaptiveTone)} />
            </div>
            {!S.prefs.adaptiveTone ? (
              <div className="st-row">
                <div className="st-row-l"><div className="st-row-title">Glass tone</div><div className="st-row-sub">Used while backdrop matching is off. Saved for the overlay and Settings.</div></div>
                <div className="st-row-r">
                  <select className="st-select" value={S.theme} aria-label="Glass tone" onChange={(e) => setThemeSelect(e.target.value)}>
                    <option value="system">Follow Windows</option>
                    <option value="light">Light glass</option>
                    <option value="dark">Dark glass</option>
                  </select>
                </div>
              </div>
            ) : null}
          </div>
          <div className="st-card">
            {cardHead("eye", "Accessibility fallbacks", "Windows 11 settings are mirrored here")}
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Reduce transparency</div><div className="st-row-sub">Shows a near-solid themed wash (T0 solid tier) with refraction depth, zoom and the selection lens disabled.</div></div>
              <CardSwitch checked={S.reducedTransparency} label="Reduce transparency" onToggle={() => setReducedTransparency(!S.reducedTransparency)} />
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">High contrast</div><div className="st-row-sub">Near-opaque themed wash, solid selection bar, 2 px focus ring, stronger hairlines, forced theme tone.</div></div>
              <CardSwitch checked={S.prefs.highContrast} label="High contrast" onToggle={() => setPref("highContrast", !S.prefs.highContrast)} />
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Reduce motion</div><div className="st-row-sub">Removes lens springs, staggered rows and glide animation. Follows Windows “Animation effects” until changed here.</div></div>
              <CardSwitch checked={isReduceMotionOn} label="Reduce motion" onToggle={toggleReduceMotion} />
            </div>
          </div>
          <div className="st-card">
            {cardHead("check", "Contrast check", "WCAG 2.2 · text over glass")}
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Primary text</div><div className="st-row-sub">Result titles and section labels · worst measured median 5.5:1</div></div><span className="st-index-pill"><span className="status-dot" /> AA · ≥ 5.5:1</span></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Secondary &amp; muted text</div><div className="st-row-sub">Subtitles, chips, footer hints and links · worst measured median 5.3:1</div></div><span className="st-index-pill"><span className="status-dot" /> AA · ≥ 5.3:1</span></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Selection label</div><div className="st-row-sub">Text over the clear selection lens, all materials · worst measured median 8.2:1</div></div><span className="st-index-pill"><span className="status-dot" /> AA · ≥ 8.2:1</span></div>
          </div>
        </>
      );
    }

    if (t === "actions") {
      return (
        <>
          <div className="st-head"><div><h2 className="st-h1">Actions</h2><p className="st-lede">Run tasks without opening an app. Actions are grouped by the app that provides them and can be assigned a quick key for instant access.</p></div></div>
          <div className="st-card">
            {cardHead("sparkle", "Suggestions", "On-device learning")}
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Learn from how I use Sift</div><div className="st-row-sub">Frequently used actions move to the top of Suggestions and can get suggested quick keys.</div></div><CardSwitch checked={!!toggles.actionLearning} label="Learn from how I use Sift" onToggle={() => toggle("actionLearning")} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Suggest actions for the app I’m in</div><div className="st-row-sub">Context-aware recommendations based on the app you are currently using.</div></div><CardSwitch checked={!!toggles.contextRanking} label="Suggest actions for the app I’m in" onToggle={() => toggle("contextRanking")} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Allow actions from apps</div><div className="st-row-sub">Apps that expose actions appear in Actions mode and in Universal Search.</div></div><CardSwitch checked={!!toggles.actionsFromApps} label="Allow actions from apps" onToggle={() => toggle("actionsFromApps")} /></div>
          </div>
          <div className="st-card">
            {cardHead("actions", "Available actions", ACTIONS.length + " actions from " + new Set(ACTIONS.map((a) => a.appName)).size + " apps")}
            {ACTIONS.slice(0, 9).map((a) => (
              <div className="st-mini-action" key={a.id}>
                <span className="row-icon" style={{ ["--icon" as string]: "28px" }}><AppIcon id={a.app} size={28} /></span>
                <span className="row-main"><span className="st-mini-name">{a.title}</span><span className="st-mini-sub">{a.appName} · {a.desc}</span></span>
                {S.prefs.quickKeys[a.id] ? <span className="row-keycaps"><Keycaps str={S.prefs.quickKeys[a.id]} /></span> : <span className="row-meta">No quick key</span>}
              </div>
            ))}
          </div>
          <div className="st-card">
            {cardHead("keyboard", "Keyboard", "Windows mapping")}
            <div className="st-shortcut-grid">
              {[["Open Actions mode", "Ctrl 3"], ["Run selected action", "Enter"], ["Open mode menus", "Ctrl 1–4"], ["Back or close", "Esc"]].map(([l, k]) => (
                <div className="st-shortcut-row" key={l}><span>{l}</span><span className="st-keys">{k.split(" ").map((x, i) => <kbd key={i}>{x}</kbd>)}</span></div>
              ))}
            </div>
          </div>
        </>
      );
    }

    if (t === "clipboard") {
      const clips = S.prefs.clipboard;
      return (
        <>
          <div className="st-head"><div><h2 className="st-h1">Clipboard history</h2><p className="st-lede">Sift can remember text, links, images and files you copy so you can find and paste them again. Everything stays on this PC.</p></div></div>
          <div className="st-card">
            {cardHead("clipboard", "History", clips.length + " items stored")}
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Keep clipboard history</div><div className="st-row-sub">When off, Clipboard mode (Ctrl 4) shows a disabled message and copy events are not recorded.</div></div><CardSwitch checked={!!toggles.clipboardEnabled} label="Keep clipboard history" onToggle={() => toggle("clipboardEnabled")} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Keep items for</div><div className="st-row-sub">Items older than this window are removed automatically.</div></div><div className="st-row-r">{retentionSeg()}</div></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Include links</div><div className="st-row-sub">URLs copied from browsers and apps</div></div><CardSwitch checked={!!toggles.includeLinks} label="Include links" onToggle={() => toggle("includeLinks")} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Include images</div><div className="st-row-sub">Screenshots and copied images</div></div><CardSwitch checked={!!toggles.includeImages} label="Include images" onToggle={() => toggle("includeImages")} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Include files</div><div className="st-row-sub">Files copied in File Explorer</div></div><CardSwitch checked={!!toggles.includeFiles} label="Include files" onToggle={() => toggle("includeFiles")} /></div>
          </div>
          <div className="st-card">
            {cardHead("shield", "Manage history")}
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Clear all clipboard history</div><div className="st-row-sub">Removes every copied item from Sift. You can undo this until you leave Settings.</div></div>
              <div className="st-row-r">
                {S.prefs.clipboardBackup ? <button type="button" className="btn" onClick={undoClear}>Undo clear</button> : null}
                <button type="button" className="btn btn-danger" onClick={clearHistory}><Glyph name="trash" size={14} /> Clear history</button>
              </div>
            </div>
          </div>
          <div className="st-card">
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title"><Glyph name="lock" size={15} /> Stored only on this PC</div><div className="st-row-sub">Clipboard items are held in local app storage and are excluded from indexing and cloud sync. Universal Clipboard is off by default on Windows.</div></div>
            </div>
          </div>
        </>
      );
    }

    if (t === "quickkeys") {
      const list = quickKeysShown();
      return (
        <>
          <div className="st-head"><div><h2 className="st-h1">Quick Keys</h2><p className="st-lede">Short phrases that jump straight to an action, app or file. Type a quick key in Universal Search and press Enter.</p></div></div>
          <div className="st-card">
            <div className="st-card-head">
              <span className="st-card-title"><Glyph name="command" size={16} />Assigned shortcuts</span>
              <span className="st-card-note">1–3 letters or digits · unique</span>
            </div>
            {list.map((a) => {
              const key = S.prefs.quickKeys[a.id] || "";
              const cap = !!S.quickKeyCapture && S.quickKeyCapture.actionId === a.id;
              const buf = cap && S.quickKeyCapture ? S.quickKeyCapture.buffer : "";
              return (
                <div className="st-row" key={a.id}>
                  <div className="st-row-l" style={{ display: "flex", alignItems: "center", gap: 10 }}>
                    <span className="row-icon" style={{ ["--icon" as string]: "30px" }}><AppIcon id={a.app} size={30} /></span>
                    <div>
                      <div className="st-row-title">{a.title}</div>
                      <div className="st-row-sub">{a.appName}{cap ? " · press 1–3 keys, then Enter" : ""}</div>
                    </div>
                  </div>
                  <div className="st-row-r">
                    {cap ? (
                      buf ? (
                        <span className="st-keys">
                          {buf.split("").map((ch, i) => <kbd key={i} style={{ background: "var(--accent)", color: "var(--on-accent)", borderColor: "transparent" }}>{ch}</kbd>)}
                        </span>
                      ) : <span className="st-card-note">Listening…</span>
                    ) : key ? <span className="st-keys"><Keycaps str={key} /></span> : <span className="st-card-note">Not set</span>}
                    <button type="button" className="btn" style={{ height: 29, fontSize: 11.5 }} onClick={() => (cap ? commitQuickKeyCapture() : startQuickKeyCapture(a.id))}>
                      {cap ? "Save" : key ? "Change" : "Set key"}
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
          <div className="st-card">
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">How Quick Keys work</div><div className="st-row-sub">Use 1–3 letters or digits (a–z, 0–9). A quick key must be unique; assigning an existing one moves it. Defaults: {Object.values(DEFAULT_QUICK_KEYS).filter(Boolean).join(", ")}. Reset in one click.</div></div>
              <div className="st-row-r"><button type="button" className="btn" onClick={resetQuickKeys}><Glyph name="refresh" size={14} /> Reset all</button></div>
            </div>
          </div>
        </>
      );
    }

    if (t === "engines") {
      const catalog = S.enginesCatalog;
      const cfg: SearchEnginesConfig = catalog?.config || S.config.searchEngines || NON_TAURI_CONFIG.searchEngines;
      const engines = catalog?.engines || [];
      const enabledCount = engines.filter((e) => e.enabled).length;
      const defaultEngine = catalog?.defaultEngine || cfg.defaultEngine;
      const custom = cfg.custom || [];
      const pluginEngines = engines.filter((e) => e.source === "plugin");
      const form = S.engineForm;
      const effectiveDefault = engines.find((e) => e.id === defaultEngine);
      const envOverridden = !!catalog && !!cfg.defaultEngine && catalog.defaultEngine !== cfg.defaultEngine;
      return (
        <>
          <div className="st-head">
            <div>
              <h2 className="st-h1">Search engines</h2>
              <p className="st-lede">Engines are providers: a default for plain queries, keyword-scoped searches (g, !g, yt, gh) and custom URL-template engines. Suggestions send only your query text to the engine you use.</p>
            </div>
            <span className="st-index-pill">
              <span className="status-dot" /> {engines.length ? `${enabledCount} of ${engines.length} enabled` : "Desktop app only"}
            </span>
          </div>
          {!catalog ? (
            <div className="st-card">
              <div className="st-row">
                <div className="st-row-l">
                  <div className="st-row-title"><Glyph name="globe" size={15} /> Search engines live in the desktop app</div>
                  <div className="st-row-sub">Open Settings from the running Sift app to pick a default engine, tune keywords or add custom engines.</div>
                </div>
              </div>
            </div>
          ) : (
            <>
              <div className="st-card">
                {cardHead("globe", "Default engine & behavior", envOverridden ? "Env override active" : "Applied immediately")}
                <div className="st-row">
                  <div className="st-row-l">
                    <div className="st-row-title">Default search engine</div>
                    <div className="st-row-sub">Plain queries show “Search the web for …” plus suggestions from this engine. Leading keywords always switch engine.</div>
                  </div>
                  <div className="st-row-r">
                    <select className="st-select" value={cfg.defaultEngine} aria-label="Default search engine" disabled={!TAURI} onChange={(e) => setDefaultEngine(e.target.value)}>
                      {engines.filter((e) => e.enabled).map((e) => <option key={e.id} value={e.id}>{e.label}</option>)}
                    </select>
                  </div>
                </div>
                <div className="st-row">
                  <div className="st-row-l">
                    <div className="st-row-title">Search suggestions</div>
                    <div className="st-row-sub">Fetch live autocomplete suggestions from the active engine — query text only, cached for 10 minutes.</div>
                  </div>
                  <CardSwitch checked={!!cfg.suggestions} label="Search suggestions" onToggle={() => saveEngines({ ...cfg, suggestions: !cfg.suggestions })} />
                </div>
                <div className="st-row">
                  <div className="st-row-l">
                    <div className="st-row-title">Wikipedia cards</div>
                    <div className="st-row-sub">Show cached Wikipedia summaries and article rows for plain queries.</div>
                  </div>
                  <CardSwitch checked={!!cfg.wikipedia} label="Wikipedia cards" onToggle={() => saveEngines({ ...cfg, wikipedia: !cfg.wikipedia })} />
                </div>
                {envOverridden && effectiveDefault ? (
                  <div className="st-row">
                    <div className="st-row-l">
                      <div className="st-row-sub" style={{ marginTop: 0 }}>An environment override is active: the effective default engine is <b>{effectiveDefault.label}</b> ({defaultEngine}). Unset SIFT_SEARCH_ENGINE to use the picker.</div>
                    </div>
                    <span className="st-chip">env</span>
                  </div>
                ) : null}
              </div>

              <div className="st-card">
                <div className="st-card-head">
                  <span className="st-card-title"><Glyph name="grid" size={16} />Engines</span>
                  <span className="st-card-note">Order sets the catalog and preview quick-switch</span>
                </div>
                {engines.map((engine) => {
                  const isCustom = engine.source === "custom";
                  const isPlugin = engine.source === "plugin";
                  const customEntry = isCustom ? custom.find((c) => c.id === engine.id) : undefined;
                  const orderIdx = cfg.order.indexOf(engine.id);
                  const canUp = !isPlugin && orderIdx > 0;
                  const canDown = !isPlugin && orderIdx >= 0 && orderIdx < cfg.order.length - 1;
                  const keywords = engine.keywords.slice(0, 4);
                  return (
                    <div className={"st-engine-row" + (engine.enabled ? "" : " is-off")} key={engine.id}>
                      <EngineTile color={engine.color} initial={engine.initial} size={34} />
                      <div className="st-engine-body">
                        <div className="st-engine-line">
                          <span className="st-engine-name">{engine.label}</span>
                          {engine.id === defaultEngine ? <span className="st-engine-tag is-default">Default</span> : null}
                          {isCustom ? <span className="st-engine-tag is-custom">Custom</span> : null}
                          {isPlugin ? <span className="st-engine-tag is-plugin">Plugin</span> : null}
                          {!engine.enabled ? <span className="st-engine-tag">Off</span> : null}
                        </div>
                        <div className="st-engine-meta">
                          {keywords.length ? (
                            <span className="st-engine-keys">
                              {keywords.map((k) => <span key={k} style={{ display: "inline-flex", gap: 3 }}><kbd>{k}</kbd><kbd>!{k}</kbd></span>)}
                            </span>
                          ) : null}
                          {keywords.length ? <span className="st-engine-sep">·</span> : null}
                          <span className="st-engine-desc">{engine.description}</span>
                        </div>
                      </div>
                      <div className="st-engine-controls">
                        {!isPlugin ? (
                          <span className="st-engine-order-btns">
                            <button type="button" className="st-icon-btn" aria-label={`Move ${engine.label} up`} title="Move up" disabled={!canUp || !TAURI} onClick={() => moveEngine(engine.id, -1)}><Glyph name="arrowUp" size={13} /></button>
                            <button type="button" className="st-icon-btn" aria-label={`Move ${engine.label} down`} title="Move down" disabled={!canDown || !TAURI} onClick={() => moveEngine(engine.id, 1)}><Glyph name="arrowDown" size={13} /></button>
                          </span>
                        ) : null}
                        {isCustom && customEntry ? (
                          <>
                            <button type="button" className="st-icon-btn" aria-label={`Edit ${engine.label}`} title="Edit custom engine" disabled={!TAURI} onClick={() => openEditEngine(customEntry)}><Glyph name="edit" size={13} /></button>
                            <button type="button" className="st-icon-btn is-danger" aria-label={`Delete ${engine.label}`} title="Delete custom engine" disabled={!TAURI} onClick={() => deleteCustomEngine(customEntry)}><Glyph name="trash" size={13} /></button>
                          </>
                        ) : null}
                        {!isPlugin ? (
                          <CardSwitch checked={engine.enabled} label={`Enable ${engine.label}`} onToggle={() => toggleEngine(engine)} />
                        ) : null}
                      </div>
                    </div>
                  );
                })}
                {pluginEngines.length ? (
                  <div className="st-engine-note">Plugin engines are read-only here: they follow their plugin's enabled state on the Plugins tab, and their keyword comes from the manifest's <span className="st-engine-code">searchEngine</span> block.</div>
                ) : null}
              </div>

              <div className="st-card">
                <div className="st-card-head">
                  <span className="st-card-title"><Glyph name="plus" size={16} />Custom engines</span>
                  <span style={{ display: "flex", gap: 8 }}>
                    <button type="button" className="btn" style={{ height: 29, fontSize: 11.5 }} disabled={!TAURI} onClick={resetEngines}><Glyph name="refresh" size={14} /> Reset to defaults</button>
                    {!form ? <button type="button" className="btn btn-primary" style={{ height: 29, fontSize: 11.5 }} disabled={!TAURI} onClick={openAddEngine}><Glyph name="plus" size={14} /> Add engine</button> : null}
                  </span>
                </div>
                <div className="st-engine-note">
                  Custom engines use a search URL template with <span className="st-engine-code">{"{query}"}</span> or <span className="st-engine-code">%s</span> where the encoded query goes — for example <span className="st-engine-code">https://developer.mozilla.org/en-US/search?q=%s</span>. Keywords are lowercase letters or digits and cannot collide with another engine or Sift's own keywords (kind, date, size, …). Built-ins and plugin engines render monogram tiles; no trademarked logos are shipped.
                </div>
                {form ? (
                  <div className="st-engine-form">
                    <div className="st-engine-form-title">{form.mode === "edit" ? `Edit ${form.name || "engine"}` : "New custom engine"}</div>
                    {form.error ? <div className="st-engine-error"><Glyph name="warning" size={13} /><span>{form.error}</span></div> : null}
                    <div className="st-engine-form-grid">
                      <label className="st-engine-field">
                        <span>Name</span>
                        <input type="text" value={form.name} placeholder="MDN Web Docs" onChange={(e) => updateEngineForm({ name: e.target.value, error: null })} />
                      </label>
                      <label className="st-engine-field">
                        <span>Keyword</span>
                        <input type="text" value={form.keyword} placeholder="mdn" maxLength={16} autoComplete="off" spellCheck={false} onChange={(e) => updateEngineForm({ keyword: e.target.value.toLowerCase().replace(/[^a-z0-9]/g, ""), error: null })} />
                      </label>
                      <label className="st-engine-field is-wide">
                        <span>Search URL</span>
                        <input type="text" value={form.searchUrl} placeholder="https://example.com/search?q={query}" autoComplete="off" spellCheck={false} onChange={(e) => updateEngineForm({ searchUrl: e.target.value, error: null })} />
                      </label>
                      <label className="st-engine-field is-wide">
                        <span>Suggestion URL (optional)</span>
                        <input type="text" value={form.suggestUrl} placeholder="https://example.com/suggest?q={query}" autoComplete="off" spellCheck={false} onChange={(e) => updateEngineForm({ suggestUrl: e.target.value, error: null })} />
                      </label>
                      <div className="st-engine-field">
                        <span>Tile color</span>
                        <div className="st-engine-color-row">
                          <input type="color" value={pickerHex(form.color)} aria-label="Tile color" onChange={(e) => updateEngineForm({ color: e.target.value.toUpperCase(), error: null })} />
                          <input type="text" value={form.color} placeholder="#5B8DEF" maxLength={7} onChange={(e) => updateEngineForm({ color: e.target.value, error: null })} />
                        </div>
                      </div>
                      <label className="st-engine-field">
                        <span>Initial (optional)</span>
                        <input type="text" value={form.initial} placeholder="M" maxLength={2} onChange={(e) => updateEngineForm({ initial: e.target.value, error: null })} />
                      </label>
                    </div>
                    <div className="st-engine-form-actions">
                      <button type="button" className="btn" onClick={cancelEngineForm}>Cancel</button>
                      <button type="button" className="btn btn-primary" onClick={submitEngineForm}>{form.mode === "edit" ? "Save changes" : "Add engine"}</button>
                    </div>
                  </div>
                ) : (
                  <div className="st-engine-empty">
                    <div className="st-engine-empty-text">
                      {custom.length
                        ? `${custom.length} custom engine${custom.length === 1 ? "" : "s"} configured. Edit or delete them from the Engines list above.`
                        : "No custom engines yet. Add one to search any site that supports a URL query template."}
                    </div>
                  </div>
                )}
              </div>
            </>
          )}
        </>
      );
    }

    if (t === "plugins") {
      const enabledCount = S.plugins.filter((p) => p.status === "running").length;
      return (
        <>
          <div className="st-head">
            <div>
              <h2 className="st-h1">Plugins</h2>
              <p className="st-lede">Extend Sift with third-party providers. Plugins run out of process as child programs that speak Sift's JSON-RPC protocol; install only plugins you trust.</p>
            </div>
            <span className="st-index-pill">
              <span className="status-dot" /> {S.plugins.length} installed · {enabledCount} running
            </span>
          </div>
          <div className="st-card">
            <div className="st-card-head">
              <span className="st-card-title"><Glyph name="grid" size={16} />Installed plugins</span>
              <span style={{ display: "flex", gap: 8 }}>
                <button type="button" className="btn" style={{ height: 29, fontSize: 11.5 }} onClick={() => { if (!TAURI) { showNotice("Plugins require the desktop app", "warning"); return; } ipc.reloadPlugins().then((list) => { S.plugins = list; bump(); showNotice("Plugins reloaded", "refresh"); }).catch((e) => showNotice(String(e), "warning")); }}><Glyph name="refresh" size={14} /> Reload</button>
                <button type="button" className="btn" style={{ height: 29, fontSize: 11.5 }} onClick={() => { if (!TAURI) { showNotice("Plugins require the desktop app", "warning"); return; } ipc.openPluginsFolder().then((path) => showNotice(`Opened ${path}`, "files", 2600)).catch((e) => showNotice(String(e), "warning")); }}><Glyph name="folder" size={14} /> Open folder</button>
              </span>
            </div>
            {S.plugins.length === 0 ? (
              <div className="st-empty">
                <span className="st-cat-ic" style={{ width: 40, height: 40, borderRadius: 12 }}><Glyph name="grid" size={20} /></span>
                <div className="st-empty-title">No plugins installed</div>
                <div className="st-empty-sub">Drop a plugin folder (a <span className="st-mono">plugin.json</span> manifest plus its executable) into <span className="st-mono">%APPDATA%\Sift\plugins\&lt;id&gt;\</span>, then Reload. See the plugin development guide for a 10-minute walkthrough.</div>
                <button type="button" className="btn" onClick={() => { if (!TAURI) return; ipc.openPluginsFolder().catch(() => {}); }}>Open plugins folder</button>
              </div>
            ) : S.plugins.map((p) => (
              <div className="st-plugin-row" key={p.id}>
                <span className="st-cat-ic"><Glyph name="grid" size={15} /></span>
                <div className="st-plugin-body">
                  <div className="st-plugin-line">
                    <span className="st-plugin-name">{p.name}</span>
                    <span className="st-plugin-ver">v{p.version || "—"}</span>
                    <span className={"st-status-pill st-status-" + p.status}><span className="status-dot" />{pluginStatusLabel(p)}</span>
                  </div>
                  <div className="st-plugin-meta">
                    <span className="st-mono">{p.id}</span>
                    {p.author ? <span>· {p.author}</span> : null}
                    {p.description ? <span>· {p.description}</span> : null}
                  </div>
                  {p.error ? <div className="st-plugin-error"><Glyph name="warning" size={12} />{p.error}</div> : null}
                  {(p.categories.length || p.permissions.length) ? (
                    <div className="st-chips">
                      {p.categories.map((c) => <span className="st-chip" key={"c-" + c}>{c}</span>)}
                      {p.permissions.map((perm) => <span className="st-chip st-chip-perm" key={"p-" + perm}>{perm}</span>)}
                    </div>
                  ) : null}
                  <div className="st-plugin-path st-mono">{p.path}{p.entry ? `\\${p.entry}` : ""}</div>
                </div>
                <CardSwitch checked={p.enabled} label={`Enable ${p.name}`} onToggle={() => {
                  if (!TAURI) { showNotice("Plugins require the desktop app", "warning"); return; }
                  ipc.setPluginEnabled(p.id, !p.enabled).then((list) => { S.plugins = list; bump(); showNotice(p.enabled ? `${p.name} disabled` : `${p.name} enabled`, "check"); }).catch((e) => showNotice(String(e), "warning"));
                }} />
              </div>
            ))}
          </div>
          <div className="st-card">
            {cardHead("shield", "Security & permissions")}
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Plugins run as you</div><div className="st-row-sub">Sift's plugin sandbox is not yet available. A plugin has the same access to this PC as your user account — only install plugins you trust. Declared permissions are shown on each plugin above and are informational in v1.</div></div>
              <span className="row-meta">v1</span>
            </div>
            <div className="st-row">
              <div className="st-row-l"><div className="st-row-title">Built-in providers stay in-process</div><div className="st-row-sub">Apps, files, calculator, units, currency, timezone, web and dictionary remain built in for speed. Plugins are the path for custom and third-party providers, and share the same result model.</div></div>
              <span className="row-meta">Docs</span>
            </div>
          </div>
        </>
      );
    }

    if (t === "privacy") {
      return (
        <>
          <div className="st-head"><div><h2 className="st-h1">Privacy &amp; indexing</h2><p className="st-lede">Sift builds its index on this PC. Nothing is uploaded, and folders you exclude never appear in results, previews or suggestions.</p></div></div>
          <div className="st-card">
            {cardHead("refresh", "Search index", "On-device · SQLite FTS5")}
            <div className="st-status-row"><span className="status-dot" /><span style={{ flex: 1 }}>{indexStateLabel(S.indexStatus)}{S.indexStatus && S.indexStatus.pendingDocuments > 0 ? ` · ${S.indexStatus.pendingDocuments} pending` : ""}</span><span className="row-meta">{S.indexStatus ? `${S.indexStatus.indexedDocuments.toLocaleString()} items · ${formatBytes(S.indexStatus.dbSizeBytes)}` : "Waiting for index"}</span></div>
            {S.indexStatus?.message ? <div className="st-row"><div className="st-row-l"><div className="st-row-sub">{S.indexStatus.message}</div></div></div> : null}
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Background indexing</div><div className="st-row-sub">Starts the on-device indexer and filesystem watcher when enabled</div></div><CardSwitch checked={!!S.config.indexing.enabled} label="Background indexing" onToggle={() => saveIndexing({ enabled: !S.config.indexing.enabled })} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Index applications</div><div className="st-row-sub">Start menu and installed apps are searchable</div></div><CardSwitch checked={!!S.config.indexing.indexApplications} label="Index applications" onToggle={() => saveIndexing({ indexApplications: !S.config.indexing.indexApplications })} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Extract file content</div><div className="st-row-sub">Full-text content from documents, PDFs and supported text formats</div></div><CardSwitch checked={!!S.config.indexing.indexContent} label="Extract file content" onToggle={() => saveIndexing({ indexContent: !S.config.indexing.indexContent })} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Include hidden files</div><div className="st-row-sub">Hidden files and dotfolders under indexed roots</div></div><CardSwitch checked={!!S.config.indexing.includeHiddenFiles} label="Include hidden files" onToggle={() => saveIndexing({ includeHiddenFiles: !S.config.indexing.includeHiddenFiles })} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Watch for changes</div><div className="st-row-sub">Keep the index current with filesystem notifications</div></div><CardSwitch checked={!!S.config.indexing.watchChanges} label="Watch for changes" onToggle={() => saveIndexing({ watchChanges: !S.config.indexing.watchChanges })} /></div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Last full scan</div><div className="st-row-sub">{S.indexStatus?.lastFullScanUnix ? new Date(S.indexStatus.lastFullScanUnix * 1000).toLocaleString() : "Not yet completed"}{S.indexStatus ? ` · ${S.indexStatus.rootCount} root${S.indexStatus.rootCount === 1 ? "" : "s"} · ${S.indexStatus.scannedDocuments.toLocaleString()} scanned · ${S.indexStatus.contentDocuments.toLocaleString()} with content${S.indexStatus.errors ? ` · ${S.indexStatus.errors} errors` : ""}` : ""}</div></div>
              <span style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                <button type="button" className="btn" onClick={() => { if (!TAURI) { showNotice("Index commands require the desktop app", "warning"); return; } ipc.pauseIndexing(!(S.indexStatus?.paused ?? false)).then((st) => { S.indexStatus = st; bump(); showNotice(st.paused ? "Indexing paused" : "Indexing resumed", "refresh"); }).catch((e) => showNotice(String(e), "warning")); }}><Glyph name={S.indexStatus?.paused ? "play" : "pause"} size={14} /> {S.indexStatus?.paused ? "Resume" : "Pause"}</button>
                <button type="button" className="btn" onClick={() => { if (!TAURI) { showNotice("Index commands require the desktop app", "warning"); return; } ipc.rescanIndex().then((st) => { S.indexStatus = st; bump(); showNotice("Rescan requested", "refresh"); }).catch((e) => showNotice(String(e), "warning")); }}><Glyph name="search" size={14} /> Rescan</button>
                <button type="button" className="btn" onClick={() => { if (!TAURI) { showNotice("Index commands require the desktop app", "warning"); return; } ipc.rebuildIndex().then((st) => { S.indexStatus = st; bump(); showNotice("Rebuilding search index in the background…", "refresh", 2200); }).catch((e) => showNotice(String(e), "warning")); }}><Glyph name="refresh" size={14} /> Rebuild index</button>
              </span>
            </div>
            <div className="st-row"><div className="st-row-l"><div className="st-row-title">Index location</div><div className="st-row-sub">Local app data, never uploaded</div></div><span className="row-meta st-mono">{S.status.dataDir || "%APPDATA%\\Sift"}</span></div>
          </div>
          <div className="st-card">
            {cardHead("files", "Indexed locations")}
            {S.config.indexing.roots.length ? S.config.indexing.roots.map((root) => (
              <div className="st-row" key={root}>
                <div className="st-row-l"><div className="st-row-title st-mono" style={{ fontWeight: 550 }}>{root}</div></div>
                <button type="button" className="btn" onClick={() => saveIndexing({ roots: S.config.indexing.roots.filter((p) => p !== root) })}>Remove</button>
              </div>
            )) : (
              <div className="st-row"><div className="st-row-l"><div className="st-row-title">Default user folders</div><div className="st-row-sub">Documents, Downloads, Desktop, Pictures, Music and Videos (custom roots can be added in config.json)</div></div><span className="row-meta st-mono">{S.indexStatus ? `${S.indexStatus.rootCount} root${S.indexStatus.rootCount === 1 ? "" : "s"} active` : "Default"}</span></div>
            )}
          </div>
          <div className="st-card">
            {cardHead("shield", "Excluded folders", "Never indexed or previewed")}
            {S.excludedPaths.length ? S.excludedPaths.map((p) => (
              <div className="st-row" key={p}>
                <div className="st-row-l"><div className="st-row-title st-mono" style={{ fontWeight: 550 }}>{p}</div></div>
                <button type="button" className="btn" onClick={() => saveIndexing({ excludedPaths: S.config.indexing.excludedPaths.filter((x) => x !== p) })}>Remove</button>
              </div>
            )) : (
              <div className="st-row"><div className="st-row-l"><div className="st-row-title">No excluded folders</div><div className="st-row-sub">Excluded paths configured in config.json never appear in results or previews.</div></div></div>
            )}
          </div>
        </>
      );
    }

    // About
    return (
      <>
        <div className="st-head"><div><h2 className="st-h1">About Sift</h2><p className="st-lede">A fast Windows search launcher rebuilt in Rust with a WebView2 front end and a refractive glass material system.</p></div></div>
        <div className="st-card">
          <div className="st-about">
            <AppIcon id="sift" size={56} />
            <div>
              <div className="st-about-name">Sift for Windows</div>
              <div className="st-about-sub">Version {S.status.version} · Glass · Tauri 2 + Rust + WebView2</div>
            </div>
          </div>
          <div className="st-row"><div className="st-row-l"><div className="st-row-title">Shortcut</div><div className="st-row-sub">Active summon and close shortcut</div></div><span className="st-keys">{bindingKeycaps(activeHotkey)}</span></div>
          <div className="st-row"><div className="st-row-l"><div className="st-row-title">Design system</div><div className="st-row-sub">design/spec.md · design/tokens.css · glass model after rf-glass (MIT)</div></div><span className="row-meta">v{S.status.version}</span></div>
          <div className="st-row"><div className="st-row-l"><div className="st-row-title">Typography</div><div className="st-row-sub">Inter (bundled variable font, SIL OFL 1.1) with Segoe UI Variable fallbacks</div></div><span className="row-meta">Inter</span></div>
          <div className="st-row"><div className="st-row-l"><div className="st-row-title">Materials</div><div className="st-row-sub">HyperGlass Clear · Tinted · Opaque, clear-lens selection, adaptive tone, plus reduced-transparency and high-contrast fallbacks</div></div><span className="row-meta">Glass</span></div>
          <div className="st-row"><div className="st-row-l"><div className="st-row-title">Data directory</div><div className="st-row-sub st-mono">{S.status.dataDir}</div></div><span className="row-meta">Data</span></div>
          <div className="st-row"><div className="st-row-l"><div className="st-row-title">Config file</div><div className="st-row-sub st-mono">{S.status.configPath}</div></div><span className="row-meta">Config</span></div>
          {S.status.logPath ? <div className="st-row"><div className="st-row-l"><div className="st-row-title">Log file</div><div className="st-row-sub st-mono">{S.status.logPath}</div></div><span className="row-meta">Log</span></div> : null}
        </div>
        <div className="st-card">
            <div className="st-row"><div className="st-row-l"><div className="st-row-title"><Glyph name="info" size={15} /> Runtime</div><div className="st-row-sub">Providers: {(S.status.providers || []).join(", ") || "Not reported"} · Glass tier reported by the overlay: {S.status.lastBackdrop ? "live" : "idle"}</div></div><span className="row-meta">{S.config.hotkey}</span></div>
        </div>
      </>
    );
  };

  const filteredNav = (label: string) => {
    const q = S.nav.trim().toLowerCase();
    return !q || label.toLowerCase().includes(q);
  };

  return (
    <div className={"spot-root settings-root" + (S.prefs.reduceMotion === null ? "" : S.prefs.reduceMotion ? " reduce-motion" : "")} data-theme={effectiveTheme} data-material={material}>
      {TAURI ? (
        <>
          <div className="st-resize st-r-n" onPointerDown={beginResize("North")} />
          <div className="st-resize st-r-s" onPointerDown={beginResize("South")} />
          <div className="st-resize st-r-e" onPointerDown={beginResize("East")} />
          <div className="st-resize st-r-w" onPointerDown={beginResize("West")} />
          <div className="st-resize st-r-ne" onPointerDown={beginResize("NorthEast")} />
          <div className="st-resize st-r-nw" onPointerDown={beginResize("NorthWest")} />
          <div className="st-resize st-r-se" onPointerDown={beginResize("SouthEast")} />
          <div className="st-resize st-r-sw" onPointerDown={beginResize("SouthWest")} />
        </>
      ) : null}
      <section id="settings" className="glass-shell settings-shell is-open" role="dialog" aria-modal="true" aria-label="Settings">
        <div className="surface-shadow" aria-hidden="true" />
        <div className="surface-wash" aria-hidden="true" />
        <div className="settings-ui">
          <div className="st-titlebar" data-tauri-drag-region onDoubleClick={(e) => { if (!(e.target as HTMLElement).closest("button")) toggleMaximizeSettings(); }}>
            <div className="st-caption-l" data-tauri-drag-region><Glyph name="gear" size={15} /><span>Settings</span><span style={{ opacity: 0.45 }}>›</span><span>System</span><span style={{ opacity: 0.45 }}>›</span><span>Sift</span></div>
            <div className="st-caption-btns">
              <button type="button" className="st-cap st-min" aria-label="Minimize Settings" title="Minimize" onClick={minimizeSettings}><Glyph name="minimize" size={14} /></button>
              <button type="button" className="st-cap st-max" aria-label={isMax ? "Restore Settings" : "Maximize Settings"} title={isMax ? "Restore" : "Maximize"} onClick={toggleMaximizeSettings}><Glyph name="maximize" size={13} /></button>
              <button type="button" className="st-cap st-close" aria-label="Close Settings" title="Close" onClick={closeSettings}><Glyph name="close" size={15} /></button>
            </div>
          </div>
          <div className="st-body">
            <aside className="st-side">
              {S.user && (S.user.displayName || S.user.userName) ? (
                <div className="st-user">
                  <span className="avatar"><span>{initialsFor(S.user.displayName || S.user.userName || "")}</span></span>
                  <div>
                    <div className="st-user-name">{S.user.displayName || S.user.userName}</div>
                    <div className="st-user-sub">
                      {S.user.domain && S.user.userName ? `${S.user.domain}\\${S.user.userName}` : S.user.userName ? "Windows account" : ""}
                    </div>
                  </div>
                </div>
              ) : null}
              <label className="st-search">
                <Glyph name="search" size={15} />
                <input
                  ref={navRef}
                  type="text"
                  placeholder="Find a setting"
                  aria-label="Find a setting"
                  value={S.nav}
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(e) => {
                    S.nav = e.target.value;
                    bump();
                  }}
                />
              </label>
              <nav className="st-nav" aria-label="Settings sections">
                {SETTINGS_NAV.filter((n) => filteredNav(n.label)).map((n) => (
                  <button key={n.id} type="button" className={"st-nav-item" + (S.tab === n.id ? " is-active" : "")} onClick={() => changeTab(n.id)}>
                    <Glyph name={n.glyph} size={17} /><span>{n.label}</span>
                  </button>
                ))}
              </nav>
              <div className="st-nav-sep" />
              <div className="st-side-foot">
                <b style={{ color: "var(--ink-2)", fontWeight: 600 }}>Sift for Windows</b><br />v{S.status.version} · Glass<br /><span style={{ opacity: 0.8 }}>{activeHotkey.replace(/\+/g, " + ")} to open Sift</span>
              </div>
            </aside>
            <div className="st-main scroll-y" id="st-main">
              {warnings.length ? (
                <div className="st-warning">
                  <Glyph name="warning" size={16} />
                  <div>{warnings.map((w, i) => <div key={i}>{w}</div>)}</div>
                </div>
              ) : null}
              <div className="st-tab" key={S.tab}>{renderTab()}</div>
            </div>
          </div>
        </div>
      </section>
      {S.notice ? (
        <div className="settings-toast" key={S.notice.message + S.notice.icon} role="status" aria-live="polite">
          <span className="st-toast-ic"><Glyph name={S.notice.icon} size={14} /></span>
          <span>{S.notice.message}</span>
        </div>
      ) : null}
    </div>
  );
}

void PREF_KEYS;
