// End-to-end test of the live words in the real app: key hook -> WASAPI capture -> VAD ->
// whisper-server -> overlay window, reading every word's position in the overlay on every frame.
//
// Safe to run while someone uses the PC: it starts a separate test copy of Voxora with its own app
// id, data folder, ports and dictation key (F20), and always cancels with Esc, so nothing is pasted.
// Needs VB-Audio Virtual Cable and bench audio (scripts/gen-bench-audio.ps1), and the test copy:
//   pnpm tauri build --debug --no-bundle --config '{"identifier":"dev.voxora.e2etest","productName":"VoxoraE2E"}'
//   node scripts/e2e-live.mjs <path to that exe> <empty work folder> [long|recover|states|gpu|restart]
// "gpu" and "restart" are not part of "all": they swap the engines for a stand-in (example lost_gpu_server).
import { spawn, execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, rmSync, symlinkSync, writeFileSync, readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";

const [exe, workArg, only = "all"] = process.argv.slice(2);
const root = resolve(import.meta.dirname, "..");
const work = resolve(workArg);
const real = join(process.env.LOCALAPPDATA, "Voxora");
const data = join(work, "Voxora");
const ASR_PORT = 18190, CDP_PORT = 19333;
mkdirSync(data, { recursive: true });
// Models are only read, so a link will do. The app writes into runtime (C++ runtime files), so that one is a copy.
if (!existsSync(join(data, "models"))) symlinkSync(join(real, "models"), join(data, "models"), "junction");
cpSync(join(real, "runtime/whisper"), join(data, "runtime/whisper"), { recursive: true });
const engine = join(data, "runtime/whisper");
const rewriter = join(data, "runtime/llama");
if (["gpu", "restart"].includes(only)) {
  for (const f of ["gpu-lost", "gpu-gone", "slow-load"]) rmSync(join(engine, f), { force: true });
  cpSync(join(root, "target/debug/examples/lost_gpu_server.exe"), join(engine, "whisper-server.exe"));
}
if (only === "restart") cpSync(join(root, "target/debug/examples/lost_gpu_server.exe"), join(rewriter, "llama-server.exe"));
writeFileSync(join(data, "settings.json"), JSON.stringify({
  hotkey: { dictation_key: "F20" }, asr: { port: ASR_PORT }, llm: { enabled: only === "restart", port: 18191 },
  audio: { device: "CABLE Output (VB-Audio Virtual Cable)" }, history: { enabled: false }, autostart: false, onboarded: true,
}));

const enginePid = () => execFileSync("powershell", ["-NoProfile", "-Command", `(Get-NetTCPConnection -LocalPort ${ASR_PORT} -State Listen).OwningProcess`]).toString().trim();
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (what, f, ms) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(50)) { const v = await f().catch(() => null); if (v) return v; }
  throw new Error(`timed out: ${what}`);
};
let failed = 0;
const check = (name, ok, detail) => { failed += !ok; console.log(`${ok ? "PASS" : "FAIL"} ${name}: ${detail}`); };

