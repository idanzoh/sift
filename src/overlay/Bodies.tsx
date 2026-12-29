import React, { useLayoutEffect, useRef } from "react";
import { Glyph, AppIcon, ItemIcon, ClipIcon, Highlight, Keycaps } from "../lib/icons";
import { GROUP_LABEL, type SpotItem } from "../lib/mock/data";
import { REAL_ACTIONS, SUGGESTED_ACTIONS, type ActionDef } from "../lib/actions";
import { clipboardPool, fileFamilyOf, realFilePasses } from "../lib/results";
import { fileTypeLabel, shortcutHighlightQuery } from "../lib/shortcuts";
import {
  formatFixedStockMoney,
  formatShares,
  formatSignedStockMoney,
  formatSignedStockPercent,
  parsePositionMeta,
  plDirection,
  stockChangeParts,
} from "../lib/stock";
import type { StockPreview } from "../lib/types";
import type { OverlayOps, OverlayState } from "./model";

interface P {
  S: OverlayState;
  ops: OverlayOps;
  q: string;
}

export function Chips({ S, ops }: { S: OverlayState; ops: OverlayOps }) {
  const chips = getChips(S);
  const rowRef = useRef<HTMLDivElement>(null);
  const activeRef = useRef<HTMLButtonElement>(null);
  const indRef = useRef<HTMLSpanElement>(null);
  const firstRef = useRef(true);
  useLayoutEffect(() => {
    const row = rowRef.current;
    const act = activeRef.current;
    const ind = indRef.current;
    if (!row || !act || !ind || !chips.length) return;
    const rr = row.getBoundingClientRect();
    const ar = act.getBoundingClientRect();
    if (ar.width < 1) return;
    const x = ar.left - rr.left + row.scrollLeft;
    const y = ar.top - rr.top;
    if (firstRef.current) {
      ind.classList.add("is-instant");
      firstRef.current = false;
      requestAnimationFrame(() => {
        requestAnimationFrame(() => ind.classList.remove("is-instant"));
      });
    }
    ind.style.width = `${ar.width}px`;
    ind.style.height = `${ar.height}px`;
    ind.style.transform = `translate3d(${x}px, ${y}px, 0)`;
    ind.classList.add("is-on");
  });
  if (!chips.length) return null;
  return (
    <div ref={rowRef} id="chips-row" className="chips-row" role="tablist" aria-label="Filters">
      <span ref={indRef} className="chip-indicator" aria-hidden="true" />
      {chips.map((c) => {
        const active = (c.value === "all" && S.typeFilter === "all") || c.value === S.typeFilter;
        return (
          <button
            ref={active ? activeRef : undefined}
            key={c.value}
            type="button"
            className={`chip${active ? " is-active" : ""}`}
            role="tab"
            aria-selected={active}
            onClick={() => ops.setChip(c.value)}
          >
            <span>{c.label}</span>
            {c.count !== undefined ? <span className="chip-count">{c.count}</span> : null}
          </button>
        );
      })}
    </div>
  );
}

export interface ChipDef {
  value: string;
  label: string;
  count?: number;
}

export function getChips(S: OverlayState): ChipDef[] {
  if (S.composer || S.loading || S.quickLookOpen || S.quickKeysOpen) return [];
  if (S.mode === "files")
    return [
      { value: "all", label: "All" },
      { value: "pdf", label: "PDF" },
      { value: "image", label: "Images" },
      { value: "doc", label: "Documents" },
      { value: "folder", label: "Folders" },
      { value: "media", label: "Media" },
    ];
  if (S.mode === "universal") {
    const res = S.res;
    if (!res || (!res.groups?.length && !res.facets?.length)) return [];
    if (!S.query.trim() || S.loading) return [];
    if (res.facets && res.facets.length) {
      return [{ value: "all", label: "All", count: res.total }, ...res.facets.map((f) => ({ value: f.id, label: f.label, count: f.count }))];
    }
    return [{ value: "all", label: "All", count: res.total }, ...res.groups.map((g) => ({ value: g.key, label: g.label, count: g.total }))];
  }
  return [];
}

