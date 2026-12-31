import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api } from "./api";
import { noteTitle, shortDate } from "./format";
import { add, edit, flush, leave, load, remove, select, snapshot, subscribe, type Draft } from "./notes";
import { actions, Button, Empty, field, note, Page, useRun } from "./ui";

/** Without the backend hearing of it, dictated text would only be copied: nothing to tell the user here. */
const report = (focused: boolean) => void api.scratchpadFocus(focused).catch(() => {});

/** Both columns fill the window, but stay usable in a small one. */
const height = "h-[max(12rem,calc(100vh-15rem))]";

export function Scratchpad() {
  const { notes, open, loadFailed, error } = useSyncExternalStore(subscribe, snapshot);
  const current = notes?.find((n) => n.key === open);
  const box = useRef<HTMLTextAreaElement>(null);
  /** A new note is to be typed in at once. */
  const wanted = useRef(false);

  useEffect(() => {
    void load();
    const hidden = () => void (document.visibilityState === "hidden" && flush());
    const away = () => void flush();
    window.addEventListener("blur", away);
    window.addEventListener("pagehide", away);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      window.removeEventListener("blur", away);
      window.removeEventListener("pagehide", away);
      document.removeEventListener("visibilitychange", hidden);
      leave(); // another tab
    };
  }, []);

  useEffect(() => {
    if (!wanted.current || !box.current) return;
    wanted.current = false;
    box.current.focus();
  });

  // A text area that is taken away says nothing of losing the focus.
  const watch = useCallback((area: HTMLTextAreaElement) => {
    box.current = area;
    return () => {
      box.current = null;
      report(false);
    };
  }, []);

  return (
    <Page
      title="Scratchpad"
      note="Notes to type or dictate into. Click in the note, then speak as usual."
      action={
        <Button
          variant="primary"
          disabled={!notes}
          onClick={() => {
            wanted.current = true;
            add();
          }}
        >
          New note
        </Button>
      }
    >
      {!notes && (loadFailed ? <Empty title="Couldn't load your notes">Open this screen again to retry.</Empty> : <p className="text-muted">Loading…</p>)}
      {notes?.length === 0 && <Empty title="No notes yet">Choose New note to start one.</Empty>}
      {notes && current && (
        <div className="grid grid-cols-[minmax(130px,200px)_1fr] gap-3">
          <ul aria-label="Notes" className={`${height} overflow-y-auto`}>
            {notes.map((n) => (
              <li key={n.key}>
                <button
                  type="button"
                  className="block w-full cursor-pointer rounded-lg border border-transparent px-3 py-1.5 text-left hover:border-accent aria-[current=true]:border-line aria-[current=true]:bg-panel aria-[current=true]:font-semibold"
                  aria-current={n.key === open ? "true" : undefined}
                  onClick={() => select(n.key)}
                >
                  <span className="block truncate">{noteTitle(n.text)}</span>
                  <small className={`${note} font-normal`}>{shortDate(n.updated)}</small>
                </button>
              </li>
            ))}
          </ul>
          <div className="grid min-w-0 content-start gap-2">
            <textarea
              ref={watch}
              className={`${field} ${height} w-full resize-none`}
              aria-label="Note"
              placeholder="Start typing, or speak"
              value={current.text}
              onChange={(e) => edit(current.key, e.target.value)}
              onFocus={() => report(true)}
              onBlur={(e) => {
                // When it is the window that loses the focus, this stays the page's text area in use.
                if (document.activeElement !== e.target) report(false);
              }}
            />
            {error && (
              <div role="status" className="flex items-center justify-between gap-3 text-xs text-bad">
                <span>Not saved. {error}</span>
                <Button small onClick={() => void flush()}>
                  Try again
                </Button>
              </div>
            )}
            <NoteActions key={current.key} current={current} />
          </div>
        </div>
      )}
    </Page>
  );
}

function NoteActions({ current }: { current: Draft }) {
  const run = useRun();
  const [asking, setAsking] = useState(false);
  return (
    <div className="flex flex-wrap items-center justify-between gap-2">
      <span className="text-[13px]">
        {asking && "Delete this note?"}
        {asking && <small className={note}>This can't be undone.</small>}
      </span>
      <span className={actions}>
        {asking ? (
          <Button onClick={() => setAsking(false)}>Cancel</Button>
        ) : (
          <Button disabled={!current.text} onClick={() => run(() => api.copy(current.text), "Copied")}>
            Copy
          </Button>
        )}
        <Button
          variant={asking ? "danger" : "default"}
          disabled={current.id === 0 && !current.text}
          onClick={() => (asking ? void run(() => remove(current.key)).then(() => setAsking(false)) : setAsking(true))}
        >
          {asking ? "Delete note" : "Delete…"}
        </Button>
      </span>
    </div>
  );
}
