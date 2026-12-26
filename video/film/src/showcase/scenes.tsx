// The shots. Script, claims and sources: video/video-v3.md. Spoken lines and results are the real
// engine output saved in video/speech3/audio-run.md.
import React from "react";
import { AbsoluteFill, Img, staticFile } from "remotion";
import katex from "katex";
import "katex/dist/katex.min.css";
import env from "../../public/env.json";
import { C, Center, Fly, Iris, Words, clamp, hit, inOut, layout, lerp, prog, rand, spring, type, useB, wordStyle } from "./kit";
import { Dots, Streaks, VoiceLine } from "./VoiceLine";

export const levelAt = (id: keyof typeof env, b: number, from: number, to: number, soft = 0.45) => {
  // Speech plays faster than real time here, so average a window or the line flickers frame to frame.
  const a = env[id];
  let sum = 0, weight = 0;
  for (let k = -8; k <= 8; k++) {
    const p = (b + (k / 8) * soft - from) / (to - from), w = Math.cos((k / 9) * (Math.PI / 2));
    weight += w;
    if (p > 0 && p < 1) sum += w * a[Math.floor(p * a.length)];
  }
  return sum / weight;
};
const glow = (hex: string, a: number) => `${hex}${Math.round(a * 255).toString(16).padStart(2, "0")}`;

// ───────────── the HUD, rebuilt from src/styles/overlay.css (same shapes, scaled up) ─────────────
const Hud: React.FC<{ id: keyof typeof env; from: number; to: number; s: number; done: number; words?: string[] }> = ({ id, from, to, s, done, words }) => {
  const { b, t } = useB();
  const pop = spring(b, from - 0.5, 18, 0.7), out = prog(b, done + 0.9, done + 1.4);
  const thinking = b >= to && b < done;
  const shown = words ? words.slice(0, Math.ceil(clamp((b - from) / (to - from)) * words.length)).join(" ") : "";
  return (
    <div style={{ display: "flex", flexDirection: "column", alignItems: "center", gap: 8 * s, opacity: clamp(pop) * (1 - out), transform: `translateY(${(1 - pop) * 60 * s + out * 40}px) scale(${lerp(0.7, 1, pop)})` }}>
      {/* The caption card: always above the pill, only once there are words, at most two lines, newest at the bottom. */}
      {shown && (
        <div style={{ position: "relative", width: 420 * s, boxSizing: "border-box", padding: `${11 * s}px ${36 * s}px ${11 * s}px ${16 * s}px`, borderRadius: 14 * s, background: "rgba(0,0,0,.94)", boxShadow: `0 0 0 1px rgba(255,255,255,.14), 0 ${12 * s}px ${30 * s}px rgba(0,0,0,.35)`, opacity: clamp((b - from) / 0.3) * (thinking ? 0.8 : 1 - prog(b, done, done + 0.4)) }}>
          <div style={{ fontFamily: "Geist", fontSize: 21 * s, lineHeight: 1.24, fontWeight: 500, color: "#f5f5f7", letterSpacing: "-0.01em", maxHeight: "2.48em", overflow: "hidden", display: "flex", flexDirection: "column", justifyContent: "flex-end" }}><div>{shown}</div></div>
          <svg width={15 * s} height={15 * s} viewBox="0 0 24 24" fill="none" stroke="rgba(255,255,255,.5)" strokeWidth={2.5} strokeLinecap="round" style={{ position: "absolute", top: 11 * s, right: 12 * s }}><path d="M18 6 6 18M6 6l12 12" /></svg>
        </div>
      )}
      <div style={{ height: 44 * s, minWidth: (b >= done ? 44 : 148) * s, display: "flex", alignItems: "center", justifyContent: "center", gap: 12 * s, borderRadius: 99 * s, background: "#000", boxShadow: `0 0 0 1px rgba(255,255,255,.18), 0 ${10 * s}px ${30 * s}px rgba(0,0,0,.35)` }}>
        {b < to && <>
          <span style={{ width: 9 * s, height: 9 * s, borderRadius: 9 * s, background: C.red }} />
          <span style={{ display: "flex", alignItems: "center", gap: 3 * s, height: 24 * s }}>
            {Array.from({ length: 16 }, (_, i) => {
              const l = levelAt(id, b - (15 - i) * 0.09, from, to, 0.1);
              return <span key={i} style={{ width: 3 * s, height: clamp(3 + l * 22, 3, 22) * s, borderRadius: 2 * s, background: "#fff", opacity: 0.5 + l * 0.5 }} />;
            })}
          </span>
        </>}
        {thinking && [0, 1, 2].map((i) => <span key={i} style={{ width: 7 * s, height: 7 * s, borderRadius: 9 * s, background: "#fff", opacity: 0.35 + 0.65 * Math.max(0, Math.sin(t * 6 - i * 0.9)) }} />)}
        {b >= done && <svg width={20 * s} height={20 * s} viewBox="0 0 24 24" fill="none" stroke="#fff" strokeWidth={3} strokeLinecap="round" strokeLinejoin="round"><path d="M20 6 9 17l-5-5" strokeDasharray={24} strokeDashoffset={24 * (1 - prog(b, done, done + 0.6))} /></svg>}
      </div>
    </div>
  );
};

