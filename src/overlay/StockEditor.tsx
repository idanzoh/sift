import React, { useEffect, useRef, useState } from "react";
import { Glyph } from "../lib/icons";
import { normalizeTickerInput } from "../lib/stock";

export interface StockEditorState {
  mode: "add" | "edit";
  symbol: string;
  shares: string;
  avgCost: string;
  note: string;
  itemId: string;
  /** Action sent by the plugin's `action` RPC when saving (with `input`). */
  actionId: string;
  removeActionId?: string;
}

export interface StockPositionInput {
  symbol: string;
  shares: number;
  avgCost: number;
  note: string;
}

export interface StockEditorResult {
  ok: boolean;
  message?: string;
}

function parseAmount(raw: string): { value?: number; error?: string } {
  const cleaned = raw.trim().replace(/,/g, "");
  if (!cleaned) return { error: "Enter a number" };
  if (!/^\+?(\d+(\.\d*)?|\.\d+)$/.test(cleaned)) return { error: "Enter a positive number" };
  const value = Number(cleaned);
  if (!Number.isFinite(value) || value <= 0) return { error: "Must be greater than zero" };
  if (value > 1e12) return { error: "Number is too large" };
  return { value };
}

/** Compact glass sheet for adding/editing a portfolio position. Enter saves, Esc cancels. */
export function StockPositionEditor({
  editor,
  onSubmit,
  onRemove,
  onClose,
}: {
  editor: StockEditorState;
  onSubmit(input: StockPositionInput): Promise<StockEditorResult>;
  onRemove(): Promise<StockEditorResult>;
  onClose(): void;
}) {
  const editing = editor.mode === "edit";
  const [symbol, setSymbol] = useState(editor.symbol);
  const [shares, setShares] = useState(editor.shares);
  const [avgCost, setAvgCost] = useState(editor.avgCost);
  const [note, setNote] = useState(editor.note);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState<"save" | "remove" | null>(null);
  const symbolRef = useRef<HTMLInputElement>(null);
  const sharesRef = useRef<HTMLInputElement>(null);
  const costRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    const timer = window.requestAnimationFrame(() => {
      if (!editing && !editor.symbol) {
        symbolRef.current?.focus();
      } else if (!editor.shares) {
        sharesRef.current?.focus();
      } else {
        costRef.current?.focus();
        costRef.current?.select();
      }
    });
    return () => window.cancelAnimationFrame(timer);
    // Only on mount: reopening creates a fresh editor with new initial values.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const saving = busy !== null;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (saving) return;
    const cleanSymbol = editing ? editor.symbol : normalizeTickerInput(symbol);
    if (!cleanSymbol) {
      setError("Enter a valid ticker, e.g. NVDA or BRK.B");
      symbolRef.current?.focus();
      return;
    }
    const parsedShares = parseAmount(shares);
    if (parsedShares.value === undefined) {
      setError(`Shares: ${parsedShares.error}`);
      sharesRef.current?.focus();
      return;
    }
    const parsedCost = parseAmount(avgCost);
    if (parsedCost.value === undefined) {
      setError(`Average cost: ${parsedCost.error}`);
      costRef.current?.focus();
      return;
    }
    const cleanNote = note.trim();
    if (cleanNote.length > 80) {
      setError("Note is too long (80 characters max)");
      return;
    }
    setError(null);
    setBusy("save");
    try {
      const result = await onSubmit({
        symbol: cleanSymbol,
        shares: parsedShares.value,
        avgCost: parsedCost.value,
        note: cleanNote,
      });
      if (!result.ok) setError(result.message || "Could not save position");
    } catch {
      setError("Could not save position");
    } finally {
      setBusy(null);
    }
  };

  const handleRemove = async () => {
    if (saving) return;
    setError(null);
    setBusy("remove");
    try {
      const result = await onRemove();
      if (!result.ok) setError(result.message || "Could not remove position");
    } catch {
      setError("Could not remove position");
    } finally {
      setBusy(null);
    }
  };

  return (
    <div
      className="stock-editor-layer"
      role="presentation"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget && !saving) onClose();
      }}
    >
      <form
        className="stock-editor"
        role="dialog"
        aria-modal="true"
        aria-label={editing ? `Edit ${editor.symbol} position` : "Add position"}
        onSubmit={handleSubmit}
        noValidate
      >
        <div className="stock-editor-head">
          <span className="stock-editor-mark">
            <Glyph name={editing ? "edit" : "plus"} size={17} />
          </span>
          <div className="stock-editor-titles">
            <div className="stock-editor-title">{editing ? `Edit ${editor.symbol} position` : "Add position"}</div>
            <div className="stock-editor-sub">
              {editing ? "Update shares, cost per share, or your note." : "Ticker, shares and average cost per share."}
            </div>
          </div>
          <button
            type="button"
            className="icon-btn stock-editor-close"
            aria-label="Close position editor"
            title="Close (Esc)"
            onClick={onClose}
            disabled={saving}
          >
            <Glyph name="close" size={16} />
          </button>
        </div>

        <div className="stock-editor-grid">
          <label className={`stock-field stock-field-symbol${editing ? " is-static" : ""}`}>
            <span className="stock-field-label">Ticker</span>
            {editing ? (
              <span className="stock-field-static" aria-label={`Ticker ${editor.symbol}`}>
                {editor.symbol}
              </span>
            ) : (
              <input
                ref={symbolRef}
                className="stock-input"
                type="text"
                inputMode="text"
                autoComplete="off"
                spellCheck={false}
                placeholder="NVDA"
                aria-label="Ticker symbol"
                value={symbol}
                onChange={(e) => setSymbol(e.target.value.toUpperCase())}
                disabled={saving}
              />
            )}
          </label>
          <label className="stock-field">
            <span className="stock-field-label">Shares</span>
            <input
              ref={sharesRef}
              className="stock-input"
              type="text"
              inputMode="decimal"
              autoComplete="off"
              spellCheck={false}
              placeholder="10"
              aria-label="Shares"
              value={shares}
              onChange={(e) => setShares(e.target.value)}
              disabled={saving}
            />
          </label>
          <label className="stock-field stock-field-cost">
            <span className="stock-field-label">Avg cost / share</span>
            <input
              ref={costRef}
              className="stock-input"
              type="text"
              inputMode="decimal"
              autoComplete="off"
              spellCheck={false}
              placeholder="120.50"
              aria-label="Average cost per share"
              value={avgCost}
              onChange={(e) => setAvgCost(e.target.value)}
              disabled={saving}
            />
          </label>
          <label className="stock-field stock-field-note">
            <span className="stock-field-label">
              Note <span className="stock-field-optional">optional</span>
            </span>
            <input
              className="stock-input"
              type="text"
              autoComplete="off"
              spellCheck={false}
              placeholder="Core holding, retirement…"
              aria-label="Position note"
              maxLength={80}
              value={note}
              onChange={(e) => setNote(e.target.value)}
              disabled={saving}
            />
          </label>
        </div>

        {error ? (
          <div className="stock-editor-error" role="alert">
            <Glyph name="warning" size={13} />
            <span>{error}</span>
          </div>
        ) : null}

        <div className="stock-editor-foot">
          {editing && editor.removeActionId ? (
            <button
              type="button"
              className="btn stock-editor-remove"
              onClick={handleRemove}
              disabled={saving}
              title="Remove this position"
            >
              <Glyph name="trash" size={14} />
              <span>{busy === "remove" ? "Removing…" : "Remove"}</span>
            </button>
          ) : (
            <span className="stock-editor-hint">Fractions allowed · nothing leaves this PC except quotes</span>
          )}
          <span className="stock-editor-buttons">
            <button type="button" className="btn" onClick={onClose} disabled={saving}>
              Cancel
            </button>
            <button type="submit" className="btn btn-primary stock-editor-save" disabled={saving}>
              {busy === "save" ? "Saving…" : editing ? "Save Changes" : "Add Position"}
            </button>
          </span>
        </div>
      </form>
    </div>
  );
}
