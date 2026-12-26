// The star of the film: one glowing line that is your voice. It bursts from the key, takes each
// app's colour, curls into a closed loop ("Nowhere."), then collapses into the logo.
import React, { useLayoutEffect, useRef } from "react";
import { AbsoluteFill } from "remotion";
import { C, clamp, hit, inOut, keys, lerp, prog, rand, useB } from "./kit";

const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const mix = (a: number[], b: number[], p: number) => a.map((v, i) => Math.round(lerp(v, b[i], p)));
const css = (c: number[], a: number) => `rgba(${c[0]},${c[1]},${c[2]},${a})`;
const ALL = [C.green, C.blue, C.amber, C.coral].map(rgb);
// Beat -> the colour every strand takes (null = all four at once).
const TINT: [number, string | null][] = [[0, null], [14, C.green], [37, C.amber], [46, C.white], [58, null]];

export const VoiceLine: React.FC<{ level: number; end?: boolean }> = ({ level, end }) => {
  const { b, t: clk, W, H, V } = useB();
  const ref = useRef<HTMLCanvasElement>(null);
  const y = end ? H / 2 - prog(b, 78.6, 79.5, inOut) * (V ? 415 : 330) : keys(b, [[13.4, 0.5], [14.4, V ? 0.8 : 0.83], [24, V ? 0.8 : 0.83], [25, 0.8], [57, 0.8], [58, V ? 0.68 : 0.72], [61.6, V ? 0.68 : 0.72], [62.4, 0.5]]) * H;
  const amp = end ? 0.05 + 0.29 * prog(b, 78.6, 80) : keys(b, [[10, 0], [10.15, 1.5], [11.5, 0.8], [13.6, 0.7], [14.4, 0.36], [21, 0.36], [22, 0.06], [37, 0.3], [41, 0.3], [42, 0.1], [58, 0.1], [59, 0.3], [61.5, 0.25], [62.3, 0.05]], (x) => x);
  const show = end || (b >= 10 && b < 26) || (b >= 37 && b < 46) || (b >= 58 && b < 68);
  const fade = end ? prog(b, 77.2, 78.4) : b < 26 ? 1 - prog(b, 24.4, 25.6) : b < 46 ? prog(b, 37, 37.6) * (1 - prog(b, 41, 42)) : prog(b, 58, 59) * (1 - prog(b, 67.2, 68));
  // The loop from "Nowhere." comes back around the logo, then opens into the line behind it.
  const curl = end ? 1 - prog(b, 78.4, 79.8, inOut) : prog(b, 61.5, 63, inOut);

  useLayoutEffect(() => {
    const cv = ref.current, g = cv?.getContext("2d");
    if (!cv || !g) return;
    g.clearRect(0, 0, W, H);
    if (!show || fade <= 0) return;
    g.globalCompositeOperation = "lighter";
    g.lineCap = "round";
    const now = [...TINT].reverse().find(([t]) => b >= t)!;
    const since = clamp((b - now[0]) / 0.8);
    const reach = b < 14 ? prog(b, 10, 10.9) : 1; // bursts outward from the centre
    const R = (V ? 0.42 : 0.43) * Math.min(W, H) * (1 + 0.03 * hit(clk % 1, 0, 0.3)), L = W * 1.3;
    for (let s = 0; s < 4; s++) {
      const col = now[1] ? mix(ALL[s], rgb(now[1]), since * 0.82) : ALL[s];
      g.beginPath();
      const N = 220;
      for (let i = 0; i <= N; i++) {
        const u = (i / N) * 2 - 1, env = Math.cos((u * Math.PI) / 2) ** (curl > 0 ? lerp(1.4, 0, curl) : 1.4);
        const k = u * (V ? 5.5 : 9);
        const wob = Math.sin(k * 2.1 + clk * 3.4 + s * 1.3) * 0.55 + Math.sin(k * 4.3 - clk * 5.1 + s * 2.1) * 0.3 + Math.sin(k * 7.7 + clk * 8.3 + s) * 0.15;
        const d = wob * env * amp * (0.35 + level * 0.9) * H * 0.26 + (s - 1.5) * 5 * env;
        let px: number, py: number;
        if (curl < 0.002) { px = W / 2 + (u * L * reach) / 2; py = y + d; }
        else {
          // Bend a straight line of length `len` into a circle: constant curvature, exact at both ends.
          const len = lerp(L, 2 * Math.PI * R, curl), rad = len / (2 * Math.PI * curl), th = u * Math.PI * curl;
          px = W / 2 + Math.sin(th) * (rad + d); py = y - rad + Math.cos(th) * (rad + d) + R * curl;
        }
        if (i) g.lineTo(px, py); else g.moveTo(px, py);
      }
      for (const [w, a] of [[90, 0.035], [48, 0.06], [22, 0.12], [9, 0.35], [3.5, 0.95]]) {
        g.lineWidth = w; g.strokeStyle = css(w < 5 ? mix(col, [255, 255, 255], 0.55) : col, a * fade); g.stroke();
      }
    }
  });
  return <AbsoluteFill><canvas ref={ref} width={W} height={H} /></AbsoluteFill>;
};

