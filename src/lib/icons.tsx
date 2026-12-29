import React from "react";
import { DESIGN_ICON_INNER } from "./designIcons";
import { GLYPHS } from "./glyphs";
import { APP_ICON_COLORS, appIconKey, appIconMarkup, fileThumb, folderMarkup, WIKIPEDIA_MARKUP } from "./mock/graphics";
import type { ClipItem, SpotItem } from "./mock/data";
import type { IconDirection, IconState, IconTone } from "./types";
import { useAppIcon, useFileIcon } from "./fileIcons";

export function Glyph({ name, size = 19, className = "", strokeWidth = 1.8 }: { name: string; size?: number; className?: string; strokeWidth?: number }) {
  const inner = GLYPHS[name] ?? DESIGN_ICON_INNER[name] ?? "";
  return (
    <svg
      className={`glyph ${className}`.trim()}
      viewBox="0 0 24 24"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      dangerouslySetInnerHTML={{ __html: inner }}
    />
  );
}

export function AppIcon({ id, size = 40, className = "" }: { id: string; size?: number; className?: string }) {
  return (
    <span
      className={`app-icon-wrap ${className}`.trim()}
      style={{ display: "inline-flex", flex: "none" }}
      dangerouslySetInnerHTML={{ __html: appIconMarkup(id, size) }}
    />
  );
}

/** Brand-tinted monogram tile for a search engine (no trademarked logo artwork). */
export function EngineTile({
  color,
  initial,
  size = 40,
  className = "",
}: {
  color?: string;
  initial?: string;
  size?: number;
  className?: string;
}) {
  const tint = /^#[0-9a-fA-F]{3,8}$/.test((color || "").trim()) ? (color as string).trim() : "#5B8DEF";
  const mono = (initial || "?").trim().slice(0, 2).toUpperCase() || "?";
  return (
    <span
      className={`engine-tile ${className}`.trim()}
      style={{ ["--engine-tile" as string]: tint, ["--engine-tile-size" as string]: `${size}px` }}
      aria-hidden="true"
    >
      <span className="engine-tile-mono">{mono}</span>
    </span>
  );
}

export function appColor(id: string): string {
  return APP_ICON_COLORS[appIconKey(id)] ?? APP_ICON_COLORS._default ?? "#7a5af8";
}

function Badge({ size, cls = "", children }: { size: number; cls?: string; children: React.ReactNode }) {
  return (
    <span className={`badge ${cls}`.trim()} style={{ ["--badge" as string]: `${size}px` }}>
      {children}
    </span>
  );
}

function Svg({ html, style, className }: { html: string; style?: React.CSSProperties; className?: string }) {
  return <span className={className} style={style} dangerouslySetInnerHTML={{ __html: html }} />;
}

/** Real Windows shell icon for file/folder/image results; keeps `fallback` until resolved. */
function FileBackedIcon({ item, size, fallback }: { item: SpotItem; size: number; fallback: React.ReactNode }) {
  const url = useFileIcon(item, size);
  if (url) {
    return (
      <span className="file-os-icon" style={{ width: size, height: size }} aria-hidden="true">
        <img src={url} alt="" draggable={false} />
      </span>
    );
  }
  return <>{fallback}</>;
}

/** Real Windows shell icon for application results (`IconRef::App`); keeps the drawn tile until resolved. */
function AppBackedIcon({ path, size, fallback }: { path: string; size: number; fallback: React.ReactNode }) {
  const url = useAppIcon(path, size);
  if (url) {
    return (
      <span className="file-os-icon app-os-icon" style={{ width: size, height: size }} aria-hidden="true">
        <img src={url} alt="" draggable={false} />
      </span>
    );
  }
  return <>{fallback}</>;
}

function ItemIconBase({ item, size = 40 }: { item: SpotItem; size?: number }) {
  switch (item.kind) {
    case "app": {
      const fallback = <AppIcon id={item.appId || "sift"} size={size} />;
      return item.iconPath ? <AppBackedIcon path={item.iconPath} size={size} fallback={fallback} /> : fallback;
    }
    case "image":
      return (
        <FileBackedIcon
          item={item}
          size={size}
          fallback={
            <Badge size={size} cls="badge-doc">
              <img className="badge-img" src={fileThumb({ fileType: item.fileType || "png" })} alt="" />
            </Badge>
          }
        />
      );
    case "folder":
      return (
        <FileBackedIcon
          item={item}
          size={size}
          fallback={
            <span className="badge badge-folder" style={{ ["--badge" as string]: `${size}px` }}>
              <Svg html={folderMarkup(size)} />
            </span>
          }
        />
      );
    case "contact":
      return (
        <Badge size={size}>
          <span className={`avatar ${item.avatarClass || ""}`.trim()}>
            <span>{item.initials || ""}</span>
          </span>
        </Badge>
      );
    case "event":
      return (
        <Badge size={size}>
          <span className={`cal-tile${item.calendarName === "Design" ? " is-blue" : ""}`}>
            <span className="ct-mon">{item.dateMon}</span>
            <span className="ct-day">{item.dateDay}</span>
          </span>
        </Badge>
      );
    case "file":
      return (
        <FileBackedIcon
          item={item}
          size={size}
          fallback={
            <Badge size={size} cls="badge-doc">
              <img className="badge-img" src={fileThumb(item)} alt="" />
            </Badge>
          }
        />
      );
    case "mail":
    case "chat":
      return <AppIcon id={item.appId || "outlook"} size={size} />;
    case "setting":
      return <AppIcon id="settings" size={size} />;
    case "action":
      return <AppIcon id={item.appId || "sift"} size={size} />;
    case "calc":
      return (
        <Badge size={size}>
          <span className="calc-badge">=</span>
        </Badge>
      );
    case "dictionary":
      return <AppIcon id="dictionary" size={size} />;
    case "stock":
      return (
        <Badge size={size} cls="badge-stock">
          <span className="stock-badge-tile">
            <Glyph name="chart" size={Math.round(size * 0.54)} strokeWidth={2} />
          </span>
        </Badge>
      );
    case "wiki":
    case "wiki-search":
      return (
        <Svg
          html={WIKIPEDIA_MARKUP}
          style={{ width: size, height: size, flexBasis: size, boxShadow: "var(--thumb-shadow)", borderRadius: "23%" }}
        />
      );
    case "engine":
      return (
        <EngineTile
          color={item.engineColor}
          initial={item.engineInitial || (item.engineLabel || item.title || "?").slice(0, 1)}
          size={size}
        />
      );
    case "web":
      return <AppIcon id="edge" size={size} />;
    default:
      return (
        <Badge size={size} cls="badge-soft">
          <Glyph name="doc" size={Math.round(size * 0.5)} />
        </Badge>
      );
  }
}