// ───────────── 1. hook ─────────────
export const Fast: React.FC = () => {
  const { b, V } = useB();
  if (b >= 3.6) return null;
  const s = V ? 196 : 250;
  const x = prog(b, 3.1, 3.55, (v) => v ** 3);
  const line = (t: string, at: number, dir: number) => {
    const p = spring(b, at, 20, 0.78), v = 1 - clamp(p);
    return <div style={{ ...type(s, C.white, 800), transform: `translateX(${dir * v * 1500 - dir * x * 2200}px) skewX(${dir * v * -24 + dir * x * 24}deg)`, filter: v + x > 0.03 ? `blur(${(v + x) * 26}px)` : undefined }}>{t}</div>;
  };
  return (
    <AbsoluteFill style={{ background: C.ink }}>
      <Streaks speed={1 - x} />
      <AbsoluteFill style={{ background: `radial-gradient(circle at 50% 50%, ${C.ink} 12%, transparent 62%)` }} />
      <Center><div style={{ transform: `scale(${1 + b * 0.025})` }}>{V ? <>{line("You", -0.7, -1)}{line("think", -0.45, 1)}{line("fast.", -0.2, -1)}</> : <>{line("You think", -0.6, -1)}{line("fast.", -0.25, 1)}</>}</div></Center>
    </AbsoluteFill>
  );
};
export const Slow: React.FC = () => {
  const { b, t, V } = useB();
  if (b < 3.5 || b >= 7) return null;
  const s = V ? 196 : 250, word = "slow", n = [4.1, 4.75, 5.4, 6.05].filter((t) => b >= t).length;
  const last = [4.1, 4.75, 5.4, 6.05][n - 1] ?? 0, k = hit(b, last, 0.12);
  return (
    <AbsoluteFill style={{ background: "#d9dce3" }}>
      <Fly from={3.5} to={7} drift={0.03} enter={false}>
        <Center>
          <div style={{ ...type(s, "#7d8492", 700), alignSelf: "center", width: s * 3.7, textAlign: "left", transform: `translateY(${(1 - prog(b, 3.5, 4)) * 80}px)` }}>You type</div>
          <div style={{ ...type(s * 1.12, C.text, 700), display: "flex", alignItems: "center", width: s * 3.7, justifyContent: "flex-start", letterSpacing: "0.03em" }}>
            {word.slice(0, n).split("").map((c, i) => <span key={i} style={{ transform: i === n - 1 ? `translateY(${k * 14}px) scale(${1 + k * 0.12})` : undefined }}>{c}</span>)}
            <span style={{ width: s * 0.055, height: s * 0.9, marginLeft: s * 0.05, background: C.red, opacity: (t * 1.1) % 1 < 0.6 || k > 0.2 ? 1 : 0.1 }} />
          </div>
        </Center>
      </Fly>
    </AbsoluteFill>
  );
};

// ───────────── 2. the key ─────────────
export const Key: React.FC = () => {
  const { b, t, V, W, H } = useB();
  if (b < 7 || b >= 10) return null;
  const size = V ? 560 : 500, press = prog(b, 9.55, 9.95, (x) => x * x), i = prog(b, 7, 8.2);
  const depth = 74 * (1 - press * 0.72), g = 0.55 + 0.12 * Math.sin(t * 6) + press * 0.45;
  return (
    <AbsoluteFill style={{ background: C.ink }}>
      <Dots strength={0.8} origin={[0.5, V ? 0.6 : 0.5]} />
      <AbsoluteFill style={{ background: `radial-gradient(circle at 50% ${V ? 62 : 55}%, ${glow(C.green, 0.7 * g)} 0%, ${glow(C.blue, 0.5 * g)} 26%, transparent 62%)` }} />
      <div style={{ position: "absolute", left: 0, right: 0, top: V ? 150 : 90, display: "flex", justifyContent: "center" }}><Words text="Hold one key." at={7.35} size={V ? 138 : 132} color={C.white} gap={0.18} /></div>
      <div style={{ position: "absolute", left: W / 2, top: V ? H * 0.62 : H * 0.6, transform: `translate(-50%,-50%) perspective(1500px) rotateX(${lerp(58, 26, i)}deg) rotateZ(${lerp(-38, -9, i)}deg) scale(${lerp(0.4, 1, i) * (1 + clamp((b - 8) / 2) * 0.1)})`, transformStyle: "preserve-3d" }}>
        <div style={{ width: size, height: size, borderRadius: 96, background: "#030406", boxShadow: `0 0 ${120 * g}px ${glow(C.green, 0.55 * g)}, 0 0 ${240 * g}px ${glow(C.blue, 0.4 * g)}` }} />
        {Array.from({ length: 10 }, (_, k) => <div key={k} style={{ position: "absolute", inset: 0, borderRadius: 96, background: k > 7 ? "#3a3e48" : "#1a1c22", transform: `translateY(${(-depth * (k + 1)) / 10}px)` }} />)}
        <div style={{ position: "absolute", inset: 0, borderRadius: 96, transform: `translateY(${-depth}px)`, background: "linear-gradient(155deg,#6a7080,#343945 60%,#262a33)" }}>
          <div style={{ position: "absolute", inset: 34, borderRadius: 70, background: "linear-gradient(170deg,#262a34,#474d5b)", boxShadow: "inset 0 3px 10px rgba(0,0,0,.6), inset 0 -2px 3px rgba(255,255,255,.12)", display: "grid", placeItems: "center" }}>
            <span style={{ ...type(190, C.white, 600), textShadow: `0 0 ${50 * press}px ${C.green}` }}>Alt</span>
          </div>
        </div>
      </div>
      <AbsoluteFill style={{ background: C.white, opacity: prog(b, 9.86, 10, (x) => x) }} />
    </AbsoluteFill>
  );
};