/** Dot field that ripples outward on the kick: gives dark scenes depth and speed. */
export const Dots: React.FC<{ color?: string; origin?: [number, number]; strength?: number }> = ({ color = C.white, origin = [0.5, 0.5], strength = 1 }) => {
  const { t, W, H } = useB();
  const ref = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const g = ref.current?.getContext("2d");
    if (!g) return;
    g.clearRect(0, 0, W, H);
    const step = 54, c = rgb(color), max = Math.hypot(W, H) / 2;
    for (let x = step / 2; x < W; x += step) for (let y = step / 2; y < H; y += step) {
      const dx = x - W * origin[0], dy = y - H * origin[1], d = Math.hypot(dx, dy) / max;
      const phase = (t + 1) % 2, wave = Math.exp(-(((d - phase * 0.9) / 0.13) ** 2));
      const push = wave * 16, r = 1.6 + wave * 3.4;
      g.fillStyle = css(c, (0.1 + wave * 0.5) * strength * clamp(1.15 - d * 0.5));
      g.beginPath(); g.arc(x + (dx / (d * max + 1)) * push, y + (dy / (d * max + 1)) * push, r, 0, 7); g.fill();
    }
  });
  return <AbsoluteFill><canvas ref={ref} width={W} height={H} /></AbsoluteFill>;
};

/** Light streaks rushing at the lens (the "fast" shot). */
export const Streaks: React.FC<{ speed: number }> = ({ speed }) => {
  const { t, W, H } = useB();
  const ref = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const g = ref.current?.getContext("2d");
    if (!g) return;
    g.clearRect(0, 0, W, H); g.globalCompositeOperation = "lighter"; g.lineCap = "round";
    const max = Math.hypot(W, H) * 0.62;
    for (let i = 0; i < 130; i++) {
      const a = rand(i) * Math.PI * 2, z = (rand(i + 500) + t * (0.45 + rand(i + 900) * 0.5)) % 1, r = z ** 2.4 * max + 40, len = (30 + z * 300) * speed;
      const c = ALL[i % 4];
      const gr = g.createLinearGradient(W / 2 + Math.cos(a) * r, H / 2 + Math.sin(a) * r, W / 2 + Math.cos(a) * (r + len), H / 2 + Math.sin(a) * (r + len));
      gr.addColorStop(0, css(c, 0)); gr.addColorStop(1, css(mix(c, [255, 255, 255], 0.35), clamp(z * 1.3) * 0.9 * speed));
      g.strokeStyle = gr; g.lineWidth = 1.5 + z * 6;
      g.beginPath(); g.moveTo(W / 2 + Math.cos(a) * r, H / 2 + Math.sin(a) * r); g.lineTo(W / 2 + Math.cos(a) * (r + len), H / 2 + Math.sin(a) * (r + len)); g.stroke();
    }
  });
  return <AbsoluteFill><canvas ref={ref} width={W} height={H} /></AbsoluteFill>;
};
