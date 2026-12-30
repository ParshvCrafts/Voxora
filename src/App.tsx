import { createContext, useCallback, useContext, useEffect, useState } from "react";
import { BookOpen, Clock, House, SlidersHorizontal, AppWindow } from "lucide-react";
import { api, IS_MAC, on, type Settings, type Status } from "./lib/api";
import Home from "./pages/Home";
import History from "./pages/History";
import Dictionary from "./pages/Dictionary";
import Apps from "./pages/Apps";
import SettingsPage from "./pages/Settings";
import Setup from "./pages/Setup";
import logo from "../assets/logo.svg";

interface Ctx {
  settings: Settings;
  status: Status;
  /** Apply a change, persist it, roll back and toast on failure. */
  update: (fn: (s: Settings) => void) => void;
  toast: (msg: string, error?: boolean) => void;
}

const AppCtx = createContext<Ctx>(null!);
export const useApp = () => useContext(AppCtx);

const PAGES = [
  { id: "home", label: "Home", icon: House },
  { id: "history", label: "History", icon: Clock },
  { id: "dictionary", label: "Dictionary", icon: BookOpen },
  { id: "apps", label: "Modes & Apps", icon: AppWindow },
  { id: "settings", label: "Settings", icon: SlidersHorizontal },
] as const;
type PageId = (typeof PAGES)[number]["id"];

export default function App() {
  const [settings, setSettings] = useState<Settings | null>(null);
  // Null until the engine answers: showing Home first would mark a fresh install as set up.
  const [status, setStatus] = useState<Status | null>(null);
  const [page, setPage] = useState<PageId>("home");
  const [loadError, setLoadError] = useState<string | null>(null);
  const [toastMsg, setToastMsg] = useState<{ msg: string; error: boolean } | null>(null);

  const toast = useCallback((msg: string, error = false) => {
    setToastMsg({ msg, error });
    setTimeout(() => setToastMsg(null), error ? 5000 : 2200);
  }, []);

  const reload = useCallback(() => {
    api.getSettings().then(setSettings).catch((e) => setLoadError(String(e)));
    api.getStatus().then(setStatus).catch((e) => setLoadError(String(e)));
  }, []);

  useEffect(() => {
    reload();
    const offs = [on<Status>("status", setStatus), on("settings", reload)];
    return () => offs.forEach((f) => f());
  }, [reload]);

  // An answer that gets lost while the window starts would leave it empty until the next start.
  const loading = !settings || !status;
  useEffect(() => {
    if (!loading) return;
    const t = setInterval(reload, 2000);
    return () => clearInterval(t);
  }, [loading, reload]);

  // macOS: the user grants the permission in System Settings; notice it without a restart.
  useEffect(() => {
    if (!status?.permission) return;
    const t = setInterval(() => api.getStatus().then(setStatus).catch(() => {}), 2000);
    return () => clearInterval(t);
  }, [status?.permission]);

  useEffect(() => {
    const t = settings?.theme ?? "system";
    if (t === "system") document.documentElement.removeAttribute("data-theme");
    else document.documentElement.setAttribute("data-theme", t);
  }, [settings?.theme]);

  const needsSetup = !!status?.missing.length;
  // After the first setup, a missing model means the user just picked another one. Offer the
  // download on Home, and keep the other pages open so they can change their mind.
  useEffect(() => {
    if (needsSetup) setPage("home");
  }, [needsSetup]);

  const update = useCallback(
    (fn: (s: Settings) => void) => {
      if (!settings) return;
      const next: Settings = structuredClone(settings);
      fn(next);
      setSettings(next);
      api.saveSettings(next).catch((e) => {
        setSettings(settings);
        toast(String(e), true);
      });
    },
    [settings, toast],
  );

  if (loading)
    return loadError ? (
      <div className="empty" role="alert">
        Voxora could not start. {loadError}
      </div>
    ) : null;

  return (
    <AppCtx.Provider value={{ settings, status, update, toast }}>
      <div className="shell">
        <nav className="side" aria-label="Sections">
          <div className="brand">
            <img src={logo} alt="" />
            <b>Voxora</b>
          </div>
          {PAGES.map((p) => (
            <button
              key={p.id}
              className={`nav ${page === p.id ? "active" : ""}`}
              aria-label={p.label}
              aria-current={page === p.id ? "page" : undefined}
              onClick={() => setPage(p.id)}
            >
              <p.icon size={18} strokeWidth={1.75} />
              <span>{p.label}</span>
            </button>
          ))}
          <div className="side-foot">
            {status.api_host ? (
              <>
                Uses your API key at
                <br />
                {status.api_host}
              </>
            ) : (
              <>
                Runs on this {IS_MAC ? "Mac" : "PC"}.
                <br />
                No account, no cloud.
              </>
            )}
          </div>
        </nav>
        <main className="main">
          {needsSetup && (!settings.onboarded || page === "home") ? (
            <Setup onDone={reload} />
          ) : page === "home" ? (
            <Home go={(p) => setPage(p as PageId)} />
          ) : page === "history" ? (
            <History />
          ) : page === "dictionary" ? (
            <Dictionary />
          ) : page === "apps" ? (
            <Apps />
          ) : (
            <SettingsPage />
          )}
        </main>
      </div>
      {toastMsg && (
        <div className={`toast ${toastMsg.error ? "err" : ""}`} role="status">
          {toastMsg.msg}
        </div>
      )}
    </AppCtx.Provider>
  );
}