// ───────────── 3. the drop ─────────────
export const Talk: React.FC = () => {
  const { b, V, W, H } = useB();
  if (b < 10) return null;
  const s = V ? 330 : 380;
  return (
    <>
      <AbsoluteFill style={{ background: C.white, opacity: hit(b, 10, 0.35) }} />
      {[0, 0.35, 0.7].map((d) => { const p = prog(b, 10 + d, 12 + d); return <div key={d} style={{ position: "absolute", left: W / 2, top: H / 2, width: p * 2200, height: p * 2200, borderRadius: "50%", transform: "translate(-50%,-50%)", border: `${lerp(16, 1, p)}px solid ${glow(C.white, (1 - p) * 0.6)}` }} />; })}
      <Fly from={10} to={14.1} enter={false} drift={0.12}>
        <Center>
          <div style={{ transform: `scale(${lerp(2.6, 1, prog(b, 10.05, 10.9))})`, filter: `blur(${(1 - prog(b, 10.05, 10.7)) * 30}px)` }}>
            {V ? <><div style={type(s, C.white, 800, { lineHeight: 0.94 })}>Just</div><div style={type(s, C.white, 800, { lineHeight: 0.94 })}>talk.</div></> : <div style={type(s, C.white, 800)}>Just talk.</div>}
          </div>
        </Center>
      </Fly>
    </>
  );
};

// ───────────── 4. prompt: messy speech becomes a clean prompt ─────────────
const SAID = "Hey, um, build me a landing page for my coffee shop, actually no, my bakery, and uh, make it feel warm and cozy.".split(" ");
const FINAL = "Build a landing page for my bakery that feels warm and cozy.".split(" ");
const TO: Record<number, number> = { 2: 0, 4: 1, 5: 2, 6: 3, 7: 4, 13: 5, 14: 6, 19: 8, 20: 9, 21: 10, 22: 11 };
const CUT = [[0, 1], [8, 12], [15, 16]]; // fillers and the retracted idea
export const Prompt: React.FC = () => {
  const { b, V, W, H } = useB();
  if (b < 14 || b >= 29) return null;
  const s1 = V ? 88 : 104, w1 = V ? 940 : 1560, a = layout(SAID, s1, w1, s1 * 1.2);
  const s2 = V ? 76 : 80, cardW = V ? 960 : 1460, pad = V ? 56 : 64, f = layout(FINAL, s2, cardW - pad * 2, s2 * 1.18, 600, "left");
  const cardH = f.h + pad * 2 + (V ? 130 : 120);
  const cx = W / 2 - cardW / 2, cy = (V ? H * 0.56 : H * 0.57) - cardH / 2;
  const top1 = (V ? H * 0.455 : H * 0.45) - a.h / 2;
  const card = spring(b, 24.3, 15, 0.85), leave = prog(b, 28.1, 29, (x) => x ** 3);
  const bx = cx + cardW - pad - 44, by = cy + cardH - pad - 30, click = hit(b, 27.6, 0.18);
  const pushIn = 1 + 0.05 * clamp((b - 14) / 7);
  return (
    <AbsoluteFill style={{ transform: `scale(${1 + leave * 1.2})`, transformOrigin: `${bx}px ${by}px` }}>
      <AbsoluteFill style={{ background: `radial-gradient(ellipse at 50% ${V ? 62 : 58}%, ${glow(C.green, 0.42 * card)} 0%, transparent 62%)` }} />
      <div style={{ position: "absolute", left: 0, right: 0, top: V ? 118 : 66, display: "flex", justifyContent: "center" }}>
        {b < 24.6 ? <Words text="Say it messy." at={13.75} size={V ? 124 : 112} color={C.green} out={23.9} /> : <Words text="Get it clean." at={24.6} size={V ? 132 : 120} color={C.white} />}
      </div>
      {/* prompt box */}
      <div style={{ position: "absolute", left: cx, top: cy, width: cardW, height: cardH, borderRadius: 56, background: C.white, opacity: clamp(card * 2), transform: `translateY(${(1 - card) * 240}px) scale(${lerp(0.8, 1, card) + click * 0.012})`, boxShadow: `0 0 90px ${glow(C.green, 0.55)}, 0 50px 120px rgba(0,0,0,.5)` }}>
        <svg style={{ position: "absolute", left: pad - 6, bottom: pad - 16 }} width={66} height={66} viewBox="0 0 24 24" fill="none" stroke="#9aa0ac" strokeWidth={2} strokeLinecap="round"><path d="M12 5v14M5 12h14" /></svg>
      </div>
      <div style={{ position: "absolute", left: bx - 50, top: by - 50, width: 100, height: 100, borderRadius: 99, background: b > 27.6 ? C.green : C.text, opacity: clamp(card * 2), transform: `scale(${card * (1 - click * 0.22)})`, display: "grid", placeItems: "center" }}>
        <svg width={56} height={56} viewBox="0 0 24 24" fill="none" stroke="#fff" strokeWidth={2.8} strokeLinecap="round" strokeLinejoin="round"><path d="M12 19V5M5 12l7-7 7 7" /></svg>
      </div>
      {/* every spoken word: pours in, gets struck, then flies into the prompt */}
      {a.words.map((p, i) => {
        const at = 14.9 + i * 0.25, q = spring(b, at, 20, 0.75);
        const c = CUT.findIndex(([x, y]) => i >= x && i <= y), cut = c >= 0, ct = 21.2 + c * 0.55;
        const strike = cut ? prog(b, ct + (i - CUT[c][0]) * 0.07, ct + 0.35 + (i - CUT[c][0]) * 0.07) : 0;
        const fall = cut ? clamp((b - 23.2 - rand(i) * 0.35) / 1.2) : 0;
        const soft = !cut && TO[i] === undefined ? prog(b, 23.8, 24.5) : 0;
        const j = TO[i], row = j === undefined ? 0 : Math.round(f.words[j].y / (s2 * 1.18) - 0.5), ma = 23.95 + row * 0.42 + (j ?? 0) * 0.03, m = j === undefined ? 0 : prog(b, ma, ma + 0.85, inOut);
        const t = j === undefined ? null : f.words[j];
        const x0 = W / 2 + (p.x - w1 / 2) * pushIn, y0 = top1 + a.h / 2 + (p.y - a.h / 2) * pushIn;
        const x = t ? lerp(x0, cx + pad + t.x, m) : x0 + fall * (rand(i + 9) - 0.5) * 300;
        const y = (t ? lerp(y0, cy + pad + t.y, m) - Math.sin(m * Math.PI) * 40 : y0) + fall * fall * 1100 + (1 - q) * 70;
        const size = t ? lerp(pushIn, s2 / s1, m) : pushIn;
        const word = t && m > 0.5 ? t.w : p.w;
        const over = card > 0.25 && y > cy + (1 - card) * 240 + 20;
        const col = t && over ? C.text : cut && strike > 0.3 ? C.red : C.white;
        const o = clamp((b - at) / 0.2) * (1 - soft) * (fall > 0.8 ? 0 : 1);
        if (o <= 0) return null;
        return (
          <span key={i} style={{ ...wordStyle(s1), color: col, opacity: o, transform: `translate(${x}px,${y}px) translate(-50%,-50%) rotate(${fall * (rand(i) - 0.5) * 80}deg) scale(${size})` }}>
            {word}
            {strike > 0 && <span style={{ position: "absolute", left: "-4%", top: "50%", height: 11, width: `${strike * 108}%`, borderRadius: 9, background: C.red }} />}
          </span>
        );
      })}
      {f.words.map((t, j) => Object.values(TO).includes(j) ? null : (
        <span key={"n" + j} style={{ ...wordStyle(s2), color: C.text, opacity: prog(b, 25.3, 25.7), transform: `translate(${cx + pad + t.x}px,${cy + pad + t.y}px) translate(-50%,-50%)` }}>{t.w}</span>
      ))}
      <div style={{ position: "absolute", left: 0, right: 0, bottom: V ? 96 : 44, display: "flex", justifyContent: "center" }}><Hud id="p1" from={14.9} to={20.9} done={24} s={V ? 2.5 : 2.1} /></div>
      <Iris at={28.2} x={bx} y={by} bg={C.green} dur={0.8} />
    </AbsoluteFill>
  );
};

