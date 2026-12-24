// Original app tiles, procedural artwork and file thumbnails from the design prototype.
// Rendered as inline SVG markup / data-URI images so icons stay crisp and need no runtime assets.

export const APP_ICON_NAMES: Record<string, string> = {
  sift: 'Sift', figma: 'Figma', outlook: 'Outlook', teams: 'Teams', calendar: 'Calendar', excel: 'Excel', word: 'Word', onenote: 'OneNote',
  settings: 'Settings', explorer: 'File Explorer', photos: 'Photos', terminal: 'Terminal', vscode: 'VS Code', calculator: 'Calculator', clock: 'Clock',
  dictionary: 'Dictionary', edge: 'Microsoft Edge', spotify: 'Spotify', acrobat: 'Acrobat Reader', notion: 'Notion', paint: 'Paint', weather: 'Weather',
  mail: 'Mail', todo: 'To Do', snipping: 'Snipping Tool', translator: 'Translator', store: 'Microsoft Store', media: 'Media Player', notes: 'OneNote'
};

export const APP_ICON_COLORS: Record<string, string> = {
  sift: '#2f8cff', figma: '#8a5cf6', outlook: '#1674e0', teams: '#5b5bd6', calendar: '#e5484d', excel: '#1b8f55', word: '#2266c9', onenote: '#8a3dc9',
  settings: '#667085', explorer: '#f0a11a', photos: '#e05a8f', terminal: '#2b303c', vscode: '#2489e8', calculator: '#e58a2b', clock: '#3a7bd5',
  dictionary: '#128b8f', edge: '#1a8fe0', spotify: '#1db954', acrobat: '#e0443e', notion: '#e7e9ee', paint: '#3277e0', weather: '#3b9be8',
  mail: '#1b74e4', todo: '#2f6fe4', snipping: '#e5484d', translator: '#0e9f9a', store: '#4b5563', media: '#e0447c', notes: '#8a3dc9', _default: '#6b7280'
};

const _artCache: Record<string, string> = {};
const _thumbCache: Record<string, string> = {};
const TILE = (id: string, c1: string, c2: string, body: string, extra = ''): string => `<svg viewBox="0 0 64 64" xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="${id}" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${c1}"/><stop offset="1" stop-color="${c2}"/></linearGradient>${extra}</defs><rect x="2" y="2" width="60" height="60" rx="16" fill="url(#${id})"/><rect x="2.5" y="2.5" width="59" height="59" rx="15.5" fill="none" stroke="rgba(255,255,255,.32)" stroke-width="1"/>${body}</svg>`;

