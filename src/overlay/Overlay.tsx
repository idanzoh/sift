import React, { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { events, ipc, isTauriRuntime } from "../lib/ipc";
import { GROUP_LABEL, type SpotItem } from "../lib/mock/data";
import {
  DEFAULT_QUICK_KEYS,
  REAL_ACTIONS,
  REAL_ACTION_MAP,
  SUGGESTED_ACTIONS,
  actionResultActions,
  actionToItem,
  type ActionDef,
} from "../lib/actions";
import {
  canQuickLookItem,
  emptyUniversalResults,
  type QueryHint,
  type ResultGroup,
  type UniversalResults,
} from "../lib/results";
import { MATERIAL_LOOKS, loadPrefs, savePrefPartial } from "../lib/mock/prefs";
import { readUiStorage, writeUiStorage } from "../lib/storage";
import { Glyph, AppIcon, ItemIcon } from "../lib/icons";
import type { AppConfig, LayoutPayload, PreviewData, ResultAction, ResultCategory, ResultItem, SearchFacet, SearchResponse, SearchSection } from "../lib/types";
import {
  ActionsBody,
  AppsBody,
  Chips,
  ClipboardBody,
  ComposerBody,
  FilesBody,
  HomeBody,
  Scroll,
  UniversalBody,
  getChips,
} from "./Bodies";
import { PreviewPane } from "./PreviewPane";
import { QuickLook } from "./QuickLook";
import { QuickKeysSheet, quickKeysShownActions } from "./QuickKeysSheet";
import { StockPositionEditor, type StockEditorResult, type StockEditorState, type StockPositionInput } from "./StockEditor";
import { parsePositionMeta } from "../lib/stock";
import { shortcutDisplayTitle } from "../lib/shortcuts";
import type { Mode, OverlayOps, OverlayState, PreviewEntry, QuickKeyCapture, SelectOptions } from "./model";
import {
  MOTION,
  SelectionGlide,
  motionAllowed,
  playDismiss,
  playLayoutMorph,
  playPanelBehind,
  playPanelSettle,
  playQuickLookOut,
  playSummon,
  prefersReducedMotion as motionPrefersReducedMotion,
  readVisual,
  scheduleScrollFades,
  setQuickLookOrigin,
  updateScrollFades,
  type Rect4,
  type ZoomOrigin,
} from "../lib/motion";

function clamp(v: number, a: number, b: number): number {
  return Math.max(a, Math.min(b, v));
}

function hashId(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

function prefersReducedMotion(): boolean {
  return motionPrefersReducedMotion();
}

function systemThemeIsDark(): boolean {
  try {
    return window.matchMedia("(prefers-color-scheme: dark)").matches;
  } catch {
    return false;
  }
}

function storedThemeChoice(): "light" | "dark" | "system" | null {
  try {
    const raw = readUiStorage("sift.ui.theme");
    if (raw === null) return null;
    let v = raw;
    try { v = String(JSON.parse(raw)); } catch { /* raw string */ }
    return v === "light" || v === "dark" || v === "system" ? v : null;
  } catch {
    return null;
  }
}

function initialConfigThemeDark(cfg: AppConfig | null): boolean {
  const stored = storedThemeChoice();
  const t = stored ?? cfg?.appearance.theme ?? "system";
  if (t === "dark") return true;
  if (t === "light") return false;
  return systemThemeIsDark();
}

function storedReducedTransparency(): boolean {
  try {
    return readUiStorage("sift.ui.reducedTransparency") === "true";
  } catch {
    return false;
  }
}

function panelWidthFor(S: OverlayState, hasPreview: boolean): number {
  if (S.mode === "universal") return hasPreview ? 1040 : 680;
  if (S.mode === "apps") return hasPreview ? 1040 : 780;
  if (S.mode === "files") return hasPreview ? 1040 : 820;
  if (S.mode === "actions") return 700;
  return 1040;
}

function hasPreviewNow(S: OverlayState): boolean {
  return S.previewOpen && (S.mode === "clipboard" || S.mode === "universal" || S.mode === "apps" || S.mode === "files") && !S.composer;
}

function isHomeState(S: OverlayState): boolean {
  return S.mode === "universal" && !S.query.trim() && !S.composer && !S.loading && !S.previewOpen;
}

function previewButtonVisible(S: OverlayState): boolean {
  if (S.composer || S.loading || S.dismissed) return false;
  if (S.mode === "clipboard" || S.mode === "actions") return false;
  if (S.mode === "universal") {
    if (!S.query.trim()) return false;
    const res = S.res;
    if (!res) return false;
    const hasEngineRow = (res.all || []).some((it) => it.kind === "engine" || it.kind === "web");
    return !!(res.topHit || res.calc || res.dict || hasEngineRow);
  }
  return true;
}

function canQuickLookSelected(S: OverlayState): boolean {
  return canQuickLookItem(findRealItem(S.selectedId));
}

function modePlaceholder(S: OverlayState): string {
  if (S.composer) return "Send Email";
  if (S.mode === "apps") return "Applications";
  if (S.mode === "files") return "Files";
  if (S.mode === "actions") return "Actions";
  if (S.mode === "clipboard") return "Clipboard";
  return "Sift Search";
}

function initialTheme(): "light" | "dark" {
  return "light";
}

function makeInitialState(): OverlayState {
  const prefs = loadPrefs();
  const reduceMotion = prefs.reduceMotion === null ? prefersReducedMotion() : prefs.reduceMotion;
  return {
    mode: "universal",
    query: "",
    typeFilter: "all",
    selectedId: null,
    previewOpen: false,
    previewClosing: null,
    showMore: false,
    expandedGroups: [],
    viewApps: "grid",
    viewFiles: "grid",
    composer: null,
    dismissed: false,
    quickLookOpen: false,
    quickLookId: null,
    quickLookPlaying: false,
    quickKeysOpen: false,
    awaitingPanel: false,
    quickKeyCapture: null,
    menuOpen: false,
    userNavigated: false,
    usingKeyboard: false,
    loading: false,
    loadingPct: 0,
    searching: false,
    realItems: [],
    quickKeys: prefs.quickKeys,
    clipboard: prefs.clipboard,
    clipboardBackup: prefs.clipboardBackup,
    clipboardRetention: prefs.clipboardRetention,
    currentClipboardId: prefs.currentClipboardId,
    disabledCategories: prefs.disabledCategories,
    toggles: prefs.toggles,
    history: prefs.history,
    toast: null,
    res: null,
    material: prefs.material,
    look: prefs.look,
    adaptiveTone: prefs.adaptiveTone,
    theme: initialTheme(),
    effectiveTheme: "light",
    toneLight: null,
    reducedTransparency: storedReducedTransparency(),
    highContrast: prefs.highContrast,
    reduceMotion,
    glassMode: typeof document !== "undefined" && document.documentElement.classList.contains("rf-glass") ? "rf-glass" : "acrylic",
    indexStatus: null,
    recentReal: [],
  };
}

const CATEGORY_KIND: Record<ResultCategory, SpotItem["kind"]> = {
  application: "app",
  systemSetting: "setting",
  file: "file",
  folder: "folder",
  document: "file",
  calculation: "calc",
  unitConversion: "calc",
  currencyConversion: "calc",
  stock: "stock",
  dictionary: "dictionary",
  webSearch: "web",
  contact: "contact",
  email: "mail",
  calendarEvent: "event",
  reminder: "event",
  note: "action",
  message: "chat",
  music: "action",
  clipboard: "action",
  quickKey: "action",
  command: "action",
  snippet: "action",
  window: "action",
  browserTab: "web",
  other: "action",
};

const CATEGORY_GROUP: Record<ResultCategory, string> = {
  application: "Applications",
  systemSetting: "Settings",
  file: "Documents",
  folder: "Folders",
  document: "Documents",
  calculation: "Calculator",
  unitConversion: "Calculator",
  currencyConversion: "Calculator",
  stock: "Stocks",
  dictionary: "Dictionary",
  webSearch: "Web Searches",
  contact: "Contacts",
  email: "Mail & Messages",
  calendarEvent: "Calendar Events",
  reminder: "Calendar Events",
  note: "Actions",
  message: "Mail & Messages",
  music: "Actions",
  clipboard: "Actions",
  quickKey: "Actions",
  command: "Actions",
  snippet: "Actions",
  window: "Actions",
  browserTab: "Web Searches",
  other: "Actions",
};

interface RealHit {
  item: SpotItem;
  actions: ResultAction[];
  primaryActionId: string;
  preview: PreviewData;
}

const realHitsMap = new Map<string, RealHit>();

function currencySourceLabel(source?: string): string {
  const s = (source || "").toLowerCase();
  if (s.includes("ecb") && s.includes("er-api")) return "ECB + open.er-api.com";
  if (s.includes("er-api")) return "open.er-api.com";
  if (s.includes("ecb") || s.includes("frankfurter")) return "ECB reference rates";
  return "online reference rates";
}

const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "webp", "gif", "bmp", "svg", "ico", "heic", "avif", "tif", "tiff", "psd"]);
const MEDIA_EXTS = new Set(["mp4", "mov", "mkv", "avi", "webm", "wmv", "mp3", "wav", "flac", "m4a", "ogg", "aac"]);

const COMMAND_APP_ICON: Record<string, string> = {
  terminal: "terminal",
  powershell: "terminal",
  cmd: "terminal",
  "windows-settings": "settings",
  "control-panel": "control-panel",
  screenshot: "snipping",
  "file-explorer": "explorer",
  calculator: "calculator",
  "task-manager": "task-manager",
};