const ICON_TONE_TEXT: Record<IconTone, string> = {
  positive: "Positive",
  negative: "Negative",
  neutral: "Neutral",
  warning: "Warning",
  stale: "Cached quote",
};

const ICON_DIRECTION_TEXT: Record<IconDirection, string> = {
  up: "rising",
  down: "falling",
  flat: "unchanged",
};

/** Non-color glyph for a state badge: arrows for direction, clock for stale, warning mark. */
function iconStateGlyph(state: IconState): string {
  if (state.tone === "stale") return "clock";
  if (state.tone === "warning") return "warning";
  if (state.direction === "up") return "arrowUp";
  if (state.direction === "down") return "arrowDown";
  if (state.direction === "flat") return "minimize";
  if (state.tone === "positive") return "arrowUp";
  if (state.tone === "negative") return "arrowDown";
  return "minimize";
}

/** Accessible label / tooltip so live state never relies on color alone. */
export function iconStateLabel(state: IconState): string {
  const head = [ICON_TONE_TEXT[state.tone] ?? "State", state.direction ? ICON_DIRECTION_TEXT[state.direction] : ""]
    .filter(Boolean)
    .join(", ");
  return state.label ? `${head}: ${state.label}` : head;
}

export function ItemIcon({ item, size = 40 }: { item: SpotItem; size?: number }) {
  const state = item.iconState;
  const base = <ItemIconBase item={item} size={size} />;
  if (!state) return base;
  const isStock = item.kind === "stock";
  const badgeSize = Math.max(13, Math.round(size * 0.32));
  const label = iconStateLabel(state);
  return (
    <span
      className={`icon-state tone-${state.tone}${isStock ? " is-stock" : ""}`}
      style={{ width: size, height: size, ["--state-badge" as string]: `${badgeSize}px` }}
      role="img"
      aria-label={label}
      title={label}
    >
      {base}
      {!isStock ? <span className="icon-state-tint" aria-hidden="true" /> : null}
      <span className="icon-state-badge" aria-hidden="true">
        <Glyph name={iconStateGlyph(state)} size={Math.max(8, Math.round(badgeSize * 0.62))} strokeWidth={2.5} />
      </span>
    </span>
  );
}

export function ClipIcon({ clip, size = 40 }: { clip: ClipItem; size?: number }) {
  let base: React.ReactNode;
  if (clip.kind === "image") {
    base = (
      <span className="soft-tile" style={{ ["--tile" as string]: "#0fa3a3" }}>
        <Glyph name="image" size={22} />
      </span>
    );
  } else if (clip.kind === "file") {
    const m = (clip.title || "").match(/\.([a-z0-9]{1,8})$/i);
    base = <img className="badge-img" src={fileThumb({ fileType: m ? m[1] : "file" })} alt="" style={{ borderRadius: 9 }} />;
  } else if (clip.kind === "link") {
    base = (
      <span className="soft-tile" style={{ ["--tile" as string]: "#2f7fe8" }}>
        <Glyph name="link" size={22} />
      </span>
    );
  } else if (clip.mono) {
    base = (
      <span className="soft-tile is-dark" style={{ ["--tile" as string]: "#5b8cff" }}>
        <Glyph name="terminal" size={22} />
      </span>
    );
  } else {
    base = (
      <span className="soft-tile" style={{ ["--tile" as string]: "#6b7a92" }}>
        <Glyph name="doc" size={22} />
      </span>
    );
  }
  return (
    <span className="badge" style={{ ["--badge" as string]: `${size}px` }}>
      {base}
      <span className="src-badge">
        <AppIcon id={clip.sourceApp || "edge"} size={18} />
      </span>
    </span>
  );
}

function escapeRe(t: string): string {
  return t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** Highlights query tokens (2+ chars) inside text, mirroring the prototype. */
export function Highlight({ text, q }: { text: string; q: string }) {
  const raw = String(text ?? "");
  const tokens = String(q || "").trim().split(/\s+/).filter((t) => t.length > 1);
  if (!tokens.length) return <>{raw}</>;
  const re = new RegExp("(" + tokens.map(escapeRe).join("|") + ")", "ig");
  const parts = raw.split(re);
  return (
    <>
      {parts.map((part, i) =>
        i % 2 ? <mark key={i}>{part}</mark> : <React.Fragment key={i}>{part}</React.Fragment>,
      )}
    </>
  );
}

export function Keycaps({ str }: { str: string }) {
  return (
    <>
      {String(str || "")
        .split("")
        .map((ch, i) => (
          <kbd key={i}>{ch}</kbd>
        ))}
    </>
  );
}
