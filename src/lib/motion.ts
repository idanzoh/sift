// Shared motion system for the Sift UI: one place for durations, curves and springs.
// Mirrors design/spec.md §8 and the HyperGlass motion tokens (omegaLead 22 / omegaTrail 15 / zeta 0.82).

export const MOTION = {
  dur: {
    instant: 90,
    fast: 160,
    base: 240,
    panel: 320,
    slow: 460,
    glide: 190,
    dismiss: 120,
    lensFade: 120,
    quickLook: 360,
    quickLookClose: 200,
    stagger: 22,
    tileStagger: 28,
    maxStaggerRows: 9,
  },
  ease: {
    out: "cubic-bezier(0.22, 0.90, 0.28, 1)",
    in: "cubic-bezier(0.40, 0, 0.90, 0.30)",
    spring: "cubic-bezier(0.20, 0.90, 0.25, 1.06)",
    springSoft: "cubic-bezier(0.24, 0.86, 0.26, 1.02)",
    glide: "cubic-bezier(0.20, 0.85, 0.25, 1)",
  },
  spring: {
    omegaLead: 22,
    omegaTrail: 15,
    zeta: 0.82,
    maxStep: 0.05,
    restDistance: 0.25,
    restSpeed: 1.0,
    travelEps: 0.5,
  },
} as const;

export function prefersReducedMotion(): boolean {
  try {
    return typeof window !== "undefined" && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  } catch {
    return false;
  }
}

export function motionAllowed(reduceMotion?: boolean): boolean {
  if (reduceMotion === true) return false;
  return !prefersReducedMotion();
}

// ---------------------------------------------------------------------------
// Four-edge rectangle spring (port of crates/rf-glass/src/spring.rs).
// Each edge is a closed-form damped oscillator; leading edges are stiffer so
// the lens stretches in the direction of travel and settles like a drop.
// ---------------------------------------------------------------------------

const { omegaLead: OMEGA_LEAD, omegaTrail: OMEGA_TRAIL, zeta: ZETA, maxStep: MAX_STEP, restDistance: REST_DISTANCE, restSpeed: REST_SPEED, travelEps: TRAVEL_EPS } = MOTION.spring;

class EdgeSpring {
  pos: number;
  vel = 0;
  target: number;
  omega: number = OMEGA_LEAD;

  constructor(x: number) {
    this.pos = x;
    this.target = x;
  }

  step(dt: number) {
    const d = Number.isFinite(dt) ? Math.min(Math.max(dt, 0), MAX_STEP) : 0;
    if (d === 0) return;
    const w = this.omega;
    const wd = w * Math.sqrt(1 - ZETA * ZETA);
    const e0 = this.pos - this.target;
    const v0 = this.vel;
    const decay = Math.exp(-ZETA * w * d);
    const s = Math.sin(wd * d);
    const c = Math.cos(wd * d);
    const b = (v0 + ZETA * w * e0) / wd;
    this.pos = this.target + decay * (e0 * c + b * s);
    this.vel = decay * (v0 * c - ((w * w * e0 + ZETA * w * v0) / wd) * s);
  }

  rested(): boolean {
    return Math.abs(this.pos - this.target) < REST_DISTANCE && Math.abs(this.vel) < REST_SPEED;
  }

  snap(x: number) {
    this.pos = x;
    this.vel = 0;
    this.target = x;
  }
}

export type Rect4 = [number, number, number, number];

function edges(r: Rect4): Rect4 {
  return [r[0], r[1], r[0] + r[2], r[1] + r[3]];
}

export class RectSpring {
  private e: [EdgeSpring, EdgeSpring, EdgeSpring, EdgeSpring];

  constructor(r: Rect4) {
    const [l, t, ri, b] = edges(r);
    this.e = [new EdgeSpring(l), new EdgeSpring(t), new EdgeSpring(ri), new EdgeSpring(b)];
  }

  snap(r: Rect4) {
    const ed = edges(r);
    for (let i = 0; i < 4; i++) this.e[i].snap(ed[i]);
  }

  follow(r: Rect4) {
    const ed = edges(r);
    for (let i = 0; i < 4; i++) this.e[i].target = ed[i];
  }

