// public/showcase.json (story beats + clock) -> out/showcase.timeline.json (seconds) for qa_media.py.
// Also the reading-time gate: every text must be fully visible long enough for a first-time viewer.
import fs from "node:fs";
const d = JSON.parse(fs.readFileSync("public/showcase.json", "utf8"));
const film = (b) => { const i = Math.max(1, d.clock.findIndex(([s]) => b <= s)), [s0, f0] = d.clock[i - 1], [s1, f1] = d.clock[i]; return f0 + ((f1 - f0) * (b - s0)) / (s1 - s0); };
const s = (b) => +((film(b) * 60) / d.bpm).toFixed(3);
const FIELD = { stat1: "#1fe08f", stat2: "#2f7bff", stat3: "#ffb21a", slow: "#d9dce3" };
const scenes = d.scenes.map((x) => ({ id: x.id, start: s(x.b[0]), end: s(x.b[1]), holds: x.reads.map(([, a, b]) => [s(a), s(b)]), ...(FIELD[x.id] ? { field: FIELD[x.id] } : {}) }));
const texts = d.scenes.flatMap((x) => x.reads.map(([text, a, b, kind]) => ({ text, from: s(a), to: s(b), role: x.id === "fast" ? "hook" : kind ?? null })));
fs.mkdirSync("out", { recursive: true });
fs.writeFileSync("out/showcase.timeline.json", JSON.stringify({ meta: { fps: d.fps, dur: +((d.beats * 60) / d.bpm).toFixed(3), clock: "music", loop: false }, scenes, texts, cuts: scenes.slice(1).filter((x) => x.id !== "nowhere").map((x) => x.start) }, null, 2));
// Need = 0.3 s to find it, then 5 words a second for text the viewer must read, 6 for a spoken line that
// builds up word by word and whose result is shown right after.
let bad = 0;
for (const t of texts) { const n = t.text.split(/\s+/).length, need = 0.3 + n / (t.role === "spoken" ? 6 : 5), has = t.to - t.from, ok = has >= need; bad += !ok; console.log(ok ? "ok  " : "SHORT", has.toFixed(1), "s of", need.toFixed(1), "|", t.text.slice(0, 60)); }
process.exitCode = bad ? 1 : 0;
