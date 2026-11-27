// The floating pill. Never takes focus (Win32 WS_EX_NOACTIVATE is set by the Rust side); it only
// renders state pushed from the engine. The dot and bars say "recording", a message says what
// went wrong or changed (D16), and while recording a caption card above the pill shows the words
// heard so far (D19). Those are a preview only: the pasted text comes from the full recording.
import { StrictMode, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { invoke } from "@tauri-apps/api/core";
import { AlertTriangle, Check, Info, Lock, X, XCircle } from "lucide-react";
import { on } from "./lib/api";
import "./styles/overlay.css";

type Kind = "listening" | "processing" | "done" | "notice" | "warning" | "error" | "hidden";
interface OverlayState {
  kind: Kind;
  message: string | null;
  hands_free: boolean;
}

const BARS = 16;
// The macOS overlay never takes clicks (clicking it would steal focus), so no X there.
const CAN_CLOSE = !navigator.userAgent.includes("Mac");

function Pill() {
  const [state, setState] = useState<OverlayState>({ kind: "hidden", message: null, hands_free: false });
  const [levels, setLevels] = useState<number[]>(() => Array(BARS).fill(0));
  const [partial, setPartial] = useState("");
  const [closed, setClosed] = useState(false);
  const latest = useRef(0);

  useEffect(() => on<OverlayState>("overlay", (s) => {
    setState(s);
    if (s.kind === "listening" && !s.hands_free) {
      setLevels(Array(BARS).fill(0));
      setPartial("");
      setClosed(false);
    }
  }), []);
  useEffect(() => on<string>("partial", setPartial), []);
  useEffect(() => on<number>("level", (l) => (latest.current = l)), []);

  // Sample the latest level at a steady 30 fps so the bars scroll smoothly.
  useEffect(() => {
    if (state.kind !== "listening") return;
    const t = setInterval(() => setLevels((prev) => [...prev.slice(1), latest.current]), 33);
    return () => clearInterval(t);
  }, [state.kind]);

  const visible = state.kind !== "hidden";
  // The card stays (dimmed) while the text is cleaned up, then leaves with the pill's checkmark.
  const card = partial !== "" && !closed && !state.message && (state.kind === "listening" || state.kind === "processing");
  const close = () => {
    setClosed(true);
    void invoke("close_preview");
  };
  return (
    <>
      <div className={`caption ${card ? "in" : "out"} ${state.kind === "processing" ? "dim" : ""}`} aria-label="heard so far">
        {/* At most two lines: the newest words sit at the bottom, older lines scroll out of the top. */}
        <div className="tail">
          <div>{partial}</div>
        </div>
        {CAN_CLOSE && (
          <button className="close" onClick={close} aria-label="Hide the live words for this dictation" title="Hide for this dictation">
            <X size={13} strokeWidth={2.5} />
          </button>
        )}
      </div>
    <div className={`pill ${visible ? "in" : "out"} ${state.kind}`} role="status" aria-live="polite">
      {state.kind === "listening" && (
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
