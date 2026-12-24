import React from "react";
import { Glyph, Keycaps, ItemIcon } from "../lib/icons";
import { REAL_ACTIONS as ACTIONS, actionToItem } from "../lib/actions";
import type { OverlayState, QuickKeyCapture } from "./model";

export function quickKeysShownActions(state: OverlayState) {
  const assigned = ACTIONS.filter((a) => state.quickKeys[a.id]);
  const extra = ACTIONS.filter((a) => !state.quickKeys[a.id]).slice(0, 2);
  const set = new Set([...assigned, ...extra].map((a) => a.id));
  if (state.quickKeyCapture?.actionId) set.add(state.quickKeyCapture.actionId);
  return ACTIONS.filter((a) => set.has(a.id));
}

export function QuickKeysSheet({
  state,
  shellStyle,
  onClose,
  onReset,
  onCapture,
  onCommit,
  onCancel,
}: {
  state: OverlayState;
  shellStyle: React.CSSProperties;
  onClose(): void;
  onReset(): void;
  onCapture(actionId: string, context: QuickKeyCapture["context"]): void;
  onCommit(): void;
  onCancel(): void;
}) {
  if (!state.quickKeysOpen) return null;
  const list = quickKeysShownActions(state);
  const cap = state.quickKeyCapture;
  return (
    <section id="quickkeys" className="glass-shell quickkeys-shell is-open" role="dialog" aria-modal="true" aria-label="Quick Keys" style={shellStyle}>
      <div className="surface-shadow" aria-hidden="true" />
      <div className="surface-wash" aria-hidden="true" />
      <div className="qk-ui" id="qk-ui">
        <div className="qk-head">
          <div className="qk-head-l">
            <span className="qk-mark"><Glyph name="command" size={19} /></span>
            <div>
              <div className="qk-title">Quick Keys</div>
              <div className="qk-sub">Type a quick key anywhere in Sift, then press Enter to run that action.</div>
            </div>
          </div>
          <button type="button" className="icon-btn qk-done" aria-label="Close Quick Keys" onClick={onClose}>
            <Glyph name="close" size={17} />
          </button>
        </div>
        <div className="qk-list scroll-y">
          {list.map((a) => {
            const key = state.quickKeys[a.id] || "";
            const listening = !!cap && cap.actionId === a.id;
            const item = actionToItem(a);
            return (
              <div key={a.id} className={`qk-row${listening ? " is-listening" : ""}`} data-id={a.id}>
                <span className="row-icon" style={{ ["--icon" as string]: "34px" }}>
                  <ItemIcon item={item} size={34} />
                </span>
                <span className="row-main">
                  <span className="qk-row-title">{a.title}</span>
                  <span className="qk-row-sub">{a.appName}{listening ? " · press 1–3 keys, then Enter" : ""}</span>
                </span>
                <span className="qk-keys">
                  {listening ? (
                    cap.buffer ? (
                      <span style={{ display: "inline-flex", gap: 3 }}>
                        {cap.buffer.split("").map((ch, i) => <kbd key={i} className="is-live">{ch}</kbd>)}
                      </span>
                    ) : (
                      <span className="qk-placeholder">Type…</span>
                    )
                  ) : key ? (
                    <Keycaps str={key} />
                  ) : (
                    <span className="qk-placeholder">Not set</span>
                  )}
                </span>
                <button
                  type="button"
                  className="qk-change"
                  onClick={() => (listening ? onCommit() : onCapture(a.id, "sheet"))}
                >
                  {listening ? "Listening…" : key ? "Change" : "Set key"}
                </button>
              </div>
            );
          })}
        </div>
        <div className="qk-foot">
          <span>{cap ? "Press 1–3 letters or digits · Enter saves · Esc cancels" : "Up to 3 letters or digits · unique across actions"}</span>
          <span style={{ display: "inline-flex", gap: 6 }}>
            <button type="button" className="btn" onClick={onReset}>
              <Glyph name="refresh" size={14} /> Reset defaults
            </button>
            {cap ? (
              <button type="button" className="btn btn-primary" onClick={onCommit}>Save</button>
            ) : (
              <button type="button" className="btn btn-primary" onClick={onClose}>Done</button>
            )}
            {cap ? (
              <button type="button" className="btn" onClick={onCancel}>Cancel</button>
            ) : null}
          </span>
        </div>
      </div>
    </section>
  );
}