  slideTo(r: Rect4) {
    const old = this.targetRect();
    const dx = r[0] + r[2] * 0.5 - (old[0] + old[2] * 0.5);
    const dy = r[1] + r[3] * 0.5 - (old[1] + old[3] * 0.5);
    const lead = (d: number): [number, number] =>
      d > TRAVEL_EPS ? [OMEGA_TRAIL, OMEGA_LEAD] : d < -TRAVEL_EPS ? [OMEGA_LEAD, OMEGA_TRAIL] : [OMEGA_LEAD, OMEGA_LEAD];
    const [lx, rx] = lead(dx);
    const [ty, by] = lead(dy);
    const ws = [lx, ty, rx, by];
    const ed = edges(r);
    for (let i = 0; i < 4; i++) {
      this.e[i].target = ed[i];
      this.e[i].omega = ws[i];
    }
  }

  step(dt: number) {
    for (const s of this.e) s.step(dt);
    if (this.rested()) this.snap(this.targetRect());
  }

  rested(): boolean {
    return this.e.every((s) => s.rested());
  }

  rect(): Rect4 {
    const [l, t, ri, b] = this.e.map((s) => s.pos);
    return [l, t, Math.max(0, ri - l), Math.max(0, b - t)];
  }

  targetRect(): Rect4 {
    const [l, t, ri, b] = this.e.map((s) => s.target);
    return [l, t, Math.max(0, ri - l), Math.max(0, b - t)];
  }
}

// ---------------------------------------------------------------------------
// Selection glide controller (solid fallback bar for acrylic / reduced
// transparency / high contrast / no-HyperGlass). The native HyperGlass lens
// keeps its own spring; this drives the CSS pill with the same physics.
// ---------------------------------------------------------------------------

function smoothstep(t: number): number {
  const x = Math.min(1, Math.max(0, t));
  return x * x * (3 - 2 * x);
}

export class SelectionGlide {
  private el: HTMLElement | null = null;
  private spring: RectSpring | null = null;
  private raf = 0;
  private last = 0;
  private appearAt = 0;
  private appearing = false;
  private visible = false;
  private fadeOut: Animation | null = null;
  private currentKey = "";

  private paint(rect: Rect4, grow = 1) {
    const el = this.el;
    if (!el) return;
    const scale = 0.92 + 0.08 * grow;
    el.style.transform = `translate3d(${rect[0]}px, ${rect[1]}px, 0) scale(${scale})`;
    el.style.width = `${rect[2]}px`;
    el.style.height = `${rect[3]}px`;
  }

  private stop() {
    if (this.raf) cancelAnimationFrame(this.raf);
    this.raf = 0;
  }

  private tick = (now: number) => {
    this.raf = 0;
    const el = this.el;
    const spring = this.spring;
    if (!el || !spring) return;
    const dt = this.last ? (now - this.last) / 1000 : 1 / 60;
    this.last = now;
    if (this.appearing) {
      const t = Math.min(1, (now - this.appearAt) / MOTION.dur.lensFade);
      el.style.opacity = String(smoothstep(t));
      this.paint(spring.rect(), smoothstep(t));
      if (t >= 1) this.appearing = false;
    } else {
      spring.step(dt);
      this.paint(spring.rect());
    }
    if (this.appearing || !spring.rested()) {
      this.raf = requestAnimationFrame(this.tick);
    } else {
      this.paint(spring.targetRect());
      el.style.opacity = "1";
      this.last = 0;
    }
  };

  /** Move the solid selection bar to `rect` (null hides it). */
  setTarget(el: HTMLElement | null, rect: Rect4 | null, opts: { key: string; animate: boolean; selectionChanged: boolean }) {
    if (!el) return;
    if (el !== this.el) {
      this.stop();
      this.el = el;
      this.spring = null;
      this.visible = false;
      this.currentKey = "";
    }
    if (!rect) {
      this.stop();
      if (this.visible) {
        this.visible = false;
        this.spring = null;
        el.style.opacity = "0";
        el.classList.remove("is-visible");
      }
      return;
    }
    this.fadeOut?.cancel();
    this.fadeOut = null;
    const changedKey = opts.key !== this.currentKey;
    this.currentKey = opts.key;

    if (!opts.animate || !this.visible || !this.spring) {
      this.spring = new RectSpring(rect);
      this.visible = true;
      el.classList.add("is-visible");
      if (opts.animate) {
        // fade/grow in over 120 ms (HyperGlass FADE_SECS / GROW_FROM 0.92)
        this.appearing = true;
        this.appearAt = performance.now();
        el.style.opacity = "0";
        this.stop();
        this.last = 0;
        this.paint(rect, 0);
        this.raf = requestAnimationFrame(this.tick);
      } else {
        this.appearing = false;
        this.stop();
        el.style.opacity = "1";
        this.paint(rect);
      }
      return;
    }

    this.appearing = false;
    if (opts.selectionChanged || changedKey) {
      this.spring.slideTo(rect);
    } else {
      this.spring.follow(rect);
    }
    this.stop();
    this.last = 0;
    this.raf = requestAnimationFrame(this.tick);
  }

