import { useEffect, useState } from "react";
import { ExternalLink } from "lucide-react";
import { useApp } from "../App";
import { api } from "../lib/api";
import { Item, Section, Toggle } from "./ui";

const PROVIDERS = [
  {
    id: "groq-keys",
    label: "Groq (free plan available)",
    address: "https://api.groq.com/openai/v1",
    speech_model: "whisper-large-v3-turbo",
    rewrite_model: "openai/gpt-oss-20b",
  },
  {
    id: "openai-keys",
    label: "OpenAI",
    address: "https://api.openai.com/v1",
    speech_model: "gpt-transcribe",
    rewrite_model: "gpt-6-luna",
  },
] as const;

const WHY = {
  key: "The key was refused",
  limit: "The limit of your key is reached",
  offline: "There was no connection",
  slow: "The provider took too long",
  server: "The provider had a problem",
  request: "The provider did not accept the request. Check the model names",
};

const hostOf = (address: string) => {
  try {
    return new URL(address).hostname;
  } catch {
    return "";
  }
};

/** Speech and rewriting with the user's own key at an online provider. Off by default. */
export default function OwnKey() {
  const { settings, status, update, toast } = useApp();
  const c = settings.cloud;
  const known = PROVIDERS.find((p) => p.address === c.address);
  const [other, setOther] = useState(!known);
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const provider = other ? undefined : known;
  const host = hostOf(c.address) || "the provider";
  // What leaves the computer, exactly.
  const speech = !!c.speech_model;
  const rewrite = !!c.rewrite_model && settings.llm.enabled;
  const sent = speech && rewrite ? "Your recordings and their text" : speech ? "Your recordings" : "The text of your dictations";
  const explain = !c.enabled
    ? "For computers without a fast graphics card. Off: everything stays on this computer."
    : !speech && !rewrite
      ? "Nothing is sent: both models below are on this computer."
      : status.api_host
        ? `${sent} and your dictionary words go to ${host}. The words shown while you speak are still recognized on this computer.`
        : `Nothing is sent until you save a key. Then ${sent[0].toLowerCase()}${sent.slice(1)} and your dictionary words go to ${host}.`;

  // The time in the note below passes while the page is open.
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), 5000);
    return () => clearInterval(t);
  }, []);
  const rest = status.api_rest && status.api_rest.until > now ? status.api_rest : null;

  const run = async (work: () => Promise<string>, done?: () => void) => {
    setBusy(true);
    try {
      toast(await work());
      done?.();
    } catch (e) {
      toast(String(e), true);
    } finally {
      setBusy(false);
    }
  };

  const choose = (id: string) => {
    const p = PROVIDERS.find((x) => x.id === id);
    setOther(!p);
    setKey("");
    if (p) update((s) => Object.assign(s.cloud, { address: p.address, speech_model: p.speech_model, rewrite_model: p.rewrite_model }));
  };

  const text = (name: "address" | "speech_model" | "rewrite_model", label: string) => (
    <input
      key={c[name]}
      className="input mono"
      aria-label={label}
      defaultValue={c[name]}
      placeholder={name === "address" ? "https://" : "On this computer"}
      spellCheck={false}
      onBlur={(e) => {
        const v = e.target.value.trim();
        if (v === c[name]) return;
        update((s) => {
          s.cloud[name] = v;
          // Another service does not have this provider's models. Empty: on this computer, until the user names some.
          if (name === "address" && PROVIDERS.some((p) => p.speech_model === c.speech_model && p.rewrite_model === c.rewrite_model))
            s.cloud.speech_model = s.cloud.rewrite_model = "";
        });
      }}
      style={{ width: 260 }}
    />
  );

  return (
    <Section title="Your own API key">
      <Item name="Use an online provider" help={explain}>
        <Toggle label="Use an online provider" checked={c.enabled} onChange={(v) => update((s) => (s.cloud.enabled = v))} />
      </Item>
      {c.enabled && (
        <>
          <Item name="Provider" help={other ? "Any service with an OpenAI-compatible API." : undefined}>
            {provider && !status.api_key && (
              <button className="btn" onClick={() => api.openLink(provider.id)}>
                <ExternalLink size={15} /> Get a key
              </button>
            )}
            <select className="input" aria-label="Provider" value={provider?.id ?? "other"} onChange={(e) => choose(e.target.value)}>
              {PROVIDERS.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
              <option value="other">Other address</option>
            </select>
          </Item>
          {other && (
            <Item name="Address" help="Most addresses end in /v1">
              {text("address", "Provider address")}
            </Item>
          )}
          <Item
            name="API key"
            help={
              status.api_key
                ? "Saved in the password store of your system. Voxora sends it only to this provider."
                : "Kept in the password store of your system, never in a file."
            }
          >
            {status.api_key ? (
              <>
                <button className="btn" disabled={busy} onClick={() => run(api.checkApi)}>
                  Test
                </button>
                <button className="btn" disabled={busy} onClick={() => run(() => api.removeApiKey().then(() => "The key is removed."))}>
                  Remove
                </button>
              </>
            ) : (
              <form
                style={{ display: "flex", gap: 8 }}
                onSubmit={(e) => {
                  e.preventDefault();
                  if (key.trim()) run(() => api.saveApiKey(c.address, key), () => setKey(""));
                }}
              >
                <input
                  className="input mono"
                  type="password"
                  aria-label="API key"
                  placeholder="Paste your key"
                  autoComplete="off"
                  value={key}
                  onChange={(e) => setKey(e.target.value)}
                  style={{ width: 200 }}
                />
                <button className="btn primary" disabled={busy || !key.trim()}>
                  {busy ? "Checking" : "Save"}
                </button>
              </form>
            )}
          </Item>
          <Item name="Speech model" help="Leave empty to recognize speech on this computer.">
            {text("speech_model", "Online speech model")}
          </Item>
          <Item name="Rewrite model" help={settings.llm.enabled ? "Leave empty to rewrite on this computer." : "Not used while AI rewrite is off."}>
            {text("rewrite_model", "Online rewrite model")}
          </Item>
          <Item
            name="Finish on this computer if the provider fails"
            help={
              c.fallback
                ? "At a limit or without internet, the built-in engines take over the same recording. Nothing is cut off."
                : "Off: a failed recording waits for Retry in the tray menu, and a failed rewrite gets the rule-based cleanup only."
            }
          >
            <Toggle
              label="Finish on this computer if the provider fails"
              checked={c.fallback}
              onChange={(v) => update((s) => (s.cloud.fallback = v))}
            />
          </Item>
          {rest && (
            <Item
              name={<span role="status">{WHY[rest.why]}.</span>}
              help={`${c.fallback ? "This computer does the work until then. " : ""}Next try at ${new Date(rest.until).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}, or now with Test.`}
            />
          )}
        </>
      )}
    </Section>
  );
}
