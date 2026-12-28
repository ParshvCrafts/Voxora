// The floating pill. Never takes focus (Win32 WS_EX_NOACTIVATE is set by the Rust side); it only
// renders state pushed from the engine. The dot and bars say "recording", a message says what
// went wrong or changed, and while recording a caption card above the pill shows the words
// heard so far. Those are a preview only: the pasted text comes from the full recording.
import { StrictMode, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { AlertTriangle, Check, Info, Lock, X, XCircle } from "lucide-react";
import { on } from "./lib/api";
import "./lib/desktop";
import "./styles/overlay.css";

type Kind = "starting" | "listening" | "processing" | "done" | "notice" | "warning" | "error" | "hidden";
interface OverlayState {
  kind: Kind;
  message: string | null;
  hands_free: boolean;
  /** The latest dictation; live words belong to one session. */
  session: number;
}
/** `stable` only ever grows; `tentative` (the newest words, with the space before them) may still
    be corrected. */
interface LiveWords {
  session: number;
  stable: string;
  tentative: string;
}

const BARS = 16;
// The macOS overlay never takes clicks (clicking it would steal focus), so no X there.
const CAN_CLOSE = !navigator.userAgent.includes("Mac");

/** Words fill the card from the top left like a page. When they need another line the text moves up
    by exactly one line, and it never moves back down, so the eye does not lose its place. */
function Words({ stable, tentative }: LiveWords) {
  const box = useRef<HTMLDivElement>(null);
  const text = useRef<HTMLDivElement>(null);
  const [offset, setOffset] = useState(0);
  useLayoutEffect(() => {
    const hidden = text.current!.offsetHeight - box.current!.clientHeight;
    setOffset((o) => Math.max(o, hidden));
  }, [stable, tentative]);
  return (
    <div className="lines" ref={box}>
      <div ref={text} style={{ transform: `translateY(${-offset}px)` }}>
        {stable}
        {tentative && <span className="tentative">{tentative}</span>}
      </div>
    </div>
  );
}

const SILENT: LiveWords = { session: 0, stable: "", tentative: "" };

function Pill() {
  const [state, setState] = useState<OverlayState>({ kind: "hidden", message: null, hands_free: false, session: 0 });
  const [levels, setLevels] = useState<number[]>(() => Array(BARS).fill(0));
  const [words, setWords] = useState(SILENT);
  const [closed, setClosed] = useState(0);
  const latest = useRef(0);

  useEffect(() => on<OverlayState>("overlay", (s) => {
    setState(s);
    if (s.kind === "hidden") setWords(SILENT);
  }), []);
  useEffect(() => on<LiveWords>("partial", setWords), []);
  useEffect(() => setLevels(Array(BARS).fill(0)), [state.session]);
  useEffect(() => on<number>("level", (l) => (latest.current = l)), []);

  // Sample the latest level at a steady 30 fps so the bars scroll smoothly.
  useEffect(() => {
    if (state.kind !== "listening") return;
    const t = setInterval(() => setLevels((prev) => [...prev.slice(1), latest.current]), 33);
    return () => clearInterval(t);
  }, [state.kind]);

  const visible = state.kind !== "hidden";
  // The card stays (dimmed) while the text is cleaned up, then leaves with the pill's checkmark.
  const mine = words.session === state.session && (words.stable !== "" || words.tentative !== "");
  const card = mine && closed !== state.session && !state.message && ["starting", "listening", "processing"].includes(state.kind);
  const close = () => {
    setClosed(state.session);
    void invoke("close_preview");
  };
  return (
    <>
      <div className={`caption ${card ? "in" : "out"} ${state.kind === "processing" ? "dim" : ""}`} aria-label="heard so far">
        <Words key={words.session} {...words} />
        {CAN_CLOSE && (
          <button className="close" onClick={close} aria-label="Hide the live words for this dictation" title="Hide for this dictation">
            <X size={13} strokeWidth={2.5} />
          </button>
        )}
      </div>
    <div className={`pill ${visible ? "in" : "out"} ${state.kind}`} role="status" aria-live="polite">
      {/* Same shape before the first sound is in, but grey: a Bluetooth headset can take a second. */}
      {(state.kind === "listening" || state.kind === "starting") && (
        <>
          <span className="rec" />
          {state.hands_free && <Lock size={13} className="lock" aria-label="hands-free" />}
          <span className="bars" aria-hidden>
            {levels.map((l, i) => (
              <span key={i} style={{ height: `${Math.max(3, Math.min(22, 3 + l * 26))}px`, opacity: 0.45 + Math.min(0.55, l) }} />
            ))}
          </span>
        </>
      )}
      {state.kind === "processing" && (
        <span className="thinking" aria-label="processing">
          <span />
          <span />
          <span />
        </span>
      )}
      {state.kind === "done" && <Check size={18} strokeWidth={2.5} className="ok" />}
      {state.kind === "notice" && <Info size={17} className="info" />}
      {state.kind === "warning" && <AlertTriangle size={17} className="warn" />}
      {state.kind === "error" && <XCircle size={17} className="err" />}
      {state.message && <span className="msg">{state.message}</span>}
    </div>
    </>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Pill />
  </StrictMode>,
);