// ───────────── 5. email ─────────────
const Title: React.FC<{ text: string; at: number; color: string; out?: number }> = ({ text, at, color, out }) => {
  const { V } = useB();
  return <div style={{ position: "absolute", left: 0, right: 0, top: V ? 104 : 54, display: "flex", justifyContent: "center" }}><Words text={text} at={at} size={V ? 138 : 128} color={color} weight={800} out={out} /></div>;
};
const E_SAID = "Hi, Sarah, um, can we move our call to Tuesday, actually no, Thursday at 3:00 p.m.? I'll, uh, send the slides tonight.".split(" ");
export const Email: React.FC = () => {
  const { b, t, V, W, H } = useB();
  if (b < 29 || b >= 37) return null;
  const s = V ? 61 : 66, cw = V ? 970 : 1300, pad = V ? 50 : 60, body = layout("Hi Sarah, can we move our call to Thursday at 3:00 p.m.? I'll send the slides tonight.".split(" "), s, cw - pad * 2, s * 1.28, 550, "left");
  const paste = 32.8, i = spring(b, 29.1, 11, 0.85), push = prog(b, 33.6, 35.2, inOut), ch = body.h + (V ? 300 : 260);
  const hl = prog(b, 33.7, 34.3, inOut);
  const day = [8, 9, 10, 11].map((k) => body.words[k]);
  return (
    <AbsoluteFill style={{ background: C.paper }}>
      <AbsoluteFill style={{ background: `radial-gradient(ellipse 130% 62% at 50% 108%, ${glow(C.blue, 0.85)} 0%, ${glow(C.blue, 0.3)} 45%, transparent 100%)` }} />
      <Fly from={29} to={37} enter={false} drift={0}>
        <Title text="Write emails." at={29.3} color={C.text} />
        <div style={{ position: "absolute", left: W / 2 - cw / 2, top: (V ? H * lerp(0.435, 0.5, push) : H * lerp(0.44, 0.54, push)) - ch / 2, width: cw, height: ch, transform: `perspective(2200px) translateY(${(1 - i) * 900}px) rotateX(${lerp(38, lerp(9, 0, push), i)}deg) rotateY(${lerp(-26, lerp(-9, 0, push), i)}deg) scale(${lerp(0.94, V ? 1.03 : 1.06, push)})`, borderRadius: 48, background: C.white, boxShadow: `0 60px 140px ${glow(C.blue, 0.38)}, 0 0 0 1px rgba(12,14,19,.06)` }}>
          <div style={{ height: V ? 128 : 112, borderBottom: "2px solid #e8eaef", display: "flex", alignItems: "center", gap: 22, padding: `0 ${pad}px` }}>
            <span style={type(50, C.dim, 500)}>To</span>
            <span style={{ ...type(50, C.text, 600), background: "#e9f0ff", borderRadius: 99, padding: "14px 34px 16px" }}>Sarah</span>
            <span style={{ marginLeft: "auto", width: 74, height: 74 }}><Icon name="gmail" color="#ea4335" size={74} /></span>
          </div>
          <div style={{ position: "absolute", left: pad, top: V ? 172 : 148 }}>
            {b < paste && <span style={{ position: "absolute", width: 6, height: s, background: C.blue, opacity: (t * 0.9) % 1 < 0.6 ? 1 : 0 }} />}
            {day.map((w, k) => <span key={k} style={{ position: "absolute", left: w.x - w.width / 2 - 12, top: w.y - s * 0.6, height: s * 1.2, width: (w.width + 26) * clamp(hl * 4 - k), background: "#cfe0ff", borderRadius: 16 }} />)}
            {body.words.map((w, k) => { const q = spring(b, paste + k * 0.018, 24, 0.8); return b < paste ? null : <span key={k} style={{ ...wordStyle(s, 550), color: k >= 8 && k <= 11 && hl > 0.5 ? C.blue : C.text, opacity: clamp(q * 2), transform: `translate(${w.x}px,${w.y + (1 - q) * 34}px) translate(-50%,-50%)` }}>{w.w}</span>; })}
          </div>
        </div>
        <div style={{ position: "absolute", left: 0, right: 0, bottom: V ? 84 : 24, display: "flex", justifyContent: "center" }}><Hud id="e1" from={29.8} to={32.2} done={paste} s={V ? 2.2 : 2.15} words={E_SAID} /></div>
      </Fly>
      <AbsoluteFill style={{ background: C.green, clipPath: `circle(${(1 - prog(b, 29, 29.7, inOut)) * Math.hypot(W, H)}px at 50% 0%)` }} />
    </AbsoluteFill>
  );
};