const APP_ICONS: Record<string, string> = {
  sift: TILE('ag-sp', '#1768ff', '#5bc9ff', `<circle cx="17" cy="5" r="22" fill="rgba(255,255,255,.22)"/><circle cx="27.5" cy="27.5" r="14" fill="rgba(255,255,255,.18)" stroke="#fff" stroke-width="4.2"/><path d="M38 38l11.5 11.5" stroke="#fff" stroke-width="5.2" stroke-linecap="round"/><path d="M20.5 23a8 8 0 0 1 6-6" fill="none" stroke="rgba(255,255,255,.86)" stroke-width="2.4" stroke-linecap="round"/><path d="M23 30.5c3.2 0 5.2-2.4 5.2-6" fill="none" stroke="#ffd9a8" stroke-width="2.4" stroke-linecap="round" opacity=".9"/>`),
  figma: TILE('ag-fg', '#26262e', '#18181d', `<circle cx="24" cy="15.5" r="7" fill="#ff7262"/><path d="M24 8.5h8a7 7 0 0 1 0 14h-8v-14Z" fill="#a259ff"/><circle cx="24" cy="22.5" r="7" fill="#f24e1e"/><path d="M24 29.5h8a7 7 0 1 1-8 7v-7Z" fill="#0acf83"/><circle cx="39" cy="29.5" r="7" fill="#1abcfe"/>`),
  outlook: TILE('ag-ol', '#0b5fce', '#2b8cff', `<rect x="27" y="16" width="25" height="32" rx="4" fill="rgba(255,255,255,.2)"/><path d="M28 20l11.5 8.5L51 20" fill="none" stroke="rgba(255,255,255,.85)" stroke-width="2.6" stroke-linejoin="round"/><rect x="10" y="14" width="28" height="36" rx="6" fill="#0a4fb5"/><ellipse cx="24" cy="32" rx="7" ry="8.2" fill="none" stroke="#fff" stroke-width="3.6"/>`),
  teams: TILE('ag-tm', '#4a4fbe', '#7b64f2', `<circle cx="42" cy="22" r="6.5" fill="rgba(255,255,255,.5)"/><path d="M32 31c0-4.5 4-8 10-8s10 3.5 10 8v10H32V31Z" fill="rgba(255,255,255,.34)"/><rect x="10" y="14" width="30" height="36" rx="7" fill="#3d40ad"/><path d="M17 24h16M25 24v17" stroke="#fff" stroke-width="4.2" stroke-linecap="round"/>`),
  calendar: TILE('ag-ca', '#ffffff', '#eef1f7', `<rect x="2" y="2" width="60" height="16" rx="16" fill="#e5484d"/><rect x="2" y="10" width="60" height="10" fill="#e5484d"/><text x="32" y="14.8" text-anchor="middle" font-family="Inter, Segoe UI, sans-serif" font-size="7.6" font-weight="700" letter-spacing="1" fill="#fff">TUE</text><text x="32" y="50" text-anchor="middle" font-family="Inter, Segoe UI, sans-serif" font-size="27" font-weight="700" letter-spacing="-1" fill="#141821">22</text>`),
  excel: TILE('ag-ex', '#0a7442', '#23a565', `<rect x="31" y="14" width="21" height="15" rx="3" fill="rgba(255,255,255,.24)"/><rect x="31" y="32" width="21" height="15" rx="3" fill="rgba(255,255,255,.17)"/><rect x="10" y="13" width="28" height="38" rx="6" fill="#0a6a3c"/><path d="m17 23 11 18M28 23 17 41" stroke="#fff" stroke-width="4" stroke-linecap="round"/>`),
  word: TILE('ag-wd', '#164fae', '#2f80e0', `<rect x="28" y="13" width="25" height="38" rx="4" fill="rgba(255,255,255,.2)"/><path d="M33 21h14M33 28h14M33 35h10" stroke="rgba(255,255,255,.78)" stroke-width="2.6" stroke-linecap="round"/><rect x="9" y="13" width="28" height="38" rx="6" fill="#134797"/><path d="m14.5 23 4 18 4.4-12 4.4 12 4-18" fill="none" stroke="#fff" stroke-width="3.6" stroke-linecap="round" stroke-linejoin="round"/>`),
  onenote: TILE('ag-on', '#6f27ab', '#a55ee0', `<path d="M36 14h13a3 3 0 0 1 3 3v30a3 3 0 0 1-3 3H36V14Z" fill="rgba(255,255,255,.2)"/><rect x="10" y="13" width="29" height="38" rx="6" fill="#621f99"/><path d="M18 41V23l12 18V23" fill="none" stroke="#fff" stroke-width="4.2" stroke-linecap="round" stroke-linejoin="round"/>`),
  settings: TILE('ag-st', '#f7f9fd', '#dfe5f0', `<circle cx="32" cy="32" r="15.5" fill="none" stroke="#3d4859" stroke-width="6.4" stroke-dasharray="6.2 6.4" stroke-linecap="round"/><circle cx="32" cy="32" r="10.2" fill="none" stroke="#556274" stroke-width="4.4"/><circle cx="32" cy="32" r="4.4" fill="#1e7bff"/>`),
  explorer: TILE('ag-fx', '#ffd866', '#f0a11a', `<path d="M5 18a5 5 0 0 1 5-5h11l5 5.4h23a5 5 0 0 1 5 5V46a5 5 0 0 1-5 5H10a5 5 0 0 1-5-5V18Z" fill="#ffd35c"/><path d="M5 25h54v21a5 5 0 0 1-5 5H10a5 5 0 0 1-5-5V25Z" fill="#ffe59a"/><rect x="13" y="32" width="38" height="4" rx="2" fill="#3a6fd8"/><rect x="13" y="39" width="24" height="3.4" rx="1.7" fill="rgba(58,111,216,.45)"/>`),
  photos: TILE('ag-ph', '#ffffff', '#eef1f7', `<g transform="translate(32 32)"><g fill="#2b8cff"><ellipse cx="0" cy="-13" rx="6.5" ry="11"/></g><g fill="#7a5af8" transform="rotate(60)"><ellipse cx="0" cy="-13" rx="6.5" ry="11"/></g><g fill="#e5488f" transform="rotate(120)"><ellipse cx="0" cy="-13" rx="6.5" ry="11"/></g><g fill="#ff9a4c" transform="rotate(180)"><ellipse cx="0" cy="-13" rx="6.5" ry="11"/></g><g fill="#ffd24a" transform="rotate(240)"><ellipse cx="0" cy="-13" rx="6.5" ry="11"/></g><g fill="#2bc7a6" transform="rotate(300)"><ellipse cx="0" cy="-13" rx="6.5" ry="11"/></g><circle r="5.2" fill="#fff"/></g>`),
  terminal: TILE('ag-te', '#2b303c', '#12151c', `<path d="m15 21 13 11-13 11" fill="none" stroke="#f2f6ff" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/><path d="M33 43h15" stroke="#63b8ff" stroke-width="5" stroke-linecap="round"/>`),
  vscode: TILE('ag-vs', '#1a7fd4', '#42b6ff', `<path d="M44.5 12 26 32l18.5 20 8-4.2V16.2L44.5 12Z" fill="rgba(255,255,255,.26)"/><path d="M44.5 12 26 32l6 6.4L44.5 21v22l-12.5-9.6L26 39l18.5 13L53 48V16l-8.5-4Z" fill="#fff"/>`),
  calculator: TILE('ag-cl', '#343945', '#1c2029', `<rect x="11" y="9" width="42" height="14" rx="4" fill="#ffb347" opacity=".92"/><g fill="#e9edf6"><rect x="11" y="28" width="11" height="9" rx="2.6"/><rect x="26.5" y="28" width="11" height="9" rx="2.6"/><rect x="11" y="41" width="11" height="11" rx="2.6"/></g><g fill="#ff9f43"><rect x="42" y="28" width="11" height="9" rx="2.6"/><rect x="42" y="41" width="11" height="11" rx="2.6"/><rect x="26.5" y="41" width="11" height="11" rx="2.6"/></g>`),
  clock: TILE('ag-ck', '#ffffff', '#e8edf5', `<circle cx="32" cy="32" r="22" fill="#f9fbff" stroke="#1e6bd6" stroke-width="3.4"/><path d="M32 18v14l9 6" fill="none" stroke="#172033" stroke-width="3.4" stroke-linecap="round" stroke-linejoin="round"/><path d="M32 32l9-6" fill="none" stroke="#e5484d" stroke-width="2" stroke-linecap="round"/><circle cx="32" cy="32" r="2.4" fill="#172033"/>`),
  dictionary: TILE('ag-di', '#0f6a70', '#35b5ae', `<path d="M13 17c6-1.8 12-1.2 17 2v29c-5-3.2-11-3.8-17-2V17ZM51 17c-6-1.8-12-1.2-17 2v29c5-3.2 11-3.8 17-2V17Z" fill="rgba(255,255,255,.9)"/><path d="M30 19v29" stroke="#0f6a70" stroke-width="1.6" opacity=".35"/><path d="M18 25h7M18 30h7M18 35h6M39 25h7M39 30h7" stroke="#1a8d8f" stroke-width="2" stroke-linecap="round"/>`),
  edge: TILE('ag-ed', '#0b6fd0', '#39c5ec', `<circle cx="16" cy="10" r="24" fill="rgba(255,255,255,.16)"/><path d="M46.8 20.8c-4.2-4.6-12.8-4.8-17.8.8-5.8 6.4-3.8 17 3.6 21 5.8 3.2 13.6 2 17.2-2.8-7.8 2.8-15.6-.2-16.8-5.8 9.8.2 16.2-5.6 13.8-13.2Z" fill="#fff"/>`),
  spotify: TILE('ag-sy', '#22c55e', '#0f9d58', `<circle cx="32" cy="32" r="21" fill="rgba(0,0,0,.16)"/><path d="M21 25.5c8-2.4 16.5-1.6 23 1.8M22.8 32.5c6.4-1.8 13-1 18 1.6M24.6 39.2c4.8-1.2 9.6-.6 13.4 1.2" fill="none" stroke="#fff" stroke-width="3.8" stroke-linecap="round"/>`),
  acrobat: TILE('ag-ac', '#b92424', '#f25b52', `<path d="M12 45c8-2 14-8 20-19 3-5.6 6.5-9 10-9 3.6 0 5.6 3.2 4.6 7-1.2 4.8-7.6 8.4-15 9.8-6 1.1-13 1.4-19.6 11.2Z" fill="none" stroke="#fff" stroke-width="3.8" stroke-linecap="round" stroke-linejoin="round"/><path d="M34 46c4-6 9-12 17-15" fill="none" stroke="rgba(255,255,255,.7)" stroke-width="3.4" stroke-linecap="round"/>`),
  notion: TILE('ag-no', '#ffffff', '#e9ecf2', `<rect x="14" y="12" width="36" height="40" rx="5" fill="none" stroke="#1b1e25" stroke-width="3.2"/><path d="M23 42V22l18 20V22" fill="none" stroke="#1b1e25" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/>`),
  paint: TILE('ag-pa', '#2c6fe0', '#66aeff', `<path d="M32 14a18 18 0 1 0 0 36c3 0 4.8-1.8 4.8-4 0-1.4-.6-2.3-1.4-3.3-.6-.8-1.2-1.6-1.2-2.7 0-2.2 1.8-3.8 4-3.8h4.2a5.6 5.6 0 0 0 5.6-5.6C48 21.4 40.8 14 32 14Z" fill="#fff"/><circle cx="22" cy="28" r="2.6" fill="#e5484d"/><circle cx="28" cy="21.5" r="2.6" fill="#ffb347"/><circle cx="36.5" cy="22" r="2.6" fill="#1db954"/><circle cx="42" cy="28.5" r="2.6" fill="#2b8cff"/>`),
  weather: TILE('ag-we', '#1878d8', '#58b8f2', `<circle cx="25" cy="24" r="10.5" fill="#ffd24a"/><path d="M19 44h24a8 8 0 0 0 1.4-15.9A11.8 11.8 0 0 0 21.6 30 7.2 7.2 0 0 0 19 44Z" fill="#fff"/>`),
  mail: TILE('ag-ml', '#1264d8', '#56abff', `<rect x="10" y="17" width="44" height="31" rx="6" fill="rgba(255,255,255,.94)"/><path d="m13 21 19 14 19-14" fill="none" stroke="#1b74e4" stroke-width="3.2" stroke-linejoin="round"/>`),
  todo: TILE('ag-td', '#1f5fd8', '#5b9bff', `<circle cx="32" cy="32" r="18" fill="none" stroke="rgba(255,255,255,.5)" stroke-width="3.4"/><path d="m23 32.5 6.4 6.4L42 25.6" fill="none" stroke="#fff" stroke-width="4.6" stroke-linecap="round" stroke-linejoin="round"/>`),
  snipping: TILE('ag-sn', '#d63a3f', '#ff7c6c', `<circle cx="21" cy="40" r="7" fill="none" stroke="#fff" stroke-width="3.6"/><circle cx="43" cy="40" r="7" fill="none" stroke="#fff" stroke-width="3.6"/><path d="M25 35 42 14M39 35 22 14" stroke="#fff" stroke-width="3.6" stroke-linecap="round"/>`),
  translator: TILE('ag-tr', '#0b8682', '#43c8bd', `<path d="M12 18h22M23 13v5c0 8-4.6 14.4-11 18M17 25c2 4.4 5.8 8 10.6 10.4" fill="none" stroke="#fff" stroke-width="3.6" stroke-linecap="round" stroke-linejoin="round"/><path d="m31 48 9-22 9 22M34.2 41h11.6" fill="none" stroke="#fff" stroke-width="3.6" stroke-linecap="round" stroke-linejoin="round"/>`),
  store: TILE('ag-sr', '#303846', '#59657a', `<path d="M17 25h30l-2.4 24a3 3 0 0 1-3 2.6H22.4a3 3 0 0 1-3-2.6L17 25Z" fill="rgba(255,255,255,.92)"/><path d="M24 27v-5a8 8 0 0 1 16 0v5" fill="none" stroke="#fff" stroke-width="3.6" stroke-linecap="round"/><path d="M26 37h12" stroke="#4b5563" stroke-width="3" stroke-linecap="round"/>`),
  media: TILE('ag-md', '#c93b72', '#ff8a5c', `<circle cx="32" cy="32" r="20" fill="rgba(255,255,255,.2)"/><path d="M27 21.5v21l18-10.5-18-10.5Z" fill="#fff"/>`),
  _default: TILE('ag-df', '#6b7280', '#9ca3af', `<rect x="17" y="17" width="30" height="30" rx="8" fill="rgba(255,255,255,.85)"/>`)
};

