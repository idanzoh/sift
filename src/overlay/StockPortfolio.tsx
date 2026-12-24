import { Glyph } from "../lib/icons";
import type { ResultAction } from "../lib/types";
import type { SpotItem } from "../lib/mock/data";
import {
  formatFixedStockMoney,
  formatShares,
  formatSignedStockMoney,
  formatSignedStockPercent,
  parsePortfolioSummary,
  parsePositionMeta,
  plDirection,
} from "../lib/stock";
import type { OverlayOps } from "./model";

export function findStockAction(item: SpotItem, suffix: string): ResultAction | undefined {
  return (item.realActions || []).find((action) => action.id.endsWith(`:${suffix}`));
}

function PlValue({ value, currency, percent }: { value?: number; currency: string; percent?: number }) {
  if (value === undefined) {
    return <span className="stock-pl is-flat">—</span>;
  }
  const direction = plDirection(value);
  return (
    <span className={`stock-pl is-${direction}`}>
      <span className="stock-pl-money">{formatSignedStockMoney(value, currency)}</span>
      {percent !== undefined ? <span className="stock-pl-pct">{formatSignedStockPercent(percent)}</span> : null}
    </span>
  );
}

/** Portfolio summary card rendered in the preview pane for `$portfolio` / `$positions`. */
export function PortfolioCard({ item, ops }: { item: SpotItem; ops: OverlayOps }) {
  const meta = item.metadata || {};
  const summary = parsePortfolioSummary(meta);
  if (!summary) return null;
  const addAction = findStockAction(item, "position-add");
  const diagnostic = summary.diagnostic || meta.diagnostic;
  const openAdd = () => {
    if (addAction) ops.runItemAction(item.id, addAction.id, addAction.title);
  };
  const primaryGroup = summary.groups.find((group) => group.marketValue !== undefined);
  const headline = summary.positionCount === 0
    ? "No positions yet"
    : summary.multiCurrency
      ? `${summary.positionCount} positions`
      : primaryGroup && primaryGroup.marketValue !== undefined
        ? formatFixedStockMoney(primaryGroup.marketValue, primaryGroup.currency)
        : formatFixedStockMoney(summary.groups[0]?.costBasisAll ?? 0, summary.groups[0]?.currency ?? "");
  const sub = summary.positionCount === 0
    ? "Add a holding to track market value, day change and total P/L."
    : summary.multiCurrency
      ? `${summary.groupCount} currencies · totals are grouped per currency, never summed`
      : summary.groups[0]?.pricedCount === 0
        ? `${summary.positionCount} position${summary.positionCount === 1 ? "" : "s"} · quotes unavailable — cost basis only`
        : `${summary.positionCount} position${summary.positionCount === 1 ? "" : "s"} · ${summary.pricedCount} priced${summary.unpricedCount ? ` · ${summary.unpricedCount} unpriced` : ""}`;

  return (
    <article className="stock-card stock-portfolio-card" aria-label="Portfolio summary">
      <header className="stock-pf-head">
        <div className="stock-pf-head-l">
          <span className="stock-pf-kicker"><Glyph name="chart" size={13} /> Portfolio</span>
          <div className="stock-pf-headline">{headline}</div>
          <div className="stock-pf-sub">{sub}</div>
        </div>
        {addAction ? (
          <button type="button" className="btn btn-primary stock-pf-add" onClick={openAdd} title={addAction.title}>
            <Glyph name="plus" size={15} />
            <span>Add Position</span>
          </button>
        ) : null}
      </header>

      {diagnostic ? (
        <div className="stock-pf-warning" role="status">
          <Glyph name="warning" size={13} />
          <span>{diagnostic}</span>
        </div>
      ) : null}

      {summary.positionCount === 0 ? (
        <div className="stock-pf-empty">
          <div className="stock-pf-empty-orb"><Glyph name="chart" size={24} /></div>
          <div className="stock-pf-empty-title">Nothing tracked yet</div>
          <div className="stock-pf-empty-sub">
            Tap <b>Add Position</b> above, or type a quick command like{" "}
            <span className="stock-code">$pos NVDA 10 @ 120.50</span> in the search field.
          </div>
        </div>
      ) : (
        <div className="stock-pf-groups">
          {summary.groups.map((group) => {
            const priced = group.pricedCount > 0 && group.marketValue !== undefined;
            return (
              <section className="stock-pf-group" key={group.currency || "unknown"} aria-label={`${group.label} totals`}>
                <div className="stock-pf-group-head">
                  <span className="stock-pf-ccy">{group.label}</span>
                  <span className="stock-pf-count">
                    {group.positionCount} position{group.positionCount === 1 ? "" : "s"}
                    {group.unpricedCount > 0 ? ` · ${group.unpricedCount} unpriced` : ""}
                  </span>
                </div>
                <dl className="stock-pf-tiles">
                  <div className="stock-pf-tile is-value">
                    <dt>Market value</dt>
                    <dd>{priced ? formatFixedStockMoney(group.marketValue as number, group.currency) : "—"}</dd>
                  </div>
                  <div className="stock-pf-tile">
                    <dt>Day change</dt>
                    <dd><PlValue value={priced ? group.dayPl : undefined} currency={group.currency} percent={group.dayPlPercent} /></dd>
                  </div>
                  <div className="stock-pf-tile">
                    <dt>Total P/L</dt>
                    <dd><PlValue value={priced ? group.totalPl : undefined} currency={group.currency} percent={group.totalPlPercent} /></dd>
                  </div>
                  <div className="stock-pf-tile">
                    <dt>Cost basis</dt>
                    <dd>{formatFixedStockMoney(priced ? (group.costBasis ?? group.costBasisAll) : group.costBasisAll, group.currency)}</dd>
                  </div>
                </dl>
                {group.unpricedCount > 0 ? (
                  <div className="stock-pf-note">
                    <Glyph name="info" size={12} />
                    <span>
                      {priced
                        ? `Totals cover ${group.pricedCount} of ${group.positionCount} positions — ${group.unpricedCount} quote${group.unpricedCount === 1 ? " is" : "s are"} unavailable.`
                        : `Quotes are unavailable for ${group.unpricedCount === 1 ? "this position" : "these positions"} — showing cost basis only.`}
                    </span>
                  </div>
                ) : null}
              </section>
            );
          })}
        </div>
      )}

      <div className="stock-pf-quick">
        <span>Quick add</span>
        <span className="stock-code">$pos NVDA 10 @ 120.50</span>
      </div>
      <p className="stock-disclaimer">Indicative quotes from Yahoo Finance · may be delayed.</p>
    </article>
  );
}