// ───────────── 6. math ─────────────
const M_SAID = "The integral from negative infinity to infinity of e to the negative x squared dx equals square root of pi.".split(" ");
const LATEX = "\\int_{-\\infty}^{\\infty} e^{-x^2} \\, dx = \\sqrt{\\pi}";
const FORMULA = katex.renderToString(LATEX, { displayMode: true, output: "html" });
export const Maths: React.FC = () => {
  const { b, V, W } = useB();
  if (b < 37 || b >= 46) return null;
  const s = V ? 82 : 92, w1 = V ? 940 : 1500, a = layout(M_SAID, s, w1, s * 1.2), sq = prog(b, 40.8, 41.5, (x) => x ** 3);
  const TEX = V ? LATEX.replace(" \\, dx", "\n\\, dx") : LATEX;
  const code = b >= 41.4 ? TEX.slice(0, Math.ceil(clamp((b - 41.4) / 0.5) * TEX.length)) : "";
  const f = spring(b, 42.4, 9, 0.8), up = prog(b, 42.3, 43.1, inOut);
  return (
    <>
      <AbsoluteFill style={{ background: `radial-gradient(ellipse at 50% 52%, ${glow(C.amber, 0.12 + 0.3 * f)} 0%, transparent 60%)` }} />
      <Fly from={37} to={46.02} drift={0.07} origin="50% 52%">
        <Title text="Speak math." at={36.8} color={C.amber} />
        <div style={{ position: "absolute", left: W / 2 - w1 / 2, top: `calc(${V ? 47 : 47}% - ${a.h / 2}px)`, width: w1, height: a.h, transform: `scale(${1 - sq * 0.75}, ${1 - sq * 0.96})`, opacity: 1 - sq ** 3, filter: sq > 0.02 ? `blur(${sq * 14}px)` : undefined }}>
          {a.words.map((p, i) => { const at = 37.8 + i * 0.145, q = spring(b, at, 20, 0.8); return <span key={i} style={{ ...wordStyle(s), color: C.white, opacity: clamp((b - at) / 0.2), transform: `translate(${p.x}px,${p.y + (1 - q) * 60}px) translate(-50%,-50%)` }}>{p.w}</span>; })}
        </div>
        <div style={{ position: "absolute", left: 0, right: 0, top: V ? `${lerp(50, 78, up)}%` : `${lerp(52, 87, up)}%`, transform: "translateY(-50%)", display: "flex", justifyContent: "center", opacity: b >= 41.4 ? 1 : 0 }}>
          <span style={{ fontFamily: "Geist Mono", fontWeight: 600, fontSize: V ? 52 : 58, lineHeight: 1.3, textAlign: "left", letterSpacing: "-0.055em", color: C.amber, background: "#17140c", border: `2px solid ${glow(C.amber, 0.5)}`, borderRadius: 30, padding: V ? "28px 30px" : "28px 44px", whiteSpace: "pre", boxShadow: `0 0 70px ${glow(C.amber, 0.35)}` }}>{code || " "}</span>
        </div>
        <Center y={V ? 0.46 : 0.5}>
          <div style={{ color: C.white, fontSize: V ? 93 : 168, transform: `perspective(1400px) rotateX(${(1 - f) * 50}deg) scale(${lerp(0.3, 1, f)})`, opacity: clamp(f * 1.6), filter: f < 0.9 ? `blur(${(1 - clamp(f)) * 20}px)` : undefined, textShadow: `0 0 60px ${glow(C.amber, 0.8)}` }} dangerouslySetInnerHTML={{ __html: FORMULA }} />
        </Center>
        <div style={{ position: "absolute", left: 0, right: 0, bottom: V ? 96 : 44, display: "flex", justifyContent: "center" }}>{b < 41.6 && <Hud id="m1" from={37.8} to={40.8} done={41.3} s={V ? 2.5 : 2.1} />}</div>
      </Fly>
    </>
  );
};

