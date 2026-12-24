import { EngineTile, Glyph } from "../lib/icons";
import type { SpotItem } from "../lib/mock/data";
import type { EnginePreview } from "../lib/types";
import type { OverlayOps } from "./model";

/** Rich preview card for a `PreviewData::SearchEngine` item (web fallback, keyword/bang search
 *  row, suggestion or keyword-only hint). */
export function EngineCard({ item, preview, ops }: { item: SpotItem; preview: EnginePreview; ops: OverlayOps }) {
  const pv = preview;
  const actions = item.realActions || [];
  const primary = actions.find((a) => a.isPrimary) || actions[0] || null;
  const secondary = actions.filter((a) => a !== primary).slice(0, 2);
  const isHint = pv.kind === "hint" || !pv.query.trim();
  const keyword = pv.keyword || "";
  const tileColor = pv.color || item.engineColor || "#5B8DEF";
  const switches = Array.isArray(pv.switches) ? pv.switches : [];

  return (
    <article className={`engine-card${isHint ? " is-hint" : ""}`} aria-label={`${pv.engineLabel} search`}>
      <section className="engine-hero" style={{ ["--engine-tile" as string]: tileColor }}>
        <div className="engine-hero-orb" aria-hidden="true" />
        <div className="engine-hero-tile">
          <EngineTile color={tileColor} initial={pv.initial} size={70} />
        </div>
        <div className="engine-hero-meta">
          <div className="engine-hero-kicker">{pv.kind === "suggestion" ? "Suggestion" : pv.kind === "hint" ? "Keyword" : "Search engine"}</div>
          <div className="engine-hero-name">{pv.engineLabel}</div>
          {keyword ? (
            <div className="engine-hero-keys">
              <span className="engine-key"><kbd>{keyword}</kbd><span>keyword</span></span>
              <span className="engine-key"><kbd>!{keyword}</kbd><span>bang</span></span>
            </div>
          ) : null}
        </div>
      </section>

      {isHint ? (
        <div className="engine-hint">
          <div className="engine-sec-label">Type to search</div>
          <p className="engine-hint-text">
            Type a query after <kbd>{keyword || "the keyword"}</kbd> to search {pv.engineLabel}. For example{" "}
            <span className="engine-hint-example">{(keyword || "g") + " " + (pv.engineLabel || "search") + " tips"}</span>.
          </p>
        </div>
      ) : (
        <>
          <div className="engine-query">
            <div className="engine-sec-label">{pv.kind === "suggestion" ? "Suggestion" : "Search query"}</div>
            <div className="engine-query-text">{pv.query}</div>
            {pv.url ? <div className="engine-query-url">{pv.url}</div> : null}
          </div>

          {actions.length ? (
            <div className="engine-actions">
              {primary ? (
                <button
                  type="button"
                  className="btn btn-primary engine-open"
                  onClick={() => ops.openItemById(item.id)}
                  title={primary.title}
                >
                  <Glyph name="globe" size={15} />
                  <span>Open in {pv.engineLabel}</span>
                </button>
              ) : null}
              {secondary.length ? (
                <div className="engine-actions-row">
                  {secondary.map((action) => (
                    <button
                      key={action.id}
                      type="button"
                      className="btn engine-copy"
                      onClick={() => ops.runItemAction(item.id, action.id, action.title)}
                      title={action.title}
                    >
                      <Glyph name="copy" size={14} />
                      <span>{action.title}</span>
                    </button>
                  ))}
                </div>
              ) : null}
            </div>
          ) : null}

          {switches.length ? (
            <div className="engine-switches">
              <div className="engine-sec-label">Search with another engine</div>
              <div className="engine-switch-row">
                {switches.map((sw) => (
                  <button
                    key={sw.id}
                    type="button"
                    className="engine-switch"
                    onClick={() => ops.pvRunAction("openurl", { url: sw.url })}
                    title={`Search ${sw.label} for “${pv.query}”`}
                  >
                    <EngineTile color={sw.color} initial={sw.initial} size={26} />
                    <span className="engine-switch-label">{sw.label}</span>
                  </button>
                ))}
              </div>
            </div>
          ) : null}
        </>
      )}

      <p className="engine-notice">Opens in your default browser · Sift never scrapes result pages.</p>
    </article>
  );
}
