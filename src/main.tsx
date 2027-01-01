import { listen } from "@tauri-apps/api/event";
import { StrictMode, useCallback, useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { api, type Settings } from "./api";
import { useModels } from "./downloads";
import { History } from "./History";
import { Dictionary, Snippets } from "./Lists";
import { Scratchpad } from "./Scratchpad";
import { SettingsPage } from "./SettingsPage";
import { Statistics } from "./Statistics";
import { Notices, useRun } from "./ui";
import "./style.css";

const TABS = ["History", "Scratchpad", "Dictionary", "Snippets", "Statistics", "Settings"] as const;

function App() {
  const run = useRun();
  const [tab, setTab] = useState<(typeof TABS)[number]>("History");
  const [settings, setSettings] = useState<Settings | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  /** The settings as last saved, for changes made before the screen has updated. */
  const saved = useRef<Settings | null>(null);
  const saving = useRef(Promise.resolve(true));
  const models = useModels();

  useEffect(() => {
    void run(async () => {
      saved.current = await api.settings();
      setSettings(saved.current);
      setProblem(await api.startupProblem());
    }).then((ok) => setFailed(!ok));
  }, [run]);

  // The pill changes the language, and so does a download that has finished.
  useEffect(() => {
    const unlisten = listen<Settings>("settings", ({ payload }) => {
      saved.current = payload;
      setSettings(payload);
    });
    return () => void unlisten.then((stop) => stop());
  }, []);

  // One save at a time, each on top of the last.
  const save = useCallback(
    (change: Partial<Settings>) => {
      saving.current = saving.current.then(() =>
        run(async () => {
          if (!saved.current) return;
          const next = { ...saved.current, ...change };
          await api.saveSettings(next);
          // Read back before the next save: the "settings" event may not have arrived yet.
          saved.current = await api.settings();
          setSettings(saved.current);
          setProblem(await api.startupProblem());
        }),
      );
      return saving.current;
    },
    [run],
  );

  if (!settings) return <p className="p-8 text-muted">{failed ? "VoiceFlow couldn't load. Quit it from the tray and open it again." : "Loading…"}</p>;
  return (
    <div className="grid h-screen grid-cols-[180px_1fr]">
      <nav aria-label="Main" className="flex flex-col gap-1 border-r border-line px-3 py-5">
        <strong className="px-3 pb-3.5 text-[17px]">VoiceFlow</strong>
        {TABS.map((t) => (
          <button
            key={t}
            type="button"
            className="cursor-pointer rounded-lg border border-transparent px-3 py-1.5 text-left hover:border-accent aria-[current=page]:border-line aria-[current=page]:bg-panel aria-[current=page]:font-semibold"
            aria-current={t === tab ? "page" : undefined}
            onClick={() => setTab(t)}
          >
            {t}
          </button>
        ))}
        <small className="mt-auto px-3 text-xs text-muted">Runs on this computer</small>
      </nav>
      <main className="overflow-y-auto px-8 py-7">
        {problem && (
          <div className="mx-auto mb-5 max-w-[720px] rounded-xl border border-bad bg-panel px-4 py-3.5" role="alert">
            {problem}
          </div>
        )}
        {tab === "History" && <History settings={settings} />}
        {tab === "Scratchpad" && <Scratchpad />}
        {tab === "Dictionary" && <Dictionary />}
        {tab === "Snippets" && <Snippets />}
        {tab === "Statistics" && <Statistics />}
        {tab === "Settings" && <SettingsPage settings={settings} onChange={save} models={models} />}
      </main>
    </div>
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Notices>
      <App />
    </Notices>
  </StrictMode>,
);