// ───────────── 7. code ─────────────
const K_SAID = "Add type hints to load underscore config in src slash utils dot py".split(" ");
export const Code: React.FC = () => {
  const { b, t, V, W, H } = useB();
  if (b < 46 || b >= 52) return null;
  const s = V ? 84 : 88, cw = V ? 960 : 1360, pad = 60, i = spring(b, 45.85, 12, 0.82);
  const f = layout("Add type hints to load_config in src/utils.py.".split(" "), s, cw - pad * 2, s * 1.4, 600, "left");
  const done = 49.2, sw = prog(b, done, done + 0.7), ch = f.h + 190;
  return (
    <AbsoluteFill style={{ background: C.coral }}>
      <AbsoluteFill style={{ background: "radial-gradient(ellipse at 50% 0%, rgba(255,210,120,.55), transparent 60%)" }} />
      <Fly from={46} to={52.02} drift={0.04}>
        <Title text="Talk code." at={45.95} color={C.white} />
        <div style={{ position: "absolute", left: W / 2 - cw / 2, top: H * (V ? 0.48 : 0.47) - ch / 2, width: cw, height: ch, borderRadius: 46, background: "#14161c", boxShadow: "0 60px 130px rgba(90,10,0,.5)", transform: `perspective(2200px) translateX(${(1 - i) * 900}px) rotateY(${lerp(40, 7 * (1 - sw), i)}deg) rotateX(${6 * (1 - sw)}deg)` }}>
          <div style={{ height: 96, borderBottom: "2px solid #262a34", display: "flex", alignItems: "center", gap: 18, padding: "0 40px" }}>
            {["#ff5f57", "#febc2e", "#28c840"].map((c) => <span key={c} style={{ width: 28, height: 28, borderRadius: 28, background: c }} />)}
            <span style={{ marginLeft: "auto" }}><Icon name="visualstudiocode" color="#3ea6ff" size={58} /></span>
          </div>
          <div style={{ position: "absolute", left: pad, top: 132 }}>
            {b < done && <span style={{ position: "absolute", top: s * 0.2, width: 7, height: s, background: C.coral, opacity: (t * 0.9) % 1 < 0.6 ? 1 : 0 }} />}
            {b >= done && f.words.map((p, k) => { const id = k === 4 || k === 6, q = spring(b, done - 0.02 + k * 0.035, 20, 0.68); return <span key={k} style={{ ...wordStyle(s, 600), color: id ? "#ffd166" : C.white, background: id ? "rgba(255,209,102,.16)" : undefined, borderRadius: 18, padding: id ? "4px 5px 10px" : undefined, opacity: clamp(q * 2), transform: `translate(${p.x}px,${p.y}px) translate(-50%,-50%) scale(${lerp(id ? 1.12 : 1.08, 1, q)})` }}>{p.w}</span>; })}
          </div>
        </div>
        <div style={{ position: "absolute", left: 0, right: 0, bottom: V ? 110 : 44, display: "flex", justifyContent: "center" }}><Hud id="k6" from={46.6} to={48.7} done={done} s={V ? 2.2 : 2.15} words={K_SAID} /></div>
      </Fly>
    </AbsoluteFill>
  );
};