export const APP_ICON_URLS: Record<string, string> = Object.fromEntries(
  Object.entries(APP_ICONS).map(([id, svg]) => [id, 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg)]),
);

/** Data URL for an app tile (falls back to the neutral default tile). */
export function appIconUrl(id: string): string {
  return APP_ICON_URLS[id] ?? APP_ICON_URLS._default;
}

/** Inline app tile markup. Real provider app results carry an executable path; map it to the matching tile. */
export function appIconKey(id: string): string {
  if (APP_ICONS[id]) return id;
  const p = id.toLowerCase();
  const rules: Array<[RegExp, string]> = [
    [/notepad/, "onenote"], [/msedge|edge/, "edge"], [/chrome/, "edge"], [/explorer/, "explorer"],
    [/cmd\.exe|powershell|windowsterminal|wt\.exe|conhost/, "terminal"], [/code\.exe/, "vscode"],
    [/calc/, "calculator"], [/spotify/, "spotify"], [/outlook/, "outlook"], [/teams/, "teams"],
    [/winword/, "word"], [/excel/, "excel"], [/onenote/, "notes"], [/settings|immersivecontrolpanel/, "settings"],
    [/photos/, "photos"], [/paint/, "paint"], [/store/, "store"], [/acrobat|reader/, "acrobat"],
    [/notion/, "notion"], [/figma/, "figma"], [/sift/, "sift"], [/snipping/, "snipping"],
    [/translator/, "translator"], [/media|wmplayer/, "media"], [/mail/, "mail"], [/todo/, "todo"],
  ];
  for (const [re, key] of rules) if (re.test(p)) return key;
  return "_default";
}

