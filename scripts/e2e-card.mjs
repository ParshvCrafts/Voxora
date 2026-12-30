// End-to-end test of "Use my graphics card (experimental)" in the real app: switch it on, wait for the comparison,
// check that the engines run on the card, switch it off again. Safe while someone uses the PC: a separate test copy
// (build it as in e2e-live.mjs), hidden, with its own data folder, ports and key. Needs a graphics card.
//   node scripts/e2e-card.mjs <test copy exe> <empty work folder> <unpacked Store package> <folder with the small models> [speech]
// "speech": without the AI rewrite, for a card with less than 3 GB free. A full card is rightly found to be slow.
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, symlinkSync, writeFileSync, readFileSync } from "node:fs";
import { join, resolve } from "node:path";

const [exe, work, app, models] = process.argv.slice(2, 6).map((p) => resolve(p)), rewrite = process.argv[6] !== "speech";
const data = join(work, "Voxora"), CDP = 19334;
mkdirSync(data, { recursive: true });
if (!existsSync(join(data, "models"))) symlinkSync(models, join(data, "models"), "junction");
writeFileSync(join(data, "settings.json"), JSON.stringify({
  hotkey: { dictation_key: "F20" }, asr: { port: 18195, model: "ggml-small.en-q8_0.bin" },
  llm: { port: 18196, model: "Qwen3.5-2B-Q4_K_M.gguf", timeout_ms: 8000, enabled: rewrite }, history: { enabled: false }, autostart: false, onboarded: true, tuned: true,
}));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (what, f, ms) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(250)) { const v = await f().catch(() => null); if (v) return v; }
  throw new Error(`timed out: ${what}`);
};
let failed = 0;
const check = (name, ok, detail) => { failed += !ok; console.log(`${ok ? "PASS" : "FAIL"} ${name}: ${detail}`); };
const voxora = spawn(exe, ["--minimized"], { stdio: "ignore", env: { ...process.env, LOCALAPPDATA: work,
  VOXORA_TEST_ENGINES: join(app, "engines"), WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${CDP}` } });
const engines = () => execFileSync("powershell", ["-NoProfile", "-Command",
  `Get-CimInstance Win32_Process -Filter "ParentProcessId=${voxora.pid}" | Where-Object Name -match 'whisper-server|llama-server' | ForEach-Object CommandLine`]).toString().trim().split(/\r?\n/).filter(Boolean);
try {
  const page = await until("window", async () => (await (await fetch(`http://127.0.0.1:${CDP}/json`)).json()).find((p) => p.type === "page" && !p.url.includes("overlay")), 30000);
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  let n = 0; const waiting = new Map();
  ws.onmessage = (m) => { const d = JSON.parse(m.data); waiting.get(d.id)?.(d.result); };
  const send = (method, params = {}) => new Promise((r) => { waiting.set(++n, r); ws.send(JSON.stringify({ id: n, method, params })); });
  const js = async (expression) => (await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true })).result.value;
  const call = (cmd) => js(`window.__TAURI_INTERNALS__.invoke("${cmd}")`);
  const ready = (gpu) => until(`engines ready, card ${gpu}`, async () => { const s = await call("get_status"); return /^ready/.test(s.asr) && (!rewrite || /^ready/.test(s.llm)) && !!s.gpu === gpu && s; }, 90000);
  const row = `[...document.querySelectorAll("*")].filter((e) => e.innerText?.startsWith("Use my graphics card")).at(-1)`;
  const text = () => js(`${row}?.parentElement.innerText`);
  const toggle = () => js(`document.querySelector('[aria-label="Use my graphics card"]').click()`);

  await ready(false);
  // The window may still be drawing itself when the engines are ready.
  await until("the switch", async () => {
    await js(`[...document.querySelectorAll("button, a")].find((b) => b.innerText.trim() === "Settings")?.click()`);
    await sleep(300);
    return text();
  }, 20000).catch(async (e) => { throw new Error(`${e.message}; the window shows: ${await js("document.body.innerText.slice(0, 600) || document.documentElement.outerHTML.slice(0, 600)")}`); });
  check("offered, and off", !(await call("get_settings")).graphics_card, await text());
  check("on the processor before", engines().every((c) => /-ng(l 0)?\b/.test(c)), `${engines().length} engines`);
  await toggle(); await sleep(500);
  check("says that it is testing", /Comparing/.test(await text()), await text());
  const said = await until("the result", async () => { const t = await text(); return !/Comparing/.test(t) && t; }, 280000);
  const card = (await call("get_settings")).graphics_card;
  check("a faster card is chosen", !!card && /times as fast/.test(said), said);
  await js(`${row}.scrollIntoView({ block: "center" })`);
  await sleep(500);
  const shot = await Promise.race([send("Page.captureScreenshot"), sleep(8000)]);
  if (shot?.data) writeFileSync(join(work, "settings.png"), Buffer.from(shot.data, "base64"));
  const on = await ready(true), used = engines();
  check("both engines run on it", used.length === 1 + rewrite && used.every((c) => /-dev (Vulkan)?\d/.test(c)), `${on.gpu}; speech ${on.asr}, rewrite ${on.llm}; ${used.map((c) => c.match(/-dev \S+/)?.[0])}`);
  check("kept for the next start", JSON.parse(readFileSync(join(data, "settings.json"), "utf8")).graphics_card === card, card);
  await toggle();
  await ready(false);
  check("switched off: back on the processor", engines().length === 1 + rewrite && engines().every((c) => !/-dev (Vulkan)?\d/.test(c)), (await text()));
} catch (e) { failed++; console.log("FAIL", e.message); } finally { voxora.kill(); }
process.exit(failed ? 1 : 0);