// ───────────── 8. every app ─────────────
const Icon: React.FC<{ name: string; color: string; size: number }> = ({ name, color, size }) => (
  <div style={{ width: size, height: size, background: color, WebkitMaskImage: `url(${staticFile(`icons/${name}.svg`)})`, WebkitMaskSize: "contain", WebkitMaskRepeat: "no-repeat", WebkitMaskPosition: "center" }}>
    <Img src={staticFile(`icons/${name}.svg`)} style={{ opacity: 0, width: 1, height: 1 }} />
  </div>
);
const APPS: [string, string][] = [["openai", "#0c0e13"], ["gmail", "#ea4335"], ["visualstudiocode", "#0a84e0"], ["slack", "#611f69"], ["notion", "#0c0e13"], ["overleaf", "#2f9e44"], ["claude", "#d97757"], ["googledocs", "#4285f4"], ["discord", "#5865f2"], ["cursor", "#0c0e13"], ["whatsapp", "#1fbf5b"], ["microsoftoutlook", "#0a6fc2"], ["linear", "#5e6ad2"], ["googlegemini", "#1a73e8"], ["github", "#0c0e13"], ["reddit", "#ff4500"]];
export const Apps: React.FC = () => {
  const { b, t, V, W, H } = useB();
  if (b < 52 || b >= 58) return null;
  const s = V ? 156 : 210, suck = prog(b, 56.7, 57.6, (x) => x ** 3);
  return (
    <AbsoluteFill style={{ background: C.paper }}>
      <AbsoluteFill style={{ background: `radial-gradient(circle at 12% 8%, ${glow(C.green, 0.35)}, transparent 42%), radial-gradient(circle at 90% 12%, ${glow(C.blue, 0.35)}, transparent 42%), radial-gradient(circle at 10% 95%, ${glow(C.amber, 0.4)}, transparent 42%), radial-gradient(circle at 92% 92%, ${glow(C.coral, 0.35)}, transparent 42%)` }} />
      {APPS.map(([n, c], i) => {
        const ring = i % 2, k = i / 2, p = spring(b, 51.75 + i * 0.07, 10, 0.8);
        const ang = ((k + ring * 0.5) / 8) * Math.PI * 2 + t * 0.2;
        const rx = (V ? (ring ? 620 : 440) : ring ? 900 : 690) * p * (1 - suck), ry = (V ? (ring ? 640 : 455) : ring ? 500 : 370) * p * (1 - suck);
        const size = (ring ? 150 : 176) * (V ? 1 : 0.95) * lerp(0.2, 1, p) * (1 - suck * 0.8);
        return (
          <div key={n} style={{ position: "absolute", left: W / 2 + Math.cos(ang) * rx, top: H / 2 + Math.sin(ang) * ry, width: size, height: size, borderRadius: size * 0.27, transform: `translate(-50%,-50%) rotate(${(1 - p) * 120 + suck * 200}deg)`, background: C.white, boxShadow: "0 24px 60px rgba(20,30,60,.18)", display: "grid", placeItems: "center" }}>
            <Icon name={n} color={c} size={size * 0.54} />
          </div>
        );
      })}
      <Center><div style={{ transform: `scale(${1 - suck})`, position: "relative" }}><div style={{ position: "absolute", inset: "-14% -16%", borderRadius: "50%", background: C.paper, filter: "blur(46px)", opacity: 0.9 }} /><div style={{ position: "relative" }}><Words text="Works in" at={52.35} size={s * 0.72} color={C.text} /><Words text="any app." at={52.85} size={s} color={C.text} weight={800} /></div></div></Center>
      <Iris at={57.35} x={W / 2} y={H / 2} bg={C.ink} dur={0.75} />
    </AbsoluteFill>
  );
};

// ───────────── 9. where does it go? ─────────────
export const Where: React.FC = () => {
  const { b, V } = useB();
  if (b < 58 || b >= 68) return null;
  const s = V ? 150 : 170;
  return (
    <>
      {b < 62.2 && <Center y={V ? 0.36 : 0.36}><Words text={V ? "Where does" : "Where does your"} at={58.2} size={s} color={C.white} gap={0.3} out={61.5} /><Words text={V ? "your voice go?" : "voice go?"} at={V ? 58.8 : 59.1} size={s} color={C.white} gap={0.3} out={61.5} /></Center>}
      {b >= 62 && <Fly from={62} to={68.02} drift={0.04} enter={false}><Center>
        <div style={{ ...type(V ? 164 : 158, C.white, 800), transform: `scale(${lerp(2.2, 1, prog(b, 62, 62.8))})`, filter: `blur(${(1 - prog(b, 62, 62.7)) * 24}px)` }}>Nowhere.</div>
        <div style={{ marginTop: 30 }}>{["No cloud.", "No account.", "No limits."].map((t, i) => <div key={t} style={{ height: V ? 96 : 88 }}><Words text={t} at={63.4 + i * 0.75} size={V ? 80 : 74} color={[C.green, C.blue, C.amber][i]} gap={0.1} /></div>)}</div>
      </Center></Fly>}
    </>
  );
};

// ───────────── 10. proof ─────────────
const STATS: [number, string, string, string, string][] = [
  [67.7, C.green, C.text, "~1 s", "from voice to text"],
  [71, C.blue, C.white, "341/342", "facts kept after AI cleanup"],
  [74, C.amber, C.text, "$0", "no subscription"],
];
export const Stats: React.FC = () => {
  const { b, V, W, H } = useB();
  if (b < 67.7 || b >= 77.9) return null;
  return <>{STATS.map(([at, bg, fg, big, small], i) => {
    const next = i < 2 ? STATS[i + 1][0] : 78; // leaves only as the next card covers it
    if (b < at || b >= next + 0.7) return null;
    const p = prog(b, at, at + 0.7, inOut), n = i === 1 ? `${Math.round(341 * prog(b, at + 0.2, at + 1.2))}/342` : big;
    const size = big.length > 4 ? (V ? 236 : 400) : V ? 500 : 560;
    const push = i < 2 ? prog(b, next, next + 0.7, inOut) : 0;
    return (
      <AbsoluteFill key={at} style={{ background: bg, transform: `translateY(${(1 - p) * H - push * H * 0.3}px)` }}>
        <Center>
          <div style={{ ...type(size, fg, 800, { letterSpacing: "-0.06em", fontVariantNumeric: "tabular-nums" }), transform: `translateY(${(1 - prog(b, at + 0.15, at + 1.1)) * 300}px) scale(${1 + clamp((b - at) / 3) * 0.05})` }}>{n}</div>
          <div style={{ marginTop: 26, maxWidth: V ? (i === 1 ? 780 : 960) : 1700 }}><Words text={small} at={at + 0.55} size={V ? 104 : 112} color={fg} gap={0.12} /></div>
        </Center>
      </AbsoluteFill>
    );
  })}<Iris at={76.7} x={W / 2} y={H / 2} bg={C.white} dur={0.9} /></>;
};