function nameHash(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

/** Polished squircle fallback for executables without a mapped tile: deterministic hue + initial. */
function genericAppTile(id: string): string {
  const base = id.split(/[\\/]/).pop() || id;
  const stem = base.replace(/\.(exe|lnk|app|com|bat|cmd)$/i, "").replace(/[^a-z0-9]+/gi, " ").trim();
  const letters = stem
    .split(/\s+/)
    .map((w) => w[0])
    .filter(Boolean)
    .slice(0, 2)
    .join("")
    .toUpperCase() || "A";
  const h = nameHash(id);
  const hue = h % 360;
  const c1 = `hsl(${hue}, 68%, 62%)`;
  const c2 = `hsl(${(hue + 28) % 360}, 60%, 38%)`;
  const gid = `ag-g${h.toString(36)}`;
  return `<svg viewBox="0 0 64 64" xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="${gid}" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${c1}"/><stop offset="1" stop-color="${c2}"/></linearGradient></defs><rect x="2" y="2" width="60" height="60" rx="16" fill="url(#${gid})"/><rect x="2.5" y="2.5" width="59" height="59" rx="15.5" fill="none" stroke="rgba(255,255,255,.34)" stroke-width="1"/><circle cx="16" cy="8" r="22" fill="rgba(255,255,255,.14)"/><text x="32" y="41" text-anchor="middle" font-family="Inter, Segoe UI, Arial, sans-serif" font-size="${letters.length > 1 ? 23 : 28}" font-weight="700" letter-spacing="-.5" fill="rgba(255,255,255,.95)">${letters}</text></svg>`;
}

export function appIconMarkup(id: string, size = 40): string {
  const key = appIconKey(id);
  const inner = key === "_default" && id && id !== "sift" ? genericAppTile(id) : APP_ICONS[key] ?? APP_ICONS._default;
  return '<span class="app-icon" style="width:' + size + 'px;height:' + size + 'px;flex-basis:' + size + 'px" aria-hidden="true">' + inner + '</span>';
}

export interface ArtCfg {
  base: [string, string, string, string];
  gx: number;
  gy: number;
  glowA: string;
  glowB: string;
  r1: [string, string, string];
  r2: [string, string, string];
  accent: string;
  orb: { x: number; y: number; r: number };
  card: { x: number; y: number; w: number; h: number; rot: number };
}
export const ART_CFG: Record<string, ArtCfg> = {
  hero: {
    base: ['#030a1c', '#08265e', '#0c5cb2', '#07142f'], gx: .72, gy: .14, glowA: '#ffe0ae', glowB: '#ff9a63',
    r1: ['#a6f5ff', '#3db6ff', '#1a43cc'], r2: ['#d6fbff', '#3cbbff', '#08287a'], accent: '#ffb37d', orb: { x: 402, y: 252, r: 132 }, card: { x: 604, y: 318, w: 86, h: 50, rot: -16 }
  },
  panelLight: {
    base: ['#fdf3e6', '#f9d8c0', '#c7d8f4', '#8bafe6'], gx: .24, gy: .20, glowA: '#fffdf5', glowB: '#ffc891',
    r1: ['#ffffff', '#ffd2ad', '#ff9e8c'], r2: ['#eef8ff', '#a9d4ff', '#5d8fe8'], accent: '#ffffff', orb: { x: 470, y: 250, r: 124 }, card: { x: 236, y: 330, w: 80, h: 46, rot: 14 }
  },
  panelDark: {
    base: ['#09051b', '#281057', '#6b2a83', '#101b4a'], gx: .78, gy: .18, glowA: '#ffc48a', glowB: '#ff6fa8',
    r1: ['#ffd2ea', '#ff7fbc', '#7838e8'], r2: ['#bdf3ff', '#5cc9ff', '#222d9e'], accent: '#ffcc8f', orb: { x: 380, y: 256, r: 130 }, card: { x: 592, y: 318, w: 86, h: 50, rot: -14 }
  },
  study: {
    base: ['#031a22', '#0a4b57', '#16978f', '#082b48'], gx: .26, gy: .16, glowA: '#fff0c2', glowB: '#ffc56d',
    r1: ['#dcfff4', '#52e0c2', '#137a95'], r2: ['#f1fffb', '#63d9ff', '#0c4c85'], accent: '#ffe4a6', orb: { x: 500, y: 250, r: 122 }, card: { x: 250, y: 330, w: 82, h: 46, rot: 12 }
  },
  tide: {
    base: ['#041226', '#0a3878', '#1693ba', '#0b244a'], gx: .76, gy: .80, glowA: '#ffe3c2', glowB: '#ff9f6f',
    r1: ['#c5fbff', '#43c4ff', '#1446c7'], r2: ['#e9fdff', '#4bb8ff', '#0a2c83'], accent: '#9df3ff', orb: { x: 560, y: 260, r: 106 }, card: { x: 200, y: 310, w: 76, h: 42, rot: -12 }
  }
};

export function artSVG(kind: string): string {
  if (_artCache[kind]) return _artCache[kind];
  const c: ArtCfg = ART_CFG[kind] || ART_CFG.hero;
  const k = 'art' + kind;
  const W = 800, H = 520;
  const o = c.orb, cd = c.card;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}">
<defs>
  <linearGradient id="${k}bg" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${c.base[0]}"/><stop offset=".36" stop-color="${c.base[1]}"/><stop offset=".72" stop-color="${c.base[2]}"/><stop offset="1" stop-color="${c.base[3]}"/></linearGradient>
  <radialGradient id="${k}glow" cx="${c.gx}" cy="${c.gy}" r=".56"><stop offset="0" stop-color="${c.glowA}" stop-opacity=".95"/><stop offset=".38" stop-color="${c.glowB}" stop-opacity=".52"/><stop offset="1" stop-color="${c.glowB}" stop-opacity="0"/></radialGradient>
  <linearGradient id="${k}r1" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="${c.r1[0]}" stop-opacity=".92"/><stop offset=".48" stop-color="${c.r1[1]}" stop-opacity=".86"/><stop offset="1" stop-color="${c.r1[2]}" stop-opacity=".22"/></linearGradient>
  <linearGradient id="${k}r2" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="${c.r2[0]}" stop-opacity=".96"/><stop offset=".42" stop-color="${c.r2[1]}" stop-opacity=".8"/><stop offset="1" stop-color="${c.r2[2]}" stop-opacity=".28"/></linearGradient>
  <linearGradient id="${k}accent" x1="0" y1="1" x2="1" y2="0"><stop offset="0" stop-color="${c.glowA}" stop-opacity="0"/><stop offset=".5" stop-color="${c.glowA}" stop-opacity=".85"/><stop offset="1" stop-color="${c.glowB}" stop-opacity="0"/></linearGradient>
  <radialGradient id="${k}orb" cx=".32" cy=".24" r=".82"><stop offset="0" stop-color="#ffffff" stop-opacity=".62"/><stop offset=".3" stop-color="#d8f4ff" stop-opacity=".24"/><stop offset=".68" stop-color="${c.r2[1]}" stop-opacity=".2"/><stop offset="1" stop-color="#ffffff" stop-opacity=".42"/></radialGradient>
  <linearGradient id="${k}card" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#ffffff" stop-opacity=".55"/><stop offset=".5" stop-color="#ffffff" stop-opacity=".16"/><stop offset="1" stop-color="#ffffff" stop-opacity=".36"/></linearGradient>
  <clipPath id="${k}clip"><circle cx="${o.x}" cy="${o.y}" r="${o.r - 2}"/></clipPath>
  <filter id="${k}b1" x="-20%" y="-30%" width="140%" height="160%"><feGaussianBlur stdDeviation="18"/></filter>
  <filter id="${k}b2" x="-20%" y="-30%" width="140%" height="160%"><feGaussianBlur stdDeviation="9"/></filter>
  <filter id="${k}b3" x="-20%" y="-40%" width="140%" height="180%"><feGaussianBlur stdDeviation="3.5"/></filter>
  <filter id="${k}grain"><feTurbulence type="fractalNoise" baseFrequency=".82" numOctaves="2" stitchTiles="stitch"/><feColorMatrix type="saturate" values="0"/><feComponentTransfer><feFuncA type="linear" slope=".22"/></feComponentTransfer></filter>
</defs>
<rect width="${W}" height="${H}" fill="url(#${k}bg)"/>
<rect width="${W}" height="${H}" fill="url(#${k}glow)"/>
<g filter="url(#${k}b1)">
  <path d="M -90 360 C 90 200 260 440 470 292 C 630 178 720 214 900 150 L 900 620 L -90 620 Z" fill="url(#${k}r1)" opacity=".82"/>
  <path d="M 860 330 C 690 190 540 410 320 300 C 170 222 60 260 -60 340 L -60 -40 L 860 -40 Z" fill="url(#${k}r2)" opacity=".34"/>
</g>
<g filter="url(#${k}b2)">
  <path d="M -90 470 C 120 340 300 528 520 388 C 680 284 770 326 900 262 L 900 620 L -90 620 Z" fill="url(#${k}r2)" opacity=".92"/>
  <path d="M 890 102 C 760 54 690 120 590 182 C 500 238 420 226 340 206 C 470 268 610 228 704 168 C 778 120 830 112 890 102 Z" fill="url(#${k}r1)" opacity=".55"/>
</g>
<g filter="url(#${k}b3)" fill="none" stroke-linecap="round">
  <path d="M -30 302 C 108 150 232 384 430 286 C 590 206 690 126 832 138" stroke="${c.accent}" stroke-opacity=".64" stroke-width="7"/>
  <path d="M 36 252 C 150 128 258 334 428 230 C 566 146 660 98 790 104" stroke="#ffffff" stroke-opacity=".5" stroke-width="2.6"/>
  <path d="M 130 505 C 280 404 430 468 600 360 C 700 298 760 272 860 246" stroke="url(#${k}accent)" stroke-width="6" stroke-opacity=".72"/>
  <path d="M 460 470 C 540 380 636 316 782 242" stroke="#ffffff" stroke-opacity=".28" stroke-width="2"/>
</g>
<ellipse cx="${o.x + 16}" cy="${o.y + o.r + 28}" rx="${o.r * .82}" ry="20" fill="#020714" opacity=".42" filter="url(#${k}b2)"/>
<g>
  <circle cx="${o.x}" cy="${o.y}" r="${o.r}" fill="url(#${k}orb)"/>
  <g clip-path="url(#${k}clip)" opacity=".86">
    <path d="M ${o.x - o.r} ${o.y + 18} C ${o.x - o.r * .3} ${o.y - 18} ${o.x + o.r * .2} ${o.y + 68} ${o.x + o.r} ${o.y - 22} L ${o.x + o.r} ${o.y + 30} C ${o.x + o.r * .2} ${o.y + 112} ${o.x - o.r * .3} ${o.y + 36} ${o.x - o.r} ${o.y + 66} Z" fill="url(#${k}r2)" opacity=".86" transform="translate(0 -64)"/>
    <path d="M ${o.x - o.r} ${o.y + 58} C ${o.x - o.r * .4} ${o.y + 10} ${o.x + o.r * .3} ${o.y + 118} ${o.x + o.r} ${o.y + 32} L ${o.x + o.r} ${o.y + 62} C ${o.x + o.r * .3} ${o.y + 140} ${o.x - o.r * .4} ${o.y + 40} ${o.x - o.r} ${o.y + 86} Z" fill="url(#${k}r1)" opacity=".8"/>
    <path d="M ${o.x - o.r * .62} ${o.y - o.r * .72} C ${o.x - o.r * .1} ${o.y - o.r * .98} ${o.x + o.r * .48} ${o.y - o.r * .86} ${o.x + o.r * .72} ${o.y - o.r * .42}" fill="none" stroke="#ffffff" stroke-opacity=".82" stroke-width="8" stroke-linecap="round" filter="url(#${k}b3)"/>
    <path d="M ${o.x - o.r * .88} ${o.y + o.r * .1} C ${o.x - o.r * .8} ${o.y + o.r * .42} ${o.x - o.r * .58} ${o.y + o.r * .68} ${o.x - o.r * .24} ${o.y + o.r * .82}" fill="none" stroke="${c.accent}" stroke-opacity=".78" stroke-width="5" stroke-linecap="round" filter="url(#${k}b3)"/>
  </g>
  <circle cx="${o.x}" cy="${o.y}" r="${o.r - 1.5}" fill="none" stroke="#ffffff" stroke-opacity=".56" stroke-width="2.6"/>
  <circle cx="${o.x}" cy="${o.y}" r="${o.r - 5}" fill="none" stroke="${c.glowA}" stroke-opacity=".26" stroke-width="1.2"/>
  <ellipse cx="${o.x + o.r * .52}" cy="${o.y - o.r * .56}" rx="9" ry="4" fill="#ffffff" opacity=".82" transform="rotate(34 ${o.x + o.r * .52} ${o.y - o.r * .56})"/>
  <circle cx="${o.x - o.r * .56}" cy="${o.y + o.r * .42}" r="3.2" fill="#ffffff" opacity=".7"/>
</g>
<g transform="rotate(${cd.rot} ${cd.x + cd.w / 2} ${cd.y + cd.h / 2})">
  <rect x="${cd.x + 3}" y="${cd.y + 10}" width="${cd.w}" height="${cd.h}" rx="${cd.h / 2}" fill="#020714" opacity=".3" filter="url(#${k}b2)"/>
  <rect x="${cd.x}" y="${cd.y}" width="${cd.w}" height="${cd.h}" rx="${cd.h / 2}" fill="url(#${k}card)" stroke="#ffffff" stroke-opacity=".62" stroke-width="1.6"/>
  <path d="M ${cd.x + 12} ${cd.y + cd.h - 13} C ${cd.x + cd.w * .34} ${cd.y + 8} ${cd.x + cd.w * .62} ${cd.y + cd.h - 6} ${cd.x + cd.w - 12} ${cd.y + 11}" fill="none" stroke="#ffffff" stroke-opacity=".62" stroke-width="2" stroke-linecap="round"/>
  <path d="M ${cd.x + 14} ${cd.y + 12} L ${cd.x + cd.w - 20} ${cd.y + 12}" stroke="#ffffff" stroke-opacity=".8" stroke-width="2.4" stroke-linecap="round"/>
</g>
<rect width="${W}" height="${H}" filter="url(#${k}grain)" opacity=".35" style="mix-blend-mode:overlay"/>
<rect width="${W}" height="${H}" fill="none" stroke="rgba(255,255,255,.14)" stroke-width="1.5"/>
</svg>`;
  _artCache[kind] = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg);
  return _artCache[kind];
}

export interface FileLook {
  c1: string;
  c2: string;
  c3: string;
  ink: string;
  label: string;
  glyph: string;
}
const TYPE_FAMILY: Record<string, Omit<FileLook, 'label'>> = {
  pdf: { c1: '#f5f6f9', c2: '#e5e8ef', c3: '#d8484d', ink: '#1a1f2b', glyph: 'invoice' },
  doc: { c1: '#eaf2ff', c2: '#d7e5ff', c3: '#2b6fd6', ink: '#16263f', glyph: 'lines' },
  xls: { c1: '#e9f8ef', c2: '#cdf0dc', c3: '#1b8f55', ink: '#0f2a1b', glyph: 'sheet' },
  ppt: { c1: '#fff1e6', c2: '#ffe0c7', c3: '#e0692a', ink: '#33190a', glyph: 'deck' },
  txt: { c1: '#3a4152', c2: '#596379', c3: '#a9b8d8', ink: '#fff', glyph: 'lines' },
  code: { c1: '#eef2ff', c2: '#dfe6ff', c3: '#3d5ae0', ink: '#141c3a', glyph: 'code' },
  img: { c1: '#e6fbfa', c2: '#c9f3f0', c3: '#0fa3a3', ink: '#0b2f2f', glyph: 'image' },
  zip: { c1: '#fff6df', c2: '#ffe9b8', c3: '#d99a1f', ink: '#3a2a08', glyph: 'deck' },
  app: { c1: '#e9edf5', c2: '#d7deea', c3: '#4b5b76', ink: '#131b29', glyph: 'code' },
  raw: { c1: '#f2f4f8', c2: '#e2e7f0', c3: '#5b6b86', ink: '#131b29', glyph: 'lines' },
};

const EXT_FAMILY: Record<string, keyof typeof TYPE_FAMILY> = {
  pdf: 'pdf',
  doc: 'doc', docx: 'doc', rtf: 'doc', odt: 'doc', pages: 'doc',
  md: 'txt', markdown: 'txt', txt: 'txt', log: 'txt',
  xls: 'xls', xlsx: 'xls', csv: 'xls', tsv: 'xls', ods: 'xls',
  ppt: 'ppt', pptx: 'ppt', odp: 'ppt', key: 'ppt',
  py: 'code', js: 'code', mjs: 'code', cjs: 'code', jsx: 'code', ts: 'code', tsx: 'code', rs: 'code', c: 'code', h: 'code', cc: 'code', cpp: 'code', hpp: 'code', cs: 'code', java: 'code', kt: 'code', go: 'code', rb: 'code', php: 'code', swift: 'code', sh: 'code', ps1: 'code', bat: 'code', cmd: 'code', json: 'code', yaml: 'code', yml: 'code', toml: 'code', xml: 'code', html: 'code', css: 'code', scss: 'code', sql: 'code', ini: 'code', cfg: 'code', env: 'code', lock: 'code',
  png: 'img', jpg: 'img', jpeg: 'img', webp: 'img', gif: 'img', bmp: 'img', svg: 'img', ico: 'img', heic: 'img', avif: 'img', tif: 'img', tiff: 'img', psd: 'img',
  zip: 'zip', rar: 'zip', '7z': 'zip', tar: 'zip', gz: 'zip', xz: 'zip', iso: 'zip',
  exe: 'app', lnk: 'app', msi: 'app', dll: 'app', sys: 'app', bat_: 'app',
  fig: 'raw', sketch: 'raw',
};

function lookForFile(_id: string | undefined, fileType: string | undefined): FileLook {
  const ext = (fileType || '').toLowerCase().replace(/^\./, '');
  if (ext) {
    const fam = EXT_FAMILY[ext] || 'raw';
    return { ...TYPE_FAMILY[fam], label: ext.slice(0, 5).toUpperCase() };
  }
  return { ...TYPE_FAMILY.raw, label: 'FILE' };
}

export function fileThumb(item: { id?: string; fileType?: string }): string {
  const type = (item.fileType || '').toLowerCase();
  const key = (item.id || 'default') + '|' + type;
  if (_thumbCache[key]) return _thumbCache[key];
  const L: FileLook = lookForFile(item.id, item.fileType);
  const typeLabel = (item.fileType || L.label || 'FILE').toUpperCase().slice(0, 5);
  let body = '';
  if (L.glyph === 'code') {
    body = `<path d="m29 29-7 7 7 7M41 29l7 7-7 7M37 26l-6 20" fill="none" stroke="rgba(255,255,255,.86)" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"/>`;
  } else if (L.glyph === 'image') {
    body = `<rect x="26" y="27" width="28" height="22" rx="4" fill="rgba(255,255,255,.82)"/><circle cx="34" cy="34" r="3" fill="#3aa9a9"/><path d="m28 45 7-7 5 5 4-4 7 7" fill="none" stroke="#2c7a7a" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round"/>`;
  } else if (L.glyph === 'tokens') {
    body = `<circle cx="33" cy="28" r="5.2" fill="#ff7a8a"/><circle cx="43" cy="28" r="5.2" fill="#7f8cff"/><circle cx="38" cy="36" r="5.2" fill="#5fe0c0"/><rect x="27" y="44" width="22" height="3.4" rx="1.7" fill="rgba(255,255,255,.65)"/><rect x="27" y="50" width="15" height="3.4" rx="1.7" fill="rgba(255,255,255,.35)"/>`;
  } else if (L.glyph === 'sheet') {
    body = `<g fill="rgba(255,255,255,.82)"><rect x="26" y="29" width="28" height="4.4" rx="1.2"/><rect x="26" y="35" width="12" height="4.4" rx="1.2"/><rect x="40" y="35" width="14" height="4.4" rx="1.2"/><rect x="26" y="41" width="12" height="4.4" rx="1.2"/><rect x="40" y="41" width="14" height="4.4" rx="1.2"/><rect x="26" y="47" width="20" height="4.4" rx="1.2" opacity=".6"/></g>`;
  } else if (L.glyph === 'deck') {
    body = `<rect x="26" y="28" width="28" height="18" rx="3" fill="rgba(255,255,255,.86)"/><rect x="31" y="33" width="11" height="3" rx="1.5" fill="#d8581f"/><rect x="31" y="38" width="17" height="2.4" rx="1.2" fill="rgba(30,20,10,.36)"/><path d="M36 52h8M40 46v6" stroke="rgba(255,255,255,.7)" stroke-width="2" stroke-linecap="round"/>`;
  } else if (L.glyph === 'invoice') {
    body = `<path d="M26 28h28M26 34h18M26 40h22M26 47h12" stroke="#96a0b4" stroke-width="2.6" stroke-linecap="round"/><rect x="40" y="44" width="14" height="8" rx="2.4" fill="#e5484d"/><path d="M43 48h8" stroke="#fff" stroke-width="1.8" stroke-linecap="round"/>`;
  } else if (L.glyph === 'brand') {
    body = `<circle cx="40" cy="36" r="11" fill="none" stroke="#3a2a1c" stroke-width="4"/><path d="M40 25v22M29 36h22" stroke="#b9854f" stroke-width="2.4"/><rect x="28" y="51" width="24" height="2.6" rx="1.3" fill="rgba(58,42,28,.5)"/>`;
  } else if (L.glyph === 'serif') {
    body = `<circle cx="43" cy="34" r="11" fill="rgba(255,255,255,.26)" stroke="rgba(255,255,255,.8)" stroke-width="1.6"/><circle cx="30" cy="43" r="6" fill="rgba(255,255,255,.2)" stroke="rgba(255,255,255,.6)" stroke-width="1.2"/><path d="M26 51h22" stroke="rgba(255,255,255,.8)" stroke-width="2.4" stroke-linecap="round"/>`;
  } else {
    body = `<path d="M27 28h26M27 34h20M27 40h24M27 46h14" stroke="rgba(255,255,255,.78)" stroke-width="2.6" stroke-linecap="round"/>`;
  }
  const labelInk = L.ink === '#fff' ? '#172033' : '#fff';
  const labelBg = L.ink === '#fff' ? '#ffffff' : '#172033';
  const uid = (nameHash(key) % 2147483647).toString(36);
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 80 80" width="80" height="80">
<defs>
  <linearGradient id="tp${uid}" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="${L.c1}"/><stop offset=".62" stop-color="${L.c2}"/><stop offset="1" stop-color="${L.c3}"/></linearGradient>
  <filter id="ts${uid}" x="-30%" y="-20%" width="160%" height="160%"><feDropShadow dx="0" dy="2.2" stdDeviation="2.2" flood-color="#0b1428" flood-opacity=".28"/></filter>