  /** Hide with a short fade-out (120 ms) instead of snapping. */
  vanish(animate: boolean) {
    const el = this.el;
    if (!el) return;
    this.stop();
    this.spring = null;
    this.currentKey = "";
    if (!this.visible) return;
    this.visible = false;
    el.classList.remove("is-visible");
    if (!animate) {
      el.style.opacity = "0";
      return;
    }
    this.fadeOut?.cancel();
    const from = el.style.opacity || "1";
    this.fadeOut = el.animate([{ opacity: from }, { opacity: 0 }], { duration: MOTION.dur.lensFade, easing: MOTION.ease.out, fill: "forwards" });
    this.fadeOut.finished.then(() => {
      if (!this.visible) el.style.opacity = "0";
    }).catch(() => {});
  }

  reset() {
    this.stop();
    this.fadeOut?.cancel();
    this.fadeOut = null;
    this.spring = null;
    this.visible = false;
    this.currentKey = "";
    this.appearing = false;
  }
}

// ---------------------------------------------------------------------------
// Panel summon / dismiss choreography (Web Animations API on the shell).
// ---------------------------------------------------------------------------

/** The visual state of a transform/opacity animated surface, read from computed style. */
export interface Visual {
  opacity: number;
  tx: number;
  ty: number;
  sx: number;
  sy: number;
}

export function readVisual(el: HTMLElement | null): Visual {
  if (!el) return { opacity: 1, tx: 0, ty: 0, sx: 1, sy: 1 };
  const cs = getComputedStyle(el);
  const op = Number.parseFloat(cs.opacity);
  let tx = 0;
  let ty = 0;
  let sx = 1;
  let sy = 1;
  const tr = cs.transform;
  if (tr && tr !== "none") {
    const m2 = tr.match(/^matrix\(([^)]+)\)$/);
    if (m2) {
      const p = m2[1].split(",").map(Number);
      if (p.length >= 6 && p.every(Number.isFinite)) {
        sx = p[0];
        sy = p[3];
        tx = p[4];
        ty = p[5];
      }
    } else {
      const m3 = tr.match(/^matrix3d\(([^)]+)\)$/);
      if (m3) {
        const p = m3[1].split(",").map(Number);
        if (p.length >= 16 && p.every(Number.isFinite)) {
          sx = p[0];
          sy = p[5];
          tx = p[12];
          ty = p[13];
        }
      }
    }
  }
  return { opacity: Number.isFinite(op) ? op : 1, tx, ty, sx: Number.isFinite(sx) ? sx : 1, sy: Number.isFinite(sy) ? sy : 1 };
}

function visualTransform(v: Visual): string {
  const tx = Math.abs(v.tx) > 0.001 ? `translate(${v.tx}px, ${v.ty}px) ` : v.ty ? `translateY(${v.ty}px) ` : "";
  return `${tx}scale(${v.sx}, ${v.sy})`;
}

function isTransformed(v: Visual): boolean {
  return (v.opacity > 0.01 && v.opacity < 0.99) || Math.abs(v.sx - 1) > 0.002 || Math.abs(v.sy - 1) > 0.002 || Math.abs(v.tx) > 0.5 || Math.abs(v.ty) > 0.5;
}

export function playSummon(el: HTMLElement | null, reduceMotion: boolean, from?: Visual | null, resume = false): Animation | null {
  if (!el) return null;
  if (!motionAllowed(reduceMotion)) {
    el.style.opacity = "";
    el.style.transform = "";
    return null;
  }
  el.style.opacity = "";
  el.style.transform = "";
  if (from && (resume || isTransformed(from))) {
    // Re-summon during a dismiss: continue from what is on screen instead of snapping to 0.
    return el.animate(
      [
        { opacity: from.opacity, transform: visualTransform(from) },
        { opacity: 1, transform: "translateY(0px) scale(1)" },
      ],
      { duration: MOTION.dur.panel + 40, easing: MOTION.ease.spring, fill: "none" },
    );
  }
  return el.animate(
    [
      { opacity: 0, transform: "translateY(-10px) scale(0.955)" },
      { opacity: 1, offset: 0.5, transform: "translateY(-2px) scale(0.985)" },
      { opacity: 1, transform: "translateY(0) scale(1)" },
    ],
    { duration: MOTION.dur.panel + 40, easing: MOTION.ease.spring, fill: "none" },
  );
}

