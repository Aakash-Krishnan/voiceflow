import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { api, type Entry, type Settings } from "./api";
import { clock, dayLabel, modifiersOnly } from "./format";
import { actions, Button, card, Empty, field, Keys, Page, useRun } from "./ui";

const PAGE = 50;

export function History({ settings }: { settings: Settings }) {
  const [query, setQuery] = useState("");
  /** The entries and the search they answer. */
  const [result, setResult] = useState<{ query: string; entries: Entry[] } | null>(null);
  const [more, setMore] = useState(false);
  const [failed, setFailed] = useState(false);
  const latest = useRef(0);
  const shown = useRef(0);
  const run = useRun();
  const entries = result?.entries;

  const load = useCallback(async () => {
    const turn = ++latest.current;
    let page = await api.history(query);
    let found = page;
    // Keep the pages the user has opened when the list changes.
    while (page.length === PAGE && found.length < shown.current) {
      page = await api.history(query, found.at(-1)?.id);
      found = [...found, ...page];
    }
    if (turn !== latest.current) return; // a newer search has started
    shown.current = found.length;
    setResult({ query, entries: found });
    setMore(page.length === PAGE);
  }, [query]);

  useEffect(() => {
    const reload = () => void run(load).then((ok) => setFailed(!ok));
    const timer = setTimeout(reload, query ? 150 : 0);
    const unlisten = listen("history", reload);
    return () => {
      clearTimeout(timer);
      void unlisten.then((stop) => stop());
    };
  }, [load, query, run]);

  const loadMore = () =>
    run(async () => {
      const turn = latest.current;
      const found = await api.history(query, entries?.at(-1)?.id);
      if (turn !== latest.current) return;
      shown.current += found.length;
      setResult((old) => old && { ...old, entries: [...old.entries, ...found] });
      setMore(found.length === PAGE);
    });

  const remove = (id: number) => {
    shown.current -= 1;
    setResult((old) => old && { ...old, entries: old.entries.filter((e) => e.id !== id) });
  };

  return (
    <Page
      title="History"
      note={
        <>
          Hold <Keys shortcut={settings.hold_shortcut} /> and speak
          {modifiersOnly(settings.hold_shortcut) && ", tap it twice to talk hands-free"}, or press <Keys shortcut={settings.toggle_shortcut} /> to start and stop.
        </>
      }
      action={
        <Button variant="primary" onClick={() => run(() => api.dictate("toggle"))}>
          Dictate
        </Button>
      }
    >
      <input
        type="search"
        className={field}
        placeholder="Search your dictations"
        aria-label="Search your dictations"
        value={query}
        onChange={(e) => {
          shown.current = 0;
          setQuery(e.target.value);
        }}
      />
      {failed && <Empty title="Couldn't load your dictations">Open this screen again to retry.</Empty>}
      {!failed && !result && <p className="text-muted">Loading…</p>}
      {entries?.length === 0 &&
        (result?.query ? (
          <Empty title="Nothing found">No dictation contains “{result.query}”.</Empty>
        ) : (
          <Empty title="No dictations yet">Click into any text box, hold the shortcut and say something.</Empty>
        ))}
      {entries?.map((entry, i) => {
        const day = dayLabel(entry.created);
        const first = i === 0 || dayLabel(entries[i - 1].created) !== day;
        return (
          <div key={entry.id}>
            {first && <h2 className="my-2 text-[13px] font-bold text-muted">{day}</h2>}
            <Row entry={entry} onDeleted={() => remove(entry.id)} />
          </div>
        );
      })}
      {more && <Button onClick={loadMore}>Show more</Button>}
    </Page>
  );
}

function Row({ entry, onDeleted }: { entry: Entry; onDeleted: () => void }) {
  const run = useRun();
  const [busy, setBusy] = useState(false);
  const player = useRef<{ audio: HTMLAudioElement; url: string } | null>(null);
  const [playing, setPlaying] = useState(false);

  const stop = useCallback(() => {
    if (player.current) {
      player.current.audio.pause();
      URL.revokeObjectURL(player.current.url);
      player.current = null;
    }
    setPlaying(false);
  }, []);
  useEffect(() => stop, [stop]);

  const play = () =>
    run(async () => {
      const url = URL.createObjectURL(new Blob([await api.recording(entry.id)], { type: "audio/wav" }));
      const audio = new Audio(url);
      audio.onended = stop;
      stop(); // a second click may have arrived while the recording loaded
      player.current = { audio, url };
      setPlaying(true);
      await audio.play();
    });

  const retry = async () => {
    setBusy(true);
    await run(() => api.retry(entry.id), "Transcribed again");
    setBusy(false);
  };

  return (
    <article className={card}>
      <p className="whitespace-pre-wrap wrap-anywhere">{entry.text}</p>
      <footer className="mt-2.5 flex items-center justify-between text-[13px]">
        <span className="text-muted">
          {new Date(entry.created).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })} · {clock(entry.seconds)}
        </span>
        <span className={actions}>
          <Button small onClick={() => run(() => api.copy(entry.text), "Copied")}>
            Copy
          </Button>
          {entry.has_audio && (
            <Button small onClick={playing ? stop : play}>
              {playing ? "Stop" : "Play"}
            </Button>
          )}
          {entry.has_audio && (
            <Button small disabled={busy} onClick={retry}>
              {busy ? "Working…" : "Retry"}
            </Button>
          )}
          <Button small onClick={async () => (await run(() => api.deleteHistory(entry.id))) && onDeleted()}>
            Delete
          </Button>
        </span>
      </footer>
    </article>
  );
}