</defs>
<g filter="url(#ts${uid})">
  <rect x="18" y="5" width="44" height="70" rx="5" fill="#fbfcff"/>
  <path d="M18 10a5 5 0 0 1 5-5h31v25H18V10Z" fill="url(#tp${uid})"/>
  <rect x="18" y="10" width="44" height="20" fill="url(#tp${uid})" opacity=".96"/>
  ${body}
  <rect x="24" y="59" width="30" height="10.5" rx="3.4" fill="${labelBg}" opacity=".92"/>
  <text x="39" y="66.7" text-anchor="middle" font-family="Segoe UI, Arial, sans-serif" font-size="6.3" font-weight="700" letter-spacing=".5" fill="${labelInk}">${typeLabel}</text>
</g>
<path d="M62 5v8.5a3 3 0 0 1-3 3h-8" fill="none" stroke="rgba(15,25,45,.10)" stroke-width="1"/>
</svg>`;
  const url = 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg);
  _thumbCache[key] = url;
  return url;
}

export const FOLDER_SVG = (w = 40): string => `<svg viewBox="0 0 48 48" width="${w}" height="${w}" aria-hidden="true"><defs><linearGradient id="fg${w}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#ffdb70"/><stop offset="1" stop-color="#f1a41b"/></linearGradient></defs><path d="M4.5 13.5a3 3 0 0 1 3-3h10.2l4.2 4.4H40.5a3 3 0 0 1 3 3V36.5a3 3 0 0 1-3 3h-33a3 3 0 0 1-3-3v-23Z" fill="url(#fg${w})"/><path d="M4.5 19.2h42" stroke="rgba(255,255,255,.42)" stroke-width="1.4"/><path d="M7.5 19.2h33l-1.9 19.6a2.4 2.4 0 0 1-2.4 2.2H11.8a2.4 2.4 0 0 1-2.4-2.2L7.5 19.2Z" fill="rgba(255,243,196,.28)"/></svg>`;

export const WIKIPEDIA_MARKUP = '<span class="app-icon" style="width:28px;height:28px;flex-basis:28px;box-shadow:none"><svg viewBox="0 0 64 64"><rect x="2" y="2" width="60" height="60" rx="16" fill="#f8f9fb"/><text x="32" y="45" text-anchor="middle" font-family="Georgia, serif" font-size="38" font-weight="700" fill="#17191f">W</text></svg></span>';

/** Render a Folder SVG markup string at a given pixel size. */
export function folderMarkup(size = 40): string {
  return FOLDER_SVG(size);
}
