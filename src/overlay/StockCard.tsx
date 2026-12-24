import React from "react";
import { Glyph } from "../lib/icons";
import type { SpotItem } from "../lib/mock/data";
import {
  formatCompactMoney,
  formatCompactNumber,
  formatFullNumber,
  formatStockMoney,
  formatStockRange,
  formatStockTimestamp,
  isStockNumber,
  parsePositionMeta,
  plDirection,
  stockChangeParts,
  weekRangePosition,
} from "../lib/stock";
import type { StockPreview } from "../lib/types";
import type { OverlayOps } from "./model";
import { findStockAction, PortfolioCard, PositionSection } from "./StockPortfolio";

interface Fact {
  label: string;
  value: string;
  title?: string;
  wide?: boolean;
}

function Sparkline({ points, previousClose, direction }: { points: number[]; previousClose?: number; direction: string }) {
  const gradientId = React.useId().replace(/[^a-zA-Z0-9_-]/g, "");
  const clean = (Array.isArray(points) ? points : []).filter((n) => isStockNumber(n));
  if (!clean.length) {
    return (
      <div className="stock-chart is-empty" role="img" aria-label="No intraday chart data">
        <Glyph name="chart" size={20} />
        <span>No intraday chart for this session</span>
      </div>
    );
  }
  const W = 320;
  const H = 92;
  const PAD_X = 2;
  const PAD_Y = 9;
  const min = Math.min(...clean);
  const max = Math.max(...clean);
  const span = max - min;
  const x = (i: number) => (clean.length <= 1 ? W / 2 : PAD_X + (i * (W - PAD_X * 2)) / (clean.length - 1));
  const y = (v: number) => (span <= 0 ? H / 2 : PAD_Y + (1 - (v - min) / span) * (H - PAD_Y * 2));
  const line = clean.map((v, i) => `${i === 0 ? "M" : "L"} ${x(i).toFixed(2)} ${y(v).toFixed(2)}`).join(" ");
  const area = clean.length > 1 ? `${line} L ${x(clean.length - 1).toFixed(2)} ${H} L ${x(0).toFixed(2)} ${H} Z` : "";
  const lastX = x(clean.length - 1);
  const lastY = y(clean[clean.length - 1]);
  // Previous close only gets a reference line when it falls inside the plotted intraday range
  // (after a gap the prior close sits outside the day's closes and would draw off-chart).
  const prevY =
    isStockNumber(previousClose) && span > 0 && previousClose >= min && previousClose <= max ? y(previousClose) : null;
  return (
    <div className={`stock-chart is-${direction}`}>
      <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" role="img" aria-label={`Intraday price chart, ${clean.length} points`}>
        <defs>
          <linearGradient id={gradientId} x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="currentColor" stopOpacity="0.30" />
            <stop offset="100%" stopColor="currentColor" stopOpacity="0" />
          </linearGradient>
        </defs>
        {prevY != null ? (
          <line className="stock-chart-prev" x1="0" x2={W} y1={prevY} y2={prevY} strokeDasharray="2 5" vectorEffect="non-scaling-stroke" />
        ) : null}
        {area ? <path d={area} fill={`url(#${gradientId})`} stroke="none" /> : null}
        <path
          className="stock-chart-line"
          d={line}
          fill="none"
          stroke="currentColor"
          strokeWidth="2.2"
          strokeLinecap="round"
          strokeLinejoin="round"
          vectorEffect="non-scaling-stroke"
        />
      </svg>
      <span className="stock-chart-dot" style={{ left: `${(lastX / W) * 100}%`, top: `${(lastY / H) * 100}%` }} aria-hidden="true" />
    </div>
  );
}