// ───────────── 11. end card ─────────────
export const End: React.FC = () => {
  const { b, t, V, W, H } = useB();
  if (b < 77) return null;
  const bars: [number, number][] = [[232, 424], [360, 264], [488, 120], [616, 264], [744, 424]];
  const L = V ? 330 : 300, up = prog(b, 78.6, 79.5, inOut), box = spring(b, 77.15, 13, 0.7);
  const cy = H / 2 - up * (V ? 415 : 330), click = hit(b, 82.6, 0.2), star = spring(b, 82.6, 14, 0.5);
  const cur = prog(b, 81, 82.4, inOut), by = V ? H * 0.665 : H * 0.725;
  const out = b > 84.4 ? prog(b, 84.4, 85.2) : 0;
  return (
    <AbsoluteFill style={{ background: C.ink, clipPath: `circle(${prog(b, 77, 77.9, inOut) * Math.hypot(W, H)}px at 50% 50%)` }}>
      <AbsoluteFill style={{ background: `radial-gradient(circle at 14% 6%, ${glow(C.green, 0.36)}, transparent 44%), radial-gradient(circle at 92% 10%, ${glow(C.blue, 0.38)}, transparent 46%), radial-gradient(circle at 8% 98%, ${glow(C.amber, 0.3)}, transparent 42%), radial-gradient(circle at 94% 96%, ${glow(C.coral, 0.34)}, transparent 44%)`, opacity: prog(b, 78, 80) }} />
      <VoiceLine level={0.7} end />
      <div style={{ position: "absolute", left: W / 2 - L / 2, top: cy - L / 2, width: L, height: L, transform: `scale(${box})`, borderRadius: L * 0.24, background: C.white, boxShadow: `0 0 120px ${glow(C.white, 0.35)}` }}>
        {bars.map(([x, h], i) => {
          const g = spring(b, 77.35 + i * 0.1, 15, 0.45), live = 1 + 0.35 * hit(b, 78.2 + i * 0.12, 0.35) * Math.sin(b * 9 + i) + 0.16 * prog(b, 79.5, 81) * Math.sin(t * 1.57 + i * 1.3);
          const hh = (h / 1024) * L * 1.14 * g * live;
          return <span key={i} style={{ position: "absolute", left: ((x + 44) / 1024 - 0.5) * L * 1.14 + L / 2 - L * 0.049, top: L / 2 - hh / 2, width: L * 0.098, height: hh, borderRadius: L, background: "#000" }} />;
        })}
      </div>
      <Center y={V ? 0.415 : 0.445}><div style={{ opacity: b < 78.8 ? 0 : 1 }}><Words text="Voxora" at={78.9} size={V ? 236 : 220} color={C.white} weight={800} /></div></Center>
      <Center y={V ? 0.53 : 0.585}><Words text="Free. Local. Open source." at={79.7} size={V ? 76 : 70} color="#d5d9e2" weight={600} gap={0.16} /></Center>
      <div style={{ position: "absolute", left: W / 2, top: by, transform: `translate(-50%,-50%) scale(${spring(b, 80.4, 14, 0.7) * (1 - click * 0.07)})`, display: "flex", alignItems: "center", gap: 26, padding: V ? "34px 60px" : "28px 54px", borderRadius: 99, background: C.white, boxShadow: `0 0 ${60 + 90 * star}px ${glow(C.amber, 0.55 * clamp(star))}` }}>
        <svg width={78} height={78} viewBox="0 0 24 24" style={{ transform: `rotate(${star * 72}deg) scale(${1 + hit(b, 82.6, 0.4) * 0.5})` }} fill={b >= 82.6 ? C.amber : "none"} stroke={b >= 82.6 ? C.amber : C.text} strokeWidth={2} strokeLinejoin="round"><path d="M12 2.5l2.95 5.98 6.6.96-4.78 4.65 1.13 6.57L12 17.56l-5.9 3.1 1.13-6.57L2.45 9.44l6.6-.96z" /></svg>
        <span style={type(76, C.text, 700)}>Star on GitHub</span>
      </div>
      {b >= 82.6 && b < 85 && Array.from({ length: 18 }, (_, i) => { const p = prog(b, 82.6, 84.8), a = (i / 18) * Math.PI * 2 + rand(i), r = p * (190 + rand(i + 3) * 330); return <span key={i} style={{ position: "absolute", left: W / 2 - (V ? 290 : 285) + Math.cos(a) * r, top: by + Math.sin(a) * r, width: 20, height: 20, borderRadius: 20, background: [C.amber, C.green, C.blue, C.coral][i % 4], transform: `scale(${1 - p})` }} />; })}
      <Center y={V ? 0.805 : 0.865}><Words text="github.com/ParshvCrafts/Voxora" at={80.9} size={V ? 60 : 58} color={C.white} weight={600} /></Center>
      <Center y={V ? 0.875 : 0.935}><Words text="Windows + macOS beta" at={81.4} size={V ? 52 : 46} color="#c3c8d4" weight={500} gap={0.1} /></Center>
      <svg width={110} height={110} viewBox="0 0 24 24" style={{ position: "absolute", left: lerp(W * 1.05, W / 2 + 190, cur) + out * W * 0.6, top: lerp(H * 1.02, by + 14, cur) + out * H * 0.35, transform: `scale(${1 - click * 0.2})`, filter: "drop-shadow(0 10px 16px rgba(0,0,0,.45))" }}><path d="M5 2.5v17l4.6-4.3 3 6.6 3.2-1.4-3-6.5h6.4z" fill="#fff" stroke="#0c0e13" strokeWidth={1.4} strokeLinejoin="round" /></svg>
    </AbsoluteFill>
  );
};