const app = spawn(resolve(exe), ["--minimized"], { env: { ...process.env, LOCALAPPDATA: work,
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${CDP_PORT}` }, stdio: "ignore" });
const keys = spawn("powershell", ["-NoProfile", "-Command", `
Add-Type 'using System; using System.Runtime.InteropServices; public static class K { [DllImport("user32.dll")] public static extern void keybd_event(byte v, byte s, uint f, UIntPtr e); }'
while ($l = [Console]::In.ReadLine()) { $v, $f = $l -split ' '; [K]::keybd_event([byte]$v, 0, [uint32]$f, [UIntPtr]::Zero); 'ok' }`], { stdio: ["pipe", "pipe", "inherit"] });
const F20 = 0x83, ESC = 0x1b;
const key = (vk, up) => new Promise((r) => { keys.stdout.once("data", r); keys.stdin.write(`${vk} ${up ? 2 : 0}\n`); });
const play = (wav) => new Promise((r) => spawn(join(root, "target/debug/examples/play_to_device.exe"), [join(root, "bench/audio", wav), "CABLE Input"], { stdio: "ignore" }).on("exit", r));

try {
  const page = await until("overlay page", async () => (await (await fetch(`http://127.0.0.1:${CDP_PORT}/json`)).json()).find((p) => p.url.includes("overlay")), 30000);
  await until("speech engine", async () => (await fetch(`http://127.0.0.1:${ASR_PORT}/health`)).ok, 60000);
  await sleep(2500);
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((r) => (ws.onopen = r));
  let n = 0;
  const waiting = new Map();
  ws.onmessage = (m) => { const d = JSON.parse(m.data); waiting.get(d.id)?.(d.result); };
  const js = async (expression) => {
    const r = await new Promise((res) => { waiting.set(++n, res); ws.send(JSON.stringify({ id: n, method: "Runtime.evaluate", params: { expression, returnByValue: true, awaitPromise: true } })); });
    if (r.exceptionDetails) throw new Error(JSON.stringify(r.exceptionDetails));
    return r.result.value;
  };
  const recording = () => js(`/ in (starting|listening|warning|notice)/.test(document.querySelector(".pill").className)`);
  const press = async () => { await key(F20); await until("recording started", recording, 3000); };
  // Voxora takes Esc only while recording. Otherwise it would reach the window in front.
  const cancel = async () => {
    if (!(await recording())) throw new Error("not recording any more; Esc not sent");
    await key(ESC); await key(ESC, true); await sleep(150); await key(F20, true); await sleep(400);
  };
  // Record what a reader sees: text, where each locked word sits on the page of text, scrolling.
  await js(`(() => {
    window.log = []; let last = "";
    const look = () => {
      requestAnimationFrame(look);
      const cap = document.querySelector(".caption"), t = document.querySelector(".lines > div"), pill = document.querySelector(".pill");
      if (!t) return;
      const tent = t.querySelector(".tentative")?.textContent ?? "";
      const full = t.textContent, stable = full.slice(0, full.length - tent.length).trimEnd();
      const goal = +(t.style.transform.match(/-?[\\d.]+/)?.[0] ?? 0);
      const state = [cap.className.includes(" in"), pill.className, full, tent, goal].join("|");
      if (state === last) return;
      last = state;
      const top = t.getBoundingClientRect(), at = [], height = pill.offsetHeight, range = document.createRange();
      const node = t.firstChild;
      if (node?.nodeType === 3) for (const m of stable.matchAll(/\\S+/g)) {
        range.setStart(node, m.index); range.setEnd(node, m.index + 1);
        const r = range.getBoundingClientRect(); at.push(Math.round(r.left - top.left) + "," + Math.round(r.top - top.top));
      }
      log.push({ ms: Math.round(performance.now()), card: cap.className.includes(" in"), pill: pill.className, stable, tent, goal, at, pillHeight: height, height: cap.offsetHeight, width: cap.offsetWidth, lines: t.offsetHeight / 21 });
    };
    look();
  })()`);
  const now = () => js("Math.round(performance.now())");
  const take = async () => JSON.parse(await js("JSON.stringify(log.splice(0))"));

  const steady = (log) => {
    let moved = 0, changed = 0, back = 0;
    for (let i = 1; i < log.length; i++) {
      const [a, b] = [log[i - 1], log[i]];
      changed += !b.stable.startsWith(a.stable);
      moved += a.at.some((p, k) => p !== b.at[k]);
      back += b.goal > a.goal;
    }
    const shapes = new Set(log.map((l) => `${l.width}x${l.height}`));
    return { ok: !moved && !changed && !back && shapes.size === 1, text: `${log.length} updates; locked words moved ${moved}x, changed ${changed}x, text scrolled back ${back}x, card sizes ${[...shapes]}` };
  };
  const shown = (log) => log.filter((l) => l.card);
  const gap = (log, from, to) => { const t = [from, ...log.map((l) => l.ms).filter((m) => m > from && m < to), to]; return Math.max(...t.slice(1).map((m, i) => m - t[i])); };

  if (["all", "long"].includes(only)) {
    await press(); await sleep(400); const t0 = await now();
    await play("l06-embedded-instructions.wav"); const t1 = await now();
    await sleep(2500);
    const quiet = await now(); await sleep(3000);
    const log = shown(await take()); const end = log.at(-1);
    check("87 s dictation keeps streaming", gap(log, t0 + 1500, t1) < 3500, `longest gap between updates ${gap(log, t0 + 1500, t1)} ms`);
    check("first and last words are there", /^this is a message/i.test(end.stable) && /before you start\.?$/i.test(end.stable), `"${end.stable.slice(0, 30)}...${end.stable.slice(-30)}", ${end.stable.split(" ").length} words, ${end.lines} lines`);
    const s = steady(log); check("locked words never move", s.ok, s.text);
    check("nothing changes during a pause", !log.some((l) => l.ms > quiet), `${log.filter((l) => l.ms > quiet).length} updates in 3 s of silence`);
    check("newest line is visible", Math.abs(-end.goal - (end.lines - 2) * 21) < 1, `scrolled ${-end.goal}px of ${end.lines} lines`);
    await cancel();
  }
  if (["all", "recover"].includes(only)) {
    await take(); await press(); await sleep(300);
    const playing = play("l05-unpunctuated.wav");
    await sleep(8000);
    execFileSync("taskkill", ["/F", "/PID", enginePid()]); const killed = await now();
    await sleep(22000);
    const log = shown(await take()), after = log.filter((l) => l.ms > killed + 500);
    check("words come back after the speech engine is killed", after.length > 5, after.length ? `next update ${after[0].ms - killed} ms after the kill, then ${after.length - 1} more` : "no updates");
    const s = steady(log); check("nothing moves across the restart", s.ok, s.text);
    await cancel();
    spawn("taskkill", ["/F", "/IM", "play_to_device.exe"], { stdio: "ignore" }); await playing;
  }
  if (["all", "states"].includes(only)) {
    await take(); await press(); await sleep(2600);
    const silent = await take();
    check("silent mic is reported", silent.some((l) => l.pill.includes("warning")) || (await js(`document.querySelector(".pill").className`)).includes("warning"), "warning shown");
    await play("corr-01.wav"); await sleep(1500);
    const log = shown(await take());
    check("pill keeps its height", new Set([...silent, ...log].filter((l) => l.pill.includes(" in ")).map((l) => l.pillHeight)).size === 1, `${[...new Set([...silent, ...log].map((l) => l.pillHeight))]} px`);
    check("words replace the warning when sound arrives", log.at(-1)?.pill.includes("listening") && /wednesday/i.test(log.at(-1).stable), log.at(-1)?.stable);
    await js(`document.querySelector(".close").click()`); await sleep(400);
    await play("corr-02.wav"); await sleep(600);
    check("X hides the card for this dictation", !(await js(`document.querySelector(".caption").className.includes(" in")`)), "card stays hidden while speaking");
    await cancel(); await take();
    await press(); await sleep(300); await play("corr-02.wav"); await sleep(1500);
    const next = shown(await take());
    check("next dictation starts with an empty card", next.length > 0 && !next.some((l) => /wednesday/i.test(l.stable + l.tent)) && /friday/i.test(next.at(-1).stable), next.at(-1)?.stable);
    await cancel();
    check("card and pill leave after Esc", !(await js(`document.querySelector(".caption").className.includes(" in")`)), "hidden");
  }
  if (only === "gpu") {
    const status = () => js(`window.__TAURI_INTERNALS__.invoke("get_status").then((s) => s.asr)`);
    check("starts on the GPU", (await status()) === "ready", await status());
    // The driver is gone and the engine with it, while someone dictates.
    writeFileSync(join(engine, "gpu-gone"), "");
    execFileSync("taskkill", ["/F", "/PID", enginePid()]);
    await press(); await sleep(300); const playing = play("l05-unpunctuated.wav");
    const words = await until("words from the processor", async () => (await take()).find((l) => /processor/.test(l.stable + l.tent)), 25000);
    check("the processor takes over during the dictation", !!words && (await status()) === "ready (CPU)", await status());
    await cancel();
    spawn("taskkill", ["/F", "/IM", "play_to_device.exe"], { stdio: "ignore" }); await playing;
    rmSync(join(engine, "gpu-gone")); rmSync(join(engine, "gpu-lost"), { force: true });
    await until("the GPU to be used again", async () => (await status()) === "ready", 90000);
    check("the GPU is used again once it works", true, await status());
  }
  if (only === "restart") {
    // Loading takes a while; restarting or changing a setting meanwhile says nothing about the GPU.
    const status = () => js(`window.__TAURI_INTERNALS__.invoke("get_status").then((s) => s.asr + ", " + s.llm)`);
    const loaded = () => until("both engines", async () => !/starting|stopped/.test(await status()) && status(), 30000);
    for (const dir of [engine, rewriter]) writeFileSync(join(dir, "slow-load"), "");
    for (const [name, meddle] of [
      ["restarted while loading", `window.__TAURI_INTERNALS__.invoke("restart_engines")`],
      ["settings changed while loading", `window.__TAURI_INTERNALS__.invoke("get_settings").then((s) => { s.asr.language = "de"; s.llm.timeout_ms += 100; return window.__TAURI_INTERNALS__.invoke("save_settings", { settings: s }); })`],
    ]) {
      rmSync(join(engine, "gpu-lost"), { force: true });
      await js(`window.__TAURI_INTERNALS__.invoke("restart_engines")`); await sleep(2000);
      await js(meddle); await sleep(1500);
      const s = await loaded(); await sleep(6000);
      check(`${name}: both stay on the GPU`, s === "ready, ready" && (await status()) === s, await status());
    }
  }
  ws.close();
} catch (e) {
  check("run", false, e.stack);
  // Stop the app before the key goes up, so an open recording is not transcribed and pasted.
  app.kill(); await sleep(300);
} finally {
  await key(F20, true).catch(() => {});
  keys.kill(); app.kill();
}
const logs = join(data, "logs");
for (const f of readdirSync(logs).filter((f) => f.startsWith("voxora"))) console.log(readFileSync(join(logs, f), "utf8").split("\n").filter((l) => /live words|WARN|ERROR/.test(l)).slice(-14).join("\n"));
process.exit(failed);