function buildFacts(pv: StockPreview): { facts: Fact[]; weekPosition: number | null } {
  const currency = pv.currency || "";
  const facts: Fact[] = [];
  if (isStockNumber(pv.previousClose) && pv.previousClose > 0) {
    facts.push({ label: "Previous close", value: formatStockMoney(pv.previousClose, currency) });
  }
  const dayRange = formatStockRange(pv.dayLow, pv.dayHigh, currency);
  if (dayRange) facts.push({ label: "Day range", value: dayRange });
  const weekRange = formatStockRange(pv.fiftyTwoWeekLow, pv.fiftyTwoWeekHigh, currency);
  if (weekRange) facts.push({ label: "52-week range", value: weekRange });
  if (isStockNumber(pv.volume)) {
    const full = formatFullNumber(pv.volume);
    facts.push({ label: "Volume", value: formatCompactNumber(pv.volume) || full, title: `${full} shares` });
  }
  const marketCap = isStockNumber(pv.marketCap) ? formatCompactMoney(pv.marketCap, currency) : null;
  if (marketCap) facts.push({ label: "Market cap", value: marketCap });
  const updated = formatStockTimestamp(pv.updatedAt);
  if (updated) facts.push({ label: pv.stale ? "Last update" : "Updated", value: updated });
  if (pv.source) facts.push({ label: "Source", value: pv.source });
  // Odd count leaves one tile on the last row; let it span both columns.
  if (facts.length % 2 === 1) facts[facts.length - 1].wide = true;
  return { facts, weekPosition: weekRangePosition(pv.price, pv.fiftyTwoWeekLow, pv.fiftyTwoWeekHigh) };
}