function formatBytesShort(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "—";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function mapRealItem(r: ResultItem): RealHit {
  const kind = CATEGORY_KIND[r.category] || "action";
  const meta = r.metadata || {};
  const metaKind = (meta.kind || "").toLowerCase();
  const isCalc = r.category === "calculation" || r.category === "unitConversion" || r.category === "currencyConversion";
  const settingsTab = meta.tab || meta.settingsTab || "sift";
  const isFileBacked = r.icon.type === "file";
  const isFileish = r.category === "file" || r.category === "folder" || r.category === "document" || isFileBacked;
  const filePath =
    r.preview && r.preview.type === "file"
      ? r.preview.path
      : meta.path || meta.filePath || meta.location || "";
  const extSource = isFileish ? (meta.ext || filePath || r.title || "") : "";
  const extMatch = extSource.match(/\.([a-z0-9]{1,8})(?:$|[?#])/i);
  const rawExt = isFileish ? (meta.ext || (extMatch ? extMatch[1] : "")).toLowerCase() : "";
  const fileType = isFileish && rawExt ? rawExt : undefined;
  let group = CATEGORY_GROUP[r.category] || "Actions";
  const keepCategoryGroup =
    r.category === "application" ||
    r.category === "contact" ||
    r.category === "email" ||
    r.category === "calendarEvent";
  if (isFileish && !keepCategoryGroup) {
    if (r.category === "folder") group = "Folders";
    else if (fileType && IMAGE_EXTS.has(fileType)) group = "Images";
    else if (fileType && MEDIA_EXTS.has(fileType)) group = "Media";
    else group = "Documents";
  }
  const isEngineRow = r.category === "webSearch" && !!meta.engineId;
  if (r.category === "webSearch" && metaKind === "wikipedia") group = "Wikipedia";
  const command = (meta.command || "").toLowerCase();
  const appId =
    r.category === "application"
      ? r.icon.type === "app"
        ? r.icon.path
        : "sift"
      : r.category === "systemSetting"
        ? "settings"
        : r.category === "email"
          ? "outlook"
          : r.category === "message"
            ? "teams"
            : r.category === "webSearch"
              ? metaKind === "wikipedia"
                ? "wikipedia"
                : "edge"
              : r.category === "dictionary"
                ? "dictionary"
                : isCalc
                  ? "calculator"
                  : r.category === "command"
                    ? COMMAND_APP_ICON[command] || "sift"
                    : "sift";
  const itemKind: SpotItem["kind"] =
    r.category === "webSearch" && metaKind === "wikipedia"
      ? "wiki"
      : isEngineRow
        ? "engine"
        : isFileBacked && r.category !== "file" && r.category !== "folder" && r.category !== "document"
          ? "file"
          : kind;
  const iconPath = r.icon.type === "app" ? r.icon.path : undefined;
  const sizeBytes =
    meta.sizeBytes != null && meta.sizeBytes !== ""
      ? Number(meta.sizeBytes)
      : r.preview && r.preview.type === "file"
        ? r.preview.sizeBytes
        : undefined;
  const modifiedMs =
    meta.modifiedMs != null && meta.modifiedMs !== ""
      ? Number(meta.modifiedMs)
      : r.preview && r.preview.type === "file" && r.preview.modifiedUnix
        ? r.preview.modifiedUnix * 1000
        : undefined;
  const item: SpotItem = {
    id: r.id,
    kind: itemKind,
    group,
    title: isFileish
      ? shortcutDisplayTitle({ kind: itemKind, title: r.title, fileType, path: filePath || undefined })
      : r.title,
    sub: r.subtitle || (isCalc ? r.badge || r.provider : r.provider),
    fileType,
    path: filePath || undefined,
    desc: r.badge || r.provider,
    appId,
    iconPath,
    quickLookable: isFileish && !!r.preview && r.preview.type === "file",
    keywords: Object.values(meta),
    settingTab: settingsTab,
    query: meta.query || meta.expression || r.title,
    real: true,
    provider: r.provider,
    metadata: meta,
    iconState: r.iconState,
    preview: r.preview,
    realActions: r.actions,
    snippet: r.snippet,
    size: sizeBytes != null && Number.isFinite(sizeBytes) ? formatBytesShort(sizeBytes) : undefined,
    modified:
      modifiedMs != null && Number.isFinite(modifiedMs)
        ? new Date(modifiedMs).toLocaleString(undefined, { year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })
        : undefined,
    tags: meta.tags ? meta.tags.split(",").map((t) => t.trim()).filter(Boolean) : undefined,
    engineLabel: meta.engineLabel || meta.engine || undefined,
    engineColor: meta.engineColor || undefined,
    engineInitial: meta.engineInitial || undefined,
    engineKeyword: meta.engineKeyword || undefined,
  };
  if (r.category === "dictionary") {
    const m = r.metadata || {};
    item.dict = {
      word: m.word || r.title,
      ipa: m.ipa || m.pronunciation || "",
      pos: m.partOfSpeech || "noun",
      def: m.firstDefinition || m.definition || r.subtitle || "",
      example: m.example || "",
      synonyms: (m.synonyms || "").split(",").map((s) => s.trim()).filter(Boolean),
      origin: m.source || "Dictionary",
    };
  }
  if (isCalc) {
    const pv: { type?: string; expression?: string; result?: string } = r.preview || {};
    const firstLine = (text: string) => text.split(/\r?\n/)[0].trim();
    const result = firstLine(pv.type === "calculation" && pv.result != null ? String(pv.result) : r.title);
    const expr = firstLine(pv.type === "calculation" && pv.expression != null ? String(pv.expression) : r.subtitle || r.title);
    const note =
      r.category === "currencyConversion"
        ? `Currency · ${currencySourceLabel(meta.source)}`
        : meta.kind === "time"
          ? "Time zone · local tz database"
          : r.category === "calculation"
            ? "Calculated locally · no data leaves this PC"
            : "Converted locally · no data leaves this PC";
    item.calc = {
      expr: expr || r.title,
      value: Number(result.replace(/[^0-9.+-eE]/g, "")) || 0,
      formatted: result,
      copy: meta.copy || meta.converted || result,
      kind: r.category === "calculation" && meta.kind !== "time" ? "math" : "unit",
      note,
    };
  }
  const primary = r.actions.find((a) => a.isPrimary) || r.actions[0];
  return { item, actions: r.actions, primaryActionId: primary ? primary.id : "open", preview: r.preview };
}

interface RealMeta {
  query: string;
  facets: SearchFacet[];
  sections: SearchSection[];
  topHitId?: string;
  warnings: string[];
}

function findRealItem(id: string | null | undefined): SpotItem | null {
  if (!id) return null;
  const hit = realHitsMap.get(id);
  if (hit) return hit.item;
  const action = REAL_ACTION_MAP[id];
  return action ? actionToItem(action) : null;
}

function hintForRealItem(top: SpotItem): QueryHint | null {
  if (top.kind === "calc") return { type: "calc", calc: top.calc };
  if (top.kind === "stock") return { type: "stock", label: "Stock", glyph: "chart" };
  if (top.kind === "dictionary") return { type: "dict", label: "Dictionary", glyph: "wiki" };
  if (top.kind === "setting") return { type: "setting", label: "Settings", glyph: "gear" };
  if (top.kind === "app") return { type: "app", label: top.title, appId: top.appId, item: top };
  if (top.kind === "file" || top.kind === "image") return { type: "file", label: top.kind === "image" ? "Image" : "Document", glyph: "doc" };
  if (top.kind === "folder") return { type: "folder", label: "Folder", glyph: "files" };
  if (top.kind === "action") return { type: "action", label: top.title, glyph: "actions" };
  if (top.kind === "wiki") return { type: "wiki", label: "Wikipedia", glyph: "wiki" };
  if (top.kind === "engine") return { type: "engine", label: top.engineLabel || "Web Search", glyph: "globe" };
  if (top.kind === "web" || top.kind === "wiki-search") return { type: "web", label: "Web Search", glyph: "globe" };
  return { type: "item", label: top.provider || "Result", glyph: "search" };
}

function buildRealResults(raw: string, hits: RealHit[], meta: RealMeta): UniversalResults {
  const base = emptyUniversalResults(raw);
  if (!hits.length) return { ...base, facets: meta.facets };
  const byId = new Map(hits.map((h) => [h.item.id, h.item]));
  const top = (meta.topHitId && byId.get(meta.topHitId)) || hits[0].item;
  const groups: ResultGroup[] = [];
  if (meta.sections.length) {
    for (const sec of meta.sections) {
      const items = sec.itemIds.filter((id) => id !== top.id).map((id) => byId.get(id)).filter((x): x is SpotItem => !!x);
      if (!items.length) continue;
      groups.push({ key: sec.id, label: sec.title, items, total: sec.total, more: sec.hasMore, expanded: false });
    }
  } else {
    const byGroup = new Map<string, SpotItem[]>();
    for (const h of hits) {
      if (h.item.id === top.id) continue;
      if (!byGroup.has(h.item.group)) byGroup.set(h.item.group, []);
      byGroup.get(h.item.group)!.push(h.item);
    }
    for (const [key, items] of byGroup) {
      groups.push({ key, label: GROUP_LABEL[key] || key, items, total: items.length, more: false, expanded: false });
    }
  }
  const seen = new Set<string>();
  const all: SpotItem[] = [];
  for (const it of [top, ...groups.flatMap((g) => g.items)]) {
    if (!seen.has(it.id)) {
      seen.add(it.id);
      all.push(it);
    }
  }
  return {
    ...base,
    calc: top.kind === "calc" ? top.calc || null : null,
    calcItem: top.kind === "calc" ? top : null,
    dict: top.dict || null,
    wiki: top.kind === "wiki" ? top : null,
    topHit: top,
    topHitMode: "real",
    groups,
    all,
    total: all.length,
    facets: meta.facets,
    hint: hintForRealItem(top),
  };
}

function quickKeyHit(action: ActionDef): RealHit {
  const item = actionToItem(action);
  return { item, actions: actionResultActions(action), primaryActionId: action.actionId, preview: item.preview || { type: "none" } };
}

function buildQuickKeyResults(raw: string, action: ActionDef, hit: RealHit): UniversalResults {
  const base = emptyUniversalResults(raw);
  return {
    ...base,
    quickKeyAction: { id: action.id, title: action.title },
    topHit: hit.item,
    topHitMode: "quickkey",
    all: [hit.item],
    total: 1,
    hint: { type: "action", label: action.title, glyph: "actions" },
  };
}

function stockActionSuffix(actionId: string): string {
  if (!actionId.startsWith("stocks:")) return "";
  return actionId.slice(actionId.lastIndexOf(":") + 1);
}

export function Overlay() {
  const stateRef = useRef<OverlayState | null>(null);
  if (!stateRef.current) stateRef.current = makeInitialState();
  const S: OverlayState = stateRef.current;
  const [, setTick] = useState(0);
  const [summonSeq, setSummonSeq] = useState(0);
  const [stockEditor, setStockEditor] = useState<StockEditorState | null>(null);
  const bump = useCallback(() => setTick((t) => t + 1), []);

  const inputRef = useRef<HTMLInputElement>(null);
  const rootRef = useRef<HTMLDivElement>(null);
  const panelRef = useRef<HTMLElement>(null);
  const measureRef = useRef<HTMLSpanElement>(null);
  const layoutRef = useRef<{ shell: [number, number, number, number]; dockX: number | null; dockY: number | null } | null>(null);
  const fallbackRef = useRef({ left: 28, top: 28, width: 680, height: 473, dockLeft: 0, dockTop: 0 });
  const lastReportRef = useRef("");
  const scrollNeededRef = useRef(false);
  const lastLensRef = useRef("");
  const layoutAnimRef = useRef<Animation | null>(null);
  const layoutAnimTargetRef = useRef<Rect4 | null>(null);
  const layoutFollowGenRef = useRef(0);
  const pendingLayoutRef = useRef<{ from: Rect4; to: Rect4; target: string } | null>(null);
  const settlePendingRef = useRef(false);
  const glideRef = useRef<SelectionGlide | null>(null);
  if (!glideRef.current) glideRef.current = new SelectionGlide();
  const dismissAnimRef = useRef<Animation | null>(null);
  const dismissingRef = useRef(false);
  const dismissGenRef = useRef(0);
  const qlClosingRef = useRef(false);
  const qlOriginRef = useRef<ZoomOrigin | null>(null);
  const qlEnteringRef = useRef(false);
  const prevModalRef = useRef(false);
  const previewClosingRef = useRef<{ entry: OverlayState["previewClosing"]; timer: number | null }>({ entry: null, timer: null });
  const lastSelectionRef = useRef<string | null>(null);
  const syncLensRef = useRef<(() => void) | null>(null);
  const configRef = useRef<AppConfig | null>(null);
  const loadingTimerRef = useRef<number | null>(null);
  const loadingIntervalRef = useRef<number | null>(null);
  const toastTimerRef = useRef<number | null>(null);
  const toastSeqRef = useRef(0);
  const realReqRef = useRef(0);
  const realQueryRef = useRef("");
  const realPendingRef = useRef(false);
  const realHitsForQueryRef = useRef<RealHit[]>([]);
  const realMetaRef = useRef<RealMeta>({ query: "", facets: [], sections: [], warnings: [] });
  const requestRealSearchRef = useRef<(q: string, category?: string, opts?: { keepSelection?: boolean }) => void>(() => {});

  const focusInput = useCallback((select = false) => {
    if (S.composer) return;
    const el = inputRef.current;
    if (!el) return;
    try {
      el.focus({ preventScroll: true });
      if (select) el.setSelectionRange(el.value.length, el.value.length);
    } catch {
      // focus may be unavailable while the window is hidden
    }
  }, [S]);

  const blurInput = useCallback(() => {
    try {
      inputRef.current?.blur();
    } catch {
      // ignore
    }
  }, []);

  const cancelLoading = useCallback(() => {
    if (loadingTimerRef.current !== null) {
      window.clearTimeout(loadingTimerRef.current);
      loadingTimerRef.current = null;
    }
    if (loadingIntervalRef.current !== null) {
      window.clearInterval(loadingIntervalRef.current);
      loadingIntervalRef.current = null;
    }
    S.loading = false;
    S.loadingPct = 0;
  }, [S]);

  const startLoadingSim = useCallback((ms = 1800) => {
    cancelLoading();
    S.loading = true;
    S.loadingPct = 8;
    const started = Date.now();
    loadingIntervalRef.current = window.setInterval(() => {
      const pct = Math.min(96, 8 + Math.round(((Date.now() - started) / ms) * 96));
      S.loadingPct = pct;
      bump();
    }, 110);
    loadingTimerRef.current = window.setTimeout(() => {
      if (loadingIntervalRef.current !== null) {
        window.clearInterval(loadingIntervalRef.current);
        loadingIntervalRef.current = null;
      }
      loadingTimerRef.current = null;
      S.loading = false;
      S.loadingPct = 100;
      bump();
    }, ms);
  }, [S, cancelLoading, bump]);

  const showToast = useCallback((message: string, icon = "check", ms = 2200) => {
    const id = ++toastSeqRef.current;
    S.toast = { id, message, icon };
    bump();
    if (toastTimerRef.current !== null) window.clearTimeout(toastTimerRef.current);
    toastTimerRef.current = window.setTimeout(() => {
      if (S.toast && S.toast.id === id) {
        S.toast = null;
        bump();
      }
      toastTimerRef.current = null;
    }, ms);
  }, [S, bump]);

  useEffect(() => {
    const timers = { loadingTimerRef, loadingIntervalRef, toastTimerRef };
    return () => {
      if (timers.loadingTimerRef.current !== null) window.clearTimeout(timers.loadingTimerRef.current);
      if (timers.loadingIntervalRef.current !== null) window.clearInterval(timers.loadingIntervalRef.current);
      if (timers.toastTimerRef.current !== null) window.clearTimeout(timers.toastTimerRef.current);
    };
  }, []);

  const tryClipboardWrite = useCallback((text: string) => {
    try {
      navigator.clipboard?.writeText(text).catch(() => {});
    } catch {
      // clipboard may be denied
    }
  }, []);

  const recordHistory = useCallback((q: string) => {
    const t = String(q || "").trim();
    if (!t) return;
    S.history = [t, ...S.history.filter((x) => x.toLowerCase() !== t.toLowerCase())].slice(0, 8);
    savePrefPartial("history", S.history);
    if (isTauriRuntime()) ipc.recordSearchHistory(t).catch(() => {});
  }, [S]);

  const closeMenu = useCallback(() => {
    if (!S.menuOpen) return;
    S.menuOpen = false;
    bump();
  }, [S, bump]);

  const closeStockEditor = useCallback(() => {
    setStockEditor(null);
    requestAnimationFrame(() => focusInput());
  }, [focusInput]);

  const refreshCurrentSearch = useCallback(() => {
    if (!isTauriRuntime()) return;
    const q = S.query;
    if (!q.trim()) return;
    requestRealSearchRef.current(q, undefined, { keepSelection: true });
  }, [S]);

  const openStockEditor = useCallback((itemId: string, actionId: string) => {
    const item = realHitsMap.get(itemId)?.item || findRealItem(itemId);
    const meta = item?.metadata || {};
    const pos = parsePositionMeta(meta);
    const suffix = stockActionSuffix(actionId);
    let symbol = pos?.symbol || meta.positionSymbol || meta.symbol || "";
    if (!symbol && actionId.startsWith("stocks:")) {
      const parts = actionId.split(":");
      if (parts.length >= 3 && parts[1] && parts[1] !== "portfolio" && parts[1] !== "watchlist") symbol = parts[1];
    }
    const editing = (suffix === "position-edit" || (!!pos && suffix !== "position-add")) && !!symbol;
    const removeAction = item?.realActions?.find((action) => action.id.endsWith(":position-remove"));
    if (S.menuOpen) S.menuOpen = false;
    setStockEditor({
      mode: editing ? "edit" : "add",
      symbol,
      shares: pos ? String(pos.shares) : "",
      avgCost: pos ? String(pos.avgCost) : "",
      note: pos?.note || "",
      itemId,
      actionId,
      removeActionId: removeAction?.id,
    });
    bump();
  }, [S, bump]);

  const submitStockEditor = useCallback(async (input: StockPositionInput): Promise<StockEditorResult> => {
    if (!stockEditor) return { ok: false, message: "Editor is closed" };
    if (!isTauriRuntime()) return { ok: false, message: "Saving positions runs in the Sift desktop app" };
    try {
      const outcome = await ipc.performAction(stockEditor.itemId, stockEditor.actionId, input);
      if (outcome.status !== "executed") return { ok: false, message: outcome.message || "Could not save position" };
      showToast(outcome.message || `Saved ${input.symbol} position`, "check", 2400);
      setStockEditor(null);
      refreshCurrentSearch();
      requestAnimationFrame(() => focusInput());
      return { ok: true };
    } catch {
      return { ok: false, message: "Could not save position" };
    }
  }, [stockEditor, showToast, refreshCurrentSearch, focusInput]);

  const removeFromStockEditor = useCallback(async (): Promise<StockEditorResult> => {
    if (!stockEditor) return { ok: false, message: "Editor is closed" };
    if (!isTauriRuntime()) return { ok: false, message: "Removing positions runs in the Sift desktop app" };
    if (!stockEditor.removeActionId) return { ok: false, message: "This position can't be removed here" };
    try {
      const outcome = await ipc.performAction(stockEditor.itemId, stockEditor.removeActionId, { symbol: stockEditor.symbol });
      if (outcome.status !== "executed") return { ok: false, message: outcome.message || "Could not remove position" };
      showToast(outcome.message || `Removed ${stockEditor.symbol} position`, "trash", 2400);
      setStockEditor(null);
      refreshCurrentSearch();
      requestAnimationFrame(() => focusInput());
      return { ok: true };
    } catch {
      return { ok: false, message: "Could not remove position" };
    }
  }, [stockEditor, showToast, refreshCurrentSearch, focusInput]);

  const clearPreviewClosing = useCallback(() => {
    const pc = previewClosingRef.current;
    if (pc.timer !== null) window.clearTimeout(pc.timer);
    previewClosingRef.current = { entry: null, timer: null };
    S.previewClosing = null;
  }, [S]);

  const resetToIdleState = useCallback(() => {
    setStockEditor(null);
    const pc = previewClosingRef.current;
    if (pc.timer !== null) window.clearTimeout(pc.timer);
    previewClosingRef.current = { entry: null, timer: null };
    cancelLoading();
    S.mode = "universal";
    S.query = "";
    S.typeFilter = "all";
    S.selectedId = null;
    S.previewOpen = false;
    S.previewClosing = null;
    S.showMore = false;
    S.expandedGroups = [];
    S.composer = null;
    S.dismissed = false;
    S.quickLookOpen = false;
    S.quickLookId = null;
    S.quickLookPlaying = false;
    S.quickKeysOpen = false;
    S.awaitingPanel = false;
    S.quickKeyCapture = null;
    S.menuOpen = false;
    S.loading = false;
    S.loadingPct = 0;
    S.searching = false;
    S.realItems = [];
    realPendingRef.current = false;
    S.userNavigated = false;
    S.usingKeyboard = false;
    settlePendingRef.current = false;
    pendingLayoutRef.current = null;
    prevModalRef.current = false;
    glideRef.current?.reset();
    lastSelectionRef.current = null;
    bump();
  }, [S, bump, cancelLoading]);

  const closeComposer = useCallback(() => {
    S.composer = null;
    S.mode = "universal";
    bump();
    requestAnimationFrame(() => focusInput());
  }, [S, bump, focusInput]);

  const runComposer = useCallback(() => {
    const c = S.composer;
    if (!c) return;
    const rec = (c.recipient || "").replace(/\s+/g, " ").trim();
    if (!rec) {
      showToast("Add a recipient before copying the draft", "warning");
      return;
    }
    const draft = `To: ${rec}\nSubject: ${c.subject || "(no subject)"}\n\n${c.message || ""}`;
    tryClipboardWrite(draft);
    recordHistory(S.query);
    S.composer = null;
    S.mode = "universal";
    S.query = "";
    S.selectedId = null;
    S.previewOpen = false;
    clearPreviewClosing();
    bump();
    showToast("Copied email draft for " + rec + " to clipboard", "copy", 2600);
    focusInput();
  }, [S, recordHistory, bump, showToast, focusInput, clearPreviewClosing, tryClipboardWrite]);

  const resetToHome = useCallback((focus = true) => {
    setStockEditor(null);
    cancelLoading();
    closeMenu();
    clearPreviewClosing();
    S.dismissed = false;
    S.mode = "universal";
    S.query = "";
    S.typeFilter = "all";
    S.selectedId = null;
    S.previewOpen = false;
    S.showMore = false;
    S.expandedGroups = [];
    S.composer = null;
    S.loading = false;
    S.searching = false;
    S.realItems = [];
    realPendingRef.current = false;
    S.userNavigated = false;
    S.usingKeyboard = false;
    S.quickLookOpen = false;
    S.quickLookId = null;
    S.quickLookPlaying = false;
    S.quickKeysOpen = false;
    S.quickKeyCapture = null;
    S.menuOpen = false;
    if (focus) requestAnimationFrame(() => focusInput());
    bump();
  }, [S, cancelLoading, closeMenu, bump, focusInput, clearPreviewClosing]);

  const openSettings = useCallback((tab = "sift") => {
    closeMenu();
    cancelLoading();
    clearPreviewClosing();
    try {
      writeUiStorage("sift.ui.settingsTab", JSON.stringify(tab));
    } catch {
      // ignore
    }
    S.quickLookOpen = false;
    S.quickLookId = null;
    S.quickKeysOpen = false;
    S.quickKeyCapture = null;
    S.composer = null;
    S.menuOpen = false;
    bump();
    if (isTauriRuntime()) {
      ipc.openSettings().catch(() => {});
    } else if (typeof window !== "undefined") {
      window.open("settings.html", "_blank");
    }
  }, [S, closeMenu, cancelLoading, bump, clearPreviewClosing]);

  const startComposer = useCallback((actionId = "local:compose-email") => {
    S.composer = { actionId, message: "", recipient: "", subject: "" };
    S.mode = "universal";
    S.query = "";
    S.previewOpen = false;
    S.showMore = false;
    S.selectedId = null;
    S.loading = false;
    S.searching = false;
    S.realItems = [];
    cancelLoading();
    S.userNavigated = false;
    if (S.quickLookOpen || S.quickKeysOpen) {
      S.quickLookOpen = false;
      S.quickKeysOpen = false;
    }
    bump();
    requestAnimationFrame(() => {
      const tok = document.querySelector<HTMLElement>(".token-message");
      if (tok) {
        tok.focus();
        const sel = window.getSelection();
        const range = document.createRange();
        range.selectNodeContents(tok);
        range.collapse(false);
        sel?.removeAllRanges();
        sel?.addRange(range);
      }
    });
  }, [S, cancelLoading, bump]);

  const performBackendAction = useCallback((itemId: string, actionId: string, fallbackTitle?: string, input?: unknown) => {
    if (actionId === "local.compose-email") {
      startComposer();
      return;
    }
    const stockSuffix = stockActionSuffix(actionId);
    // Stock editor actions open the inline dialog; only the dialog itself sends the form input.
    if ((stockSuffix === "position-add" || stockSuffix === "position-edit") && input === undefined) {
      openStockEditor(itemId, actionId);
      return;
    }
    if (!isTauriRuntime()) {
      showToast(input === undefined ? "This action runs in the Sift desktop app" : "Saving runs in the Sift desktop app", "info", 2200);
      return;
    }
    ipc.performAction(itemId, actionId, input)
      .then((outcome) => {
        if (outcome.message) {
          showToast(outcome.message, outcome.status === "failed" ? "warning" : "check", outcome.status === "failed" ? 3200 : 2600);
        } else if (fallbackTitle) {
          showToast(fallbackTitle + " ran", "check", 2000);
        }
        if (outcome.dismissOverlay) {
          S.previewOpen = false;
          bump();
          ipc.dismissOverlay().catch(() => {});
        }
        if (outcome.status === "executed" && itemId.startsWith("stocks:") && (stockSuffix.startsWith("watchlist-") || stockSuffix.startsWith("position-"))) {
          refreshCurrentSearch();
        }
      })
      .catch(() => showToast("Action failed", "warning", 2600));
  }, [S, bump, showToast, startComposer, openStockEditor, refreshCurrentSearch]);

  const openItemById = useCallback((id: string) => {
    const hit = realHitsMap.get(id);
    if (hit) {
      recordHistory(S.query);
      performBackendAction(id, hit.primaryActionId, hit.item.title);
      return;
    }
    const action = REAL_ACTION_MAP[id];
    if (action) {
      recordHistory(S.query);
      performBackendAction(action.id, action.actionId, action.title);
    }
  }, [S, performBackendAction, recordHistory]);

  const runAction = useCallback((id: string) => {
    const a = REAL_ACTION_MAP[id];
    if (!a) return;
    closeMenu();
    recordHistory(S.query);
    if (a.actionId === "local.compose-email") {
      startComposer();
      return;
    }
    performBackendAction(a.id, a.actionId, a.title);
  }, [S, closeMenu, recordHistory, startComposer, performBackendAction]);

  const runItemAction = useCallback((itemId: string, actionId: string, label?: string) => {
    const action = REAL_ACTION_MAP[itemId];
    if (action && action.actionId === actionId) {
      performBackendAction(action.id, action.actionId, label || action.title);
      return;
    }
    const hit = realHitsMap.get(itemId);
    performBackendAction(itemId, actionId, label || (hit ? hit.item.title : undefined));
  }, [performBackendAction]);

  const runActionRef = useRef(runAction);
  runActionRef.current = runAction;

  const copyCalc = useCallback(() => {
    const calc = S.res?.calc;
    if (!calc) return;
    const text = calc.copy || calc.formatted;
    tryClipboardWrite(text);
    showToast("Copied " + text + " to clipboard", "copy");
  }, [S, tryClipboardWrite, showToast]);
  const copyCalcRef = useRef(copyCalc);
  copyCalcRef.current = copyCalc;

  const copyExpr = useCallback(() => {
    const calc = S.res?.calc;
    if (!calc) return;
    tryClipboardWrite(calc.expr);
    showToast("Copied expression", "copy");
  }, [S, tryClipboardWrite, showToast]);

  const copyClipboard = useCallback((id: string) => {
    const clip = S.clipboard.find((c) => c.id === id);
    if (!clip) return;
    S.currentClipboardId = id;
    savePrefPartial("currentClipboardId", id);
    const text = clip.kind === "link" ? clip.url || clip.title : clip.kind === "text" ? clip.text || clip.title : clip.title;
    tryClipboardWrite(text || "");
    S.usingKeyboard = false;
    bump();
    showToast("Copied to clipboard · " + clip.source + " · " + clip.copied, "copy", 2200);
    requestAnimationFrame(() => focusInput());
  }, [S, tryClipboardWrite, bump, showToast, focusInput]);

  const deleteClipboard = useCallback((id: string) => {
    const idx = S.clipboard.findIndex((c) => c.id === id);
    if (idx < 0) return;
    S.clipboard.splice(idx, 1);
    savePrefPartial("clipboard", S.clipboard);
    if (S.currentClipboardId === id) {
      S.currentClipboardId = S.clipboard[0] ? S.clipboard[0].id : null;
      savePrefPartial("currentClipboardId", S.currentClipboardId);
    }
    if (S.selectedId === id) {
      const next = S.clipboard[Math.min(idx, S.clipboard.length - 1)];
      S.selectedId = next ? next.id : null;
    }
    S.showMore = false;
    bump();
    requestAnimationFrame(() => focusInput());
    showToast("Removed from clipboard history", "trash", 1800);
  }, [S, bump, showToast, focusInput]);

  const clearClipboardHistory = useCallback(() => {
    closeMenu();
    S.clipboardBackup = S.clipboard.map((c) => ({ ...c }));
    S.clipboard = [];
    savePrefPartial("clipboard", S.clipboard);
    savePrefPartial("clipboardBackup", S.clipboardBackup);
    S.selectedId = null;
    S.currentClipboardId = null;
    savePrefPartial("currentClipboardId", null);
    S.showMore = false;
    bump();
    showToast("Clipboard history cleared", "trash", 2000);
  }, [S, closeMenu, bump, showToast]);

  const undoClearClipboard = useCallback(() => {
    if (!S.clipboardBackup) return;
    S.clipboard = S.clipboardBackup;
    S.clipboardBackup = null;
    savePrefPartial("clipboard", S.clipboard);
    savePrefPartial("clipboardBackup", null);
    S.currentClipboardId = S.clipboard[0] ? S.clipboard[0].id : null;
    savePrefPartial("currentClipboardId", S.currentClipboardId);
    S.selectedId = S.clipboard[0] ? S.clipboard[0].id : null;
    bump();
    showToast("Clipboard history restored", "refresh", 1800);
  }, [S, bump, showToast]);

  const pvRunAction = useCallback((value: string, extra?: { url?: string; tab?: string }) => {
    const item = findRealItem(S.selectedId);
    switch (value) {
      case "openwiki": {
        const q = item && (item.kind === "wiki" || item.kind === "wiki-search") ? item.title : S.query.trim();
        if (!q) { showToast("Type a topic to search Wikipedia", "info", 1600); break; }
        try { window.open("https://en.wikipedia.org/wiki/Special:Search?search=" + encodeURIComponent(q), "_blank", "noopener"); } catch { /* ignore */ }
        showToast("Opened Wikipedia in Microsoft Edge", "wiki", 1800);
        break;
      }
      case "openweb": {
        const q = (item && item.query) || S.query.trim();
        if (!q) { showToast("Type a query to search the web", "info", 1600); break; }
        try { window.open("https://www.bing.com/search?q=" + encodeURIComponent(q), "_blank", "noopener"); } catch { /* ignore */ }
        showToast("Opened web search in Microsoft Edge", "globe", 1800);
        break;
      }
      case "opensetting": openSettings(extra?.tab || "sift"); break;
      case "openurl": {
        const u = extra?.url;
        if (u) {
          if (isTauriRuntime()) {
            ipc.openUrl(u)
              .then(() => showToast("Opened link in your default browser", "globe", 1800))
              .catch((err) => showToast(String(err || "Could not open the link"), "warning", 2800));
          } else {
            try { window.open(u, "_blank", "noopener"); } catch { /* ignore */ }
            showToast("Opened link in your default browser", "globe", 1800);
          }
        }
        break;
      }
      default:
        break;
    }
  }, [S, showToast, openSettings]);

  const select = useCallback((id: string, opts: SelectOptions = {}) => {
    if (!id) return;
    if (S.previewOpen && id !== S.selectedId) S.showMore = false;
    S.selectedId = id;
    if (opts.userNav) S.userNavigated = true;
    if (opts.kb) S.usingKeyboard = true;
    if (opts.pointer) S.usingKeyboard = false;
    if (opts.scroll !== false) scrollNeededRef.current = true;
    bump();
    if (opts.focus !== false && !S.composer && !S.quickLookOpen && !S.quickKeysOpen) focusInput();
  }, [S, bump, focusInput]);

  const navigate = useCallback((dir: "up" | "down" | "left" | "right") => {
    const scroller = document.getElementById("body-scroll");
    if (!scroller) return;
    const items = Array.from(scroller.querySelectorAll<HTMLElement>(".sel-item"));
    if (!items.length) return;
    const cur = scroller.querySelector<HTMLElement>(".sel-item.is-selected");
    if (!cur) {
      const first = dir === "up" || dir === "left" ? items[items.length - 1] : items[0];
      select(first.dataset.id || "", { kb: true, scroll: true, userNav: true });
      return;
    }
    const cr = cur.getBoundingClientRect();
    const cc = { x: cr.left + cr.width / 2, y: cr.top + cr.height / 2 };
    let best: HTMLElement | null = null;
    let bestScore = Infinity;
    for (const el of items) {
      if (el === cur) continue;
      const r = el.getBoundingClientRect();
      if (!r.width || !r.height) continue;
      const p = { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      const dx = p.x - cc.x;
      const dy = p.y - cc.y;
      let primary = 0;
      let perp = 0;
      let ok = false;
      if (dir === "down") { ok = dy > 6; primary = dy; perp = Math.abs(dx); }
      else if (dir === "up") { ok = dy < -6; primary = -dy; perp = Math.abs(dx); }
      else if (dir === "right") { ok = dx > 6 && Math.abs(dy) < Math.max(cr.height, r.height) * 0.62; primary = dx; perp = Math.abs(dy); }
      else { ok = dx < -6 && Math.abs(dy) < Math.max(cr.height, r.height) * 0.62; primary = -dx; perp = Math.abs(dy); }
      if (!ok) continue;
      const overlap = dir === "up" || dir === "down" ? Math.abs(dx) <= Math.max(cr.width, r.width) * 0.55 : true;
      const score = primary + perp * (overlap ? 1.6 : 6.5);
      if (score < bestScore) {
        bestScore = score;
        best = el;
      }
    }
    if (best) select((best as HTMLElement).dataset.id || "", { kb: true, scroll: true, userNav: true });
  }, [select]);

  const recallHistory = useCallback(() => {
    if (!S.history.length) return;
    const q = S.history[0];
    S.query = q;
    S.typeFilter = "all";
    S.selectedId = null;
    S.expandedGroups = [];
    S.showMore = false;
    S.userNavigated = false;
    cancelLoading();
    bump();
    focusInput();
    requestAnimationFrame(() => {
      try { inputRef.current?.setSelectionRange(q.length, q.length); } catch { /* ignore */ }
    });
    showToast("Recalled last search · “" + q + "”", "clock", 1600);
  }, [S, bump, focusInput, showToast, cancelLoading]);

  const togglePreview = useCallback(() => {
    if (S.previewOpen) closePreviewRef.current();
    else openPreviewRef.current();
  }, [S]);

  const openPreview = useCallback(() => {
    if (S.composer || S.loading || S.mode === "clipboard" || S.mode === "actions") return;
    if (S.mode === "universal" && !S.query.trim()) return;
    const scroller = document.getElementById("body-scroll");
    const items = scroller ? Array.from(scroller.querySelectorAll<HTMLElement>(".sel-item")) : [];
    const hasCalc = S.mode === "universal" && !!S.res && !!S.res.calc;
    if (!items.length && !hasCalc) return;
    if (items.length && (!S.selectedId || !items.some((x) => x.dataset.id === S.selectedId))) S.selectedId = items[0].dataset.id || null;
    if (hasCalc && !S.selectedId) S.selectedId = S.res?.topHit?.id || "calc-result";
    clearPreviewClosing();
    S.previewOpen = true;
    S.showMore = false;
    S.userNavigated = true;
    bump();
    focusInput();
  }, [S, bump, focusInput, clearPreviewClosing]);
  const openPreviewRef = useRef(openPreview);
  openPreviewRef.current = openPreview;

  const closePreview = useCallback(() => {
    if (S.mode === "clipboard") {
      resetToHome();
      return;
    }
    if (S.previewOpen && motionAllowed(S.reduceMotion)) {
      const item = findRealItem(S.selectedId);
      const entry: PreviewEntry | null = item ? { type: "item", item } : null;
      if (entry) {
        const pc = previewClosingRef.current;
        if (pc.timer !== null) window.clearTimeout(pc.timer);
        S.previewClosing = entry;
        const timer = window.setTimeout(() => {
          previewClosingRef.current = { entry: null, timer: null };
          S.previewClosing = null;
          bump();
        }, 210);
        previewClosingRef.current = { entry, timer };
      }
    }
    S.previewOpen = false;
    S.showMore = false;
    bump();
    focusInput();
  }, [S, bump, focusInput, resetToHome]);
  const closePreviewRef = useRef(closePreview);
  closePreviewRef.current = closePreview;

  const enterMode = useCallback((mode: Mode) => {
    cancelLoading();
    closeMenu();
    clearPreviewClosing();
    S.mode = mode;
    S.query = "";
    S.typeFilter = "all";
    S.selectedId = null;
    S.showMore = false;
    S.expandedGroups = [];
    S.composer = null;
    S.loading = false;
    S.searching = false;
    S.realItems = [];
    realPendingRef.current = false;
    S.userNavigated = false;
    S.usingKeyboard = false;
    S.previewOpen = mode === "clipboard";
    if (S.quickLookOpen || S.quickKeysOpen) {
      S.quickLookOpen = false;
      S.quickKeysOpen = false;
      S.awaitingPanel = true;
      S.quickKeyCapture = null;
    }
    bump();
    focusInput();
  }, [S, cancelLoading, closeMenu, bump, focusInput, clearPreviewClosing]);

  const rowActionRef = useRef<(id: string) => void>(() => {});
  rowActionRef.current = (id: string) => runAction(id);

  const activateSelected = useCallback(() => {
    if (S.composer) {
      runComposer();
      return;
    }
    if (S.mode === "clipboard") {
      if (S.selectedId) copyClipboard(S.selectedId);
      return;
    }
    if (S.mode === "actions") {
      if (S.selectedId) runActionRef.current(S.selectedId);
      return;
    }
    if (!S.selectedId) {
      if (S.mode === "universal" && !S.query.trim()) {
        const first = SUGGESTED_ACTIONS[0];
        if (first) runActionRef.current(first.id);
      }
      return;
    }
    const item = findRealItem(S.selectedId);
    if (!item) return;
    openItemById(item.id);
  }, [S, runComposer, copyClipboard, openItemById]);

  const openRecent = useCallback((id: string) => {
    openItemById(id);
  }, [openItemById]);

  const openQuickLook = useCallback((id: string) => {
    const item = findRealItem(id);
    if (!canQuickLookItem(item)) return;
    closeMenu();
    cancelLoading();
    clearPreviewClosing();
    // Capture the selected card / row as the zoom origin for the Quick Look entrance.
    let origin: ZoomOrigin | null = null;
    const panelEl = document.getElementById("sift");
    if (panelEl && !S.reduceMotion && motionAllowed(S.reduceMotion)) {
      const srcEl =
        (document.querySelector<HTMLElement>("#preview-scroll .pv-hero") ||
          document.querySelector<HTMLElement>("#body-scroll .sel-item.is-selected") ||
          document.querySelector<HTMLElement>("#body-scroll .sel-item")) as HTMLElement | null;
      if (srcEl) {
        const sr = srcEl.getBoundingClientRect();
        const pr = panelEl.getBoundingClientRect();
        if (sr.width > 0 && pr.width > 0) {
          origin = {
            dx: sr.left + sr.width / 2 - (pr.left + pr.width / 2),
            dy: sr.top + sr.height / 2 - (pr.top + pr.height / 2),
            w: sr.width,
            h: sr.height,
          };
        }
      }
    }
    qlOriginRef.current = origin;
    setQuickLookOrigin(origin);
    qlEnteringRef.current = true;
    qlClosingRef.current = false;
    S.quickLookOpen = true;
    S.awaitingPanel = false;
    S.quickLookId = id;
    S.selectedId = id;
    S.previewOpen = false;
    S.showMore = false;
    S.quickLookPlaying = false;
    S.usingKeyboard = false;
    S.quickKeysOpen = false;
    S.quickKeyCapture = null;
    S.composer = null;
    const pe = panelRef.current;
    if (pe) {
      const from = readVisual(pe);
      dismissAnimRef.current?.cancel();
      dismissAnimRef.current = null;
      const behind = playPanelBehind(pe, S.reduceMotion, from);
      if (behind) dismissAnimRef.current = behind;
    }
    bump();
    blurInput();
    requestAnimationFrame(() => {
      const c = document.getElementById("ql-close");
      try { c?.focus({ preventScroll: true }); } catch { /* ignore */ }
    });
  }, [S, closeMenu, cancelLoading, bump, blurInput, clearPreviewClosing]);

  const closeQuickLook = useCallback((refocus = true) => {
    if (!S.quickLookOpen || qlClosingRef.current) return;
    const finish = () => {
      qlClosingRef.current = false;
      qlEnteringRef.current = false;
      S.quickLookOpen = false;
      S.quickLookId = null;
      S.quickLookPlaying = false;
      S.awaitingPanel = true;
      settlePendingRef.current = true;
      bump();
      window.setTimeout(() => {
        if (S.awaitingPanel) {
          S.awaitingPanel = false;
          if (settlePendingRef.current) {
            settlePendingRef.current = false;
            dismissAnimRef.current?.cancel();
            dismissAnimRef.current = null;
            const pel = panelRef.current;
            if (pel) {
              const a = playPanelSettle(pel, S.reduceMotion);
              if (a) dismissAnimRef.current = a;
            }
          }
          bump();
        }
      }, 420);
      if (refocus) requestAnimationFrame(() => focusInput());
    };
    const el = document.getElementById("quicklook") as HTMLElement | null;
    if (!el || !motionAllowed(S.reduceMotion)) {
      finish();
      return;
    }
    qlClosingRef.current = true;
    const from = readVisual(el);
    el.getAnimations().forEach((a) => a.cancel());
    el.classList.add("is-closing");
    playQuickLookOut(el, qlOriginRef.current, S.reduceMotion, finish, from);
  }, [S, bump, focusInput]);

  const qlQuickList = useCallback((): string[] => {
    const sc = document.getElementById("body-scroll");
    if (!sc) return [];
    return Array.from(sc.querySelectorAll<HTMLElement>(".sel-item"))
      .map((el) => el.dataset.id || "")
      .filter((id) => canQuickLookItem(findRealItem(id)));
  }, []);

  const qlStep = useCallback((dir: number) => {
    if (qlClosingRef.current) return;
    const list = qlQuickList();
    if (!list.length) return;
    let idx = list.indexOf(S.quickLookId || S.selectedId || "");
    if (idx < 0) idx = 0;
    const next = list[(idx + dir + list.length) % list.length];
    S.selectedId = next;
    S.quickLookId = next;
    S.quickLookPlaying = false;
    S.usingKeyboard = true;
    S.userNavigated = true;
    S.showMore = false;
    scrollNeededRef.current = true;
    bump();
    requestAnimationFrame(() => {
      const c = document.getElementById("ql-close");
      try { c?.focus({ preventScroll: true }); } catch { /* ignore */ }
    });
  }, [S, qlQuickList, bump]);

  const qlOpenCurrent = useCallback(() => {
    const id = S.quickLookId || S.selectedId;
    if (!id) return;
    const item = findRealItem(id);
    closeQuickLook(false);
    if (item) openItemById(id);
  }, [S, closeQuickLook, openItemById]);

  const toggleQLPlay = useCallback(() => {
    showToast("Media playback isn't available in Quick Look yet", "info", 1800);
  }, [showToast]);

  const openMenu = useCallback(() => {
    if (S.dismissed || S.quickKeysOpen || S.quickLookOpen) return;
    if (S.menuOpen) {
      closeMenu();
      return;
    }
    S.menuOpen = true;
    bump();
  }, [S, closeMenu, bump]);

  const setChip = useCallback((value: string) => {
    if (value === "") {
      S.query = "";
      bump();
      focusInput();
      return;
    }
    S.typeFilter = value;
    S.expandedGroups = [];
    S.selectedId = null;
    S.showMore = false;
    const isFacet = realMetaRef.current.facets.some((f) => f.id === value);
    if (isTauriRuntime() && S.query.trim() && (value === "all" || isFacet)) {
      requestRealSearchRef.current(S.query, value === "all" ? undefined : value);
    }
    bump();
    focusInput();
  }, [S, bump, focusInput]);

  const toggleGroup = useCallback((group: string) => {
    const i = S.expandedGroups.indexOf(group);
    if (i >= 0) S.expandedGroups.splice(i, 1);
    else S.expandedGroups.push(group);
    if (isTauriRuntime() && S.query.trim()) {
      const facet = realMetaRef.current.facets.some((f) => f.id === S.typeFilter) ? S.typeFilter : undefined;
      requestRealSearchRef.current(S.query, facet);
    }
    bump();
    focusInput();
  }, [S, bump, focusInput]);

  const setShowMore = useCallback((v: boolean) => {
    S.showMore = v;
    bump();
    requestAnimationFrame(() => {
      const sc = document.getElementById("preview-scroll");
      if (sc) sc.scrollTop = v ? sc.scrollHeight : 0;
    });
  }, [S, bump]);

  const filterPreviewSwitch = useCallback((id: string) => {
    const it = findRealItem(id);
    if (!it || !S.previewOpen) return;
    S.query = it.title.replace(/\.(pdf|png|fig|docx|mp4)$/i, "");
    S.selectedId = id;
    S.typeFilter = "all";
    S.expandedGroups = [];
    S.showMore = false;
    S.userNavigated = true;
    bump();
    focusInput();
  }, [S, bump, focusInput]);

  const startQuickKeyCapture = useCallback((actionId: string, context: QuickKeyCapture["context"]) => {
    if (!REAL_ACTION_MAP[actionId]) return;
    S.quickKeyCapture = { actionId, context, buffer: "" };
    bump();
  }, [S, bump]);

  const commitQuickKeyCapture = useCallback(() => {
    const cap = S.quickKeyCapture;
    if (!cap) return;
    const key = cap.buffer.trim().toLowerCase();
    const a = REAL_ACTION_MAP[cap.actionId];
    S.quickKeyCapture = null;
    if (!key) {
      bump();
      return;
    }
    for (const [id, k] of Object.entries(S.quickKeys)) {
      if (id !== cap.actionId && k === key) S.quickKeys[id] = "";
    }
    S.quickKeys[cap.actionId] = key;
    savePrefPartial("quickKeys", S.quickKeys);
    bump();
    showToast("Quick key “" + key + "” assigned to " + (a ? a.title : "action"), "command", 2400);
  }, [S, bump, showToast]);

  const cancelQuickKeyCapture = useCallback(() => {
    S.quickKeyCapture = null;
    bump();
  }, [S, bump]);

  const resetQuickKeys = useCallback(() => {
    S.quickKeys = { ...DEFAULT_QUICK_KEYS };
    S.quickKeyCapture = null;
    savePrefPartial("quickKeys", S.quickKeys);
    bump();
    showToast("Quick Keys reset to defaults", "refresh", 2000);
  }, [S, bump, showToast]);

  const closeQuickKeys = useCallback(() => {
    if (S.quickKeysOpen) {
      S.awaitingPanel = true;
      settlePendingRef.current = true;
    }
    S.quickKeysOpen = false;
    S.quickKeyCapture = null;
    bump();
    window.setTimeout(() => {
      if (S.awaitingPanel) {
        S.awaitingPanel = false;
        if (settlePendingRef.current) {
          settlePendingRef.current = false;
          dismissAnimRef.current?.cancel();
          dismissAnimRef.current = null;
          const pel = panelRef.current;
          if (pel) {
            const a = playPanelSettle(pel, S.reduceMotion);
            if (a) dismissAnimRef.current = a;
          }
        }
        bump();
      }
    }, 420);
    requestAnimationFrame(() => focusInput());
  }, [S, bump, focusInput]);

  const menuAction = useCallback((value: string) => {
    closeMenu();
    if (value === "home") { resetToHome(); return; }
    if (value === "apps" || value === "files" || value === "actions" || value === "clipboard") { enterMode(value); return; }
    if (value === "view-grid" || value === "view-list") {
      const v = value === "view-grid" ? "grid" : "list";
      if (S.mode === "apps") S.viewApps = v;
      else S.viewFiles = v;
      bump();
      focusInput();
      return;
    }
    if (value === "reset-qk") { resetQuickKeys(); return; }
    if (value === "clear-history") { clearClipboardHistory(); return; }
    if (value === "quickkeys") {
      S.quickKeysOpen = true;
      S.quickKeyCapture = null;
      S.menuOpen = false;
      S.composer = null;
      S.previewOpen = false;
      S.selectedId = null;
      S.mode = "universal";
      S.query = "";
      loadingCancelRef.current();
      const pe = panelRef.current;
      if (pe) {
        const from = readVisual(pe);
        dismissAnimRef.current?.cancel();
        dismissAnimRef.current = null;
        const behind = playPanelBehind(pe, S.reduceMotion, from);
        if (behind) dismissAnimRef.current = behind;
      }
      bump();
      blurInput();
      return;
    }
    if (value === "settings") { openSettings("sift"); return; }
    if (value === "settings-clipboard") { openSettings("clipboard"); return; }
  }, [S, closeMenu, resetToHome, enterMode, resetQuickKeys, clearClipboardHistory, openSettings, bump, focusInput, blurInput]);

  const loadingCancelRef = useRef(cancelLoading);
  loadingCancelRef.current = cancelLoading;

  const setRecipient = useCallback((name: string) => {
    if (!S.composer) return;
    S.composer.recipient = name;
    const tok = document.querySelector<HTMLElement>(".token-recipient");
    if (tok) {
      tok.textContent = name;
      tok.classList.remove("is-empty");
    }
    showToast("Recipient set to " + name, "contact", 1400);
    requestAnimationFrame(() => {
      const subj = document.querySelector<HTMLElement>('.token[data-field="subject"]');
      if (subj) subj.focus();
    });
  }, [S, showToast]);

  const editComposer = useCallback((field: "message" | "recipient" | "subject", value: string) => {
    if (!S.composer) return;
    S.composer[field] = value;
  }, [S]);

  const onQueryInput = useCallback((val: string) => {
    if (S.quickLookOpen || S.quickKeysOpen) return;
    if (S.composer) return;
    cancelLoading();
    S.query = val;
    S.selectedId = null;
    S.typeFilter = "all";
    S.expandedGroups = [];
    S.showMore = false;
    S.userNavigated = false;
    S.usingKeyboard = false;
    if (val.trim().toLowerCase() === "indexing") startLoadingSim(1800);
    const wantSearch = !!val.trim() && isTauriRuntime() && S.mode !== "actions" && S.mode !== "clipboard";
    S.searching = wantSearch;
    S.realItems = [];
    if (!val.trim()) {
      realQueryRef.current = "";
      realHitsForQueryRef.current = [];
      realMetaRef.current = { query: "", facets: [], sections: [], warnings: [] };
      realReqRef.current++;
      realPendingRef.current = false;
    }
    if (wantSearch) realPendingRef.current = true;
    bump();
    if (wantSearch) requestRealSearchRef.current(val);
  }, [S, cancelLoading, startLoadingSim, bump]);

  const requestRealSearch = useCallback((q: string, category?: string, opts?: { keepSelection?: boolean }) => {
    if (!isTauriRuntime()) return;
    const reqId = ++realReqRef.current;
    realQueryRef.current = q;
    realPendingRef.current = true;
    S.searching = true;
    const expand = S.expandedGroups.length > 0 || S.showMore || S.mode === "files";
    const cat = category || (S.mode === "apps" ? "application" : undefined);
    const options = expand || cat ? { ...(expand ? { limit: 60 } : {}), ...(cat ? { category: cat } : {}) } : undefined;
    ipc.searchPage(q, reqId, options)
      .then((resp: SearchResponse) => {
        if (reqId !== realReqRef.current || resp.cancelled) return;
        realPendingRef.current = false;
        S.searching = false;
        const items = resp.items || [];
        const real = items.filter((it) => !it.id.startsWith("placeholder."));
        realMetaRef.current = {
          query: q,
          facets: resp.facets || [],
          sections: resp.sections || [],
          topHitId: resp.topHitId,
          warnings: resp.warnings || [],
        };
        const hits = real.map(mapRealItem);
        realHitsForQueryRef.current = hits;
        S.realItems = hits.map((h) => h.item);
        for (const h of hits) realHitsMap.set(h.item.id, h);
        if (opts?.keepSelection && S.selectedId && !hits.some((h) => h.item.id === S.selectedId)) {
          S.selectedId = hits[0]?.item.id ?? null;
        }
        bump();
      })
      .catch(() => {
        if (reqId === realReqRef.current) {
          realPendingRef.current = false;
          S.searching = false;
          bump();
        }
      });
  }, [S, bump]);
  requestRealSearchRef.current = requestRealSearch;

  const dismissOverlay = useCallback(() => {
    if (dismissingRef.current) return;
    closeMenu();
    blurInput();
    const gen = ++dismissGenRef.current;
    const panelEl = panelRef.current;
    const modalEl = S.quickLookOpen ? document.getElementById("quicklook") : S.quickKeysOpen ? document.getElementById("quickkeys") : null;
    const targetEl = (modalEl || panelEl) as HTMLElement | null;
    const finalizeIdle = () => {
      if (gen !== dismissGenRef.current) return;
      dismissingRef.current = false;
      clearPreviewClosing();
      resetToIdleState();
      if (panelRef.current) {
        panelRef.current.style.opacity = "0";
        panelRef.current.style.transform = "";
      }
    };
    if (!isTauriRuntime() || !targetEl || !motionAllowed(S.reduceMotion)) {
      if (isTauriRuntime()) ipc.dismissOverlay().catch(() => {});
      finalizeIdle();
      return;
    }
    dismissingRef.current = true;
    const from = readVisual(targetEl);
    layoutAnimRef.current?.cancel();
    layoutAnimRef.current = null;
    layoutAnimTargetRef.current = null;
    pendingLayoutRef.current = null;
    layoutFollowGenRef.current++;
    dismissAnimRef.current?.cancel();
    dismissAnimRef.current = null;
    targetEl.getAnimations().forEach((a) => a.cancel());
    if (isTauriRuntime()) ipc.dismissOverlay().catch(() => {});
    const anim = playDismiss(targetEl, S.reduceMotion, finalizeIdle, from);
    if (anim) dismissAnimRef.current = anim;
    else finalizeIdle();
  }, [S, closeMenu, blurInput, cancelLoading, bump, clearPreviewClosing, resetToIdleState]);

  const captureKeyEvent = useCallback((e: KeyboardEvent): boolean => {
    const cap = S.quickKeyCapture;
    if (!cap) return false;
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      cancelQuickKeyCapture();
      return true;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      e.stopPropagation();
      commitQuickKeyCapture();
      return true;
    }
    if (e.key === "Backspace") {
      e.preventDefault();
      e.stopPropagation();
      if (cap.buffer.length) {
        cap.buffer = cap.buffer.slice(0, -1);
        bump();
      }
      return true;
    }
    if (/^[a-z0-9]$/i.test(e.key) && !e.ctrlKey && !e.metaKey && !e.altKey) {
      e.preventDefault();
      e.stopPropagation();
      if (cap.buffer.length < 3) {
        cap.buffer = (cap.buffer + e.key.toLowerCase()).slice(0, 3);
        bump();
      }
      return true;
    }
    if (["Tab", "Shift", "Control", "Alt", "Meta", "CapsLock", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"].includes(e.key)) {
      e.preventDefault();
      e.stopPropagation();
      return true;
    }
    return false;
  }, [S, bump, cancelQuickKeyCapture, commitQuickKeyCapture]);

  const revealSelected = useCallback(() => {
    const id = S.selectedId;
    const hit = id ? realHitsMap.get(id) : undefined;
    if (hit) {
      const reveal = hit.actions.find((a) => /reveal|explorer/i.test(a.id + " " + a.title));
      if (reveal) {
        performBackendAction(hit.item.id, reveal.id, reveal.title);
        return;
      }
    }
    showToast("Nothing to reveal for this result", "info", 1600);
  }, [S, performBackendAction, showToast]);

  const handleGlobalKey = useCallback((e: KeyboardEvent) => {
    if (e.isComposing) return;
    if (stockEditor) {
      if (e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        closeStockEditor();
      }
      return;
    }
    if (S.quickKeyCapture) {
      if (captureKeyEvent(e)) return;
    }
    const tgt = e.target as HTMLElement | null;
    const closest = (sel: string): HTMLElement | null => (tgt && tgt.closest ? (tgt.closest(sel) as HTMLElement | null) : null);

    if (S.composer) {
      if (e.key === "Escape") {
        e.preventDefault();
        closeComposer();
        return;
      }
      if (e.key === "Enter" && !e.shiftKey && (closest(".token") || !closest("button"))) {
        e.preventDefault();
        runComposer();
        return;
      }
      return;
    }

    if (S.quickLookOpen) {
      if (qlClosingRef.current) {
        if (e.key === "Escape" || e.code === "Space" || e.key === " ") e.preventDefault();
        return;
      }
      if (e.key === "Escape" || e.code === "Space" || e.key === " ") {
        e.preventDefault();
        closeQuickLook();
        return;
      }
      if (e.key === "ArrowRight" || e.key === "ArrowDown") {
        e.preventDefault();
        qlStep(1);
        return;
      }
      if (e.key === "ArrowLeft" || e.key === "ArrowUp") {
        e.preventDefault();
        qlStep(-1);
        return;
      }
      if (e.key === "Enter") {
        e.preventDefault();
        qlOpenCurrent();
        return;
      }
      if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey && !closest("button")) {
        e.preventDefault();
        closeQuickLook(false);
        S.query += e.key;
        bump();
        requestAnimationFrame(() => {
          focusInput();
          try { inputRef.current?.setSelectionRange(S.query.length, S.query.length); } catch { /* ignore */ }
        });
      }
      return;
    }

    if (S.quickKeysOpen) {
      if (e.key === "Escape") {
        e.preventDefault();
        closeQuickKeys();
      }
      return;
    }

    const isButton = !!closest("button, a, input, select, textarea, [contenteditable=\"true\"]");

    if (S.menuOpen && e.key === "Escape") {
      e.preventDefault();
      closeMenu();
      return;
    }

    if (e.altKey && (e.code === "Space" || e.key === " ")) {
      e.preventDefault();
      if (!S.dismissed) focusInput();
      return;
    }

    if (e.altKey && (e.key === "p" || e.key === "P")) {
      e.preventDefault();
      let id = S.selectedId;
      if (!canQuickLookItem(findRealItem(id))) {
        const first = Array.from(document.querySelectorAll<HTMLElement>("#body-scroll .sel-item")).find((el) => canQuickLookItem(findRealItem(el.dataset.id)));
        if (first) id = first.dataset.id || null;
      }
      if (canQuickLookItem(findRealItem(id))) {
        S.selectedId = id;
        openQuickLook(id || "");
      }
      return;
    }

    const ctrl = e.ctrlKey || e.metaKey;
    if (ctrl && ["1", "2", "3", "4"].includes(e.key)) {
      e.preventDefault();
      enterMode((["apps", "files", "actions", "clipboard"] as Mode[])[Number(e.key) - 1]);
      return;
    }
    if (ctrl && e.key === ",") {
      e.preventDefault();
      openSettings("sift");
      return;
    }
    if (ctrl && (e.key === "b" || e.key === "B")) {
      e.preventDefault();
      const q = S.query.trim();
      if (q) showToast("Searching the web for “" + q + "” in Microsoft Edge", "globe");
      return;
    }

    if (isButton && tgt !== inputRef.current && (e.key === " " || e.key === "Enter")) return;

    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const scroller = document.getElementById("body-scroll");
      const hasSel = !!(scroller && scroller.querySelector(".sel-item.is-selected"));
      if (e.key === "ArrowUp" && S.mode === "universal" && !S.query.trim() && !hasSel) {
        recallHistory();
        return;
      }
      navigate(e.key === "ArrowDown" ? "down" : "up");
      return;
    }
    if (e.key === "ArrowRight") {
      const gridMode = (S.mode === "apps" || S.mode === "files") && !S.previewOpen;
      if (gridMode) {
        e.preventDefault();
        navigate("right");
        return;
      }
      if (!S.previewOpen && previewButtonVisible(S)) {
        e.preventDefault();
        openPreview();
        return;
      }
      if ((S.mode === "apps" || S.mode === "files") && S.previewOpen) {
        e.preventDefault();
      }
      return;
    }
    if (e.key === "ArrowLeft") {
      if (S.previewOpen) {
        e.preventDefault();
        closePreview();
        return;
      }
      if (S.mode === "apps" || S.mode === "files") {
        e.preventDefault();
        navigate("left");
      }
      return;
    }
    if (e.key === "Escape") {
      e.preventDefault();
      if (S.menuOpen) { closeMenu(); return; }
      if (S.previewOpen) { closePreview(); return; }
      if (S.mode !== "universal" || S.query.trim() !== "" || S.typeFilter !== "all") { resetToHome(); return; }
      dismissOverlay();
      return;
    }
    if (e.key === "Tab") {
      if (previewButtonVisible(S)) {
        e.preventDefault();
        togglePreview();
      }
      return;
    }
    if (e.key === " " || e.code === "Space") {
      if (document.activeElement === inputRef.current && !S.userNavigated) return;
      if (S.userNavigated) {
        e.preventDefault();
        if (canQuickLookSelected(S)) openQuickLook(S.selectedId || "");
        return;
      }
      if (document.activeElement !== inputRef.current) {
        e.preventDefault();
        focusInput();
      }
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      if (ctrl) {
        revealSelected();
        return;
      }
      if (S.mode === "universal" && S.res && S.res.calc && !S.previewOpen) {
        copyCalc();
        return;
      }
      activateSelected();
      return;
    }
    if (e.key === "Backspace" && S.query === "" && (S.mode === "apps" || S.mode === "files" || S.mode === "actions")) {
      e.preventDefault();
      enterMode("universal");
      return;
    }
    if (e.key === "Delete" && S.mode === "clipboard" && S.selectedId) {
      e.preventDefault();
      deleteClipboard(S.selectedId);
      return;
    }
    if (e.key.length === 1 && !ctrl && !e.altKey && document.activeElement !== inputRef.current && !closest("input, textarea, [contenteditable=\"true\"]")) {
      focusInput();
    }
  }, [S, stockEditor, closeStockEditor, captureKeyEvent, closeComposer, runComposer, closeQuickLook, qlStep, qlOpenCurrent, closeQuickKeys, closeMenu, focusInput, openQuickLook, enterMode, openSettings, showToast, navigate, recallHistory, openPreview, closePreview, resetToHome, dismissOverlay, togglePreview, revealSelected, copyCalc, activateSelected, deleteClipboard, bump]);
  const keyHandlerRef = useRef(handleGlobalKey);
  keyHandlerRef.current = handleGlobalKey;

  const [layout, setLayout] = useState<{ shell: [number, number, number, number]; dockX: number | null; dockY: number | null } | null>(null);
  const TAURI = isTauriRuntime();

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => keyHandlerRef.current(e);
    window.addEventListener("keydown", onKey);
    const onPointer = (e: PointerEvent) => {
      const t = e.target as HTMLElement | null;
      if (S.menuOpen && t && !t.closest("#pop-menu") && !t.closest("#menu-btn")) closeMenu();
    };
    document.addEventListener("pointerdown", onPointer, true);
    const onCtx = (e: MouseEvent) => {
      const t = e.target as HTMLElement | null;
      if (t && t.closest(".spot-root")) e.preventDefault();
    };
    document.addEventListener("contextmenu", onCtx);
    const onScroll = () => {
      scheduleScrollFades();
      syncLensRef.current?.();
    };
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onScroll);
    return () => {
      window.removeEventListener("keydown", onKey);
      document.removeEventListener("pointerdown", onPointer, true);
      document.removeEventListener("contextmenu", onCtx);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onScroll);
    };
  }, [S, closeMenu]);

  useEffect(() => {
    if (!TAURI) return;
    let disposed = false;
    const unlists: Array<() => void> = [];
    const add = (p: Promise<() => void>) => {
      p.then((u) => {
        if (disposed) u();
        else unlists.push(u);
      }).catch(() => {});
    };

    let lastRecentFetch = 0;
    const refreshRecent = (force = false) => {
      const now = Date.now();
      if (!force && now - lastRecentFetch < 2500) return;
      lastRecentFetch = now;
      ipc.getRecentItems(6).then((items) => {
        if (disposed) return;
        const mapped = (items || []).filter((it) => !it.id.startsWith("placeholder.")).map((raw) => {
          const hit = mapRealItem(raw);
          realHitsMap.set(hit.item.id, hit);
          return hit.item;
        });
        S.recentReal = mapped;
        bump();
      }).catch(() => {});
    };
    refreshRecent(true);
    add(events.onSummoned(() => {
      cancelLoading();
      S.toneLight = null;
      const resuming = dismissingRef.current;
      dismissGenRef.current++;
      dismissingRef.current = false;
      qlClosingRef.current = false;
      qlEnteringRef.current = false;
      S.mode = "universal";
      S.query = "";
      S.typeFilter = "all";
      S.selectedId = null;
      S.previewOpen = false;
      S.previewClosing = null;
      S.showMore = false;
      S.expandedGroups = [];
      S.composer = null;
      S.loading = false;
      S.loadingPct = 0;
      S.userNavigated = false;
      S.usingKeyboard = false;
      S.quickLookOpen = false;
      S.quickLookId = null;
      S.quickLookPlaying = false;
      S.quickKeysOpen = false;
      S.awaitingPanel = false;
      S.quickKeyCapture = null;
      S.menuOpen = false;
      S.dismissed = false;
      setStockEditor(null);
      lastLensRef.current = "";
      glideRef.current?.reset();
      lastSelectionRef.current = null;
      prevModalRef.current = false;
      settlePendingRef.current = false;
      if (previewClosingRef.current.timer !== null) window.clearTimeout(previewClosingRef.current.timer);
      previewClosingRef.current = { entry: null, timer: null };
      const el = panelRef.current;
      const from = el ? readVisual(el) : null;
      if (el) el.getAnimations().forEach((a) => a.cancel());
      dismissAnimRef.current = null;
      layoutAnimRef.current = null;
      layoutAnimTargetRef.current = null;
      pendingLayoutRef.current = null;
      layoutFollowGenRef.current++;
      setSummonSeq((n) => n + 1);
      bump();
      // Start the summon spring synchronously in the event handler so the first painted frame of
      // the newly shown window is already the animation's first frame (no full-opacity flash).
      const anim = playSummon(el, S.reduceMotion, resuming ? from : null, resuming);
      if (anim) dismissAnimRef.current = anim;
      requestAnimationFrame(() => focusInput());
      // Refresh recents after the summon settles so a late IPC response cannot resize the panel
      // mid-animation; recents are also refreshed while hidden on dismiss.
      window.setTimeout(() => refreshRecent(true), 520);
    }));

    add(events.onDismissed(() => {
      if (dismissingRef.current) return;
      const gen = ++dismissGenRef.current;
      const modalEl = S.quickLookOpen ? document.getElementById("quicklook") : S.quickKeysOpen ? document.getElementById("quickkeys") : null;
      const targetEl = (modalEl || panelRef.current) as HTMLElement | null;
      blurInput();
      const from = targetEl ? readVisual(targetEl) : null;
      layoutAnimRef.current?.cancel();
      layoutAnimRef.current = null;
      layoutAnimTargetRef.current = null;
      pendingLayoutRef.current = null;
      layoutFollowGenRef.current++;
      dismissAnimRef.current?.cancel();
      dismissAnimRef.current = null;
      if (targetEl) targetEl.getAnimations().forEach((a) => a.cancel());
      const done = () => {
        if (gen !== dismissGenRef.current) return;
        dismissingRef.current = false;
        resetToIdleState();
        if (panelRef.current) {
          panelRef.current.style.opacity = "0";
          panelRef.current.style.transform = "";
        }
        refreshRecent(true);
      };
      if (!targetEl || !motionAllowed(S.reduceMotion)) {
        done();
        return;
      }
      dismissingRef.current = true;
      const anim = playDismiss(targetEl, S.reduceMotion, done, from);
      if (anim) dismissAnimRef.current = anim;
      else done();
    }));

    add(events.onLayout((p: LayoutPayload) => {
      const modalNow = S.quickLookOpen || S.quickKeysOpen;
      if (p.phase === "start" && p.from && p.animate && !S.reduceMotion && !modalNow) {
        // Capture the visual rect before React applies the new target geometry, so the WAAPI morph
        // starts from what is actually on screen (matching the native glass shape frame for frame).
        const curEl = document.getElementById("sift");
        // Use the untransformed layout box (offset*), so a running summon/dismiss transform on the
        // shell does not leak into the geometry morph: native animates its base shape separately
        // from the presentation scale/translate.
        const curW = curEl ? curEl.offsetWidth : 0;
        const curH = curEl ? curEl.offsetHeight : 0;
        const from: Rect4 = curEl && curW > 0 && curH > 0
          ? [curEl.offsetLeft, curEl.offsetTop, curW, curH]
          : (p.from as Rect4);
        pendingLayoutRef.current = { from, to: p.shell as Rect4, target: "sift" };
        setLayout({ shell: p.shell, dockX: p.dockX, dockY: p.dockY });
        return;
      }
      const finishModal = S.awaitingPanel && p.phase === "final" && !modalNow;
      const finalizingRunning = p.phase === "final" && !pendingLayoutRef.current && !modalNow && layoutAnimRef.current && layoutAnimTargetRef.current && Math.abs(layoutAnimTargetRef.current[0] - p.shell[0]) < 0.75 && Math.abs(layoutAnimTargetRef.current[1] - p.shell[1]) < 0.75 && Math.abs(layoutAnimTargetRef.current[2] - p.shell[2]) < 0.75 && Math.abs(layoutAnimTargetRef.current[3] - p.shell[3]) < 0.75;
      if (!finalizingRunning) {
        layoutAnimRef.current?.cancel();
        layoutAnimRef.current = null;
        layoutAnimTargetRef.current = null;
        layoutFollowGenRef.current++;
        pendingLayoutRef.current = null;
      }
      layoutRef.current = { shell: p.shell, dockX: p.dockX, dockY: p.dockY };
      setLayout({ shell: p.shell, dockX: p.dockX, dockY: p.dockY });
      if (finishModal) {
        S.awaitingPanel = false;
        if (settlePendingRef.current) {
          settlePendingRef.current = false;
          dismissAnimRef.current?.cancel();
          dismissAnimRef.current = null;
          const el = panelRef.current;
          if (el) {
            const anim = playPanelSettle(el, S.reduceMotion);
            if (anim) dismissAnimRef.current = anim;
          }
        }
        bump();
      }
    }));

    add(events.onGlass((p) => {
      const prev = S.glassMode;
      S.glassMode = p.mode;
      if (p.luma !== null && p.luma !== undefined) {
        if (S.adaptiveTone) {
          // Hysteresis on the backdrop mean luma. Light glass needs a genuinely bright
          // backdrop (live desktops mix dark wallpaper with bright windows; the mean can sit
          // in the middle while half the panel is dark, so the light threshold is raised and
          // the first sample picks polarity directly). Dark glass stays legible over both.
          const TO_DARK = 0.50;
          const TO_LIGHT = 0.66;
          let eff = S.effectiveTheme;
          if (S.toneLight === null) eff = p.luma > TO_LIGHT ? "light" : "dark";
          else if (eff === "light" && p.luma < TO_DARK) eff = "dark";
          else if (eff === "dark" && p.luma > TO_LIGHT) eff = "light";
          S.toneLight = eff === "light";
          if (eff !== S.effectiveTheme) {
            S.effectiveTheme = eff;
            S.theme = eff;
            ipc.setGlassDark(eff === "dark").catch(() => {});
            lastLensRef.current = "";
          }
        }
      }
      if (prev !== p.mode) lastLensRef.current = "";
      bump();
    }));

    add(events.onConfigChanged((cfg: AppConfig) => {
      configRef.current = cfg;
      S.reducedTransparency = cfg.appearance.reduceTransparency;
      if (!S.adaptiveTone) {
        const dark = initialConfigThemeDark(cfg);
        S.effectiveTheme = dark ? "dark" : "light";
        S.theme = S.effectiveTheme;
        ipc.setGlassDark(dark).catch(() => {});
      }
      bump();
    }));

    add(events.onIndexStatus((status) => {
      S.indexStatus = status;
      if (status.state === "ready" || status.indexedDocuments > 0) refreshRecent();
      bump();
    }));

    ipc.getIndexStatus().then((status) => {
      if (disposed) return;
      S.indexStatus = status;
      bump();
    }).catch(() => {});

    ipc.getSearchHistory(8).then((hist) => {
      if (disposed || !hist || !hist.length) return;
      const merged: string[] = [];
      for (const q of [...hist, ...S.history]) {
        const t = String(q || "").trim();
        if (t && !merged.some((x) => x.toLowerCase() === t.toLowerCase())) merged.push(t);
      }
      S.history = merged.slice(0, 8);
      bump();
    }).catch(() => {});

    ipc.getConfig().then((cfg) => {
      configRef.current = cfg;
      S.reducedTransparency = cfg.appearance.reduceTransparency;
      if (!S.adaptiveTone) {
        const dark = initialConfigThemeDark(cfg);
        S.effectiveTheme = dark ? "dark" : "light";
        S.theme = S.effectiveTheme;
      }
      if (cfg.appearance.glassIntensity >= 0 && cfg.appearance.glassIntensity < 0.36 && S.look.frost === MATERIAL_LOOKS.clear.frost) {
        // keep user's look
      }
      ipc.setGlassLook(S.look).catch(() => {});
      bump();
    }).catch(() => {});

    return () => {
      disposed = true;
      unlists.forEach((u) => u());
    };
  }, [S, TAURI, bump, cancelLoading, focusInput, resetToIdleState]);

  useEffect(() => {
    if (!TAURI) return;
    const el = panelRef.current;
    if (el) el.style.opacity = "0";
  }, [TAURI]);

  useEffect(() => {
    if (!TAURI) return;
    ipc.reportMotion(S.reduceMotion).catch(() => {});
  }, [TAURI, S.reduceMotion]);

  useEffect(() => {
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === "sift.ui.reducedTransparency") {
        S.reducedTransparency = storedReducedTransparency();
        lastLensRef.current = "";
        bump();
        return;
      }
      if (ev.key === "sift.ui.theme") {
        if (!S.adaptiveTone) {
          const dark = initialConfigThemeDark(configRef.current);
          S.effectiveTheme = dark ? "dark" : "light";
          S.theme = S.effectiveTheme;
          if (TAURI) ipc.setGlassDark(dark).catch(() => {});
        }
        bump();
        return;
      }
      const p = loadPrefs();
      S.material = p.material;
      S.look = p.look;
      S.adaptiveTone = p.adaptiveTone;
      S.toneLight = null;
      S.quickKeys = p.quickKeys;
      S.toggles = p.toggles;
      S.clipboard = p.clipboard;
      S.currentClipboardId = p.currentClipboardId;
      S.clipboardRetention = p.clipboardRetention;
      S.clipboardBackup = p.clipboardBackup;
      S.disabledCategories = p.disabledCategories;
      S.reduceMotion = p.reduceMotion === null ? prefersReducedMotion() : p.reduceMotion;
      S.highContrast = p.highContrast;
      if (!S.adaptiveTone) {
        const dark = initialConfigThemeDark(configRef.current);
        S.effectiveTheme = dark ? "dark" : "light";
        S.theme = S.effectiveTheme;
        if (TAURI) ipc.setGlassDark(dark).catch(() => {});
      }
      if (TAURI) ipc.setGlassLook(S.look).catch(() => {});
      lastLensRef.current = "";
      bump();
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, [S, TAURI, bump]);

  const computeRes = () => {
    if (S.mode !== "universal") return null;
    if (S.loading) return null;
    const raw = S.query.trim();
    if (!raw || S.composer) return null;
    const qLower = raw.toLowerCase();
    const quickEntry = Object.entries(S.quickKeys).find(([, k]) => k && k.toLowerCase() === qLower);
    if (quickEntry) {
      const action = REAL_ACTION_MAP[quickEntry[0]];
      if (action) {
        const hit = quickKeyHit(action);
        realHitsMap.set(hit.item.id, hit);
        return buildQuickKeyResults(raw, action, hit);
      }
    }
    if (!isTauriRuntime()) return emptyUniversalResults(raw);
    if (realQueryRef.current === raw) {
      const hits = realHitsForQueryRef.current.filter((h) => !S.disabledCategories.includes(h.item.group));
      return buildRealResults(raw, hits, realMetaRef.current);
    }
    return emptyUniversalResults(raw);
  };
  S.res = computeRes();

  useLayoutEffect(() => {
    const scroller = document.getElementById("body-scroll");
    let changed = false;
    const items = scroller ? Array.from(scroller.querySelectorAll<HTMLElement>(".sel-item")) : [];
    if (!items.length) {
      const want = S.mode === "universal" && S.res && S.res.calc && S.query.trim() ? "calc-result" : null;
      if (S.selectedId !== want) {
        S.selectedId = want;
        changed = true;
      }
    } else if (!items.some((x) => x.dataset.id === S.selectedId)) {
      const wantsAuto = S.mode === "actions" || S.mode === "clipboard" || S.previewOpen || (S.query.trim() !== "" && S.mode !== "universal") || (S.mode === "universal" && S.query.trim() !== "");
      const pick = wantsAuto ? items[0].dataset.id || null : null;
      if (S.selectedId !== pick) {
        S.selectedId = pick;
        changed = true;
      }
    }
    if (changed) {
      bump();
      return;
    }

    const input = inputRef.current;
    const measure = measureRef.current;
    if (input && measure) {
      if (S.query && !S.composer) {
        const tw = measure.getBoundingClientRect().width || 0;
        const panelW = panelRef.current?.offsetWidth || 680;
        const avail = Math.max(120, Math.min(560, panelW - 250));
        input.style.width = Math.min(tw + 3, avail) + "px";
        input.style.flex = "0 0 auto";
      } else {
        input.style.width = "";
        input.style.flex = "";
      }
    }

    let reportKey = "";
    let dims = { width: 680, height: 473, dock: false };
    if (S.quickLookOpen) {
      dims = { width: 820, height: 642, dock: false };
      reportKey = "ql";
    } else if (S.quickKeysOpen) {
      const rows = quickKeysShownActions(S).length;
      const h = clamp(128 + rows * 51 + 58, 300, 640);
      dims = { width: 524, height: h, dock: false };
      reportKey = "qk:" + h;
    } else {
      const hasPrev = hasPreviewNow(S);
      const chips = getChips(S);
      let bodyH = 300;
      if (scroller) {
        if (hasPrev) {
          scroller.style.height = "100%";
          scroller.style.maxHeight = "none";
          bodyH = 544;
        } else {
          scroller.style.height = "auto";
          scroller.style.maxHeight = "none";
          const natural = scroller.scrollHeight;
          bodyH = S.mode === "actions" ? Math.max(natural, 260) : clamp(natural, 150, 544);
          scroller.style.height = bodyH + "px";
        }
      }
      const w = panelWidthFor(S, hasPrev);
      const h = 68 + (chips.length ? 46 : 0) + bodyH + 40;
      const isHome = isHomeState(S);
      dims = { width: w, height: h, dock: isHome && S.toggles.showModes };
      reportKey = w + "x" + h + "x" + (dims.dock ? 1 : 0);
    }
    const modalNow = S.quickLookOpen || S.quickKeysOpen;
    const modalChanged = modalNow !== prevModalRef.current;
    const searchPending = TAURI && S.mode === "universal" && !S.composer && !!S.query.trim() && realPendingRef.current;
    if (reportKey !== lastReportRef.current && !searchPending) {
      lastReportRef.current = reportKey;
      if (TAURI) {
        // Modal surfaces (Quick Look / Quick Keys) snap their native shape and run their own
        // zoom/sheet entrance; normal panel resizes morph on the spring-soft curve. The `home`
        // flag lets native keep the resting home panel size across dismissals so the next summon
        // opens at the real size instead of morphing from the compact bar.
        ipc.reportPanelSize({ width: dims.width, height: dims.height, dock: dims.dock, animate: !modalNow && !modalChanged, home: isHomeState(S) && !modalNow }).catch(() => {});
      } else {
        const vw = window.innerWidth;
        const left = Math.max(28, Math.round((vw - dims.width) / 2));
        const top = 40;
        fallbackRef.current = { left, top, width: dims.width, height: dims.height, dockLeft: left + dims.width + 14, dockTop: top };
        setTick((t) => t + 1);
      }
    }
    if (modalChanged && !modalNow) {
      // Wait for the native snap layout event (home geometry) before settling the panel back in;
      // playing the settle here would animate the panel at the modal's old geometry.
      settlePendingRef.current = true;
    }
    prevModalRef.current = modalNow;

    let active: HTMLElement | null = null;
    if (scroller) {
      active = scroller.querySelector<HTMLElement>(".sel-item.is-selected");
      const glide = scroller.querySelector<HTMLElement>(".selection-glide");
      if (glide) {
        const kbd = S.usingKeyboard && !!active;
        glide.classList.toggle("is-kbd", kbd);
        const gc = glideRef.current;
        if (gc) {
          if (active) {
            const id = active.dataset.id || "?";
            const selChanged = lastSelectionRef.current !== id;
            lastSelectionRef.current = id;
            gc.setTarget(glide, [active.offsetLeft, active.offsetTop, active.offsetWidth, active.offsetHeight], {
              key: id,
              animate: motionAllowed(S.reduceMotion),
              selectionChanged: selChanged,
            });
          } else {
            lastSelectionRef.current = null;
            gc.vanish(motionAllowed(S.reduceMotion));
          }
        }
      }
      if (active && scrollNeededRef.current) {
        const top = active.offsetTop;
        const bottom = top + active.offsetHeight;
        const vt = scroller.scrollTop;
        const vb = vt + scroller.clientHeight;
        if (top < vt + 6) scroller.scrollTop = Math.max(0, top - 6);
        else if (bottom > vb - 6) scroller.scrollTop = bottom - scroller.clientHeight + 6;
      }
    }
    scrollNeededRef.current = false;

    // Native HyperGlass clear lens: recomputed from the final layout so the spring slides to the
    // settled row; scroll / layout-morph frames call the same sync while geometry moves.
    const syncLens = () => {
      if (!TAURI) return;
      const sc = document.getElementById("body-scroll");
      const act = sc ? sc.querySelector<HTMLElement>(".sel-item.is-selected") : null;
      const lensOn = S.glassMode === "rf-glass" && !S.reducedTransparency && !S.highContrast && !!act && !!sc && !S.quickLookOpen && !S.quickKeysOpen;
      if (!lensOn || !act || !sc) {
        if (lastLensRef.current !== "null") {
          lastLensRef.current = "null";
          ipc.setGlassLens(null, true).catch(() => {});
        }
        return;
      }
      const dpr = window.devicePixelRatio || 1;
      const r = act.getBoundingClientRect();
      const sr = sc.getBoundingClientRect();
      const key = hashId(act.dataset.id || "");
      const rect: [number, number, number, number] = [r.left * dpr, r.top * dpr, r.width * dpr, r.height * dpr];
      const clip: [number, number, number, number] = [sr.left * dpr, sr.top * dpr, sr.width * dpr, sr.height * dpr];
      const sig = key + "|" + rect.join(",") + "|" + clip.join(",");
      if (sig !== lastLensRef.current) {
        lastLensRef.current = sig;
        ipc.setGlassLens({ key, rect, clip, radius: 14 * dpr }, true).catch(() => {});
      }
    };
    syncLensRef.current = syncLens;
    syncLens();
    updateScrollFades();

    // Start the pending native-synced panel morph now that the page is at its final rect: the
    // animation begins from the visual rect currently on screen (so an interrupted morph continues
    // smoothly from where it is) and starts before paint, so there is no one-frame flash.
    const pending = pendingLayoutRef.current;
    if (pending) {
      pendingLayoutRef.current = null;
      const el = document.getElementById(pending.target);
      const from: Rect4 = pending.from;
      layoutAnimRef.current?.cancel();
      layoutAnimRef.current = null;
      const anim = playLayoutMorph(el, from, pending.to, S.reduceMotion);
      layoutAnimRef.current = anim;
      layoutAnimTargetRef.current = pending.to;
      if (anim) {
        anim.finished.then(() => {
          if (layoutAnimRef.current === anim) {
            layoutAnimRef.current = null;
            layoutAnimTargetRef.current = null;
          }
        }).catch(() => {});
      }
      const followGen = ++layoutFollowGenRef.current;
      const until = performance.now() + MOTION.dur.panel + 50;
      const follow = () => {
        if (followGen !== layoutFollowGenRef.current) return;
        syncLensRef.current?.();
        scheduleScrollFades();
        if (performance.now() < until) requestAnimationFrame(follow);
      };
      requestAnimationFrame(follow);
    }
  });

  const ops: OverlayOps = {
    state: S,
    showToast,
    itemFor: findRealItem,
    runItemAction,
    runAction,
    runComposer,
    openItemById,
    openRecent,
    select,
    navigate,
    enterMode,
    goHome: resetToHome,
    togglePreview,
    openPreview,
    closePreview,
    setShowMore,
    openQuickLook,
    closeQuickLook,
    qlStep,
    qlOpenCurrent,
    toggleQLPlay,
    copyCalc,
    copyExpr,
    copyClipboard,
    deleteClipboard,
    clearClipboardHistory,
    undoClearClipboard,
    pvRunAction,
    closeComposer,
    setRecipient,
    editComposer,
    setChip,
    toggleGroup,
    openMenu,
    closeMenu,
    menuAction,
    startQuickKeyCapture,
    closeQuickKeys,
    resetQuickKeys,
    openSettings,
    filterPreviewSwitch,
    setTypeFilter: setChip,
  };

  const res = S.res;
  const hasPrev = hasPreviewNow(S);
  const showPrevBtn = previewButtonVisible(S);
  const modeGlyph = S.composer ? "mail" : S.mode === "apps" ? "apps" : S.mode === "files" ? "files" : S.mode === "actions" ? "actions" : S.mode === "clipboard" ? "clipboard" : "search";
  const hasQuery = S.query.length > 0 || !!S.composer;
  const showHint = S.mode === "universal" && !S.composer && !!S.query.trim() && !S.loading && !!res && !!res.hint && showPrevBtn;
  const hintFallbackGlyph: Record<string, string> = { file: "doc", image: "image", folder: "files", contact: "contact", event: "calendar", setting: "gear", action: "actions", wiki: "wiki", web: "globe", dict: "wiki", app: "apps" };

  const shell = layout?.shell ?? null;
  const shellStyle: React.CSSProperties = shell
    ? { left: shell[0], top: shell[1], width: shell[2], height: shell[3] }
    : TAURI
      ? { left: 28, top: 28, width: 680, height: 473 }
      : { left: fallbackRef.current.left, top: fallbackRef.current.top, width: fallbackRef.current.width, height: fallbackRef.current.height };

  const previewEntry = S.mode === "clipboard"
    ? (() => {
        const clip = S.clipboard.find((c) => c.id === S.selectedId);
        return clip ? ({ type: "clipboard" as const, clip }) : null;
      })()
    : (() => {
        const item = findRealItem(S.selectedId);
        return item ? ({ type: "item" as const, item }) : null;
      })();

  const hintJSX = showHint && res && res.hint ? (
    res.hint.type === "calc" ? (
      <span className="query-hint is-calc">{res.calc?.formatted.includes("=") ? res.calc?.formatted : `= ${res.calc?.formatted}`}</span>
    ) : res.hint.type === "app" && res.hint.appId ? (
      <span className="query-hint">{res.hint.item ? <ItemIcon item={res.hint.item} size={17} /> : <AppIcon id={res.hint.appId} size={17} />}<span className="qh-text">{res.hint.label}</span></span>
    ) : (
      <span className="query-hint">
        <Glyph name={res.hint.glyph || hintFallbackGlyph[res.hint.type] || "search"} size={15} />
        <span className="qh-text">{res.hint.label}</span>
      </span>
    )
  ) : null;

  const skIdx = S.indexStatus;
  const pendingSearch = TAURI && S.mode === "universal" && !!S.query.trim() && S.searching && !(res && res.topHit);
  const skeleton = (
    <Scroll hideGlide>
      <div className="loading-banner">
        <span className="spinner" />
        <span>
          {S.loading
            ? `Indexing files and apps… ${Math.round(S.loadingPct || 8)}%${skIdx ? ` · ${skIdx.indexedDocuments.toLocaleString()} items indexed` : ""}`
            : "Searching this PC…"}
        </span>
      </div>
      <div className="skeleton-list">
        <div className="sk-group-label" />
        {[0, 1, 2].map((i) => (
          <div className="sk-row" key={"a" + i}>
            <div className="sk-icon" />
            <div style={{ flex: 1 }}><div className="sk-line sk-title" /><div className="sk-line sk-sub" /></div>
          </div>
        ))}
        <div className="sk-group-label" style={{ width: 64 }} />
        {[0, 1, 2, 3].map((i) => (
          <div className="sk-row" key={"b" + i}>
            <div className="sk-icon" />
            <div style={{ flex: 1 }}>
              <div className="sk-line sk-title" style={{ width: 38 + i * 8 + "%" }} />
              <div className="sk-line sk-sub" />
            </div>
          </div>
        ))}
      </div>
    </Scroll>
  );

  let bodyNode: React.ReactNode;
  if ((S.loading && S.mode === "universal") || pendingSearch) bodyNode = skeleton;
  else if (S.composer) bodyNode = <ComposerBody S={S} ops={ops} />;
  else if (S.mode === "universal") bodyNode = S.query.trim() ? <UniversalBody S={S} ops={ops} q={S.query.trim()} /> : <HomeBody S={S} ops={ops} q="" />;
  else if (S.mode === "apps") bodyNode = <AppsBody S={S} ops={ops} q={S.query} />;
  else if (S.mode === "files") bodyNode = <FilesBody S={S} ops={ops} q={S.query} />;
  else if (S.mode === "actions") bodyNode = <ActionsBody S={S} ops={ops} q={S.query} />;
  else bodyNode = <ClipboardBody S={S} ops={ops} q={S.query} />;

  const hintEl = (k: string, label: string) => {
    const tokens = k.split(" ");
    return (
      <span className="hint" key={k + label}>
        {tokens.map((x, i) => (/^[↑↓←→↵]+$/.test(x) ? <span className="arrowset" key={i}>{x}</span> : <kbd key={i}>{x}</kbd>))}
        <span>{label}</span>
      </span>
    );
  };

  let hints: React.ReactNode = null;
  let status: React.ReactNode = null;
  const idx = S.indexStatus;
  const idxLabel = idx
    ? idx.state === "scanning" || idx.state === "starting"
      ? `Indexing… ${idx.indexedDocuments.toLocaleString()} items`
      : idx.paused || idx.state === "paused"
        ? `Index paused · ${idx.indexedDocuments.toLocaleString()} items`
        : `${idx.indexedDocuments.toLocaleString()} items indexed${idx.contentDocuments ? ` · ${idx.contentDocuments.toLocaleString()} with content` : ""}`
    : TAURI ? "Index not started" : "Index available in the desktop app";
  const indexedStatus = <span className="footer-status"><span className="status-dot" /><span>{idxLabel}</span></span>;
  const calcSelected = !!(S.mode === "universal" && res && res.calc);
  const resTotal = (res && res.total) || 0;
  const resEmpty = !!(!calcSelected && res && resTotal === 0);
  const resHasQL = !!(res && res.all && res.all.some(canQuickLookItem));
  if (S.loading) {
    hints = <>{hintEl("Esc", "Cancel")}</>;
    status = <span className="footer-status is-loading"><span className="status-dot" /><span>Indexing… {Math.round(S.loadingPct || 8)}%</span></span>;
  } else if (S.composer) {
    hints = <>{hintEl("↵", "Run action")}{hintEl("Esc", "Back")}</>;
    status = <span className="footer-status"><Glyph name="lock" size={13} /> <span>Runs locally · nothing leaves this PC</span></span>;
  } else if (S.mode === "clipboard") {
    hints = <>{hintEl("↑↓", "Navigate")}{hintEl("↵", "Copy")}{hintEl("Esc", "Back")}{hintEl("Del", "Delete")}</>;
    status = <span className="footer-status"><span className="status-dot" /><span>{S.clipboard.length} items · {S.clipboardRetention} history</span></span>;
  } else if (S.mode === "actions") {
    hints = <>{hintEl("↑↓", "Navigate")}{hintEl("↵", "Run action")}{hintEl("Esc", "Back")}</>;
    status = <span className="footer-status"><span>{REAL_ACTIONS.length} actions · {Object.values(S.quickKeys).filter(Boolean).length} quick keys</span></span>;
  } else if (S.mode === "apps") {
    hints = <>{hintEl("↑↓←→", "Navigate")}{hintEl("↵", "Open")}{hintEl("→", "Preview")}{hintEl("Esc", "Back")}</>;
    status = S.previewOpen ? null : (
      <span className="footer-status">
        <span>{S.query.trim() ? `${S.realItems.filter((it) => it.kind === "app").length} apps` : "Type to search installed apps"}</span>
      </span>
    );
  } else if (S.mode === "files") {
    hints = <>{hintEl("↑↓←→", "Navigate")}{hintEl("Space", "Quick Look")}{hintEl("→", "Preview")}{hintEl("Esc", "Back")}</>;
    status = S.previewOpen ? null : (
      <span className="footer-status">
        <span>
          {S.query.trim()
            ? `${S.realItems.filter((it) => it.kind === "file" || it.kind === "folder").length} files`
            : `${S.recentReal.filter((it) => it.kind === "file" || it.kind === "folder").length} recent files`}
        </span>
      </span>
    );
  } else if (S.mode === "universal" && !S.query.trim()) {
    hints = <>{hintEl("↑↓", "Navigate")}{hintEl("↵", "Open")}{hintEl("Ctrl 1–4", "Modes")}{hintEl("Esc", "Close")}</>;
    status = indexedStatus;
  } else if (S.previewOpen) {
    hints = <>{hintEl("↑↓", "Navigate")}{hintEl("↵", "Open")}{hintEl("←", "Close preview")}{canQuickLookSelected(S) ? hintEl("Space", "Quick Look") : null}</>;
    status = null;
  } else if (calcSelected) {
    hints = <>{hintEl("↵", "Copy result")}{hintEl("→", "Preview")}{hintEl("Esc", "Clear")}</>;
    status = <span className="footer-status"><Glyph name="lock" size={13} /> <span>Calculated locally · nothing leaves this PC</span></span>;
  } else if (S.searching && S.mode === "universal" && S.query.trim() && !(res && res.topHit)) {
    hints = <>{hintEl("Esc", "Clear")}</>;
    status = <span className="footer-status"><span>Searching…</span></span>;
  } else if (resEmpty) {
    hints = <>{hintEl("Esc", "Clear")}</>;
    status = <span className="footer-status"><span>0 results</span></span>;
  } else {
    const qlHint = resHasQL && (!S.selectedId || canQuickLookSelected(S));
    hints = <>{hintEl("↑↓", "Navigate")}{hintEl("↵", "Open")}{hintEl("→", "Preview")}{qlHint ? hintEl("Space", "Quick Look") : null}</>;
    status = <span className="footer-status"><span>{resTotal} result{resTotal === 1 ? "" : "s"}</span></span>;
  }

  const showDock = isHomeState(S) && S.toggles.showModes && !S.quickLookOpen && !S.quickKeysOpen && (!TAURI || (layout !== null && layout.dockX !== null));
  const dockStyle: React.CSSProperties = TAURI && layout && layout.dockX !== null
    ? { left: layout.dockX, top: layout.dockY ?? 28 }
    : { left: fallbackRef.current.dockLeft, top: fallbackRef.current.dockTop };
  const dockGlyphs: Array<[string, string, string]> = [
    ["apps", "apps", "Applications"],
    ["files", "files", "Files"],
    ["actions", "actions", "Actions"],
    ["clipboard", "clipboard", "Clipboard"],
  ];

  const panelClass = "glass-shell sift-shell" + (S.quickLookOpen || S.quickKeysOpen || S.awaitingPanel ? " is-behind" : "") + (S.dismissed ? " is-dismissed" : "");
  const rootClass = [
    "spot-root",
    S.usingKeyboard ? "using-keyboard" : "",
    S.highContrast ? "high-contrast" : "",
    S.reduceMotion ? "reduce-motion" : "",
    S.glassMode === "rf-glass" ? "rf-glass" : "glass-fallback",
    S.glassMode === "rf-glass" && !S.reducedTransparency && !S.highContrast ? "lens-mode" : "",
  ].filter(Boolean).join(" ");

  const menuItems: React.ReactNode[] = [];
  const mItem = (value: string, icon: string, label: string, extraIcon = "", kbd = "", cls = "") => (
    <button key={value + label} type="button" className={"menu-item" + (extraIcon ? " is-checked" : "") + (cls ? " " + cls : "")} role="menuitem" onClick={() => menuAction(value)}>
      {extraIcon ? <Glyph name={extraIcon} size={17} /> : <span style={{ width: 17, height: 17, display: "inline-flex", alignItems: "center", justifyContent: "center", opacity: 0.8 }}><Glyph name={icon} size={17} /></span>}
      <span className="menu-txt">{label}</span>
      {kbd ? <span className="menu-kbd">{kbd}</span> : null}
    </button>
  );
  if (S.menuOpen) {
    const isUni = S.mode === "universal" && !S.query;
    menuItems.push(<div className="menu-label" key="lbl-modes">Search modes</div>);
    menuItems.push(mItem("home", "search", "Universal Search", isUni ? "check" : ""));
    menuItems.push(mItem("apps", "apps", "Applications", S.mode === "apps" ? "check" : "", "Ctrl 1"));
    menuItems.push(mItem("files", "files", "Files", S.mode === "files" ? "check" : "", "Ctrl 2"));
    menuItems.push(mItem("actions", "actions", "Actions", S.mode === "actions" ? "check" : "", "Ctrl 3"));
    menuItems.push(mItem("clipboard", "clipboard", "Clipboard", S.mode === "clipboard" ? "check" : "", "Ctrl 4"));
    if (S.mode === "apps" || S.mode === "files") {
      const cur = S.mode === "apps" ? S.viewApps : S.viewFiles;
      menuItems.push(<div className="menu-sep" key="sep-view" />);
      menuItems.push(<div className="menu-label" key="lbl-view">View as</div>);
      menuItems.push(mItem("view-grid", "grid", "Grid", cur === "grid" ? "check" : ""));
      menuItems.push(mItem("view-list", "list", "List", cur === "list" ? "check" : ""));
    }
    if (S.mode === "actions") {
      menuItems.push(<div className="menu-sep" key="sep-actions" />);
      menuItems.push(mItem("reset-qk", "refresh", "Reset Quick Keys"));
    }
    if (S.mode === "clipboard") {
      menuItems.push(<div className="menu-sep" key="sep-clip" />);
      menuItems.push(mItem("clear-history", "trash", "Clear History", "", "", "is-danger"));
      menuItems.push(mItem("settings-clipboard", "gear", "Clipboard settings…"));
    }
    menuItems.push(<div className="menu-sep" key="sep-main" />);
    menuItems.push(mItem("quickkeys", "command", "Quick Keys…"));
    menuItems.push(mItem("settings", "gear", "Settings…", "", "Ctrl ,"));
  }
  const panelPos = shell ? { x: shell[0], y: shell[1], w: shell[2] } : TAURI ? { x: 28, y: 28, w: 680 } : { x: fallbackRef.current.left, y: fallbackRef.current.top, w: fallbackRef.current.width };
  const winW = typeof window !== "undefined" ? window.innerWidth : 1440;
  const winH = typeof window !== "undefined" ? window.innerHeight : 900;
  const menuLeft = clamp(panelPos.x + panelPos.w - 256, 8, Math.max(8, winW - 250));
  const menuTop = clamp(panelPos.y + 58, 8, Math.max(8, winH - 380));

  return (
    <div
      ref={rootRef}
      className={rootClass}
      data-theme={S.effectiveTheme}
      data-material={S.material}
      data-tier={S.glassMode}
      onMouseDown={(e) => {
        const t = e.target as HTMLElement;
        const row = t.closest(".sel-item, .home-tile");
        if (row && !t.closest("[data-act='qk-capture'], .qk-assign, .clip-copy, button.link-btn")) e.preventDefault();
      }}
      onDoubleClick={(e) => {
        const t = e.target as HTMLElement;
        const row = t.closest<HTMLElement>(".result-row, .file-cell, .app-cell, .action-row, .clipboard-row");
        if (row && row.dataset.id) {
          if (S.mode === "clipboard") copyClipboard(row.dataset.id);
          else {
            select(row.dataset.id, { pointer: true, scroll: false, userNav: true, focus: false });
            activateSelected();
          }
        }
      }}
      onClick={(e) => {
        const t = e.target as HTMLElement;
        if (t.closest("#sift") && !t.closest("button, input, select, [contenteditable='true']")) focusInput();
      }}
    >
      <section id="sift" ref={panelRef} className={panelClass} style={shellStyle} role="dialog" aria-label="Sift search">
        <div className="surface-shadow" aria-hidden="true" />
        <div className="surface-wash" aria-hidden="true" />
        <div className="sift-ui">
          <header className="search-row" id="search-row">
            <span className="search-glyph" aria-hidden="true"><Glyph name={modeGlyph} size={26} strokeWidth={1.85} /></span>
            <div className={"search-field" + (hasQuery ? " has-query" : "")} id="search-field" onClick={() => { if (!S.composer) focusInput(); }}>
              <input
                id="search-input"
                ref={inputRef}
                type="text"
                autoComplete="off"
                autoCapitalize="off"
                spellCheck={false}
                placeholder={modePlaceholder(S)}
                aria-label="Search Sift"
                value={S.composer ? "" : S.query}
                onChange={(e) => onQueryInput(e.target.value)}
                onClick={() => {
                  if (S.usingKeyboard) {
                    S.usingKeyboard = false;
                    bump();
                  }
                }}
              />
              {hintJSX}
              {hasQuery && S.query && !S.composer ? (
                <button
                  type="button"
                  className="search-clear"
                  aria-label="Clear search"
                  title="Clear search (Esc)"
                  onMouseDown={(e) => e.preventDefault()}
                  onClick={(e) => {
                    e.stopPropagation();
                    onQueryInput("");
                    focusInput();
                  }}
                >
                  <Glyph name="close" size={11} />
                </button>
              ) : null}
              <span ref={measureRef} className="measure" aria-hidden="true">{S.composer ? "" : S.query}</span>
            </div>
            <div className="search-actions" id="search-actions">
              {showPrevBtn ? (
                <button
                  id="preview-toggle"
                  className={"pill-btn" + (S.previewOpen ? " is-on" : "")}
                  type="button"
                  aria-pressed={S.previewOpen}
                  title={S.previewOpen ? "Close preview (← or Tab)" : "Open preview pane (→ or Tab)"}
                  onClick={() => togglePreview()}
                >
                  <Glyph name={S.previewOpen ? "close" : "preview"} size={16} />
                  <span>{S.previewOpen ? "Close" : "Preview"}</span>
                </button>
              ) : null}
              <button
                id="menu-btn"
                className={"icon-btn" + (S.menuOpen ? " is-on" : "")}
                type="button"
                aria-label="More options"
                aria-haspopup="menu"
                aria-expanded={S.menuOpen}
                onClick={(e) => {
                  e.stopPropagation();
                  openMenu();
                }}
              >
                <Glyph name="more" size={20} />
              </button>
            </div>
          </header>
          <Chips S={S} ops={ops} />
          <div key={"pb" + summonSeq} className={"panel-body" + (hasPrev || S.previewClosing ? " has-preview" : "") + (S.previewClosing && !hasPrev ? " is-closing" : "")} id="panel-body">
            {hasPrev || S.previewClosing ? <div className="results-col">{bodyNode}</div> : bodyNode}
            {hasPrev ? <PreviewPane entry={previewEntry} showMore={S.showMore} ops={ops} /> : null}
            {!hasPrev && S.previewClosing ? (
              <div className="preview-closing" aria-hidden="true">
                <PreviewPane entry={S.previewClosing} showMore={false} ops={ops} />
              </div>
            ) : null}
          </div>
          <footer id="panel-footer" className="panel-footer">
            <div className="hints">{hints}</div>
            {status}
          </footer>
        </div>
      </section>

      {showDock ? (
        <div key={"dock" + summonSeq} id="mode-dock" className="mode-dock" role="toolbar" aria-label="Sift modes" style={dockStyle}>
          {dockGlyphs.map(([mode, glyphName, label], i) => (
            <button key={mode} className="mode-circle glass-shell" data-mode={mode} type="button" aria-label={label + " — Ctrl " + (i + 1)} onClick={() => enterMode(mode as Mode)}>
              <div className="surface-shadow" aria-hidden="true" />
              <span className="mode-glyph" aria-hidden="true"><Glyph name={glyphName} size={23} strokeWidth={1.85} /></span>
              <span className="mode-tip" role="tooltip">{label} <kbd>Ctrl {i + 1}</kbd></span>
            </button>
          ))}
        </div>
      ) : null}

      {S.menuOpen ? (
        <div className="menu" id="pop-menu" role="menu" style={{ left: menuLeft, top: menuTop }}>
          {menuItems}
        </div>
      ) : null}

      <QuickKeysSheet
        state={S}
        shellStyle={shellStyle}
        onClose={closeQuickKeys}
        onReset={resetQuickKeys}
        onCapture={startQuickKeyCapture}
        onCommit={commitQuickKeyCapture}
        onCancel={cancelQuickKeyCapture}
      />

      <QuickLook ops={ops} shellStyle={shellStyle} entering={qlEnteringRef.current} origin={qlOriginRef.current} />

      {stockEditor ? (
        <StockPositionEditor
          key={`${stockEditor.itemId}:${stockEditor.actionId}:${stockEditor.mode}`}
          editor={stockEditor}
          onSubmit={submitStockEditor}
          onRemove={removeFromStockEditor}
          onClose={closeStockEditor}
        />
      ) : null}

      <div id="toast" className={"toast" + (S.toast ? " is-on" : "")} role="status" aria-live="polite">
        {S.toast ? (
          <>
            <span className="toast-ic"><Glyph name={S.toast.icon} size={14} /></span>
            <span>{S.toast.message}</span>
          </>
        ) : null}
      </div>
    </div>
  );
}
