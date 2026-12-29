import React, { useEffect, useLayoutEffect, useRef } from "react";
import { Glyph, ItemIcon } from "../lib/icons";
import { playQuickLookIn, takeQuickLookOrigin, type ZoomOrigin } from "../lib/motion";
import { canQuickLookItem, fileFamilyOf } from "../lib/results";
import {
  SHORTCUT_FORMAT_LABEL,
  SHORTCUT_KIND_LABEL,
  SHORTCUT_TYPE_LABEL,
  isShortcutFile,
  shortcutDisplayPath,
} from "../lib/shortcuts";
import type { SpotItem } from "../lib/mock/data";
import type { OverlayOps } from "./model";

function formatBytes(n?: number): string {
  if (n === undefined || n === null || !Number.isFinite(n)) return "—";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function quickList(ops: OverlayOps): string[] {
  const sc = document.getElementById("body-scroll");
  if (!sc) return [];
  return Array.from(sc.querySelectorAll<HTMLElement>(".sel-item"))
    .map((el) => el.dataset.id || "")
    .filter((id) => canQuickLookItem(ops.itemFor(id)));
}

function RealQuickLookBody({ item }: { item: SpotItem }) {
  const pv = item.preview;
  const meta = item.metadata || {};
  const pvFile = pv && pv.type === "file" ? pv : null;
  const family = fileFamilyOf(item);
  const shortcut = isShortcutFile(item);
  const kindLabel =
    item.kind === "folder"
      ? "Folder"
      : shortcut
        ? SHORTCUT_KIND_LABEL
        : family === "pdf"
          ? "PDF document"
          : family === "image"
            ? "Image"
            : family === "media"
              ? "Media file"
              : family === "doc"
                ? "Document"
                : (item.fileType || "file").toUpperCase();
  const sizeText = pvFile?.sizeBytes != null ? formatBytes(pvFile.sizeBytes) : meta.sizeBytes ? formatBytes(Number(meta.sizeBytes)) : item.size || "—";
  const modifiedText = pvFile?.modifiedUnix
    ? new Date(pvFile.modifiedUnix * 1000).toLocaleString(undefined, { year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })
    : meta.modifiedMs
      ? new Date(Number(meta.modifiedMs)).toLocaleString(undefined, { year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })
      : item.modified || "—";
  const pathText = pvFile?.path || item.path || meta.path || "";
  const facts: Array<[string, string]> = [
    ["Kind", kindLabel],
    ["Format", item.kind === "folder" ? "Folder" : shortcut ? SHORTCUT_FORMAT_LABEL : (item.fileType || pvFile?.kind || "—").toString().toUpperCase()],
    ["Size", sizeText],
    ["Modified", modifiedText],
  ];
  if (pathText) facts.push(["Location", shortcut ? shortcutDisplayPath(pathText) : pathText]);
  if (item.snippet) facts.push(["Match", "Indexed content"]);

  const textPreview = pv && pv.type === "text" ? pv : null;
  return (
    <div className="ql-pdf">
      <div
        style={{
          width: 440,
          maxWidth: "92%",
          height: "100%",
          maxHeight: 498,
          background: "var(--pill-bg-strong, var(--pill-bg))",
          color: "var(--ink)",
          borderRadius: 18,
          padding: "26px 28px",
          display: "flex",
          flexDirection: "column",
          gap: 16,
          boxShadow: "0 22px 48px -12px rgba(25, 35, 60, .45), 0 0 0 .5px rgba(20, 30, 50, .12)",
          overflow: "hidden",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 14, minWidth: 0 }}>
          <ItemIcon item={item} size={54} />
          <div style={{ minWidth: 0 }}>
            <div style={{ fontSize: 10, fontWeight: 700, letterSpacing: ".1em", textTransform: "uppercase", color: "var(--ink-3)" }}>Quick Look</div>
            <div style={{ fontFamily: "var(--font-display)", fontSize: 20, fontWeight: 650, letterSpacing: "-.02em", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{item.title}</div>
            {item.sub ? <div style={{ fontSize: 12, color: "var(--ink-3)", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{item.sub}</div> : null}
          </div>
        </div>
        <div style={{ borderTop: "1px solid var(--hair)", paddingTop: 8 }}>
          {facts.map(([k, v]) => (
            <div className="pv-meta-row" key={k}>
              <span className="k">{k}</span>
              <span className="v">{v}</span>
            </div>
          ))}
        </div>
        {textPreview ? (
          <div style={{ minHeight: 0, overflow: "auto" }}>
            <div className="pv-sec-title">Preview</div>
            <p className="pv-snippet" style={{ whiteSpace: "pre-line" }}>{textPreview.body}</p>
          </div>
        ) : item.snippet ? (
          <div style={{ minHeight: 0, overflow: "auto" }}>
            <div className="pv-sec-title">Indexed excerpt</div>
            <p className="pv-snippet">{item.snippet}</p>
          </div>
        ) : null}
        {!textPreview ? (
          <div style={{ marginTop: "auto", padding: "10px 12px", borderRadius: 10, background: "var(--recess)", color: "var(--ink-2)", fontSize: 12, lineHeight: 1.45 }}>
            <b>Content rendering isn't available in Quick Look yet.</b> Press Enter to open this item with its default app.
          </div>
        ) : null}
      </div>
    </div>
  );
}

export function QuickLook({
  ops,
  shellStyle,
  entering = false,
  origin = null,
}: {
  ops: OverlayOps;
  shellStyle: React.CSSProperties;
  entering?: boolean;
  origin?: ZoomOrigin | null;
}) {
  const s = ops.state;
  const sectionRef = useRef<HTMLElement>(null);
  const playedRef = useRef(false);
  const originRef = useRef<ZoomOrigin | null>(origin);
  if (origin && !originRef.current) originRef.current = origin;
  useEffect(() => {
    if (!s.quickLookOpen) {
      playedRef.current = false;
      originRef.current = null;
    }
  }, [s.quickLookOpen]);
  const shellW = parseFloat(String(shellStyle.width ?? 0));
  const shellH = parseFloat(String(shellStyle.height ?? 0));
  useLayoutEffect(() => {
    const el = sectionRef.current;
    if (!el || !s.quickLookOpen || !entering || playedRef.current) return;
    // Wait for the layout event that snaps the Quick Look window/shell to its 820×642 geometry.
    if (Math.abs(shellW - 820) > 1 || Math.abs(shellH - 642) > 1) return;
    playedRef.current = true;
    // Suppress the base CSS opacity/transform transition while handing off from the
    // hidden `is-entering` state to the zoom animation, so only the zoom plays.
    el.style.transition = "none";
    el.style.opacity = "1";
    el.classList.remove("is-entering");
    void el.offsetWidth;
    requestAnimationFrame(() => {
      el.style.transition = "";
      el.style.opacity = "";
    });
    const o = takeQuickLookOrigin() ?? originRef.current;
    playQuickLookIn(el, o, s.reduceMotion);
  }, [entering, shellW, shellH, shellStyle.left, shellStyle.top, s.quickLookOpen, s.reduceMotion]);
  const item = ops.itemFor(s.quickLookId || s.selectedId);
  if (!s.quickLookOpen || !item || !canQuickLookItem(item)) return null;
  const list = quickList(ops);
  let idx = list.indexOf(item.id);
  const count = list.length || 1;
  if (idx < 0) idx = 0;

  const pv = item.preview;
  const pvFile = pv && pv.type === "file" ? pv : null;
  const metaParts = [
    item.kind === "folder" ? "Folder" : isShortcutFile(item) ? SHORTCUT_TYPE_LABEL : (item.fileType || pvFile?.kind || "File").toString().toUpperCase(),
    pvFile?.sizeBytes != null ? formatBytes(pvFile.sizeBytes) : item.size || "",
    pvFile?.modifiedUnix
      ? new Date(pvFile.modifiedUnix * 1000).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" })
      : item.modified || "",
  ].filter(Boolean);

  return (
    <section
      ref={sectionRef}
      id="quicklook"
      className={"glass-shell quicklook-shell is-open" + (entering && !playedRef.current ? " is-entering" : "")}
      role="dialog"
      aria-modal="true"
      aria-label="Quick Look"
      style={shellStyle}
    >
      <div className="surface-shadow" aria-hidden="true" />
      <div className="surface-wash" aria-hidden="true" />
      <div className="ql-ui">
        <header className="ql-bar">
          <div className="ql-title" key={item.id}>
            <span className="qt-icon"><ItemIcon item={item} size={20} /></span>
            <span className="qt-name">{item.title}</span>
          </div>
          <div className="ql-actions">
            <button className="ql-pill" type="button" onClick={() => ops.qlOpenCurrent()}>Open</button>
            <button
              className="ql-pill"
              type="button"
              onClick={() => {
                const value = item.path || item.sub || item.title;
                navigator.clipboard?.writeText(value).catch(() => {});
                ops.showToast(item.path ? "Copied path to clipboard" : "Copied name to clipboard", "copy", 1800);
              }}
            >
              Copy Path
            </button>
            <button className="ql-close icon-btn" type="button" aria-label="Close Quick Look" onClick={() => ops.closeQuickLook()}>×</button>
          </div>
        </header>
        <div className="ql-content" key={item.id}><RealQuickLookBody item={item} /></div>
        <footer className="ql-foot">
          <span className="qf-meta">
            {metaParts.map((part, i) => (
              <React.Fragment key={part + i}>
                {i > 0 ? <span className="qf-dot" /> : null}
                {part}
              </React.Fragment>
            ))}
          </span>
          <span className="ql-nav">
            <button type="button" aria-label="Previous item" onClick={() => ops.qlStep(-1)}><Glyph name="chevronLeft" size={16} /></button>
            <span className="qn-count">{idx + 1} of {count}</span>
            <button type="button" aria-label="Next item" onClick={() => ops.qlStep(1)}><Glyph name="chevronRight" size={16} /></button>
          </span>
        </footer>
      </div>
    </section>
  );
}