/** Rich preview card for a `PreviewData::Stock` item (Stocks plugin). */
export function StockCard({ item, preview, ops }: { item: SpotItem; preview: StockPreview; ops: OverlayOps }) {
  const pv = preview;
  const meta = item.metadata || {};
  if (meta.view === "portfolio") {
    return <PortfolioCard item={item} ops={ops} />;
  }
  const parts = stockChangeParts(pv);
  const name = (pv.name || "").trim();
  const currency = pv.currency || "";
  const updated = formatStockTimestamp(pv.updatedAt);
  const staleNote = pv.stale ? (updated ? `Cached · as of ${updated}` : "Cached · offline copy") : null;
  const { facts, weekPosition } = buildFacts(pv);
  const actions = item.realActions || [];
  const primary = actions.find((a) => a.isPrimary && (a.kind.type === "openUrl" || a.kind.type === "open")) || actions.find((a) => a.isPrimary) || null;
  const watchToggle = findStockAction(item, "watchlist-remove") || findStockAction(item, "watchlist-add");
  const watchRemove = !!findStockAction(item, "watchlist-remove");
  const moveUp = findStockAction(item, "watchlist-up");
  const moveDown = findStockAction(item, "watchlist-down");
  const positionAdd = findStockAction(item, "position-add");
  const copyActions = actions.filter((a) => a.kind.type === "copyText");
  const watchlisted = meta.watchlisted === "true";
  const watchCount = Number(meta.watchlistCount || "0");
  const watchIndex = Number(meta.watchlistIndex || "0");
  const view = meta.view || "quote";
  const diagnostic = meta.diagnostic;
  const position = parsePositionMeta(meta);
  const plDirectionForMeta = position && position.totalPl !== undefined ? plDirection(position.totalPl) : "flat";

  const run = (action: { id: string; title: string }) => ops.runItemAction(item.id, action.id, action.title);

  return (
    <article className={`stock-card is-${parts.direction}${position ? ` has-position is-pos-${plDirectionForMeta}` : ""}`} aria-label={`${pv.symbol} stock quote`}>
      <section className="stock-hero">
        <div className="stock-hero-top">
          <div className="stock-id">
            <span className="stock-symbol">{pv.symbol}</span>
            {pv.exchange ? <span className="stock-exchange">{pv.exchange}</span> : null}
          </div>
          <div className="stock-hero-badges">
            {watchlisted ? (
              <span className="stock-watch-chip" title="On your watchlist">
                <Glyph name="star" size={11} />
                <span>{watchCount > 0 ? `Watchlist · ${watchIndex > 0 && watchCount > 0 ? `${watchIndex} of ${watchCount}` : watchCount}` : "Watchlist"}</span>
              </span>
            ) : null}
            {pv.stale ? (
              <span className="stock-status is-stale">
                <span className="stock-status-dot" aria-hidden="true" />
                Cached
              </span>
            ) : null}
          </div>
        </div>
        {name ? <div className="stock-name">{name}</div> : null}
        <div className="stock-price-row">
          <span className="stock-price">{formatStockMoney(pv.price, currency)}</span>
          {currency ? <span className="stock-ccy">{currency}</span> : null}
        </div>
        <div className="stock-change-row">
          <span className={`stock-pill is-${parts.direction}`}>
            {parts.direction === "up" ? <Glyph name="arrowUp" size={13} strokeWidth={2.4} /> : null}
            {parts.direction === "down" ? <Glyph name="arrowDown" size={13} strokeWidth={2.4} /> : null}
            <span>{parts.compact}</span>
          </span>
        </div>
        {staleNote ? (
          <div className="stock-stale-note">
            <Glyph name="clock" size={12} />
            <span>{staleNote}</span>
          </div>
        ) : null}
        <Sparkline
          points={Array.isArray(pv.sparkline) ? pv.sparkline : []}
          previousClose={pv.previousClose}
          direction={parts.direction}
        />
        {weekPosition != null ? (
          <div className="stock-week" aria-hidden="true">
            <span className="stock-week-end">{formatStockMoney(pv.fiftyTwoWeekLow as number, currency)}</span>
            <span className="stock-week-track">
              <span className="stock-week-fill" style={{ width: `${Math.max(2, weekPosition * 100)}%` }} />
              <span className="stock-week-dot" style={{ left: `${weekPosition * 100}%` }} />
            </span>
            <span className="stock-week-end">{formatStockMoney(pv.fiftyTwoWeekHigh as number, currency)}</span>
          </div>
        ) : null}
      </section>

      {diagnostic ? (
        <div className="stock-card-warning" role="status">
          <Glyph name="warning" size={13} />
          <span>{diagnostic}</span>
        </div>
      ) : null}

      {position ? <PositionSection item={item} ops={ops} meta={meta} /> : null}

      {facts.length ? (
        <dl className="stock-facts">
          {facts.map((fact) => (
            <div className={`stock-fact${fact.wide ? " is-wide" : ""}`} key={fact.label}>
              <dt>{fact.label}</dt>
              <dd title={fact.title}>{fact.value}</dd>
            </div>
          ))}
        </dl>
      ) : null}

      <div className="stock-actions">
        {primary ? (
          <button type="button" className="btn btn-primary stock-open" onClick={() => ops.openItemById(item.id)} title={primary.title}>
            <Glyph name="external" size={15} />
            <span>{primary.title}</span>
          </button>
        ) : null}
        {watchToggle || positionAdd || (view === "watchlist" && (moveUp || moveDown)) ? (
          <div className="stock-actions-row stock-actions-toggles">
            {watchToggle ? (
              <button
                type="button"
                className={`btn stock-toggle-btn${watchRemove ? " is-on" : ""}`}
                onClick={() => run(watchToggle)}
                title={watchToggle.title}
                aria-pressed={watchRemove}
              >
                <Glyph name="star" size={14} />
                <span>{watchToggle.title}</span>
              </button>
            ) : null}
            {positionAdd ? (
              <button type="button" className="btn stock-toggle-btn" onClick={() => run(positionAdd)} title={positionAdd.title}>
                <Glyph name="plus" size={14} />
                <span>{positionAdd.title}</span>
              </button>
            ) : null}
            {view === "watchlist" && (moveUp || moveDown) ? (
              <span className="stock-move-group">
                {moveUp ? (
                  <button type="button" className="btn stock-move-btn" onClick={() => run(moveUp)} title={moveUp.title} aria-label={`Move ${pv.symbol} up in watchlist`}>
                    <Glyph name="arrowUp" size={14} />
                  </button>
                ) : null}
                {moveDown ? (
                  <button type="button" className="btn stock-move-btn" onClick={() => run(moveDown)} title={moveDown.title} aria-label={`Move ${pv.symbol} down in watchlist`}>
                    <Glyph name="arrowDown" size={14} />
                  </button>
                ) : null}
              </span>
            ) : null}
          </div>
        ) : null}
        {copyActions.length ? (
          <div className="stock-actions-row">
            {copyActions.map((action) => (
              <button
                key={action.id}
                type="button"
                className="btn stock-copy"
                onClick={() => ops.runItemAction(item.id, action.id, action.title)}
                title={action.kind.type === "copyText" ? `Copy “${action.kind.text}”` : action.title}
              >
                <Glyph name="copy" size={14} />
                <span>{action.title}</span>
              </button>
            ))}
          </div>
        ) : null}
      </div>

      <p className="stock-disclaimer">Indicative quotes from Yahoo Finance · may be delayed.</p>
    </article>
  );
}
