// First run on a stranger's PC, driven through the real window: click "Download and start", wait
// for both engines, point the app at the virtual microphone, take screenshots.
// Used by .github/workflows/clean-machine.yml. Voxora must run with
// WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=19444.
//   node scripts/clean-pc.mjs <screenshot folder> [microphone name] [upgraded | card | <speech model file>]
// "card": switch on "Use my graphics card" where there is none; Voxora has to say so and go on as before.
// A speech model: choose it in the settings of a Voxora that is set up, download it, wait until it runs.
// "upgraded": the Store version after the installer version. Nothing to set up, the history is there.
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const [shots, mic, upgraded] = process.argv.slice(2);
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

if (upgraded === "card") {
  const before = await call("get_status");
  const row = `[...document.querySelectorAll("*")].filter((e) => e.innerText?.startsWith("Use my graphics card")).at(-1)?.parentElement`;
  await until("the switch", async () => {
    await js(`[...document.querySelectorAll("button, a")].find((b) => b.innerText.trim() === "Settings")?.click()`);
    await sleep(500);
    return js(`${row}?.innerText`);
  }, 20000);
  await js(`document.querySelector('[aria-label="Use my graphics card"]').click()`);
  await sleep(500);
  const said = await until("the result", async () => { const t = await js(`${row}.innerText`); return !/Comparing/.test(t) && t; }, 240000);
  await js(`${row}.scrollIntoView({ block: "center" })`);
  await sleep(500);
  await shot("6-no-card");
  const s = await call("get_settings"), after = await call("get_status");
  const ok = before.other_card && !s.graphics_card && /no graphics card|stays on the processor/.test(said) && /^ready/.test(after.asr) && /^ready/.test(after.llm);
  console.log(`${ok ? "PASS" : "FAIL"} without a card: ${said}`);
  process.exit(ok ? 0 : 1);
}

const t0 = Date.now();
const model = /\.bin$/.test(upgraded ?? "") && upgraded;
if (model) {
  const s = await call("get_settings");
  s.asr.model = model;
  await call("save_settings", { settings: s });
  if ((await call("get_status")).missing.length) await call("install");
  await sleep(2000); // the old engine still says "ready" at first
} else if (!upgraded) {
  await until("setup page", () => js(`!!document.querySelector(".btn.primary.lg")`), 60000);
  console.log("shown before setup is done: onboarded =", (await call("get_settings")).onboarded);
  await sleep(1500);
  await shot("1-setup");
  console.log(await js("document.querySelector('.main').innerText"));
  await js(`document.querySelector(".btn.primary.lg").click()`);
  await sleep(8000);
  await shot("2-downloading");
}
const settled = (s) => /^(ready|error)/.test(s.asr) && /^(ready|error|off)/.test(s.llm);
const status = await until("engines to settle", async () => {
  const s = await call("get_status");
  const stopped = await js(`document.querySelector(".note-box.err")?.innerText`);
  if (stopped) return { asr: `error: ${stopped}`, llm: "" };
  return !s.installing && !s.missing.length && settled(s) && s;
}, 15 * 60000, 1000);
await sleep(1500);
await shot(model ? "4-other-model" : "3-home");
if (model) {
  await js("setTimeout(() => location.reload(), 0)"); // shows the settings saved above
  await sleep(2000);
  const open = `[...document.querySelectorAll("button, a")].find((b) => b.innerText.trim() === "Settings")`;
  await until("the Settings button", () => js(`!!${open}`), 30000);
  await js(`${open}.click()`);
  await sleep(1000);
  await js(`[...document.querySelectorAll("select")].find((e) => e.value === "${model}")?.scrollIntoView({ block: "center" })`);
  await sleep(500);
  await shot(`5-settings-${model.split("-")[1]}`);
}
console.log(`settled after ${Math.round((Date.now() - t0) / 1000)} s:`, JSON.stringify(status));
if (mic) {
  const s = await call("get_settings");
  s.audio.device = mic;
  await call("save_settings", { settings: s });
  console.log(`speech model ${s.asr.model}, rewrite model ${s.llm.model}, key ${s.hotkey.dictation_key}`);
}
let ok = status.asr.startsWith("ready") && status.llm.startsWith("ready");
if (model) ok &&= (await call("get_settings")).asr.model === model; // not put back by the app
if (upgraded && !model) {
  const rows = await call("history", { query: "", limit: 10, offset: 0 });
  const notice = await js(`document.querySelector('.main').innerText.includes("You have two versions of Voxora")`);
  console.log(`history rows: ${rows.length}, told about the two versions: ${notice}`);
  ok &&= rows.length > 0 && notice;
}
const what = model ? `runs ${model}` : "first run";
console.log(ok ? `PASS ${what}` : `FAIL ${what}`);
ws.close();
process.exit(ok ? 0 : 1);