function EmptyState({ title, sub, children }: { title: string; sub: string; children?: React.ReactNode }) {
  return (
    <div className="body-scroll" id="body-scroll">
      <div className="empty-state">
        <div className="empty-orb"><Glyph name="search" size={30} /></div>
        <div className="empty-title">{title}</div>
        <div className="empty-sub">{sub}</div>
        {children ? <div className="empty-actions">{children}</div> : null}
      </div>
    </div>
  );
}

function Scroll({ children, hideGlide }: { children: React.ReactNode; hideGlide?: boolean }) {
  return (
    <div className="body-scroll scroll-y" id="body-scroll">
      {hideGlide ? null : <div className="selection-glide" aria-hidden="true" />}
      {children}
    </div>
  );
}

// ---------------------------------------------------------------------------
// Result rows
// ---------------------------------------------------------------------------

function StockSub({ preview }: { preview: StockPreview }) {
  const parts = stockChangeParts(preview);
  const name = (preview.name || "").trim();
  return (
    <>
      {name ? <span className="stock-row-name">{name} · </span> : null}
      <span className={`stock-change-text is-${parts.direction}`}>{parts.compact}</span>
    </>
  );
}

function StockPositionSub({ meta }: { meta: Record<string, string> }) {
  const pos = parsePositionMeta(meta);
  if (!pos) return null;
  const plDir = pos.priced && pos.totalPl !== undefined ? plDirection(pos.totalPl) : "flat";
  const dayDir = pos.priced && pos.dayPl !== undefined ? plDirection(pos.dayPl) : "flat";
  return (
    <span className="stock-pos-sub">
      <span>{formatShares(pos.shares)} sh</span>
      {pos.priced && pos.marketValue !== undefined ? (
        <>
          <span className="stock-sub-dot">·</span>
          <span className="stock-pos-value">{formatFixedStockMoney(pos.marketValue, pos.currency)}</span>
          <span className="stock-sub-dot">·</span>
          <span className={`stock-pl-row is-${plDir}`}>
            P/L {formatSignedStockMoney(pos.totalPl ?? 0, pos.currency)} ({formatSignedStockPercent(pos.totalPlPercent ?? 0)})
          </span>
          <span className="stock-sub-dot">·</span>
          <span className={`stock-pl-row is-${dayDir}`}>
            Day {formatSignedStockMoney(pos.dayPl ?? 0, pos.currency)}
            {pos.dayPlPercent !== undefined ? ` (${formatSignedStockPercent(pos.dayPlPercent)})` : ""}
          </span>
        </>
      ) : (
        <>
          <span className="stock-sub-dot">·</span>
          <span className="stock-pos-unpriced">quote unavailable</span>
        </>
      )}
    </span>
  );
}

function Row({
  S,
  ops,
  item,
  i,
  q,
  noMeta,
  hideKeys,
  metaText,
}: {
  S: OverlayState;
  ops: OverlayOps;
  item: SpotItem;
  i: number;
  q: string;
  noMeta?: boolean;
  hideKeys?: boolean;
  metaText?: string;
}) {
  const sel = item.id === S.selectedId;
  const hq = shortcutHighlightQuery(item, q);
  const stockMeta = item.metadata || {};
  const stockView = stockMeta.view || "";
  const watchlisted = item.kind === "stock" && stockMeta.watchlisted === "true";
  const showPositionSub =
    item.kind === "stock" &&
    stockMeta.position === "true" &&
    (stockView === "positionRow" || stockView === "position");
  let meta = metaText || "";
  if (!meta && !noMeta) {
    if (item.kind === "file") meta = [fileTypeLabel(item), item.size].filter(Boolean).join(" · ");
    else if (item.kind === "folder") meta = "Folder";
    else if (item.kind === "engine") meta = item.engineLabel || "Search";
    else if (item.kind === "web" || item.kind === "wiki" || item.kind === "wiki-search") meta = "Web";
    else if (item.kind === "setting") meta = "Settings";
    else if (item.kind === "stock") meta = stockMeta.rowMeta || (item.preview?.type === "stock" && item.preview.stale ? "Stock · cached" : "Stock");
    else if (item.kind === "action") meta = item.sub || "";
    else meta = item.provider || "";
  }
  let side: React.ReactNode = null;
  if (item.kind === "action" && !hideKeys) {
    const k = S.quickKeys[item.id] || "";
    if (k) side = <span className="row-keycaps"><Keycaps str={k} /></span>;
  }
  if (!side && meta) side = <span className="row-meta">{meta}</span>;
  return (
    <button
      type="button"
      className={`result-row sel-item${sel ? " is-selected" : ""}`}
      data-id={item.id}
      style={{ ["--i" as string]: i }}
      role="option"
      aria-selected={sel}
      onClick={() => ops.select(item.id, { pointer: true, scroll: false, userNav: true })}
    >
      <span className="row-icon"><ItemIcon item={item} size={40} /></span>
      <span className="row-main">
        <span className="row-title">
          <Highlight text={item.title} q={hq} />
          {watchlisted ? (
            <span className="stock-row-star" title="On your watchlist" aria-label="On your watchlist">
              <Glyph name="star" size={11} />
            </span>
          ) : null}
        </span>
        <span className="row-sub">
          {item.kind === "stock" && item.preview?.type === "stock" && stockView !== "portfolio" ? (
            showPositionSub ? (
              <StockPositionSub meta={stockMeta} />
            ) : (
              <StockSub preview={item.preview} />
            )
          ) : (
            <Highlight text={item.sub || ""} q={hq} />
          )}
        </span>
      </span>
      {side ? <span className="row-side">{side}</span> : null}
    </button>
  );
}

