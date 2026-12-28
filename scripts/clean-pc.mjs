// First run on a stranger's PC, driven through the real window: click "Download and start", wait
// for both engines, point the app at the virtual microphone, take screenshots.
// Used by .github/workflows/clean-machine.yml. Voxora must run with
// WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=19444.
//   node scripts/clean-pc.mjs <screenshot folder> [microphone name]
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [shots, mic] = process.argv.slice(2);
mkdirSync(shots, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (what, f, ms, every = 500) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(every)) { const v = await f().catch(() => null); if (v) return v; }
  throw new Error(`timed out: ${what}`);
};
const page = await until("Voxora's window", async () =>
  (await (await fetch("http://127.0.0.1:19444/json")).json()).find((p) => p.type === "page" && !p.url.includes("overlay")), 60000);
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let n = 0;
const waiting = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); waiting.get(d.id)?.(d.result); };
const send = (method, params = {}) => new Promise((r) => { waiting.set(++n, r); ws.send(JSON.stringify({ id: n, method, params })); });
const js = async (expression) => {
  const r = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
  return r.result.value;
};
const shot = async (name) => writeFileSync(join(shots, `${name}.png`), Buffer.from((await send("Page.captureScreenshot")).data, "base64"));
const call = (cmd, args = {}) => js(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`);

await until("setup page", () => js(`!!document.querySelector(".btn.primary.lg")`), 60000);
console.log("shown before setup is done: onboarded =", (await call("get_settings")).onboarded);
await sleep(1500);
await shot("1-setup");
console.log(await js("document.querySelector('.main').innerText"));
const t0 = Date.now();
await js(`document.querySelector(".btn.primary.lg").click()`);
await sleep(8000);
await shot("2-downloading");
const settled = (s) => /^(ready|error)/.test(s.asr) && /^(ready|error|off)/.test(s.llm);
const status = await until("engines to settle", async () => {
  const s = await call("get_status");
  const stopped = await js(`document.querySelector(".note-box.err")?.innerText`);
  if (stopped) return { asr: `error: ${stopped}`, llm: "" };
  return !s.installing && !s.missing.length && settled(s) && s;
}, 15 * 60000, 1000);
await sleep(1500);
await shot("3-home");
console.log(`settled after ${Math.round((Date.now() - t0) / 1000)} s:`, JSON.stringify(status));
if (mic) {
  const s = await call("get_settings");
  s.audio.device = mic;
  await call("save_settings", { settings: s });
  console.log(`speech model ${s.asr.model}, rewrite model ${s.llm.model}, key ${s.hotkey.dictation_key}`);
}
const ok = status.asr.startsWith("ready") && status.llm.startsWith("ready");
console.log(ok ? "PASS first run" : "FAIL first run");
ws.close();
process.exit(ok ? 0 : 1);