/** Fade the panel behind a modal surface (Quick Look / Quick Keys) from its current visual. */
export function playPanelBehind(el: HTMLElement | null, reduceMotion: boolean, from?: Visual | null): Animation | null {
  if (!el || !motionAllowed(reduceMotion)) return null;
  const start = from ?? readVisual(el);
  if (start.opacity <= 0.001 && Math.abs(start.sx - 1) <= 0.002 && Math.abs(start.ty) <= 0.5) return null;
  return el.animate(
    [
      { opacity: start.opacity, transform: visualTransform(start) },
      { opacity: 0, transform: "translateY(8px) scale(0.985)" },
    ],
    { duration: MOTION.dur.base, easing: MOTION.ease.out, fill: "forwards" },
  );
}

export function playDismiss(el: HTMLElement | null, reduceMotion: boolean, onDone: () => void, from?: Visual | null) {
  if (!el || !motionAllowed(reduceMotion)) {
    if (el) {
      el.style.opacity = "0";
      el.style.transform = "";
    }
    onDone();
    return;
  }
  const start = from ?? readVisual(el);
  const anim = el.animate(
    [
      { opacity: start.opacity, transform: visualTransform(start) },
      { opacity: 0, transform: "translateY(-6px) scale(0.96)" },
    ],
    { duration: MOTION.dur.dismiss, easing: MOTION.ease.in, fill: "forwards" },
  );
  let done = false;
  anim.addEventListener("cancel", () => {
    done = true;
  });
  const finish = () => {
    if (done) return;
    done = true;
    try {
      anim.cancel();
    } catch {
      /* ignore */
    }
    el.style.opacity = "0";
    el.style.transform = "";
    onDone();
  };
  anim.finished.then(finish).catch(() => {});
  window.setTimeout(finish, MOTION.dur.dismiss + 40);
  return anim;
}

export function playPanelSettle(el: HTMLElement | null, reduceMotion: boolean): Animation | null {
  if (!el || !motionAllowed(reduceMotion)) {
    if (el) {
      el.style.opacity = "";
      el.style.transform = "";
    }
    return null;
  }
  el.style.opacity = "";
  el.style.transform = "";
  return el.animate(
    [
      { opacity: 0, transform: "translateY(-4px) scale(0.985)" },
      { opacity: 1, transform: "translateY(0) scale(1)" },
    ],
    { duration: MOTION.dur.base, easing: MOTION.ease.springSoft, fill: "none" },
  );
}

// ---------------------------------------------------------------------------
// Quick Look zoom origin (from the selected preview card / row) + zoom helpers
// ---------------------------------------------------------------------------

export interface ZoomOrigin {
  dx: number;
  dy: number;
  w: number;
  h: number;
}

let pendingQuickLookOrigin: ZoomOrigin | null = null;

export function setQuickLookOrigin(origin: ZoomOrigin | null) {
  pendingQuickLookOrigin = origin;
}

export function takeQuickLookOrigin(): ZoomOrigin | null {
  const o = pendingQuickLookOrigin;
  pendingQuickLookOrigin = null;
  return o;
}

interface ZoomShape {
  sx: number;
  sy: number;
  dx: number;
  dy: number;
}

function zoomShapeFor(el: HTMLElement, origin: ZoomOrigin): ZoomShape | null {
  const w = el.offsetWidth || el.getBoundingClientRect().width;
  const h = el.offsetHeight || el.getBoundingClientRect().height;
  if (!w || !h) return null;
  return {
    sx: Math.min(1, Math.max(0.3, origin.w / w)),
    sy: Math.min(1, Math.max(0.3, origin.h / h)),
    dx: origin.dx,
    dy: origin.dy,
  };
}

