import { useState, type ReactNode } from "react";
import { Copy } from "lucide-react";
import { useApp } from "../App";
import { api, bothVersions, type Dictation } from "../lib/api";

/** A dictation's text with its Final / Exact words switch and copy buttons. */
export function DictationBody({ d, notes, children }: { d: Dictation; notes?: ReactNode; children?: ReactNode }) {
  const { toast } = useApp();
  const [exact, setExact] = useState(false);
  const final = d.final_text ?? d.raw_text;
  const differs = final !== d.raw_text;
  const showExact = exact && differs;
  const text = showExact ? d.raw_text : final;
  const copy = (t: string, done: string) =>
    api
      .copyText(t)
      .then(() => toast(done))
      .catch((e) => toast(String(e), true));

  return (
    <>
      {differs && (
        <div className="seg small" role="radiogroup" aria-label="Version">
          <button role="radio" aria-checked={!showExact} className={showExact ? "" : "on"} onClick={() => setExact(false)}>
            Final
          </button>
          <button
            role="radio"
            aria-checked={showExact}
            className={showExact ? "on" : ""}
            title="What the speech recognizer heard, before any cleanup"
            onClick={() => setExact(true)}
          >
            Exact words
          </button>
        </div>
      )}
      <div className="text">{text}</div>
      {notes}
      <div className="actions">
        <button className="btn plain" onClick={() => copy(text, showExact ? "Exact words copied" : "Copied")}>
          <Copy size={15} /> Copy
        </button>
        {differs && (
          <button
            className="btn plain"
            title="The final text and your exact words, labelled, for an AI assistant"
            onClick={() => copy(bothVersions(d), "Both versions copied")}
          >
            Copy both
          </button>
        )}
        {children}
      </div>
    </>
  );
}
