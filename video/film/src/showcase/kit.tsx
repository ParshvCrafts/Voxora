// Shared motion kit for the v3 film. Everything is a pure function of time, measured in beats, so
// cuts sit on the music and any frame can be rendered on its own.
import React, { createContext, useContext, useEffect, useState } from "react";
import { AbsoluteFill, Easing, continueRender, delayRender, staticFile, useCurrentFrame, useVideoConfig } from "remotion";
import plan from "../../public/showcase.json";

export const BEAT = 60 / plan.bpm;
export const SECS = plan.beats * BEAT;
/** Two clocks. Scenes are written in story beats `b`; `plan.clock` maps them to film beats `t`, so a hold
 *  is stretched in one table without touching a scene. Ambient motion (waves, carets, pulses) uses `t`. */
export const story = (t: number) => {
  const c = plan.clock, i = Math.max(1, c.findIndex(([, f]) => t <= f)), [s0, f0] = c[i - 1], [s1, f1] = c[i];
  return s0 + ((s1 - s0) * (t - f0)) / (f1 - f0);
};
export const C = {
  ink: "#07080b", paper: "#f5f6f8", text: "#0c0e13", white: "#ffffff", dim: "#8b919e", red: "#ff453a",
  green: "#1fe08f", blue: "#2f7bff", amber: "#ffb21a", coral: "#ff5436",
};

// ───────────── time and easing ─────────────
export const clamp = (v: number, a = 0, b = 1) => Math.min(b, Math.max(a, v));
export const lerp = (a: number, b: number, p: number) => a + (b - a) * p;
export const expoOut = Easing.bezier(0.16, 1, 0.3, 1);
export const inOut = Easing.bezier(0.76, 0, 0.18, 1);
/** Progress 0..1 between beats a and b. */
export const prog = (b: number, from: number, to: number, ease: (x: number) => number = expoOut) => ease(clamp((b - from) / (to - from)));
/** Damped spring step response (z < 1 overshoots). `w` is stiffness per second. */
export const spring = (b: number, at: number, w = 16, z = 0.72) => {
  const t = (b - at) * BEAT;
  if (t <= 0) return 0;
  if (z >= 1) return 1 - Math.exp(-w * t) * (1 + w * t);
  const wd = w * Math.sqrt(1 - z * z);
  return 1 - Math.exp(-z * w * t) * (Math.cos(wd * t) + ((z * w) / wd) * Math.sin(wd * t));
};
/** Decaying hit that starts at a beat (camera shake, flashes, kick pulses). */
export const hit = (b: number, at: number, decay = 0.5) => (b < at ? 0 : Math.exp(-(b - at) / decay));
/** Piecewise keyframes [beat, value], eased between neighbours. */
export const keys = (b: number, ks: [number, number][], ease: (x: number) => number = inOut) => {
  if (b <= ks[0][0]) return ks[0][1];
  for (let i = 0; i < ks.length - 1; i++) if (b <= ks[i + 1][0]) return lerp(ks[i][1], ks[i + 1][1], ease((b - ks[i][0]) / (ks[i + 1][0] - ks[i][0])));
  return ks[ks.length - 1][1];
};
export const rand = (i: number) => {
  const x = Math.sin(i * 127.1 + 311.7) * 43758.5453;
  return x - Math.floor(x);
};

// ───────────── frame context ─────────────
export type Ctx = { b: number; t: number; W: number; H: number; V: boolean };
export const FrameCtx = createContext<Ctx>({ b: 0, t: 0, W: 1080, H: 1350, V: true });
export const useB = () => useContext(FrameCtx);
export const useFrameCtx = (): Ctx => {
  const f = useCurrentFrame(), { fps, width: W, height: H } = useVideoConfig();
  const t = Math.min(plan.beats, f / fps / BEAT);
  return { b: story(t), t, W, H, V: H > W };
};

const FONTS = [["Geist", "Geist.ttf"], ["Geist Mono", "GeistMono.ttf"]];
export const useFonts = () => {
  const [ready, setReady] = useState(false);
  const [handle] = useState(() => delayRender("fonts"));
  useEffect(() => {
    Promise.all(FONTS.map(([name, file]) => new FontFace(name, `url(${staticFile("fonts/" + file)})`, { weight: "100 900" }).load()))
      .then((fs) => {
        fs.forEach((f) => (document.fonts as unknown as Set<FontFace>).add(f));
        setReady(true);
        continueRender(handle);
      });
  }, [handle]);
  return ready;
};

// ───────────── type ─────────────
export const type = (size: number, color: string, weight = 700, extra: React.CSSProperties = {}): React.CSSProperties => ({
  fontFamily: "Geist", fontSize: size, fontWeight: weight, letterSpacing: "-0.045em", lineHeight: 1.02, color, whiteSpace: "nowrap", ...extra,
});

