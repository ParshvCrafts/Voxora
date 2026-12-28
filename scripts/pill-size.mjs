// Does the pill have the room its page was designed for (184 px)? With a larger Windows text size the
// browser enlarges the page, and a window that does not grow with it cuts the pill off.
// Used by .github/workflows/clean-machine.yml after a dictation; same debugging port as clean-pc.mjs.
const pages = await (await fetch("http://127.0.0.1:19444/json")).json();
const ws = new WebSocket(pages.find((p) => p.url.includes("overlay")).webSocketDebuggerUrl);
await new Promise((r) => (ws.onopen = r));
const answer = new Promise((r) => (ws.onmessage = (m) => r(JSON.parse(m.data).result.result.value)));
ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression: "[innerWidth, devicePixelRatio].join()", returnByValue: true } }));
const [width, ratio] = (await answer).split(",").map(Number);
const ok = width >= 183 && ratio > 1.4;
console.log(`${ok ? "PASS" : "FAIL"} pill at text size 150%: ${width} px wide inside, ${ratio} screen pixels each`);
process.exit(ok ? 0 : 1);
