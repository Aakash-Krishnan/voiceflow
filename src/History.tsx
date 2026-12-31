import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { api, type Entry, type Offer, type Settings } from "./api";
import { drafts } from "./drafts";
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
    // Keep the pages the user has opened when the list changes, and the entries being edited: a new dictation pushes
    // the last one off its page.
    const edited = () => Math.min(...drafts.keys());
    while (page.length === PAGE && (found.length < shown.current || found[found.length - 1].id > edited())) {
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

  const change = (id: number, text: string) =>
    setResult((old) => old && { ...old, entries: old.entries.map((e) => (e.id === id ? { ...e, text } : e)) });

  const remove = (id: number) => {
    drafts.delete(id);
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
            <Row entry={entry} onSaved={(text) => change(entry.id, text)} onDeleted={() => remove(entry.id)} />
          </div>
        );
      })}
      {more && <Button onClick={loadMore}>Show more</Button>}
    </Page>
  );
}

type RowProps = { entry: Entry; onSaved: (text: string) => void; onDeleted: () => void };

function Row({ entry, onSaved, onDeleted }: RowProps) {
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

  /** The text being edited, or null. */
  const [draft, setDraft] = useState(() => drafts.get(entry.id) ?? null);
  const [saving, setSaving] = useState(false);
  const [offers, setOffers] = useState<Offer[]>([]);
  /** Where the keyboard goes next: set by what the user just did, so that a row that comes back doesn't take it. */
  const focus = useRef<"text" | "edit" | null>(null);
  const edit = (text: string | null) => {
    if (text === null) drafts.delete(entry.id);
    else drafts.set(entry.id, text);
    setDraft(text);
  };
  const startEditing = () => {
    focus.current = "text";
    setOffers([]);
    edit(entry.text);
  };
  const cancel = () => {
    focus.current = "edit";
    edit(null);
  };
  const empty = !draft?.trim();
  const save = async () => {
    if (draft === null || empty || saving) return;
    setSaving(true);
    await run(async () => {
      const found = await api.editHistory(entry.id, draft);
      onSaved(draft.trim());
      setOffers(found);
      cancel();
    });
    setSaving(false);
  };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return; // Esc and Enter belong to the input method
    if (e.key === "Escape" && !saving) cancel();
    else if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) void save();
    else return;
    e.preventDefault();
  };
  const answer = (offer: Offer) => {
    focus.current = "edit"; // the buttons that had the keyboard go away
    setOffers((old) => old.filter((o) => o !== offer));
  };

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
    setOffers([]);
    await run(() => api.retry(entry.id), "Transcribed again");
    setBusy(false);
  };

  return (
    <article className={card}>
      {draft === null ? (
        <p className="whitespace-pre-wrap wrap-anywhere">{entry.text}</p>
      ) : (
        <textarea
          className={`${field} field-sizing-content max-h-80 min-h-20 w-full resize-y`}
          aria-label="Text of this dictation"
          rows={3}
          value={draft}
          readOnly={saving}
          onChange={(e) => edit(e.target.value)}
          onKeyDown={onKeyDown}
          ref={(box) => {
            if (!box || focus.current !== "text") return;
            focus.current = null;
            box.focus();
            box.setSelectionRange(box.value.length, box.value.length);
          }}
        />
      )}
      <footer className="mt-2.5 flex items-center justify-between text-[13px]">
        <span className="text-muted">
          {new Date(entry.created).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })} · {clock(entry.seconds)}
        </span>
        {draft === null ? (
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
            <Button
              small
              disabled={busy}
              onClick={startEditing}
              ref={(button) => {
                if (!button || focus.current !== "edit") return;
                focus.current = null;
                button.focus();
              }}
            >
              Edit
            </Button>
            <Button small onClick={async () => (await run(() => api.deleteHistory(entry.id))) && onDeleted()}>
              Delete
            </Button>
          </span>
        ) : (
          <span className={actions}>
            <Button small disabled={saving} onClick={cancel}>
              Cancel
            </Button>
            <Button small variant="primary" disabled={empty || saving} onClick={save}>
              {saving ? "Saving…" : "Save"}
            </Button>
          </span>
        )}
      </footer>
      <div aria-live="polite">
        {draft === null && offers.map((offer) => <Suggestion key={offer.heard} offer={offer} onAnswered={() => answer(offer)} />)}
      </div>
    </article>
  );
}

function Suggestion({ offer, onAnswered }: { offer: Offer; onAnswered: () => void }) {
  const run = useRun();
  const [adding, setAdding] = useState(false);
  const add = async () => {
    setAdding(true);
    if (await run(() => api.saveWord({ id: 0, ...offer }), "Added to your dictionary")) onAnswered();
    else setAdding(false);
  };
  return (
    <div className="mt-2.5 flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5 border-t border-line pt-2.5 text-[13px]">
      <span className="min-w-0 wrap-anywhere">
        Always write “{offer.word}” instead of “{offer.heard}”?
      </span>
      <span className={actions}>
        <Button small onClick={onAnswered}>
          No thanks
        </Button>
        <Button small variant="primary" disabled={adding} onClick={add}>
          Add to dictionary
        </Button>
      </span>
    </div>
  );
}