/** "Your position" section on a stock quote card when the symbol is held. */
export function PositionSection({ item, ops, meta }: { item: SpotItem; ops: OverlayOps; meta: Record<string, string> }) {
  const pos = parsePositionMeta(meta);
  if (!pos) return null;
  const editAction = findStockAction(item, "position-edit") || findStockAction(item, "position-add");
  const removeAction = findStockAction(item, "position-remove");
  const currency = pos.currency;
  const avgDecimals = pos.avgCost !== 0 && Math.abs(pos.avgCost) < 1 ? 4 : 2;
  return (
    <section className="stock-position" aria-label={`Your ${pos.symbol} position`}>
      <div className="stock-position-head">
        <div className="stock-position-title">
          <span className="stock-position-kicker">Your position</span>
          {pos.note ? <span className="stock-position-note" title={pos.note}>{pos.note}</span> : null}
          {pos.stale ? <span className="stock-status is-stale"><span className="stock-status-dot" aria-hidden="true" />Cached</span> : null}
        </div>
        <div className="stock-position-actions">
          {editAction ? (
            <button
              type="button"
              className="stock-mini-btn"
              title={editAction.title}
              onClick={() => ops.runItemAction(item.id, editAction.id, editAction.title)}
            >
              <Glyph name="edit" size={13} />
              <span>Edit</span>
            </button>
          ) : null}
          {removeAction ? (
            <button
              type="button"
              className="stock-mini-btn is-danger"
              title={removeAction.title}
              onClick={() => ops.runItemAction(item.id, removeAction.id, removeAction.title)}
            >
              <Glyph name="trash" size={13} />
              <span>Remove</span>
            </button>
          ) : null}
        </div>
      </div>
      <dl className="stock-position-grid">
        <div className="stock-pos-fact">
          <dt>Shares</dt>
          <dd>{formatShares(pos.shares)}</dd>
        </div>
        <div className="stock-pos-fact">
          <dt>Avg cost</dt>
          <dd>{formatFixedStockMoney(pos.avgCost, currency, avgDecimals)}</dd>
        </div>
        <div className="stock-pos-fact">
          <dt>Market value</dt>
          <dd>{pos.priced && pos.marketValue !== undefined ? formatFixedStockMoney(pos.marketValue, currency) : "—"}</dd>
        </div>
        <div className="stock-pos-fact">
          <dt>Total P/L</dt>
          <dd><PlValue value={pos.priced ? pos.totalPl : undefined} currency={currency} percent={pos.totalPlPercent} /></dd>
        </div>
        <div className="stock-pos-fact">
          <dt>Day P/L</dt>
          <dd><PlValue value={pos.priced ? pos.dayPl : undefined} currency={currency} percent={pos.dayPlPercent} /></dd>
        </div>
        <div className="stock-pos-fact">
          <dt>Cost basis</dt>
          <dd>{formatFixedStockMoney(pos.costBasis, currency)}</dd>
        </div>
      </dl>
      {!pos.priced ? (
        <div className="stock-position-unpriced">
          <Glyph name="info" size={12} /> Quote unavailable — market value and P/L appear once a price is available.
        </div>
      ) : null}
    </section>
  );
}
