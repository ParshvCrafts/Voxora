// The user's own API key in the real app, against a stand-in for the provider: saving, testing and removing
// a key, rewrites and dictations online, and the engines on this computer taking over at a limit, with a
// refused key and without a connection.
//   node scripts/e2e-api.mjs <debug port of the running app> [playback name]
// Without a playback name nothing is dictated or pasted: safe while the PC is in use, with a test copy (see
// e2e-live.mjs). With one, e2e.ps1 dictates into its own text box. The app's settings are put back at the end.
import { spawnSync } from "node:child_process";
import { createServer } from "node:http";
import { join } from "node:path";

const [port, playback] = process.argv.slice(2);
const KEY = "placeholder_example_key";
let failed = 0;
const check = (name, ok, detail = "") => { failed += !ok; console.log(`${ok ? "PASS" : "FAIL"} ${name}: ${detail}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

// ── the provider ──
let mode = "ok", seen = [];
const provider = createServer((req, res) => {
  const parts = [];
  req.on("data", (d) => parts.push(d));
  req.on("end", () => {
    const body = Buffer.concat(parts).toString("latin1");
    seen.push({ url: req.url, key: req.headers.authorization, body });
    const send = (status, json, headers = {}) => res.writeHead(status, { "Content-Type": "application/json", ...headers }).end(JSON.stringify(json));
    if (mode === "silent") return;
    if (mode === "gone") return req.socket.destroy();
    if (mode === "limit") return send(429, { error: { code: "rate_limit_exceeded" } }, { "retry-after": "600" });
    if (mode === "key" || req.headers.authorization !== `Bearer ${KEY}`) return send(401, { error: { code: "invalid_api_key" } });
    if (req.url === "/v1/models") return send(200, { data: [{ id: "speech-1" }, { id: "rewrite-1" }] });
    if (req.url === "/v1/audio/transcriptions") return send(200, { text: "um the provider heard this, uh, on Friday." });
    if (req.url === "/v1/chat/completions") {
      const said = JSON.parse(Buffer.from(body, "latin1").toString("utf8")).messages.at(-1).content.replace(/<\/?transcript>/g, "").trim();
      const text = said.replace(/\b(um|uh),? /gi, "").replace(/^./, (c) => c.toUpperCase());
      return send(200, { choices: [{ message: { content: JSON.stringify({ text }) } }] });
    }
    send(404, {});
  });
});
await new Promise((r) => provider.listen(0, "127.0.0.1", r));
const address = `http://127.0.0.1:${provider.address().port}/v1`;

// ── the app ──
const pages = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = pages.find((p) => p.type === "page" && !p.url.includes("overlay")) ?? pages[0];
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
let n = 0;
const waiting = new Map();
ws.onmessage = (m) => { const d = JSON.parse(m.data); waiting.get(d.id)?.(d.result); };
const js = async (expression) => {
  const r = await new Promise((res) => { waiting.set(++n, res); ws.send(JSON.stringify({ id: n, method: "Runtime.evaluate", params: { expression, returnByValue: true, awaitPromise: true } })); });
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.value ?? r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
  return r.result.value;
};
const call = (cmd, args = {}) => js(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`);
const fails = (cmd, args) => call(cmd, args).then(() => null, (e) => e.message);
const status = () => call("get_status");
const until = async (what, f, ms = 15000) => {
  for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) { const v = await f(); if (v) return v; }
  throw new Error(`timed out: ${what}`);
};
const change = async (f) => { const s = await call("get_settings"); f(s); await call("save_settings", { settings: s }); return s; };
const now = () => seen.splice(0).map((r) => r.url.replace("/v1", ""));
/** The app forgets a pause when the key works again. */
const recover = async () => { mode = "ok"; await call("check_api"); now(); };

const before = await call("get_settings");
try {
  // 1. The key.
  await change((s) => (s.cloud = { enabled: true, address, speech_model: "speech-1", rewrite_model: "rewrite-1", fallback: true }));
  // An address in the own network works without a key, and says so in the window.
  check("the window names the server", (await until("connected", status)).api_host === "127.0.0.1", (await status()).api_host);
  check("a wrong key is not saved", /refused/.test(await fails("save_api_key", { address, key: "placeholder_wrong_key" })) && !(await status()).api_key, "refused");
  check("a key for another address is not taken", !!(await fails("save_api_key", { address: "https://example.com/v1", key: KEY })), "refused");
  check("a http address outside the own network is not taken", /https/.test(await fails("save_settings", { settings: { ...(await call("get_settings")), cloud: { ...before.cloud, enabled: true, address: "http://example.com/v1" } } })), "refused");
  check("a good key is saved", /works/.test(await call("save_api_key", { address, key: ` ${KEY} ` })) && (await until("key", async () => (await status()).api_key)), "works");
  const all = JSON.stringify([await call("get_settings"), await status()]);
  check("the window never gets the key back", !all.includes(KEY), "not in settings or status");
  check("test button", /works/.test(await call("check_api")), "works");
  now();

  // 2. Rewrites, on a dictation from the history if there is one.
  const old = (await call("history", { query: "", limit: 50, offset: 0 })).find((d) => /\b(um|uh)\b/i.test(d.raw_text));
  const rewrite = async () => { const t = performance.now(); const text = await call("reprocess", { id: old.id, mode: "clean" }); return { text, ms: Math.round(performance.now() - t), asked: now() }; };
  if (old) {
    let r = await rewrite();
    check("the provider rewrites", r.asked.join() === "/chat/completions" && !/\bum\b/i.test(r.text), `${r.ms} ms: ${r.text}`);
    mode = "limit"; r = await rewrite();
    check("at a limit the text still comes", r.asked.length === 1 && r.text.length > 10, `${r.ms} ms: ${r.text}`);
    const rest = (await status()).api_rest;
    check("the window knows why and until when", rest?.why === "limit" && Math.abs(rest.until - Date.now() - 600000) < 20000, JSON.stringify(rest));
    r = await rewrite();
    check("the provider is left alone meanwhile", r.asked.length === 0 && r.text.length > 10, `${r.ms} ms`);
    await recover(); mode = "silent"; r = await rewrite();
    check("a silent provider costs five seconds, once", r.ms > 4500 && r.ms < 12000 && (await rewrite()).asked.length === 0, `${r.ms} ms: ${r.text}`);
    check("the engine here was not blamed", /^ready/.test((await status()).llm), (await status()).llm);
    await recover();
  } else console.log("SKIP rewrites: no dictation with um or uh in the history");

  // 3. Dictations.
  const dictate = (expect) => {
    const r = spawnSync("powershell", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", join(import.meta.dirname, "e2e.ps1"), "-Only", "once", "-Expect", expect, "-Wait", "40000", "-Out", playback], { encoding: "utf8" });
    return { ok: r.status === 0, asked: null, text: (r.stdout + r.stderr).split(/\r?\n/).filter((l) => /PASS|FAIL|lost|abort/i.test(l)).join(" ") };
  };
  // spawnSync would stop the provider above from answering, so dictate in a thread of its own.
  if (playback) {
    const { Worker } = await import("node:worker_threads");
    const say = async (expect) => {
      const w = new Worker(`const { parentPort } = require("node:worker_threads"); const { spawnSync } = require("node:child_process"); const { join } = require("node:path");
        const dictate = ${dictate.toString().replace("import.meta.dirname", JSON.stringify(import.meta.dirname)).replace("playback", JSON.stringify(playback))};
        parentPort.postMessage(dictate(${JSON.stringify(expect)}));`, { eval: true });
      const r = await new Promise((res, rej) => { w.on("message", res); w.on("error", rej); });
      return { ...r, asked: now() };
    };
    let r = await say("provider heard this");
    check("online: heard and rewritten by the provider", r.ok && r.asked.join() === "/audio/transcriptions,/chat/completions", `${r.asked} ${r.text}`);
    mode = "limit"; r = await say("Friday");
    check("limit reached in the middle: this computer finishes the same recording", r.ok && r.asked.length >= 1 && !/provider/.test(r.text), `${r.asked} ${r.text}`);
    r = await say("Friday");
    check("next dictation: this computer at once", r.ok && r.asked.length === 0, r.text);
    await recover(); mode = "gone"; r = await say("Friday");
    check("no connection: this computer finishes", r.ok && (await status()).api_rest?.why === "offline", r.text);
    await recover(); await change((s) => (s.cloud.fallback = false)); await until("reconnected", async () => (await status()).api_host);
    mode = "key"; r = await say("^$");
    check("without the fallback nothing is pasted, the recording waits", r.ok && (await status()).api_rest?.why === "key", r.text);
    await change((s) => (s.cloud.enabled = false)); mode = "ok"; now(); r = await say("Friday");
    check("switched off: nothing is sent", r.ok && r.asked.length === 0 && (await status()).api_host === null, r.text);
    await change((s) => (s.cloud.enabled = true)); await until("reconnected", async () => (await status()).api_key);
  }

  // 4. Without the key again. An address outside the own network needs one, so then all is done here.
  await change((s) => (s.cloud.fallback = false));
  await until("the local rewrite engine to rest", async () => (await status()).llm === "off");
  check("without the fallback the local rewrite engine is not loaded", true, "off");
  await call("remove_api_key");
  await until("key removed", async () => !(await status()).api_key);
  check("the key can be removed", true, "gone");
  await change((s) => (s.cloud.address = "https://example.com/v1"));
  await until("the local rewrite engine", async () => /^ready/.test((await status()).llm), 90000);
  check("without a key everything is done here again", (await status()).api_host === null, (await status()).llm);
} catch (e) {
  check("run", false, e.stack);
} finally {
  await call("save_settings", { settings: before }).catch((e) => check("settings put back", false, e.message));
  ws.close(); provider.closeAllConnections(); provider.close();
}
process.exit(failed);
