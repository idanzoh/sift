// TypeScript mirror of the Rust shared model (crates/sift-core/src/model.rs, config.rs,
// hotkey.rs) and the shell's runtime status (src-tauri/src/state.rs).
// Keep these in sync with the Rust types in the same commit; everything crosses IPC as camelCase.

export type ResultCategory =
  | "application"
  | "systemSetting"
  | "file"
  | "folder"
  | "document"
  | "calculation"
  | "unitConversion"
  | "currencyConversion"
  | "stock"
  | "dictionary"
  | "webSearch"
  | "contact"
  | "email"
  | "calendarEvent"
  | "reminder"
  | "note"
  | "message"
  | "music"
  | "clipboard"
  | "quickKey"
  | "command"
  | "snippet"
  | "window"
  | "browserTab"
  | "other";

export type IconRef =
  | { type: "app"; path: string }
  | { type: "file"; path: string }
  | { type: "symbol"; name: string }
  | { type: "dataUrl"; dataUrl: string };

/** Semantic tones for a live-state icon annotation (`ResultItem.iconState`). */
export type IconTone = "positive" | "negative" | "neutral" | "warning" | "stale";

/** Optional direction of change paired with an icon state. */
export type IconDirection = "up" | "down" | "flat";

/**
 * Optional live-state annotation attached to a result's icon. Absent on static results (and on
 * older payloads); third-party plugins may attach it to any result.
 */
export interface IconState {
  tone: IconTone;
  direction?: IconDirection;
  /** Short label for accessibility/tooltips, e.g. `-6.51 (-4.60%)` or `Muted`. */
  label?: string;
}

export type ActionKind =
  | { type: "open" }
  | { type: "openWith"; application: string }
  | { type: "revealInExplorer" }
  | { type: "copyText"; text: string }
  | { type: "openUrl"; url: string }
  | { type: "runCommand"; program: string; args: string[] }
  | { type: "custom"; handler: string };

export interface EngineSwitchOption {
  id: string;
  label: string;
  keyword: string;
  color: string;
  initial: string;
  url: string;
}

/** Search-engine preview card for web/engine rows. Mirrors `PreviewData::SearchEngine`. */
export interface EnginePreview {
  type: "searchEngine";
  engineId: string;
  engineLabel: string;
  keyword: string;
  color: string;
  initial: string;
  query: string;
  url: string;
  kind: string;
  switches?: EngineSwitchOption[];
}

export interface ResultAction {
  id: string;
  title: string;
  kind: ActionKind;
  shortcut?: string;
  isPrimary: boolean;
}

/** Live quote card emitted by the Stocks plugin (`$TICKER` queries). Mirrors `PreviewData::Stock`. */
export interface StockPreview {
  type: "stock";
  symbol: string;
  name?: string;
  exchange?: string;
  currency: string;
  price: number;
  change: number;
  changePercent: number;
  previousClose?: number;
  dayHigh?: number;
  dayLow?: number;
  fiftyTwoWeekHigh?: number;
  fiftyTwoWeekLow?: number;
  volume?: number;
  marketCap?: number;
  sparkline?: number[];
  updatedAt?: string;
  stale?: boolean;
  source: string;
  url?: string;
}

export type PreviewData =
  | { type: "none" }
  | { type: "text"; title: string; body: string; language?: string }
  | { type: "file"; path: string; kind: string; sizeBytes?: number; modifiedUnix?: number }
  | { type: "url"; url: string; title?: string }
  | { type: "calculation"; expression: string; result: string }
  | StockPreview
  | EnginePreview
  | { type: "deferred"; previewId: string }
  | { type: "error"; message: string };

export interface ResultItem {
  id: string;
  snippet?: string;
  title: string;
  subtitle?: string;
  category: ResultCategory;
  icon: IconRef;
  iconState?: IconState;
  score: number;
  provider: string;
  badge?: string;
  actions: ResultAction[];
  preview: PreviewData;
  metadata?: Record<string, string>;
}

export interface SearchFacet {
  id: string;
  label: string;
  count: number;
  category?: ResultCategory;
}

export interface SearchSection {
  id: string;
  title: string;
  category?: ResultCategory;
  total: number;
  shown: number;
  hasMore: boolean;
  itemIds: string[];
}

export interface SearchOptions {
  limit?: number;
  offset?: number;
  category?: string;
}

export interface SearchResponse {
  requestId: number;
  query: string;
  items: ResultItem[];
  elapsedMs: number;
  isPartial: boolean;
  totalCandidates: number;
  facets: SearchFacet[];
  sections: SearchSection[];
  topHitId?: string;
  cancelled: boolean;
  warnings?: string[];
}

export type ActionStatus = "executed" | "stub" | "failed";

export interface ActionOutcome {
  status: ActionStatus;
  message?: string;
  dismissOverlay: boolean;
}

export type ThemePreference = "system" | "light" | "dark";

/** Where the overlay opens on summon (AppConfig `appearance.openAt`, config v5). */
export type OpenAt = "activeDisplay" | "nearPointer" | "lastPosition";

export interface StartupConfig {
  startWithWindows: boolean;
}

export interface AppearanceConfig {
  theme: ThemePreference;
  panelWidth: number;
  verticalAnchorPercent: number;
  glassIntensity: number;
  reduceTransparency: boolean;
  accent: string | null;
  openAt: OpenAt;
}

export interface SearchConfig {
  maxResults: number;
  debounceMs: number;
  showWebFallback: boolean;
  fuzzyMatching: boolean;
  includeClipboardHistory: boolean;
}

