// Pure formatting helpers for the Stocks plugin's `PreviewData` (`type: "stock"`), shared by the
// result row subtitle and the preview card. Mirror of plugins/stocks/src/quote.rs.

import type { StockPreview } from "./types";

export type StockDirection = "up" | "down" | "flat";

export function isStockNumber(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value);
}

/** Prices below 1 unit keep four decimals, matching the plugin's formatting. */
export function stockDecimals(price: number): number {
  return price !== 0 && Math.abs(price) < 1 ? 4 : 2;
}

function roundTo(value: number, digits: number): number {
  if (!Number.isFinite(value)) return 0;
  const factor = 10 ** digits;
  return Math.round(value * factor) / factor;
}

/** `1234567.891` with 2 decimals → `1,234,567.89` (absolute value, grouped). */
export function formatStockNumber(value: number, decimals: number): string {
  if (!Number.isFinite(value)) return "—";
  const fixed = Math.abs(value).toFixed(decimals);
  const [intPart, frac] = fixed.split(".");
  const grouped = intPart.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return frac ? `${grouped}.${frac}` : grouped;
}

const CURRENCY_SYMBOLS: Record<string, string> = { USD: "$", EUR: "€", GBP: "£" };

/** `$123.45`, `€187.48`, `£64.20`, `123.45 CHF`. */
export function formatStockMoney(value: number, currency: string): string {
  if (!Number.isFinite(value)) return "—";
  const code = (currency || "").trim().toUpperCase();
  const sign = value < 0 ? "-" : "";
  const number = formatStockNumber(value, stockDecimals(value));
  const symbol = CURRENCY_SYMBOLS[code];
  return symbol ? `${sign}${symbol}${number}` : code ? `${sign}${number} ${code}` : `${sign}${number}`;
}

export interface StockChangeParts {
  direction: StockDirection;
  decimals: number;
  /** Signed change, e.g. `+2.31` / `-6.51`. */
  change: string;
  /** Signed percent, e.g. `+1.91%` / `-4.60%`. */
  percent: string;
  /** `+2.31 (+1.91%)`. */
  compact: string;
  /** `+1.91%` for badges. */
  pill: string;
}

/** Signed change text derived from preview numbers only (never trusts pre-formatted strings). */
export function stockChangeParts(
  preview: Pick<StockPreview, "price" | "change" | "changePercent">,
): StockChangeParts {
  const decimals = stockDecimals(preview.price);
  const change = isStockNumber(preview.change) ? preview.change : 0;
  const percent = isStockNumber(preview.changePercent) ? preview.changePercent : 0;
  const roundedChange = roundTo(change, decimals);
  const roundedPercent = roundTo(percent, 2);
  const direction: StockDirection =
    roundedChange > 0 || (roundedChange === 0 && roundedPercent > 0)
      ? "up"
      : roundedChange < 0 || (roundedChange === 0 && roundedPercent < 0)
        ? "down"
        : "flat";
  const sign = direction === "up" ? "+" : direction === "down" ? "-" : "";
  const changeText = `${sign}${formatStockNumber(roundedChange, decimals)}`;
  const percentText = `${sign}${formatStockNumber(roundedPercent, 2)}%`;
  return {
    direction,
    decimals,
    change: changeText,
    percent: percentText,
    compact: `${changeText} (${percentText})`,
    pill: percentText,
  };
}

/** `203.07M`, `1.23B`, `4,521` — compact magnitudes for volume and market cap. */
export function formatCompactNumber(value: number): string | null {
  if (!isStockNumber(value) || value < 0) return null;
  if (value >= 1e12) return `${(value / 1e12).toFixed(2)}T`;
  if (value >= 1e9) return `${(value / 1e9).toFixed(2)}B`;
  if (value >= 1e6) return `${(value / 1e6).toFixed(2)}M`;
  if (value >= 1e3) return `${(value / 1e3).toFixed(1)}K`;
  return String(Math.round(value));
}

