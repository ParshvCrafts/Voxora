import { useEffect, useState } from "react";
import { Pause, Play } from "lucide-react";
import { useApp } from "../App";
import { DictationBody } from "../components/DictationBody";
import { EngineStatus, Item, Keys, Section } from "../components/ui";
import { api, IS_MAC, keyLabel, MOD, MODES, modeLabel, on, type Dictation, type Stats } from "../lib/api";

const fmtMs = (v: number | null) => (v == null ? "Not yet" : v >= 1000 ? `${(v / 1000).toFixed(2)} s` : `${v} ms`);

export default function Home({ go }: { go: (page: string) => void }) {
  const { settings, status, update, toast } = useApp();
  const [stats, setStats] = useState<Stats | null>(null);
  const [recent, setRecent] = useState<Dictation[]>([]);
  const key = keyLabel(settings.hotkey.dictation_key);

  useEffect(() => {
    const load = () => {
      api.stats().then(setStats);
      api.history("", 3).then(setRecent);
    };
    load();
    return on("history", load);
  }, []);

  useEffect(() => {
    if (!settings.onboarded) update((s) => (s.onboarded = true));
  }, [settings.onboarded, update]);

  const speechDown = status.asr.startsWith("error");
  const engineError = [status.asr, status.llm].find((s) => s.startsWith("error"))?.replace(/^error: | Log tail:$/g, "");

  const togglePause = () =>
    api
      .setPaused(!status.paused)
      .then(() => api.getStatus())
      .then((s) => toast(s.paused ? "Paused. The key does nothing until you resume." : "Listening for the key again"));

  return (
    <div className="page">
      {status.permission && (
        <div className="group pad" role="alert" style={{ display: "flex", gap: 20, alignItems: "center" }}>
          <div style={{ flex: 1 }}>
            <div style={{ fontWeight: 600, marginBottom: 4 }}>One permission to go</div>
            <div className="muted">{status.permission}</div>
          </div>
          <button className="btn primary" onClick={() => api.requestPermission()}>
            Open System Settings
          </button>
        </div>
      )}
      {engineError && (
        <div className="group pad" role="alert" style={{ display: "flex", gap: 20, alignItems: "center" }}>
          <div style={{ flex: 1, minWidth: 0 }}>
            <div style={{ fontWeight: 600, marginBottom: 4 }}>
              {speechDown ? "Speech recognition did not start" : "The AI rewrite did not start"}
            </div>
            <div className="muted" style={{ overflowWrap: "anywhere" }}>
              {speechDown ? "Dictation will not work until it does." : "Dictation still works, with the rule-based cleanup."}{" "}
              Restart the engines. If that does not help, the logs say why. ({engineError})
            </div>
          </div>
          <button className="btn" onClick={() => api.openFolder("logs")}>
            Logs
          </button>
          <button className="btn primary" onClick={() => api.restartEngines()}>
            Restart
          </button>
        </div>
      )}
      {status.history_problem && (
        <div className="note-box err" role="alert">
          Voxora cannot open your history, so new dictations are kept only until it quits. The file is still in the data folder. Restart
          Voxora; if this stays, report it in Settings. ({status.history_problem})
        </div>
      )}
      {status.update && (
        <div className="group pad" role="status" style={{ display: "flex", gap: 20, alignItems: "center" }}>
          <div style={{ flex: 1 }}>
            <div style={{ fontWeight: 600, marginBottom: 4 }}>Voxora {status.update} is out</div>
            <div className="muted">Install it over this version. Your history, settings and models stay.</div>
          </div>
          <button className="btn primary" onClick={() => api.openLink("update")}>
            See what is new
          </button>
        </div>
      )}
      {status.old_version && (
        <div className="group pad" role="status" style={{ display: "flex", gap: 20, alignItems: "center" }}>
          <div style={{ flex: 1 }}>
            <div style={{ fontWeight: 600, marginBottom: 4 }}>You have two versions of Voxora</div>
            <div className="muted">
              This one is from the Microsoft Store and has your history. Uninstall the older one. Its copy of your history stays in{" "}
              <code>%LOCALAPPDATA%\Voxora</code>; delete that folder when you no longer need it.
            </div>
          </div>
          <button className="btn" onClick={() => api.openLink("apps")}>
            Installed apps
          </button>
        </div>
      )}
      <div className="group hero">
        <div>
          <h1>{status.paused ? "Voxora is paused." : `Hold ${key} and speak.`}</h1>
          <p>
            Let go, and clean text appears wherever your cursor is. Tap the key once to keep listening hands-free.
            {!stats?.count && (
              <>
                {" "}
                No {key} key?{" "}
                <a href="#" onClick={() => go("settings")}>
                  Choose another
                </a>
                .
              </>
            )}
          </p>
          <div className="status-line">
            <EngineStatus label="Speech" value={status.asr} />
            <EngineStatus label="Rewrite" value={status.llm} />
            {status.gpu && <span>{status.gpu}</span>}
          </div>
        </div>
        <div style={{ display: "flex", flexDirection: "column", alignItems: "center", gap: 16 }}>
          <div className="keycap" aria-hidden>
            {key}
          </div>
          <button className="btn plain" onClick={togglePause}>
            {status.paused ? <Play size={15} /> : <Pause size={15} />}
            {status.paused ? "Resume" : "Pause"}
          </button>
        </div>
      </div>

      <div className="group stats">
        {(
          [
            ["Dictations", (stats?.count ?? 0).toLocaleString()],
            ["Words", (stats?.words_total ?? 0).toLocaleString()],
            ["Typical speed", fmtMs(stats?.p50_total_ms ?? null)],
            ["Slowest 5%", fmtMs(stats?.p95_total_ms ?? null)],
          ] as const
        ).map(([lbl, num]) => (
          <div className="stat" key={lbl}>
            <div className="num">{num}</div>
            <div className="lbl">{lbl}</div>
          </div>
        ))}
      </div>

      <Section
        title="Mode"
        aside={<Keys keys={[MOD.ctrl, MOD.alt, settings.hotkey.cycle_mode_key]} />}
        footer={
          <>
            {MODES.find((m) => m.id === settings.mode)?.blurb}{" "}
            {settings.auto_context && (
              <>
                Code editors, terminals and email switch modes on their own.{" "}
                <a href="#" onClick={() => go("apps")}>
                  Edit app rules
                </a>
              </>
            )}
          </>
        }
        pad
      >
        <div className="seg" role="radiogroup" aria-label="Default mode">
          {MODES.map((m) => (
            <button
              key={m.id}
              role="radio"
              aria-checked={settings.mode === m.id}
              className={settings.mode === m.id ? "on" : ""}
              onClick={() => update((s) => (s.mode = m.id))}
            >
              {m.label}
            </button>
          ))}
        </div>
      </Section>

      <Section title="Try it">
        <div style={{ padding: 16 }}>
          <textarea
            className="input"
            placeholder={`Click here, hold ${key}, and say: "um, so the meeting is Tuesday at 2, actually no, Wednesday at 4."`}
          />
        </div>
      </Section>

      <Section title="Shortcuts">
        <Item name="Dictate">
          <span className="muted">Hold</span> <Keys keys={[key]} />
        </Item>
        <Item name="Hands-free" help="Stops by itself when you pause, or tap again.">
          <span className="muted">Tap</span> <Keys keys={[key]} />
        </Item>
        <Item name="Cancel while listening">
          <Keys keys={["Esc"]} />
        </Item>
        <Item name="Paste the last dictation again" help="For apps that missed the paste.">
          <Keys keys={[MOD.ctrl, MOD.alt, settings.hotkey.repaste_key]} />
        </Item>
        <Item name="Paste your exact words" help="The last dictation as you said it, before any cleanup.">
          <Keys keys={[MOD.ctrl, MOD.alt, settings.hotkey.exact_key]} />
        </Item>
        <Item name="Undo an insertion" help="Works in the app you dictated into.">
          <Keys keys={[IS_MAC ? "Command" : "Ctrl", "Z"]} />
        </Item>
      </Section>

      <Section
        title="Recent"
        aside={
          recent.length > 0 && (
            <a href="#" onClick={() => go("history")}>
              Show all
            </a>
          )
        }
      >
        {recent.length === 0 ? (
          <div className="empty">Your dictations will show up here. They stay on this {IS_MAC ? "Mac" : "PC"}.</div>
        ) : (
          recent.map((d) => (
            <div className="entry" key={d.id}>
              <div className="meta">
                <span className="tag">{modeLabel(d.mode)}</span>
                {d.app_exe && <span>{d.app_exe}</span>}
                <span>{new Date(d.created_ms).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}</span>
                {d.total_ms != null && <span>{fmtMs(d.total_ms)}</span>}
              </div>
              <DictationBody d={d} />
            </div>
          ))
        )}
      </Section>
    </div>
  );
}