// ---------------------------------------------------------------------------
// Home
// ---------------------------------------------------------------------------

export function HomeBody({ S, ops }: P) {
  const suggestions = SUGGESTED_ACTIONS.slice(0, 4);
  return (
    <Scroll>
      <div className="mode-content">
        <div className="make-section-label">
          <span>Suggestions</span>
          <button type="button" className="link-btn" onClick={() => ops.enterMode("actions")}>All Actions</button>
        </div>
        <div className="home-tiles">
          {suggestions.map((a, i) => {
            const key = S.quickKeys[a.id] || "";
            const sel = S.selectedId === a.id;
            return (
              <button
                key={a.id}
                type="button"
                className={`home-tile sel-item${sel ? " is-selected" : ""}`}
                data-id={a.id}
                style={{ ["--i" as string]: i }}
                aria-label={`${a.title} — ${a.appName}`}
                onClick={() => {
                  S.selectedId = a.id;
                  ops.runAction(a.id);
                }}
              >
                <span className="ht-top">
                  <AppIcon id={a.app} size={28} />
                  {key ? <span className="row-keycaps"><Keycaps str={key} /></span> : null}
                </span>
                <span className="ht-name">{a.title}</span>
                <span className="ht-sub">{a.appName}</span>
              </button>
            );
          })}
        </div>
        <div className="make-section-label">
          <span>Recents</span>
          <span className="grid-label-meta">{S.history.length ? `Last search · “${S.history[0]}”` : "From this PC"}</span>
        </div>
        {S.recentReal.length ? (
          S.recentReal.map((item, i) => {
            const id = item.id;
            const sel = S.selectedId === id;
            const meta = [item.provider, item.fileType ? fileTypeLabel(item) : ""].filter(Boolean).join(" · ");
            return (
              <button
                key={id}
                type="button"
                className={`result-row sel-item${sel ? " is-selected" : ""}`}
                data-id={id}
                style={{ ["--i" as string]: i + 4 }}
                role="option"
                aria-selected={sel}
                onClick={() => ops.openItemById(id)}
              >
                <span className="row-icon"><ItemIcon item={item} size={40} /></span>
                <span className="row-main">
                  <span className="row-title"><Highlight text={item.title} q="" /></span>
                  <span className="row-sub">{item.sub || ""}</span>
                </span>
                <span className="row-side"><span className="row-meta">{meta}</span></span>
              </button>
            );
          })
        ) : (
          <div className="empty-sub" style={{ padding: "6px 8px 10px" }}>
            No recent items yet — files and apps you open from Sift will appear here.
          </div>
        )}
      </div>
    </Scroll>
  );
}

// ---------------------------------------------------------------------------
// Universal
// ---------------------------------------------------------------------------

