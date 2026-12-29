// Shared UI view-model types and Settings catalog metadata. All result/action data now comes from
// the Rust providers and `src/lib/actions.ts`; this module holds no demo records.

export type SpotKind =
  | "app"
  | "file"
  | "image"
  | "folder"
  | "contact"
  | "event"
  | "mail"
  | "chat"
  | "setting"
  | "action"
  | "wiki"
  | "web"
  | "wiki-search"
  | "calc"
  | "dictionary"
  | "stock"
  | "engine";

export interface DictionaryEntry {
  word: string;
  ipa: string;
  pos: string;
  def: string;
  example: string;
  synonyms: string[];
  origin: string;
}

export interface CalcResult {
  expr: string;
  value: number;
  formatted: string;
  copy?: string;
  kind: "math" | "unit";
  note: string;
}

export interface SpotItem {
  id: string;
  category?: string;
  meta?: string;
  kind: SpotKind;
  group: string;
  title: string;
  sub?: string;
  keywords?: string[];
  boost?: number;
  quickLookable?: boolean;
  appId?: string;
  /** OS icon source for application results (`IconRef::App { path }`: `.lnk`, `.exe` or AUMID). */
  iconPath?: string;
  fileType?: string;
  art?: string;
  pages?: number;
  size?: string;
  dims?: string;
  colorSpace?: string;
  camera?: string;
  duration?: string;
  durationLong?: string;
  codec?: string;
  author?: string;
  modified?: string;
  created?: string;
  opened?: string;
  path?: string;
  cover?: string;
  tags?: string[];
  snippet?: string;
  desc?: string;
  count?: number;
  contents?: string[];
  avatarClass?: string;
  initials?: string;
  email?: string;
  phone?: string;
  role?: string;
  company?: string;
  location?: string;
  timezone?: string;
  note?: string;
  dateMon?: string;
  dateDay?: string;
  dateWeekday?: string;
  time?: string;
  tz?: string;
  isToday?: boolean;
  calendarName?: string;
  attendees?: string[];
  from?: string;
  fromEmail?: string;
  date?: string;
  to?: string;
  subject?: string;
  body?: string;
  messages?: Array<[string, string, string]>;
  settingTab?: string;
  summary?: string;
  extract?: string;
  facts?: Array<[string, string]>;
  dict?: DictionaryEntry;
  calc?: CalcResult;
  query?: string;
  real?: boolean;
  provider?: string;
  metadata?: Record<string, string>;
  iconState?: import("../types").IconState;
  preview?: import("../types").PreviewData;
  realActions?: import("../types").ResultAction[];
  appName?: string;
  actionId?: string;
  engineLabel?: string;
  engineColor?: string;
  engineInitial?: string;
  engineKeyword?: string;
}

export interface WikiTopic {
  title: string;
  sub: string;
  art: string;
  summary: string;
  extract: string;
  facts: Array<[string, string]>;
  keywords: string[];
}

export interface ClipItem {
  id: string;
  kind: "text" | "link" | "image" | "file";
  title: string;
  text?: string;
  url?: string;
  host?: string;
  pageTitle?: string;
  source: string;
  sourceApp: string;
  copied: string;
  day: string;
  typeLabel: string;
  meta?: string;
  mono?: boolean;
  fileId?: string;
  art?: string;
  keywords?: string[];
}

export interface SettingsNavEntry {
  id: string;
  label: string;
  glyph: string;
}

export interface SettingsCategory {
  id: string;
  label: string;
  glyph: string;
  sub: string;
}

export const GROUP_LABEL: Record<string, string> = {
  Applications: "Applications",
  Documents: "Documents",
  Folders: "Folders",
  Images: "Images",
  Media: "Videos",
  Contacts: "Contacts",
  "Calendar Events": "Calendar Events",
  "Mail & Messages": "Mail & Messages",
  Settings: "System Settings",
  Actions: "Actions",
  "Web Searches": "Web Searches",
  Wikipedia: "Wikipedia",
  Calculator: "Calculator",
  Stocks: "Stocks",
  Dictionary: "Dictionary",
  "Quick Keys": "Quick Keys",
};

export const SETTINGS_NAV: SettingsNavEntry[] = [
  { id: "sift", label: "Sift", glyph: "search" },
  { id: "appearance", label: "Appearance & material", glyph: "sparkle" },
  { id: "actions", label: "Actions", glyph: "actions" },
  { id: "clipboard", label: "Clipboard history", glyph: "clipboard" },
  { id: "quickkeys", label: "Quick Keys", glyph: "command" },
  { id: "engines", label: "Search engines", glyph: "globe" },
  { id: "plugins", label: "Plugins", glyph: "grid" },
  { id: "privacy", label: "Privacy & indexing", glyph: "shield" },
  { id: "about", label: "About Sift", glyph: "info" },
];

export const SETTINGS_CATEGORIES: SettingsCategory[] = [
  { id: "Applications", label: "Applications", glyph: "apps", sub: "Installed apps and shortcuts" },
  { id: "Documents", label: "Documents", glyph: "doc", sub: "PDF, Office, text and Markdown" },
  { id: "Folders", label: "Folders", glyph: "files", sub: "Folder names and locations" },
  { id: "Images", label: "Images", glyph: "image", sub: "Photos, screenshots and renders" },
  { id: "Media", label: "Videos & audio", glyph: "play", sub: "Movies, recordings and music" },
  { id: "Contacts", label: "Contacts", glyph: "contact", sub: "Not connected yet" },
  { id: "Calendar Events", label: "Calendar events", glyph: "calendar", sub: "Not connected yet" },
  { id: "Mail & Messages", label: "Mail & messages", glyph: "mail", sub: "Not connected yet" },
  { id: "Settings", label: "System settings", glyph: "gear", sub: "Windows settings and control panels" },
  { id: "Actions", label: "Actions", glyph: "actions", sub: "Run tasks without opening apps" },
  { id: "Web Searches", label: "Web searches", glyph: "globe", sub: "Search suggestions at the bottom" },
  { id: "Wikipedia", label: "Wikipedia", glyph: "wiki", sub: "Wikipedia articles" },
];

export const DEFAULT_SETTINGS_TOGGLES: Record<string, boolean> = {
  showModes: true,
  webSuggestions: true,
  contextRanking: true,
  clipboardEnabled: false,
  includeUniversalClipboard: false,
  indexDownloads: true,
  indexOneDrive: true,
  indexProjects: true,
  actionsFromApps: true,
  actionLearning: true,
  richPreviews: true,
  includeLinks: true,
  includeImages: true,
  includeFiles: true,
  soundEffects: false,
};