export interface IndexingConfig {
  enabled: boolean;
  indexApplications: boolean;
  indexContent: boolean;
  includeHiddenFiles: boolean;
  roots: string[];
  excludedPaths: string[];
  watchChanges: boolean;
  followLinks: boolean;
  debounceMs: number;
  reconcileIntervalSecs: number;
  maxContentFileMb: number;
  maxTextKb: number;
}

export type IndexState = "stopped" | "starting" | "scanning" | "ready" | "degraded" | "paused";

export interface IndexStatus {
  state: IndexState;
  indexedDocuments: number;
  pendingDocuments: number;
  lastUpdatedUnix?: number;
  message?: string;
  contentDocuments: number;
  scannedDocuments: number;
  errors: number;
  paused: boolean;
  rootCount: number;
  currentRoot?: string;
  dbSizeBytes: number;
  lastFullScanUnix?: number;
  watcherActive: boolean;
  contentIndexing: boolean;
}

export interface PreviewConfig {
  quickLookEnabled: boolean;
  previewDelayMs: number;
}

export interface ClipboardConfig {
  historyEnabled: boolean;
  maxItems: number;
  captureImages: boolean;
}

export interface QuickKeysConfig {
  enabled: boolean;
}

export interface PluginsConfig {
  enabled: boolean;
  disabled: string[];
}

export interface CustomSearchEngine {
  id: string;
  name: string;
  keyword: string;
  searchUrl: string;
  suggestUrl?: string;
  color: string;
  initial?: string;
}

/** Persisted search engine configuration (AppConfig `searchEngines`, config v4). */
export interface SearchEnginesConfig {
  defaultEngine: string;
  suggestions: boolean;
  wikipedia: boolean;
  disabled: string[];
  order: string[];
  custom: CustomSearchEngine[];
}

export type SearchEngineSource = "builtin" | "custom" | "plugin";

export interface SearchEngineInfo {
  id: string;
  label: string;
  keyword: string;
  keywords: string[];
  searchUrl: string;
  suggestUrl?: string;
  color: string;
  description: string;
  initial: string;
  source: SearchEngineSource;
  enabled: boolean;
  isDefault: boolean;
  readOnly: boolean;
  pluginId?: string;
}

export interface SearchEngineCatalog {
  engines: SearchEngineInfo[];
  defaultEngine: string;
  suggestions: boolean;
  wikipedia: boolean;
  config: SearchEnginesConfig;
}

export interface AppConfig {
  version: number;
  hotkey: string;
  startup: StartupConfig;
  appearance: AppearanceConfig;
  search: SearchConfig;
  indexing: IndexingConfig;
  preview: PreviewConfig;
  clipboard: ClipboardConfig;
  quickKeys: QuickKeysConfig;
  plugins: PluginsConfig;
  searchEngines: SearchEnginesConfig;
}

export interface HotkeyAttempt {
  binding: string;
  error?: string;
}

export interface BackdropInfo {
  width: number;
  height: number;
  captureMs: number;
}

export interface UserAccount {
  displayName: string | null;
  userName: string | null;
  domain: string | null;
}

export interface RuntimeStatus {
  version: string;
  configuredHotkey: string;
  activeHotkey: string | null;
  hotkeyAttempts: HotkeyAttempt[];
  startWithWindows: boolean;
  startWithWindowsRegistered: boolean;
  dataDir: string;
  configPath: string;
  logPath: string | null;
  overlayVisible: boolean;
  providers: string[];
  lastBackdrop: BackdropInfo | null;
  warnings: string[];
}

export interface SummonedPayload {
  showMs: number;
  backdropCaptureMs: number | null;
}

// --- Provider plugins (crates/sift-plugins) ----------------------------------------------

export type PluginStatus = "disabled" | "starting" | "running" | "stopped" | "failed" | "invalid";

export interface PluginSearchEngine {
  keyword: string;
  urlTemplate: string;
  suggestionUrl?: string;
  color?: string;
}

export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  author: string | null;
  description: string | null;
  status: PluginStatus;
  error: string | null;
  categories: string[];
  permissions: string[];
  timeoutMs: number;
  enabled: boolean;
  path: string;
  entry: string;
  searchEngine?: PluginSearchEngine | null;
}

// --- HyperGlass wiring (src-tauri/src/overlay.rs) -------------------------------------------

export type MaterialId = "clear" | "tinted" | "opaque";

/** Matches `rf_glass::LookParams` (four 0..100 values). */
export interface LookParams {
  frost: number;
  tint: number;
  refraction: number;
  saturation: number;
}

/** `sift://layout` — in-window geometry (CSS px) for the panel and optional mode dock. */
export interface LayoutPayload {
  phase: "start" | "final";
  scale: number;
  margin: number;
  width: number;
  height: number;
  shell: [number, number, number, number];
  from: [number, number, number, number] | null;
  dockX: number | null;
  dockY: number | null;
  animate: boolean;
}

/** `sift://glass` — active glass tier plus backdrop luma for adaptive tone. */
export interface GlassPayload {
  mode: "rf-glass" | "acrylic" | "solid";
  luma: number | null;
  scale: number;
}

/** `sift://glass-lens` — the clear selection lens, in window device pixels. */
export interface LensPayload {
  key: number;
  rect: [number, number, number, number];
  clip: [number, number, number, number];
  radius: number;
}

export interface UiSearchResult {
  items: ResultItem[];
  elapsedMs: number;
  isPartial: boolean;
  totalCandidates: number;
  facets?: SearchFacet[];
  sections?: SearchSection[];
  topHitId?: string;
  warnings?: string[];
}
