// Typed wrappers around the Tauri IPC commands and events exposed by src-tauri/src/commands.rs
// and src-tauri/src/overlay.rs.

import { invoke } from "@tauri-apps/api/core";
import { emit, listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ActionOutcome,
  AppConfig,
  GlassPayload,
  IndexStatus,
  IndexingConfig,
  LayoutPayload,
  LensPayload,
  LookParams,
  OpenAt,
  PreviewData,
  PluginInfo,
  ResultItem,
  RuntimeStatus,
  UserAccount,
  SearchEnginesConfig,
  SearchEngineCatalog,
  SearchOptions,
  SearchResponse,
  SummonedPayload,
} from "./types";

export const EVENT_SUMMONED = "sift://summoned";
export const EVENT_CONFIG_CHANGED = "config://changed";
export const EVENT_PANEL_SIZE = "sift://panel-size";
export const EVENT_GLASS_LOOK = "sift://glass-look";
export const EVENT_GLASS_DARK = "sift://glass-dark";
export const EVENT_GLASS_LENS = "sift://glass-lens";
export const EVENT_LAYOUT = "sift://layout";
export const EVENT_GLASS = "sift://glass";
export const EVENT_INDEX_STATUS = "sift://index-status";
export const EVENT_DISMISSED = "sift://dismissed";
export const EVENT_MOTION = "sift://motion";

export interface FileIconRequestItem {
  path: string;
  ext?: string;
  kind?: string;
}

export interface AppIconRequestItem {
  path: string;
}

export interface PanelSizeReport {
  width: number;
  height: number;
  dock: boolean;
  animate: boolean;
  home?: boolean;
}

export const ipc = {
  search: (query: string, requestId: number) =>
    invoke<SearchResponse>("search", { query, requestId }),
  searchPage: (query: string, requestId: number, options?: SearchOptions) =>
    invoke<SearchResponse>("search_page", { query, requestId, options }),
  performAction: (itemId: string, actionId: string, input?: unknown) =>
    invoke<ActionOutcome>("perform_action", { itemId, actionId, input: input ?? null }),
  getPreview: (itemId: string) => invoke<PreviewData>("get_preview", { itemId }),
  getFileIcons: (items: FileIconRequestItem[], size: number) =>
    invoke<Record<string, string>>("get_file_icons", { items, size }),
  getAppIcons: (items: AppIconRequestItem[], size: number) =>
    invoke<Record<string, string>>("get_app_icons", { items, size }),
  getIndexStatus: () => invoke<IndexStatus>("get_index_status"),
  startIndexing: () => invoke<IndexStatus>("start_indexing"),
  stopIndexing: () => invoke<IndexStatus>("stop_indexing"),
  pauseIndexing: (paused: boolean) => invoke<IndexStatus>("pause_indexing", { paused }),
  rescanIndex: () => invoke<IndexStatus>("rescan_index"),
  rebuildIndex: () => invoke<IndexStatus>("rebuild_index"),
  getRecentItems: (limit?: number) => invoke<ResultItem[]>("get_recent_items", { limit }),
  setIndexingConfig: (indexing: IndexingConfig) =>
    invoke<IndexStatus>("set_indexing_config", { indexing }),
  recordItemUsage: (itemId: string, action?: string) =>
    invoke<void>("record_item_usage", { itemId, action }),
  recordSearchHistory: (query: string) => invoke<void>("record_search_history", { query }),
  getSearchHistory: (limit?: number) => invoke<string[]>("get_search_history", { limit }),
  clearSearchHistory: () => invoke<void>("clear_search_history"),
  getConfig: () => invoke<AppConfig>("get_config"),
  getRuntimeStatus: () => invoke<RuntimeStatus>("get_runtime_status"),
  getCurrentUser: () => invoke<UserAccount>("get_current_user"),
  setHotkey: (binding: string) => invoke<RuntimeStatus>("set_hotkey", { binding }),
  setStartWithWindows: (enabled: boolean) =>
    invoke<RuntimeStatus>("set_start_with_windows", { enabled }),
  setOpenAt: (mode: OpenAt) => invoke<AppConfig>("set_open_at", { mode }),
  listPlugins: () => invoke<PluginInfo[]>("list_plugins"),
  setPluginEnabled: (id: string, enabled: boolean) =>
    invoke<PluginInfo[]>("set_plugin_enabled", { id, enabled }),
  reloadPlugins: () => invoke<PluginInfo[]>("reload_plugins"),
  openPluginsFolder: () => invoke<string>("open_plugins_folder"),
  listSearchEngines: () => invoke<SearchEngineCatalog>("list_search_engines"),
  setSearchEngines: (config: SearchEnginesConfig) =>
    invoke<SearchEngineCatalog>("set_search_engines", { config }),
  openUrl: (url: string) => invoke<void>("open_url", { url }),
  dismissOverlay: () => invoke<void>("dismiss_overlay"),
  setOverlayPanelHeight: (height: number) =>
    invoke<void>("set_overlay_panel_height", { height }),
  openSettings: () => invoke<void>("open_settings"),
  quitApp: () => invoke<void>("quit_app"),
  // HyperGlass wiring over Tauri events (no extra command needed in commands.rs).
  reportPanelSize: (payload: PanelSizeReport) =>
    emit<PanelSizeReport>(EVENT_PANEL_SIZE, payload),
  setGlassLook: (look: LookParams) => emit<LookParams>(EVENT_GLASS_LOOK, look),
  setGlassDark: (dark: boolean) => emit<{ dark: boolean }>(EVENT_GLASS_DARK, { dark }),
  setGlassLens: (lens: LensPayload | null, animate: boolean) =>
    emit<{ lens: LensPayload | null; animate: boolean }>(EVENT_GLASS_LENS, { lens, animate }),
  reportMotion: (reduce: boolean) => emit<{ reduce: boolean }>(EVENT_MOTION, { reduce }),
};

export const events = {
  onSummoned: (handler: (payload: SummonedPayload) => void): Promise<UnlistenFn> =>
    listen<SummonedPayload>(EVENT_SUMMONED, (event) => handler(event.payload)),
  onConfigChanged: (handler: (config: AppConfig) => void): Promise<UnlistenFn> =>
    listen<AppConfig>(EVENT_CONFIG_CHANGED, (event) => handler(event.payload)),
  onLayout: (handler: (payload: LayoutPayload) => void): Promise<UnlistenFn> =>
    listen<LayoutPayload>(EVENT_LAYOUT, (event) => handler(event.payload)),
  onGlass: (handler: (payload: GlassPayload) => void): Promise<UnlistenFn> =>
    listen<GlassPayload>(EVENT_GLASS, (event) => handler(event.payload)),
  onIndexStatus: (handler: (status: IndexStatus) => void): Promise<UnlistenFn> =>
    listen<IndexStatus>(EVENT_INDEX_STATUS, (event) => handler(event.payload)),
  onDismissed: (handler: () => void): Promise<UnlistenFn> =>
    listen<null>(EVENT_DISMISSED, () => handler()),
};

/** True when running inside the Tauri webview (false in a plain `vite` browser preview). */
export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}