export function formatFullNumber(value: number): string {
  if (!isStockNumber(value)) return "—";
  return Math.round(value)
    .toString()
    .replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

/** `$3.01T` / `123.45 CHF` style compact market cap. */
export function formatCompactMoney(value: number, currency: string): string | null {
  if (!isStockNumber(value) || value <= 0) return null;
  const compact = formatCompactNumber(value);
  if (!compact) return null;
  const code = (currency || "").trim().toUpperCase();
  const symbol = CURRENCY_SYMBOLS[code];
  return symbol ? `${symbol}${compact}` : code ? `${compact} ${code}` : compact;
}

/** `120.90 – 124.00` from a low/high pair; falls back to whichever bound exists. */
export function formatStockRange(low: unknown, high: unknown, currency: string): string | null {
  const hasLow = isStockNumber(low) && low > 0;
  const hasHigh = isStockNumber(high) && high > 0;
  if (hasLow && hasHigh) {
    const a = formatStockMoney(low as number, currency);
    const b = formatStockMoney(high as number, currency);
    return a === b ? a : `${a} – ${b}`;
  }
  if (hasLow) return formatStockMoney(low as number, currency);
  if (hasHigh) return formatStockMoney(high as number, currency);
  return null;
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** `2026-12-22T21:00:00Z` → `Dec 22 · 21:00 UTC` (kept in UTC so market times are unambiguous). */
export function formatStockTimestamp(iso?: string | null): string | null {
  if (!iso) return null;
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return null;
  const hh = String(date.getUTCHours()).padStart(2, "0");
  const mm = String(date.getUTCMinutes()).padStart(2, "0");
  return `${MONTHS[date.getUTCMonth()]} ${date.getUTCDate()} · ${hh}:${mm} UTC`;
}

/** Position (0..1) of `price` inside a 52-week low/high band, or null when the band is unusable. */
export function weekRangePosition(price: unknown, low: unknown, high: unknown): number | null {
  if (!isStockNumber(price) || !isStockNumber(low) || !isStockNumber(high)) return null;
  if (low <= 0 || high <= low) return null;
  return Math.min(1, Math.max(0, (price - low) / (high - low)));
}

// --- Watchlist / portfolio helpers ---------------------------------------------------------
// Mirrors plugins/stocks/src/portfolio.rs + rows.rs metadata keys and formatting rules.

function metaNumber(meta: Record<string, string> | undefined, key: string): number | undefined {
  const raw = meta?.[key];
  if (raw === undefined || raw === "") return undefined;
  const value = Number(raw);
  return isStockNumber(value) ? value : undefined;
}

export interface StockPositionMeta {
  symbol: string;
  shares: number;
  avgCost: number;
  costBasis: number;
  currency: string;
  note?: string;
  priced: boolean;
  stale: boolean;
  marketValue?: number;
  totalPl?: number;
  totalPlPercent?: number;
  dayPl?: number;
  dayPlPercent?: number;
}

/** Parse the raw `position*` metadata the Stocks plugin attaches to held symbols. */
export function parsePositionMeta(meta?: Record<string, string>): StockPositionMeta | null {
  if (!meta || meta.position !== "true") return null;
  const shares = metaNumber(meta, "positionShares");
  const avgCost = metaNumber(meta, "positionAvgCost");
  if (shares === undefined || avgCost === undefined) return null;
  return {
    symbol: meta.positionSymbol || meta.symbol || "",
    shares,
    avgCost,
    costBasis: metaNumber(meta, "positionCostBasis") ?? shares * avgCost,
    currency: meta.positionCurrency || "",
    note: meta.positionNote || undefined,
    priced: meta.positionPriced === "true" || metaNumber(meta, "positionMarketValue") !== undefined,
    stale: meta.positionStale === "true",
    marketValue: metaNumber(meta, "positionMarketValue"),
    totalPl: metaNumber(meta, "positionTotalPl"),
    totalPlPercent: metaNumber(meta, "positionTotalPlPercent"),
    dayPl: metaNumber(meta, "positionDayPl"),
    dayPlPercent: metaNumber(meta, "positionDayPlPercent"),
  };
}

export interface PortfolioGroupTotals {
  currency: string;
  label: string;
  positionCount: number;
  pricedCount: number;
  unpricedCount: number;
  costBasis?: number;
  costBasisAll: number;
  marketValue?: number;
  totalPl?: number;
  totalPlPercent?: number;
  dayPl?: number;
  dayPlPercent?: number;
}

export interface PortfolioSummary {
  groupCount: number;
  positionCount: number;
  pricedCount: number;
  unpricedCount: number;
  multiCurrency: boolean;
  groups: PortfolioGroupTotals[];
  diagnostic?: string;
}

/** Parse the `portfolioSummary` JSON metadata emitted by `$portfolio` / `$positions`. */
export function parsePortfolioSummary(meta?: Record<string, string>): PortfolioSummary | null {
  const raw = meta?.portfolioSummary;
  if (!raw) return null;
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (!parsed || !Array.isArray(parsed.groups)) return null;
    const groups: PortfolioGroupTotals[] = (parsed.groups as Array<Record<string, unknown>>).map((g) => ({
      currency: String(g.currency ?? ""),
      label: String(g.label ?? (g.currency || "Currency unknown")),
      positionCount: Number(g.positionCount) || 0,
      pricedCount: Number(g.pricedCount) || 0,
      unpricedCount: Number(g.unpricedCount) || 0,
      costBasis: isStockNumber(g.costBasis) ? g.costBasis : undefined,
      costBasisAll: Number(g.costBasisAll) || 0,
      marketValue: isStockNumber(g.marketValue) ? g.marketValue : undefined,
      totalPl: isStockNumber(g.totalPl) ? g.totalPl : undefined,
      totalPlPercent: isStockNumber(g.totalPlPercent) ? g.totalPlPercent : undefined,
      dayPl: isStockNumber(g.dayPl) ? g.dayPl : undefined,
      dayPlPercent: isStockNumber(g.dayPlPercent) ? g.dayPlPercent : undefined,
    }));
    return {
      groupCount: Number(parsed.groupCount) || groups.length,
      positionCount: Number(parsed.positionCount) || 0,
      pricedCount: Number(parsed.pricedCount) || 0,
      unpricedCount: Number(parsed.unpricedCount) || 0,
      multiCurrency: !!parsed.multiCurrency,
      groups,
      diagnostic: typeof parsed.diagnostic === "string" ? parsed.diagnostic : undefined,
    };
  } catch {
    return null;
  }
}

/** Fixed-decimal money (`$1,234.50`, `€187.48`, `1,234.50 CHF`, or bare with no currency). */
export function formatFixedStockMoney(value: number, currency: string, decimals = 2): string {
  if (!isStockNumber(value)) return "—";
  const code = (currency || "").trim().toUpperCase();
  const sign = value < 0 ? "-" : "";
  const number = formatStockNumber(value, decimals);
  const symbol = CURRENCY_SYMBOLS[code];
  if (symbol) return `${sign}${symbol}${number}`;
  return code ? `${sign}${number} ${code}` : `${sign}${number}`;
}

/** `+$24.50`, `-$12.30`, `$0.00` — sign decided on the displayed two-decimal value. */
export function formatSignedStockMoney(value: number, currency: string): string {
  if (!isStockNumber(value)) return "—";
  const rounded = roundTo(value, 2);
  if (rounded > 0) return `+${formatFixedStockMoney(rounded, currency, 2)}`;
  if (rounded < 0) return formatFixedStockMoney(rounded, currency, 2);
  return formatFixedStockMoney(0, currency, 2);
}

/** `+2.03%`, `-1.41%`, `0.00%`. */
export function formatSignedStockPercent(value: number): string {
  if (!isStockNumber(value)) return "—";
  const rounded = roundTo(value, 2);
  if (rounded > 0) return `+${formatStockNumber(rounded, 2)}%`;
  if (rounded < 0) return `-${formatStockNumber(rounded, 2)}%`;
  return "0.00%";
}

export function plDirection(value: number): StockDirection {
  if (!isStockNumber(value)) return "flat";
  const rounded = roundTo(value, 2);
  return rounded > 0 ? "up" : rounded < 0 ? "down" : "flat";
}

/** `10`, `1.25`, `0.125` — up to four decimals, trailing zeros trimmed. */
export function formatShares(shares: number): string {
  if (!isStockNumber(shares)) return "—";
  let decimals = 0;
  while (decimals < 4) {
    const rounded = roundTo(shares, decimals);
    if (Math.abs(rounded - shares) <= 1e-9 * Math.max(1, Math.abs(shares))) break;
    decimals += 1;
  }
  return formatStockNumber(shares, decimals);
}

/** Normalize a ticker typed in the editor: `nvda` → `NVDA`, `$brk.b` → `BRK.B`; null if invalid. */
export function normalizeTickerInput(raw: string): string | null {
  const trimmed = raw.trim().replace(/^\$/, "").trim().toUpperCase();
  if (!trimmed || trimmed.length > 12) return null;
  if (!/^[A-Z0-9.\-]+$/.test(trimmed)) return null;
  const startsWithLetter = /^[A-Z]/.test(trimmed);
  const numericExchange = /^\d+\.([A-Z]{1,3})$/.test(trimmed);
  if (!startsWithLetter && !numericExchange) return null;
  if (trimmed.includes("..") || trimmed.includes("--") || trimmed.includes(".-") || trimmed.includes("-.")) return null;
  if (trimmed.endsWith(".") || trimmed.endsWith("-")) return null;
  return trimmed;
}
