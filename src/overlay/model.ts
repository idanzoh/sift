import type { ClipItem, SpotItem } from "../lib/mock/data";
import type { ClipboardRetention } from "../lib/mock/prefs";
import type { IndexStatus, LookParams, MaterialId } from "../lib/types";
import type { UniversalResults } from "../lib/results";

export type Mode = "universal" | "apps" | "files" | "actions" | "clipboard";
export type ViewKind = "grid" | "list";

export interface ComposerState {
  actionId: string;
  message: string;
  recipient: string;
  subject: string;
}

export interface QuickKeyCapture {
  actionId: string;
  context: "sheet" | "settings" | "actions";
  buffer: string;
}

export interface ToastState {
  id: number;
  message: string;
  icon: string;
}

export interface OverlayState {
  mode: Mode;
  query: string;
  typeFilter: string;
  selectedId: string | null;
  previewOpen: boolean;
  previewClosing: PreviewEntry | null;
  showMore: boolean;
  expandedGroups: string[];
  viewApps: ViewKind;
  viewFiles: ViewKind;
  composer: ComposerState | null;
  dismissed: boolean;
  quickLookOpen: boolean;
  quickLookId: string | null;
  quickLookPlaying: boolean;
  quickKeysOpen: boolean;
  awaitingPanel: boolean;
  quickKeyCapture: QuickKeyCapture | null;
  menuOpen: boolean;
  userNavigated: boolean;
  usingKeyboard: boolean;
  loading: boolean;
  loadingPct: number;
  searching: boolean;
  realItems: SpotItem[];
  quickKeys: Record<string, string>;
  clipboard: ClipItem[];
  clipboardBackup: ClipItem[] | null;
  clipboardRetention: ClipboardRetention;
  currentClipboardId: string | null;
  disabledCategories: string[];
  toggles: Record<string, boolean>;
  history: string[];
  toast: ToastState | null;
  res: UniversalResults | null;
  material: MaterialId;
  look: LookParams;
  adaptiveTone: boolean;
  theme: "light" | "dark";
  effectiveTheme: "light" | "dark";
  toneLight: boolean | null;
  reducedTransparency: boolean;
  highContrast: boolean;
  reduceMotion: boolean;
  glassMode: "rf-glass" | "acrylic" | "solid";
  indexStatus: IndexStatus | null;
  recentReal: SpotItem[];
}

export interface SelectOptions {
  pointer?: boolean;
  userNav?: boolean;
  scroll?: boolean;
  kb?: boolean;
  focus?: boolean;
  instant?: boolean;
  preview?: boolean;
}

export interface OverlayOps {
  state: OverlayState;
  showToast(message: string, icon?: string, ms?: number): void;
  itemFor(id: string | null | undefined): SpotItem | null;
  runItemAction(itemId: string, actionId: string, label?: string): void;
  runAction(id: string): void;
  runComposer(): void;
  openItemById(id: string): void;
  openRecent(id: string): void;
  select(id: string, opts?: SelectOptions): void;
  navigate(dir: "up" | "down" | "left" | "right"): void;
  enterMode(mode: Mode): void;
  goHome(): void;
  togglePreview(): void;
  openPreview(): void;
  closePreview(): void;
  setShowMore(v: boolean): void;
  openQuickLook(id: string): void;
  closeQuickLook(refocus?: boolean): void;
  qlStep(dir: number): void;
  qlOpenCurrent(): void;
  toggleQLPlay(): void;
  copyCalc(): void;
  copyExpr(): void;
  copyClipboard(id: string): void;
  deleteClipboard(id: string): void;
  clearClipboardHistory(): void;
  undoClearClipboard(): void;
  pvRunAction(value: string, extra?: { url?: string; tab?: string }): void;
  closeComposer(): void;
  setRecipient(name: string): void;
  editComposer(field: "message" | "recipient" | "subject", value: string): void;
  setChip(value: string): void;
  toggleGroup(group: string): void;
  openMenu(): void;
  closeMenu(): void;
  menuAction(value: string): void;
  startQuickKeyCapture(actionId: string, context: QuickKeyCapture["context"]): void;
  closeQuickKeys(): void;
  resetQuickKeys(): void;
  openSettings(tab?: string): void;
  filterPreviewSwitch(id: string): void;
  setTypeFilter(v: string): void;
}

export interface QuickKeysSheetOps {
  state: OverlayState;
  closeQuickKeys(): void;
  resetQuickKeys(): void;
  startQuickKeyCapture(actionId: string, context: QuickKeyCapture["context"]): void;
  commitQuickKey(): void;
  cancelQuickKey(): void;
}

export type PreviewEntry =
  | { type: "clipboard"; clip: ClipItem }
  | { type: "item"; item: SpotItem };