/** Words that arrive from blur, one after another. `hot` words take the accent colour. */
export const Words: React.FC<{ text: string; at: number; size: number; color: string; hot?: string; hotColor?: string; gap?: number; weight?: number; out?: number }> =
  ({ text, at, size, color, hot, hotColor, gap = 0.22, weight = 700, out }) => {
    const { b } = useB();
    const x = out === undefined ? 0 : prog(b, out, out + 0.5, (v) => v * v);
    return (
      <div style={{ ...type(size, color, weight), display: "flex", flexWrap: "wrap", justifyContent: "center", columnGap: size * 0.24, opacity: 1 - x, filter: x > 0 ? `blur(${x * 18}px)` : undefined, transform: `translateY(${-x * size * 0.5}px)` }}>
        {text.split(" ").map((w, i) => {
          const p = spring(b, at + i * gap, 17, 0.8), o = clamp((b - at - i * gap) / 0.25);
          const bl = (1 - clamp(p)) * size * 0.16;
          return (
            <span key={i} style={{ display: "inline-block", opacity: o, transform: `translateY(${(1 - p) * size * 0.55}px) scale(${lerp(0.9, 1, p)})`, filter: bl > 0.4 ? `blur(${bl}px)` : undefined, color: hot && hot.split(" ").includes(w) ? hotColor : undefined }}>
              {w}
            </span>
          );
        })}
      </div>
    );
  };

export type Placed = { w: string; x: number; y: number; width: number };
let ruler: CanvasRenderingContext2D | null = null;
/** Lays words out by measurement so each one can be moved on its own. Coordinates are word centres. */
export const layout = (words: string[], size: number, maxW: number, lh: number, weight = 600, align: "left" | "center" = "center", family = "Geist"): { words: Placed[]; h: number } => {
  ruler ??= document.createElement("canvas").getContext("2d")!;
  ruler.font = `${weight} ${size}px ${family}`;
  (ruler as unknown as { letterSpacing: string }).letterSpacing = `${-0.035 * size}px`;
  const space = size * 0.24, lines: Placed[][] = [[]];
  let x = 0;
  for (const w of words) {
    const width = ruler.measureText(w).width;
    if (x + width > maxW && x > 0) { lines.push([]); x = 0; }
    lines[lines.length - 1].push({ w, x: x + width / 2, y: (lines.length - 0.5) * lh, width });
    x += width + space;
  }
  if (align === "center") for (const l of lines) {
    const last = l[l.length - 1], shift = (maxW - (last.x + last.width / 2)) / 2;
    l.forEach((p) => (p.x += shift));
  }
  return { words: lines.flat(), h: lines.length * lh };
};
export const wordStyle = (size: number, weight = 600, family = "Geist"): React.CSSProperties => ({
  position: "absolute", left: 0, top: 0, fontFamily: family, fontSize: size, fontWeight: weight, letterSpacing: "-0.035em", lineHeight: 1, whiteSpace: "nowrap",
});

// ───────────── camera ─────────────
/** Fly-through shot: arrives from far away, drifts forward, then rushes past the lens. */
export const Fly: React.FC<{ from: number; to: number; drift?: number; enter?: boolean; exit?: boolean; origin?: string; children: React.ReactNode }> =
  ({ from, to, drift = 0.05, enter = true, exit = true, origin = "50% 50%", children }) => {
    const { b } = useB();
    if (b < from || b >= to) return null;
    const i = enter ? prog(b, from, from + 1.1) : 1;
    const o = exit ? clamp((b - (to - 0.7)) / 0.7) ** 3 : 0;
    const s = lerp(0.42, 1, i) * (1 + drift * ((b - from) / (to - from))) * (1 + o * 4.2);
    const blur = (1 - i) * 16 + o * 26;
    return (
      <AbsoluteFill style={{ transform: `scale(${s})`, transformOrigin: origin, opacity: clamp((b - from) / 0.25) * (1 - clamp((o - 0.55) / 0.45)), filter: blur > 0.3 ? `blur(${blur}px)` : undefined }}>
        {children}
      </AbsoluteFill>
    );
  };

export const Center: React.FC<{ y?: number; children: React.ReactNode }> = ({ y = 0.5, children }) => (
  <div style={{ position: "absolute", left: 0, right: 0, top: `${y * 100}%`, transform: "translateY(-50%)", display: "flex", flexDirection: "column", alignItems: "center", textAlign: "center" }}>{children}</div>
);

/** A field that opens as a growing circle from a point: the new scene comes out of the old one. */
export const Iris: React.FC<{ at: number; x: number; y: number; bg: string; dur?: number; until?: number }> = ({ at, x, y, bg, dur = 0.8, until }) => {
  const { b, W, H } = useB();
  if (b < at || (until !== undefined && b >= until)) return null;
  const r = prog(b, at, at + dur, Easing.bezier(0.6, 0, 0.2, 1)) * Math.hypot(W, H);
  return <AbsoluteFill style={{ background: bg, clipPath: `circle(${r}px at ${x}px ${y}px)` }} />;
};