function zoomKeyframes(el: HTMLElement, origin: ZoomOrigin, inverse: boolean): Keyframe[] {
  const z = zoomShapeFor(el, origin);
  if (!z) return [{ opacity: 0 }, { opacity: 1 }];
  const { sx, sy, dx, dy } = z;
  const from = { transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`, opacity: 0 };
  const mid = { transform: `translate(${dx * 0.35}px, ${dy * 0.35}px) scale(${0.3 + sx * 0.7}, ${0.3 + sy * 0.7})`, opacity: 1, offset: 0.42 };
  const to = { transform: "translate(0px, 0px) scale(1, 1)", opacity: 1 };
  if (!inverse) return [from, mid, to];
  return [
    { transform: "translate(0px, 0px) scale(1, 1)", opacity: 1 },
    { transform: `translate(${dx * 0.3}px, ${dy * 0.3}px) scale(${0.45 + sx * 0.55}, ${0.45 + sy * 0.55})`, opacity: 0.96, offset: 0.35 },
    { transform: `translate(${dx}px, ${dy}px) scale(${sx}, ${sy})`, opacity: 0 },
  ];
}

export function playQuickLookIn(el: HTMLElement, origin: ZoomOrigin | null, reduceMotion: boolean): Animation | null {
  if (!el || !motionAllowed(reduceMotion)) return null;
  if (!origin) {
    return el.animate(
      [
        { opacity: 0, transform: "translateY(14px) scale(0.955)" },
        { opacity: 1, transform: "translateY(0) scale(1)" },
      ],
      { duration: MOTION.dur.panel + 20, easing: MOTION.ease.spring, fill: "none" },
    );
  }
  return el.animate(zoomKeyframes(el, origin, false), {
    duration: MOTION.dur.quickLook,
    easing: MOTION.ease.spring,
    fill: "none",
  });
}

export function playQuickLookOut(
  el: HTMLElement,
  origin: ZoomOrigin | null,
  reduceMotion: boolean,
  onDone: () => void,
  from?: Visual | null,
) {
  if (!el || !motionAllowed(reduceMotion)) {
    if (el) el.style.opacity = "0";
    onDone();
    return;
  }
  const z = origin ? zoomShapeFor(el, origin) : null;
  const target: Visual = z ? { opacity: 0, tx: z.dx, ty: z.dy, sx: z.sx, sy: z.sy } : { opacity: 0, tx: 0, ty: 10, sx: 0.97, sy: 0.97 };
  const start = from ?? readVisual(el);
  const interrupted = isTransformed(start);
  const frames: Keyframe[] = interrupted
    ? [
        { opacity: start.opacity, transform: visualTransform(start) },
        { opacity: 0, transform: visualTransform(target) },
      ]
    : z
      ? zoomKeyframes(el, origin!, true)
      : [
          { opacity: 1, transform: "translateY(0) scale(1)" },
          { opacity: 0, transform: "translateY(10px) scale(0.97)" },
        ];
  const anim = el.animate(frames, { duration: MOTION.dur.quickLookClose, easing: MOTION.ease.in, fill: "forwards" });
  let done = false;
  anim.addEventListener("cancel", () => {
    done = true;
  });
  const finish = () => {
    if (done) return;
    done = true;
    try {
      anim.cancel();
    } catch {
      /* ignore */
    }
    el.style.opacity = "0";
    onDone();
  };
  anim.finished.then(finish).catch(() => {});
  window.setTimeout(finish, MOTION.dur.quickLookClose + 40);
}

// ---------------------------------------------------------------------------
// Layout morph: native glass shape + page shell move together on the same
// spring-soft curve, inside a fixed overlay window envelope.
// ---------------------------------------------------------------------------

export function playLayoutMorph(el: HTMLElement | null, from: Rect4, to: Rect4, reduceMotion: boolean): Animation | null {
  if (!el || !motionAllowed(reduceMotion)) return null;
  const f = (r: Rect4) => ({ left: `${r[0]}px`, top: `${r[1]}px`, width: `${r[2]}px`, height: `${r[3]}px` });
  return el.animate([f(from), f(to)], { duration: MOTION.dur.panel, easing: MOTION.ease.springSoft, fill: "none" });
}

// ---------------------------------------------------------------------------
// Scroll edge fades: toggle fade-top / fade-bottom classes on scroll containers.
// ---------------------------------------------------------------------------

export function updateScrollFades(root: ParentNode = document) {
  const nodes = root.querySelectorAll<HTMLElement>(".scroll-y, .st-main, .preview-scroll");
  nodes.forEach((el) => {
    const max = el.scrollHeight - el.clientHeight;
    const scrollable = max > 2;
    const top = scrollable && el.scrollTop > 2;
    const bottom = scrollable && el.scrollTop < max - 2;
    el.classList.toggle("fade-top", top);
    el.classList.toggle("fade-bottom", bottom);
  });
}

let fadeRaf = 0;
export function scheduleScrollFades() {
  if (fadeRaf) return;
  fadeRaf = requestAnimationFrame(() => {
    fadeRaf = 0;
    updateScrollFades();
  });
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

export function staggerIndex(i: number): number {
  if (!Number.isFinite(i) || i < 0) return 0;
  return Math.min(i, MOTION.dur.maxStaggerRows);
}

export function clamp(v: number, a: number, b: number): number {
  return Math.min(b, Math.max(a, v));
}