function CalcCard({ S, ops, i }: { S: OverlayState; ops: OverlayOps; i: number }) {
  const c = S.res!.calc!;
  return (
    <div className="group" style={{ ["--i" as string]: i }}>
      <div className="group-head">
        <span className="group-title">Calculator</span>
        <button type="button" className="group-action" onClick={() => ops.copyCalc()}>Copy Result</button>
      </div>
      <div className="calc-card">
        <div className="calc-expr">{c.expr}</div>
        <div className="calc-result">{c.formatted}</div>
        <div className="calc-note">{c.note}</div>
        <div className="calc-actions">
          <button type="button" className="btn btn-primary" onClick={() => ops.copyCalc()}><Glyph name="copy" size={14} /> Copy Result</button>
          <button type="button" className="btn" onClick={() => ops.openPreview()}>Show in preview <Glyph name="arrowRight" size={14} /></button>
        </div>
      </div>
    </div>
  );
}

export function UniversalBody({ S, ops, q }: P) {
  const res = S.res!;
  const filtered = S.typeFilter !== "all" && res.groups.some((g) => g.key === S.typeFilter);
  const parts: React.ReactNode[] = [];
  let rowIndex = 0;

  if (filtered) {
    let items = res.groups.filter((g) => g.key === S.typeFilter).flatMap((g) => g.items);
    if (res.topHit && res.topHit.group === S.typeFilter && !items.some((x) => x.id === res.topHit!.id)) items = [res.topHit, ...items];
    if (!items.length) return <EmptyState title="No matches" sub="Try All to see results from other categories." />;
    const g = res.groups.find((x) => x.key === S.typeFilter);
    parts.push(
      <div className="group" key="filtered">
        <div className="group-head">
          <span className="group-title">{GROUP_LABEL[S.typeFilter] || g?.label || S.typeFilter}<span className="group-count">{g ? g.total : items.length}</span></span>
        </div>
        {items.map((item) => {
          rowIndex++;
          return <Row key={item.id} S={S} ops={ops} item={item} i={rowIndex} q={q} />;
        })}
      </div>,
    );
  } else {
    if (res.topHit) {
      const top = res.topHit;
      if (top.kind === "calc" && res.calc) {
        parts.push(<CalcCard key="calc" S={S} ops={ops} i={0} />);
      } else {
        let right: React.ReactNode = null;
        if (res.quickKeyAction) right = <span className="row-keycaps"><Keycaps str={S.quickKeys[res.quickKeyAction.id] || ""} /></span>;
        else if (top.kind === "wiki") right = <span className="group-action" style={{ pointerEvents: "none" }}>Wikipedia</span>;
        parts.push(
          <div className="group" key="tophit">
            <div className="group-head"><span className="group-title">Top Hit</span>{right}</div>
            <Row S={S} ops={ops} item={top} i={0} q={q} />
          </div>,
        );
        rowIndex = 1;
      }
    }
    for (const g of res.groups) {
      const limitN = 3;
      const isExp = S.expandedGroups.includes(g.key);
      const shown = isExp ? g.items : g.items.slice(0, limitN);
      const remaining = Math.max(0, g.total - limitN);
      parts.push(
        <div className="group" key={g.key} data-group={g.key}>
          <div className="group-head">
            <span className="group-title">{g.label}<span className="group-count">{g.total}</span></span>
            {remaining > 0 || (isExp && g.items.length > limitN) ? (
              <button type="button" className="group-action" onClick={() => ops.toggleGroup(g.key)}>
                {isExp ? "Show Less" : `Show More (${remaining})`}
              </button>
            ) : null}
          </div>
          {shown.map((item) => {
            rowIndex++;
            return <Row key={item.id} S={S} ops={ops} item={item} i={rowIndex} q={q} />;
          })}
        </div>,
      );
    }
  }
  if (!parts.length) {
    return (
      <EmptyState title={`No results for “${res.raw}”`} sub="Check the spelling, or search the web for something similar. Sift only searches what is indexed on this PC.">
        <button type="button" className="btn btn-primary" onClick={() => ops.pvRunAction("openweb")}><Glyph name="globe" size={15} /> Search the web</button>
        <button type="button" className="btn" onClick={() => ops.pvRunAction("openwiki")}><Glyph name="wiki" size={15} /> Search Wikipedia</button>
      </EmptyState>
    );
  }
  return <Scroll>{parts}</Scroll>;
}

