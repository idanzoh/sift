import React from "react";
import { Glyph, AppIcon, ItemIcon, appColor } from "../lib/icons";
import type { SpotItem } from "../lib/mock/data";
import { fileFamilyOf } from "../lib/results";
import {
  SHORTCUT_FORMAT_LABEL,
  SHORTCUT_KIND_LABEL,
  isShortcutFile,
  shortcutDisplayPath,
} from "../lib/shortcuts";
import type { OverlayOps, PreviewEntry } from "./model";
import { StockCard } from "./StockCard";
import { EngineCard } from "./EngineCard";

const FAMILY_LABEL: Record<string, string> = {
  pdf: "PDF document",
  image: "Image",
  sheet: "Spreadsheet",
  deck: "Presentation",
  doc: "Document",
  archive: "Archive",
  folder: "Folder",
  other: "File",
};

const SHEET_EXT = new Set(["xls", "xlsx", "csv", "tsv", "ods", "numbers"]);
const DECK_EXT = new Set(["ppt", "pptx", "key", "odp"]);
const ARCHIVE_EXT = new Set(["zip", "rar", "7z", "tar", "gz", "xz", "iso"]);

function formatBytes(n?: number): string {
  if (n === undefined || n === null || !Number.isFinite(n)) return "—";
  if (n < 1024) return `${n} B`;
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(n < 10240 ? 1 : 0)} KB`;
  if (n < 1024 * 1024 * 1024) return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  return `${(n / (1024 * 1024 * 1024)).toFixed(2)} GB`;
}

function extOfItem(item: SpotItem): string {
  if (item.fileType) return item.fileType.toLowerCase();
  const pvPath = item.preview && item.preview.type === "file" ? item.preview.path : "";
  const src = item.path || pvPath || item.title || "";
  const m = src.match(/\.([a-z0-9]{1,8})$/i);
  return m ? m[1].toLowerCase() : "";
}

function familyLabel(item: SpotItem): string {
  if (item.kind === "folder") return "Folder";
  if (isShortcutFile(item)) return SHORTCUT_KIND_LABEL;
  const ext = extOfItem(item);
  const base = fileFamilyOf(item);
  if (base === "image" || base === "pdf" || base === "media") return base === "media" ? "Media" : FAMILY_LABEL[base];
  if (SHEET_EXT.has(ext)) return FAMILY_LABEL.sheet;
  if (DECK_EXT.has(ext)) return FAMILY_LABEL.deck;
  if (ARCHIVE_EXT.has(ext)) return FAMILY_LABEL.archive;
  if (base === "doc") return FAMILY_LABEL.doc;
  return FAMILY_LABEL.other;
}

function RealFileHero({ item }: { item: SpotItem }) {
  const shortcut = isShortcutFile(item);
  const ext = extOfItem(item).toUpperCase();
  const kind = familyLabel(item);
  const name = item.title.replace(/\.[a-z0-9]{1,8}$/i, "");
  return (
    <div className="pv-hero pv-hero-file is-file">
      <div className="pvf-glow" aria-hidden="true" />
      <div className="pvf-tile"><ItemIcon item={item} size={86} /></div>
      <div className="pvf-foot">
        <span className="pvf-ext">
          {item.kind === "folder" ? "Folder" : shortcut ? SHORTCUT_KIND_LABEL.toUpperCase() : ext || "FILE"}
        </span>
        <span className="pvf-kind">{shortcut ? SHORTCUT_FORMAT_LABEL : kind}</span>
      </div>
      <div className="pvf-name" aria-hidden="true">{name}</div>
    </div>
  );
}

function MetaRow({ k, v, cls = "" }: { k: string; v: string; cls?: string }) {
  return (
    <div className="pv-meta-row">
      <span className="k">{k}</span>
      <span className={`v ${cls}`.trim()}>{v}</span>
    </div>
  );
}

function HeroApp({ item, chip }: { item: SpotItem; chip?: string }) {
  const appId = item.appId || "sift";
  return (
    <div className="pv-hero pv-hero-app" style={{ ["--app-color" as string]: appColor(appId) }}>
      <div className="hero-glow" />
      <div className="hero-badges">{chip ? <span className="hero-chip">{chip}</span> : null}</div>
      <ItemIcon item={item} size={92} />
    </div>
  );
}

export function PreviewPane({ entry, showMore, ops }: { entry: PreviewEntry | null; showMore: boolean; ops: OverlayOps }) {
  const closeBtn = (
    <button type="button" className="pv-close" data-act="pv-close" aria-label="Close preview" onClick={() => ops.closePreview()}>
      <Glyph name="close" size={15} />
    </button>
  );
  if (!entry) {
    return (
      <aside className="preview-pane">
        <div className="pv-topline" style={{ padding: "14px 18px 0" }}>
          <span className="pv-kicker"><Glyph name="preview" size={13} />Preview</span>
          {closeBtn}
        </div>
        <div className="empty-state" style={{ paddingTop: 90 }}>
          <div className="empty-orb"><Glyph name="preview" size={30} /></div>
          <div className="empty-title">Nothing to preview</div>
          <div className="empty-sub">Select a result to see its preview here.</div>
        </div>
      </aside>
    );
  }

  const pv = entry.type === "item" ? entry.item.preview : undefined;
  if (entry.type === "item" && pv?.type === "stock") {
    const stockItem = entry.item;
    return (
      <aside className="preview-pane preview-stock">
        <div className="pv-topline">
          <span className="pv-kicker"><Glyph name="chart" size={13} />Stock</span>
          {closeBtn}
        </div>
        <div className="preview-scroll scroll-y" id="preview-scroll">
          <div className="pv-body pv-stock-body" key={"item:" + stockItem.id}>
            <StockCard item={stockItem} preview={pv} ops={ops} />
          </div>
        </div>
      </aside>
    );
  }

  if (entry.type === "item" && pv?.type === "searchEngine") {
    const engineItem = entry.item;
    return (
      <aside className="preview-pane preview-engine">
        <div className="pv-topline">
          <span className="pv-kicker"><Glyph name="globe" size={13} />Search engine</span>
          {closeBtn}
        </div>
        <div className="preview-scroll scroll-y" id="preview-scroll">
          <div className="pv-body pv-engine-body" key={"item:" + engineItem.id}>
            <EngineCard item={engineItem} preview={pv} ops={ops} />
          </div>
        </div>
      </aside>
    );
  }

  let hero: React.ReactNode = null;
  let title = "";
  let sub = "";
  let actions: React.ReactNode = null;
  let facts: Array<[string, string]> = [];
  let extraFacts: Array<[string, string]> = [];
  let extra: React.ReactNode = null;

  if (entry.type === "clipboard") {
    const clip = entry.clip;
    const copyBtn = (
      <button type="button" className="btn btn-primary" onClick={() => ops.copyClipboard(clip.id)}>
        <Glyph name="copy" size={15} />Copy
      </button>
    );
    const delBtn = (
      <button type="button" className="icon-btn" title="Delete from history" onClick={() => ops.deleteClipboard(clip.id)}>
        <Glyph name="trash" size={17} />
      </button>
    );
    title = clip.title;
    sub = `${clip.typeLabel} · ${clip.source} · Copied ${clip.day === "Today" ? "today" : "yesterday"} at ${clip.copied}`;
    if (clip.kind === "text") {
      hero = <div className={`clip-preview-text${clip.mono ? " is-mono is-code" : ""}`}>{clip.text || clip.title}</div>;
      title = "Copied text";
      sub = `Text · ${clip.source} · Copied ${clip.copied}`;
      actions = (<>{copyBtn}{delBtn}</>);
      facts = [["Source app", clip.source], ["Kind", "Text"], ["Copied", `${clip.day} · ${clip.copied}`], ["Length", `${(clip.text || "").length} characters`]];
      extraFacts = [["Lines", String((clip.text || "").split("\n").length)], ["Retention", `Kept for ${ops.state.clipboardRetention}`], ["Synced", "This PC only"], ["Format", clip.mono ? "Monospace / code" : "Plain text"]];
      extra = <div><div className="pv-sec-title">Full text</div><p className="pv-snippet">{clip.text}</p></div>;
    } else if (clip.kind === "link") {
      hero = (
        <>
          <div className="clip-preview-link">
            <span className="cpl-icon"><Glyph name="link" size={20} /></span>
            <div>
              <div className="cpl-url">{clip.pageTitle || clip.title}</div>
              <div className="cpl-host">{clip.host}</div>
            </div>
          </div>
          <div className="clip-preview-text is-mono" style={{ maxHeight: "none" }}>{clip.url}</div>
        </>
      );
      title = clip.pageTitle || "Copied link";
      sub = `Link · ${clip.source} · Copied ${clip.copied}`;
      actions = (
        <>
          {copyBtn}
          <button type="button" className="btn" onClick={() => ops.pvRunAction("openurl", { url: clip.url })}>
            <Glyph name="external" size={15} />Open
          </button>
          {delBtn}
        </>
      );
      facts = [["Source app", clip.source], ["Kind", "URL"], ["Host", clip.host || ""], ["Copied", `${clip.day} · ${clip.copied}`]];
      extraFacts = [["Retention", `Kept for ${ops.state.clipboardRetention}`], ["Title", clip.pageTitle || "—"]];
      extra = <div><div className="pv-sec-title">Full address</div><div className="pv-path">{clip.url}</div></div>;
    } else if (clip.kind === "image") {
      hero = (
        <div className="clip-preview-link">
          <span className="cpl-icon"><Glyph name="image" size={20} /></span>
          <div>
            <div className="cpl-url">{clip.title}</div>
            <div className="cpl-host">{clip.meta || "Image"}</div>
          </div>
        </div>
      );
      title = clip.title;
      sub = `Image · ${clip.source} · Copied ${clip.copied}`;
      actions = (<>{copyBtn}{delBtn}</>);
      facts = [["Source app", clip.source], ["Kind", "Image"], ["Copied", `${clip.day} · ${clip.copied}`], ["Retention", `Kept for ${ops.state.clipboardRetention}`]];
      extra = <div><div className="pv-sec-title">Image preview</div><p className="pv-snippet">Image pixels aren't stored in clipboard history yet, so only metadata is shown here.</p></div>;
    } else {
      hero = (
        <div className="clip-preview-link">
          <span className="cpl-icon"><Glyph name="doc" size={20} /></span>
          <div>
            <div className="cpl-url">{clip.title}</div>
            <div className="cpl-host">{clip.text || clip.meta || ""}</div>
          </div>
        </div>
      );
      title = clip.title;
      sub = `File · ${clip.source} · Copied ${clip.copied}`;
      actions = (<>{copyBtn}{delBtn}</>);
      facts = [["Source app", clip.source], ["Kind", "File"], ["Copied", `${clip.day} · ${clip.copied}`], ["Location", clip.meta || clip.text || "—"]];
      extraFacts = [["Retention", `Kept for ${ops.state.clipboardRetention}`], ["Synced", "This PC only"]];
    }
  } else {
    const item = entry.item;
    title = item.title;
    sub = item.sub || "";
    const pv = item.preview;
    const primaryLabel = item.realActions?.find((a) => a.isPrimary)?.title || "Open";
    if (pv && pv.type === "calculation") {
      const c = item.calc;
      const result = c?.formatted || pv.result;
      const expression = c?.expr || pv.expression;
      const meta = item.metadata || {};
      hero = (
        <div className="pv-hero pv-hero-calc">
          <div className="hc-expr">{expression}</div>
          <div className="hc-result">{result}</div>
          <div className="hc-unit">{c?.note || "Calculated locally"}</div>
        </div>
      );
      title = result;
      sub = c?.note || "calculated locally";
      if (item.provider === "currency" || meta.kind === "currency") {
        const rate = meta.from && meta.to && meta.rate ? `1 ${meta.from} = ${meta.rate} ${meta.to}` : "—";
        const inverse = meta.to && meta.from && meta.inverseRate ? `1 ${meta.to} = ${meta.inverseRate} ${meta.from}` : "—";
        facts = [["Result", result], ["Expression", expression], ["Rate", rate], ["Updated", meta.updated || meta.rateDate || "—"]];
        extraFacts = [["Inverse rate", inverse], ["Source", meta.source || "Reference rates"], ["Network", "Online · cached"]];
        extra = <div><div className="pv-sec-title">Rates</div><p className="pv-snippet">Rates are fetched online and cached on this PC.</p></div>;
      } else if (meta.kind === "time") {
        const dayDiff = Number(meta.dayDiff || "0");
        const dayText = dayDiff === 0 ? "Same day" : `${dayDiff > 0 ? "+" : ""}${dayDiff} day${Math.abs(dayDiff) === 1 ? "" : "s"}`;
        facts = [["Result", result], ["Expression", expression], ["Time zone", meta.timezone || "—"], ["Day difference", dayText]];
        extraFacts = [["UTC offset", meta.utcOffset || "—"], ["Date", meta.date || "—"], ["Local time", meta.localTime || "—"]];
        if (meta.sourceZone) extraFacts.push(["Source zone", meta.sourceZone]);
        extra = <div><div className="pv-sec-title">Time zone</div><p className="pv-snippet">Times are converted using the local time-zone database.</p></div>;
      } else {
        facts = [["Result", result], ["Expression", expression], ["Kind", c?.kind === "unit" ? "Unit conversion" : "Arithmetic"], ["Source", "Local calculator"]];
        extraFacts = [["Method", c?.kind === "unit" ? "Exact conversion factors" : "Operator precedence"], ["Network", "Not used"]];
        extra = <div><div className="pv-sec-title">How it was computed</div><p className="pv-snippet">{c?.note || "Computed locally on this PC. No data leaves this device."}</p></div>;
      }
    } else if (item.kind === "calc" && item.calc) {
      const c = item.calc;
      hero = (
        <div className="pv-hero pv-hero-calc">
          <div className="hc-expr">{c.expr}</div>
          <div className="hc-result">{c.formatted}</div>
          <div className="hc-unit">{c.note}</div>
        </div>
      );
      title = c.formatted;
      sub = c.note;
      facts = [["Result", c.formatted], ["Expression", c.expr], ["Kind", c.kind === "unit" ? "Conversion" : "Calculation"], ["Source", item.provider || "Calculator"]];
      extra = <div><div className="pv-sec-title">How it was computed</div><p className="pv-snippet">{c.note}</p></div>;
    } else if (item.kind === "dictionary" && item.dict) {
      const d = item.dict;
      hero = (
        <div className="pv-hero pv-hero-dict">
          <div className="hd-word">{d.word}</div>
          <div className="hd-row"><span className="hd-ipa">{d.ipa || "dictionary"}</span><span className="hd-pos">{d.pos}</span></div>
          <div className="hd-def">{d.def}</div>
        </div>
      );
      title = "Definition";
      sub = `${d.word} · ${d.pos}`;
      facts = [["Word", d.word], ["Part of speech", d.pos], ["Definition", d.def || "—"], ["Source", d.origin]];
      if (d.example) extra = <div><div className="pv-sec-title">Example</div><p className="pv-quote">“{d.example}”</p></div>;
      if (d.synonyms.length) extraFacts = [["Synonyms", d.synonyms.join(", ")]];
    } else if (item.kind === "app") {
      hero = <HeroApp item={item} chip={item.provider || "Application"} />;
      facts = [["Category", "Application"], ["Source", item.provider || "Start menu"], ["Match", item.sub || "—"], ["Action", primaryLabel]];
      if (pv && pv.type === "text") extra = <div><div className="pv-sec-title">Launch details</div><p className="pv-snippet" style={{ whiteSpace: "pre-line" }}>{pv.body}</p></div>;
    } else if (item.kind === "setting") {
      hero = (
        <div className="pv-hero pv-hero-chain">
          <span className="chain-node"><AppIcon id="settings" size={22} /> Windows Settings</span>
          <span className="chain-arrow"><Glyph name="arrowRight" size={16} /></span>
          <span className="chain-node"><Glyph name="search" size={15} /> {item.title}</span>
        </div>
      );
      facts = [["Category", "System setting"], ["Source", "Windows Settings"], ["Match", item.sub || "—"], ["Action", primaryLabel]];
      if (pv && pv.type === "text") extra = <div><div className="pv-sec-title">Settings page</div><p className="pv-snippet" style={{ whiteSpace: "pre-line" }}>{pv.body}</p></div>;
    } else if ((item.kind === "file" || item.kind === "image" || item.kind === "folder") && (!pv || pv.type === "file" || pv.type === "none")) {
      const ext = extOfItem(item);
      const shortcut = isShortcutFile(item);
      const pvFile = pv && pv.type === "file" ? pv : null;
      const meta = item.metadata || {};
      const sizeText = pvFile?.sizeBytes != null ? formatBytes(pvFile.sizeBytes) : meta.sizeBytes ? formatBytes(Number(meta.sizeBytes)) : item.size || "—";
      const modified = pvFile?.modifiedUnix
        ? new Date(pvFile.modifiedUnix * 1000).toLocaleString(undefined, { year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })
        : meta.modifiedMs
          ? new Date(Number(meta.modifiedMs)).toLocaleString(undefined, { year: "numeric", month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" })
          : item.modified || "—";
      hero = <RealFileHero item={item} />;
      const location = pvFile?.path || item.path || item.sub || "—";
      facts = [
        ["Kind", familyLabel(item)],
        ["Format", shortcut ? SHORTCUT_FORMAT_LABEL : ext ? ext.toUpperCase() : "—"],
        ["Size", sizeText],
        ["Location", shortcut ? shortcutDisplayPath(location) : location],
      ];
      extraFacts = [
        ["Modified", modified],
        ["Source", item.provider || "Search index"],
        ["Match", item.sub || "—"],
      ];
      if (pvFile?.kind) extraFacts.push(["Index kind", pvFile.kind]);
      if (meta.tags) extraFacts.push(["Tags", meta.tags.split(",").join(", ")]);
      extra = (
        <>
          {item.snippet ? (
            <div>
              <div className="pv-sec-title">Indexed excerpt</div>
              <p className="pv-snippet">{item.snippet}</p>
            </div>
          ) : null}
          <div>
            <div className="pv-sec-title">Open with</div>
            <div className="pv-actions-chips">
              <button type="button" className="pv-action-chip" onClick={() => ops.openItemById(item.id)}><Glyph name="doc" size={13} /> Open in default app</button>
            </div>
          </div>
        </>
      );
    } else if (pv && pv.type === "url") {
      hero = (
        <div className="pv-hero pv-hero-chain">
          <span className="chain-node"><Glyph name="globe" size={15} />Web</span>
          <span className="chain-arrow"><Glyph name="arrowRight" size={16} /></span>
          <span className="chain-node">{pv.title || item.title}</span>
        </div>
      );
      facts = [["Title", pv.title || item.title], ["Source", item.provider || "Web"], ["Match", item.sub || "—"], ["Action", primaryLabel]];
      extra = <div><div className="pv-sec-title">Link</div><div className="pv-path">{pv.url}</div><div style={{ marginTop: 10 }}><div className="pv-sec-title">What happens next</div><p className="pv-snippet">Opening this link uses your default browser. Nothing is sent until you press Enter or click {primaryLabel}.</p></div></div>;
    } else if (pv && pv.type === "text") {
      hero = (
        <div className="pv-hero pv-hero-wiki">
          <div className="hw-badge"><Glyph name="doc" size={18} /></div>
          <div className="hw-source">{item.provider || item.group}</div>
          <div className="hw-title">{pv.title || item.title}</div>
        </div>
      );
      facts = [["Title", pv.title || item.title], ["Section", item.group], ["Source", item.provider || "Sift"], ["Match", item.sub || "—"]];
      extra = <div><div className="pv-sec-title">Details</div><p className="pv-snippet" style={{ whiteSpace: "pre-line" }}>{pv.body}</p></div>;
    } else if (item.kind === "action") {
      hero = (
        <div className="pv-hero pv-hero-chain">
          <span className="chain-node"><AppIcon id={item.appId || "sift"} size={22} /> {item.sub || "Action"}</span>
          <span className="chain-arrow"><Glyph name="arrowRight" size={16} /></span>
          <span className="chain-node"><Glyph name="actions" size={15} /> {item.title}</span>
        </div>
      );
      facts = [["Kind", "Action"], ["Source", item.provider || "Sift Actions"], ["Runs", primaryLabel]];
      extra = <div><div className="pv-sec-title">About this action</div><p className="pv-snippet">{item.desc || `Runs ${item.title}.`}</p></div>;
    } else {
      hero = <div className="pv-hero pv-hero-chain"><span className="chain-node"><Glyph name="search" size={15} />{item.provider || "Sift"}</span></div>;
      facts = [["Kind", item.kind], ["Source", item.provider || item.group || "Sift"], ["Match", item.sub || "—"]];
    }
    const secondary = (item.realActions || []).filter((a) => !a.isPrimary).slice(0, 2);
    actions = (
      <>
        <button type="button" className="btn btn-primary" onClick={() => ops.openItemById(item.id)}>{primaryLabel}</button>
        {secondary.map((a) => (
          <button key={a.id} type="button" className="btn" onClick={() => ops.runItemAction(item.id, a.id, a.title)}>{a.title}</button>
        ))}
        {item.kind === "calc" ? <button type="button" className="btn" onClick={() => ops.copyCalc()}><Glyph name="copy" size={15} />Copy Result</button> : null}
      </>
    );
  }

  const moreBtn = (
    <button type="button" className={`pv-more-btn${showMore ? " is-open" : ""}`} onClick={() => ops.setShowMore(!showMore)} aria-expanded={showMore}>
      <span>{showMore ? "Show Less" : "Show More"}</span>
      <Glyph name="chevronDown" size={14} />
    </button>
  );
  const body = showMore ? (
    <>
      <div className="pv-meta-2col">
        {[...facts, ...extraFacts].map(([k, v], i) => <MetaRow key={k + i} k={k} v={v} />)}
      </div>
      <div className="pv-extra"><div className="pv-extra-inner">{extra}</div></div>
    </>
  ) : (
    <div className="pv-meta">
      {facts.map(([k, v], i) => <MetaRow key={k + i} k={k} v={v} cls={k === "Location" || k === "Where" ? "is-path" : ""} />)}
    </div>
  );

  return (
    <aside className={`preview-pane${showMore ? " show-more" : ""}`}>
      <div className="pv-topline">
        <span className="pv-kicker">
          <Glyph name={entry.type === "clipboard" ? "clipboard" : "preview"} size={13} />
          {entry.type === "clipboard" ? "Clipboard preview" : "Preview"}
        </span>
        {closeBtn}
      </div>
      <div className="preview-scroll scroll-y" id="preview-scroll">
        <div className="pv-body" key={entry.type === "clipboard" ? "clip:" + entry.clip.id : "item:" + entry.item.id}>
          {hero}
          <h3 className="pv-title">{title}</h3>
          <p className="pv-sub">{sub}</p>
          <div className="pv-actions">{actions}</div>
          {body}
          {moreBtn}
        </div>
      </div>
    </aside>
  );
}