// ---------------------------------------------------------------------------
// Apps
// ---------------------------------------------------------------------------

function AppCell({ S, ops, it, idx }: { S: OverlayState; ops: OverlayOps; it: SpotItem; idx: number }) {
  const sel = it.id === S.selectedId;
  return (
    <button
      type="button"
      className={`app-cell sel-item${sel ? " is-selected" : ""}`}
      data-id={it.id}
      style={{ ["--i" as string]: idx }}
      role="option"
      aria-selected={sel}
      aria-label={it.title}
      onClick={() => ops.select(it.id, { pointer: true, scroll: false, userNav: true })}
    >
      <ItemIcon item={it} size={52} />
      <span className="ac-name">{it.title}</span>
    </button>
  );
}

export function AppsBody({ S, ops, q }: P) {
  const query = q.trim();
  if (!query) {
    return (
      <EmptyState title="Search applications" sub="Start typing to find and launch apps installed on this PC." />
    );
  }
  const matches = S.realItems.filter((it) => it.kind === "app");
  if (!matches.length) {
    if (S.searching) return <EmptyState title="Searching applications…" sub="Looking through Start Menu shortcuts and installed apps." />;
    return <EmptyState title={`No apps match “${query}”`} sub="Check the spelling or try another name." />;
  }
  if (S.viewApps === "list") {
    return (
      <Scroll>
        <div className="group">
          <div className="group-head"><span className="group-title">Applications<span className="group-count">{matches.length}</span></span></div>
          {matches.map((it, i) => <Row key={it.id} S={S} ops={ops} item={it} i={i} q={query} noMeta />)}
        </div>
      </Scroll>
    );
  }
  return (
    <Scroll>
      <div className="grid-wrap">
        <div className="grid-section-label"><span>Applications</span><span className="grid-label-meta">{matches.length} {matches.length === 1 ? "app" : "apps"}</span></div>
        <div className="app-grid">{matches.map((it, i) => <AppCell key={it.id} S={S} ops={ops} it={it} idx={i} />)}</div>
      </div>
    </Scroll>
  );
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

function FileCell({ S, ops, item, idx, small }: { S: OverlayState; ops: OverlayOps; item: SpotItem; idx: number; small?: boolean }) {
  const sel = item.id === S.selectedId;
  const family = fileFamilyOf(item);
  const thumb = <ItemIcon item={item} size={72} />;
  const meta =
    item.kind === "folder"
      ? "Folder"
      : [fileTypeLabel(item), item.size].filter(Boolean).join(" · ");
  return (
    <button
      type="button"
      className={`file-cell sel-item${sel ? " is-selected" : ""}`}
      data-id={item.id}
      style={{ ["--i" as string]: idx }}
      role="option"
      aria-selected={sel}
      aria-label={item.title}
      onClick={() => ops.select(item.id, { pointer: true, scroll: false, userNav: true })}
    >
      <span className={`fc-thumb${family !== "folder" ? " is-doc" : ""}`}>{thumb}</span>
      <span className="fc-name">{item.title}</span>
      {small ? null : <span className="fc-meta">{meta}</span>}
    </button>
  );
}

export function FilesBody({ S, ops, q }: P) {
  const query = q.trim();
  if (query) {
    const items = S.realItems
      .filter((it) => it.kind === "file" || it.kind === "folder")
      .filter((it) => realFilePasses(it, S.typeFilter));
    if (!items.length) {
      if (S.searching) return <EmptyState title="Searching files…" sub="Looking through the on-device index." />;
      return <EmptyState title={`No files match “${query}”`} sub="Try All to see other file types, or check the spelling." />;
    }
    let idx = 0;
    const byGroup = new Map<string, SpotItem[]>();
    for (const it of items) {
      if (!byGroup.has(it.group)) byGroup.set(it.group, []);
      byGroup.get(it.group)!.push(it);
    }
    const groups: React.ReactNode[] = [];
    for (const key of ["Documents", "Folders", "Images", "Media"]) {
      const list = byGroup.get(key);
      if (!list) continue;
      const isExp = S.expandedGroups.includes(key);
      const shown = isExp ? list : list.slice(0, 3);
      groups.push(
        <div className="group" key={key}>
          <div className="group-head">
            <span className="group-title">{GROUP_LABEL[key] || key}<span className="group-count">{list.length}</span></span>
            {list.length > 3 ? (
              <button type="button" className="group-action" onClick={() => ops.toggleGroup(key)}>
                {isExp ? "Show Less" : `Show More (${list.length - 3})`}
              </button>
            ) : null}
          </div>
          {shown.map((it) => <Row key={it.id} S={S} ops={ops} item={it} i={idx++} q={query} />)}
        </div>,
      );
    }
    if (!groups.length) {
      const shown = items.slice(0, 40);
      groups.push(
        <div className="group" key="all">
          <div className="group-head"><span className="group-title">Files<span className="group-count">{items.length}</span></span></div>
          {shown.map((it) => <Row key={it.id} S={S} ops={ops} item={it} i={idx++} q={query} />)}
        </div>,
      );
    }
    return <Scroll>{groups}</Scroll>;
  }
  const pool = S.recentReal
    .filter((it) => it.kind === "file" || it.kind === "folder")
    .filter((it) => realFilePasses(it, S.typeFilter));
  if (!pool.length) {
    return (
      <EmptyState title="No recent files" sub="Type to search the files and folders indexed on this PC.">
        {S.typeFilter !== "all" ? (
          <button type="button" className="btn btn-primary" onClick={() => ops.setChip("all")}>Show all files</button>
        ) : null}
      </EmptyState>
    );
  }
  if (S.viewFiles === "list") {
    return (
      <Scroll>
        <div className="group">
          <div className="group-head"><span className="group-title">Recents<span className="group-count">{pool.length}</span></span></div>
          {pool.map((it, i) => <Row key={it.id} S={S} ops={ops} item={it} i={i} q="" />)}
        </div>
      </Scroll>
    );
  }
  return (
    <Scroll>
      <div className="grid-wrap">
        <div className="grid-section-label"><span>Recents</span><span className="grid-label-meta">{pool.length} items</span></div>
        <div className="file-grid">{pool.map((it, i) => <FileCell key={it.id} S={S} ops={ops} item={it} idx={i} />)}</div>
      </div>
    </Scroll>
  );
}

// ---------------------------------------------------------------------------
// Actions
// ---------------------------------------------------------------------------

function ActionRow({ S, ops, a, idx }: { S: OverlayState; ops: OverlayOps; a: ActionDef; idx: number }) {
  const sel = S.selectedId === a.id;
  const key = S.quickKeys[a.id] || "";
  const cap = !!S.quickKeyCapture && S.quickKeyCapture.actionId === a.id && S.quickKeyCapture.context === "actions";
  return (
    <div
      className={`action-row sel-item${sel ? " is-selected" : ""}`}
      data-id={a.id}
      style={{ ["--i" as string]: idx }}
      role="option"
      tabIndex={-1}
      aria-selected={sel}
      onClick={() => ops.select(a.id, { pointer: true, scroll: false, userNav: true })}
    >
      <span className="row-icon"><AppIcon id={a.app} size={40} /></span>
      <span className="row-main">
        <span className="row-title">{a.title}</span>
        <span className="row-sub">{a.appName}</span>
      </span>
      {cap ? (
        <span
          className="qk-assign is-listening"
          onClick={(e) => {
            e.stopPropagation();
          }}
        >
          {S.quickKeyCapture && S.quickKeyCapture.buffer ? (
            <Keycaps str={S.quickKeyCapture.buffer} />
          ) : (
            <span>Press keys…</span>
          )}
        </span>
      ) : key ? (
        <button
          type="button"
          className="qk-assign is-assigned"
          title="Change quick key"
          onClick={(e) => {
            e.stopPropagation();
            ops.startQuickKeyCapture(a.id, "actions");
          }}
        >
          <Keycaps str={key} />
        </button>
      ) : (
        <button
          type="button"
          className="qk-assign"
          onClick={(e) => {
            e.stopPropagation();
            ops.startQuickKeyCapture(a.id, "actions");
          }}
        >
          Add quick keys
        </button>
      )}
    </div>
  );
}

export function ActionsBody({ S, ops, q }: P) {
  const query = q.trim().toLowerCase();
  let pool: ActionDef[];
  if (!query) {
    pool = REAL_ACTIONS.slice();
  } else {
    const qt = query.split(/\s+/).filter(Boolean);
    pool = REAL_ACTIONS.filter((a) => {
      const qk = (S.quickKeys[a.id] || "").toLowerCase();
      if (qk && (qk === query || qk.startsWith(query))) return true;
      const hay = [a.title, a.desc, a.appName, a.id, ...a.keywords].join(" ").toLowerCase();
      return qt.every((t) => hay.includes(t));
    });
  }
  if (!pool.length)
    return (
      <EmptyState title={`No actions match “${query}”`} sub="Try “screenshot”, “task manager”, “settings” or a quick key like “ss”.">
        <button type="button" className="btn btn-primary" onClick={() => ops.enterMode("actions")}>Show all actions</button>
      </EmptyState>
    );
  let idx = 0;
  const groups: React.ReactNode[] = [];
  if (!query) {
    groups.push(
      <div className="group" key="sugg">
        <div className="group-head"><span className="group-title">Suggestions</span><span className="grid-label-meta">Registered actions</span></div>
        {SUGGESTED_ACTIONS.map((a) => <ActionRow key={a.id} S={S} ops={ops} a={a} idx={idx++} />)}
      </div>,
    );
    const suggestedIds = new Set(SUGGESTED_ACTIONS.map((a) => a.id));
    const byApp = new Map<string, ActionDef[]>();
    for (const a of REAL_ACTIONS) {
      if (suggestedIds.has(a.id)) continue;
      if (!byApp.has(a.appName)) byApp.set(a.appName, []);
      byApp.get(a.appName)!.push(a);
    }
    for (const [appName, arr] of byApp) {
      groups.push(
        <div className="group" key={appName}>
          <div className="group-head"><span className="group-title">{appName}<span className="group-count">{arr.length}</span></span></div>
          {arr.map((a) => <ActionRow key={a.id} S={S} ops={ops} a={a} idx={idx++} />)}
        </div>,
      );
    }
  } else {
    groups.push(
      <div className="group" key="res">
        <div className="group-head"><span className="group-title">Actions<span className="group-count">{pool.length}</span></span></div>
        {pool.map((a) => <ActionRow key={a.id} S={S} ops={ops} a={a} idx={idx++} />)}
      </div>,
    );
  }
  return <Scroll>{groups}</Scroll>;
}

// ---------------------------------------------------------------------------
// Clipboard
// ---------------------------------------------------------------------------

function ClipboardRow({ S, ops, clip, idx }: { S: OverlayState; ops: OverlayOps; clip: OverlayState["clipboard"][number]; idx: number }) {
  const sel = clip.id === S.selectedId;
  const isCur = clip.id === S.currentClipboardId;
  const title = clip.kind === "link" ? clip.url || clip.title : clip.kind === "text" && clip.mono ? clip.text || clip.title : clip.title;
  const meta = `${clip.typeLabel} · Copied ${clip.copied} · ${clip.source}`;
  return (
    <div
      className={`clipboard-row sel-item${sel ? " is-selected" : ""}`}
      role="option"
      tabIndex={0}
      data-id={clip.id}
      style={{ ["--i" as string]: idx }}
      aria-selected={sel}
      onClick={() => ops.select(clip.id, { pointer: true, scroll: false, userNav: true })}
    >
      <span className="row-icon"><ClipIcon clip={clip} size={40} /></span>
      <span className="row-main">
        <span className="row-title">
          <Highlight text={title} q={S.query} />
          {isCur ? <span className="clip-current">Current</span> : null}
        </span>
        <span className="row-sub">{meta}</span>
      </span>
      <button
        type="button"
        className="clip-copy"
        aria-label="Copy item"
        title="Copy to clipboard"
        onClick={(e) => {
          e.stopPropagation();
          ops.copyClipboard(clip.id);
        }}
      >
        <Glyph name="copy" size={15} />
      </button>
    </div>
  );
}

export function ClipboardBody({ S, ops, q }: P) {
  if (!S.toggles.clipboardEnabled) {
    return (
      <div className="body-scroll scroll-y" id="body-scroll">
        <div className="empty-state">
          <div className="empty-orb"><Glyph name="clipboard" size={30} /></div>
          <div className="empty-title">Clipboard history is turned off</div>
          <div className="empty-sub">Turn it on to search and paste text, links, images and files you copy. Nothing is recorded while it is off.</div>
          <div className="empty-actions">
            <button type="button" className="btn btn-primary" onClick={() => ops.openSettings("clipboard")}>Turn on in Settings</button>
          </div>
        </div>
      </div>
    );
  }
  if (!S.clipboard.length) {
    return (
      <div className="body-scroll scroll-y" id="body-scroll">
        <div className="empty-state">
          <div className="empty-orb"><Glyph name="clipboard" size={30} /></div>
          <div className="empty-title">Clipboard history is empty</div>
          <div className="empty-sub">Copy text, links, images or files and they will appear here for {S.clipboardRetention}.</div>
          {S.clipboardBackup ? (
            <div className="empty-actions">
              <button type="button" className="btn btn-primary" onClick={() => ops.undoClearClipboard()}><Glyph name="refresh" size={15} /> Undo clear</button>
            </div>
          ) : null}
        </div>
      </div>
    );
  }
  const pool = clipboardPool(q, S.clipboard);
  if (!pool.length) {
    return (
      <div className="body-scroll scroll-y" id="body-scroll">
        <div className="empty-state">
          <div className="empty-orb"><Glyph name="clipboard" size={30} /></div>
          <div className="empty-title">No copied items match “{q}”</div>
          <div className="empty-sub">Search the text, URL, source app or item type.</div>
          <div className="empty-actions">
            <button type="button" className="btn btn-primary" onClick={() => ops.setChip("")}>Clear search</button>
          </div>
        </div>
      </div>
    );
  }
  return (
    <Scroll>
      {pool.map((c, i) => <ClipboardRow key={c.id} S={S} ops={ops} clip={c} idx={i} />)}
    </Scroll>
  );
}

// ---------------------------------------------------------------------------
// Composer (Compose Email flow)
// ---------------------------------------------------------------------------

export function ComposerBody({ S, ops }: { S: OverlayState; ops: OverlayOps }) {
  const c = S.composer!;
  const token = (field: "message" | "recipient" | "subject", cls: string, placeholder: string, label: string) => (
    <span
      className={`token ${cls}${c[field] ? "" : " is-empty"}`}
      contentEditable
      suppressContentEditableWarning
      role="textbox"
      aria-label={label}
      data-field={field}
      data-placeholder={placeholder}
      onInput={(e) => {
        const el = e.currentTarget;
        const raw = (el.textContent || "").replace(/\u00a0/g, " ");
        ops.editComposer(field, raw.trim());
        el.classList.toggle("is-empty", raw.trim().length === 0);
      }}
    >
      {c[field]}
    </span>
  );
  return (
    <div className="body-scroll" id="body-scroll">
      <div className="composer-wrap">
        <div className="compose-flow" id="compose-flow">
          <span className="compose-app"><AppIcon id="mail" size={36} /></span>
          <span className="compose-word">Send</span>
          {token("message", "token-message", "Write a message…", "Message")}
          <span className="compose-word">to</span>
          {token("recipient", "token-recipient", "Recipient", "Recipient")}
          <span className="compose-word">with</span>
          {token("subject", "token-subject", "Subject", "Subject")}
          <span className="compose-run">— <button type="button" onClick={() => ops.runComposer()}>Run ↵</button></span>
        </div>
        <div className="compose-divider" />
        <div className="composer-hint-row">
          <Glyph name="info" size={14} /> <span>Flow values are editable — click a token to change it. <b>Enter</b> copies the draft to the clipboard, <b>Esc</b> goes back.</span>
        </div>
      </div>
    </div>
  );
}

export { EmptyState, Scroll, Row };
