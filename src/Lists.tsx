import { useCallback, useEffect, useState, type FormEvent } from "react";
import { api, type Snippet, type Word } from "./api";
import { actions, Button, card, Empty, field, note, Page, row, useRun } from "./ui";

/** Loads a list and reloads it after each successful change. */
function useList<T>(load: () => Promise<T[]>) {
  const [items, setItems] = useState<T[] | null>(null);
  const [failed, setFailed] = useState(false);
  const run = useRun();
  const change = useCallback(
    (action: () => Promise<unknown>) =>
      run(async () => {
        await action();
        setItems(await load());
      }),
    [load, run],
  );
  useEffect(() => void change(async () => {}).then((ok) => setFailed(!ok)), [change]);
  const status = items ? null : failed ? <Empty title="Couldn't load this list">Open this screen again to retry.</Empty> : <p className="text-muted">Loading…</p>;
  return { items, change, status };
}

const newWord: Word = { id: 0, word: "", heard: "" };

export function Dictionary() {
  const { items, change, status } = useList(api.words);
  const [draft, setDraft] = useState(newWord);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (await change(() => api.saveWord(draft))) setDraft(newWord);
  };
  const remove = async (id: number) => {
    if ((await change(() => api.deleteWord(id))) && draft.id === id) setDraft(newWord);
  };
  return (
    <Page title="Dictionary" note="Names and terms VoiceFlow should spell your way.">
      <form className={`${card} flex items-end gap-3`} onSubmit={save}>
        <label className="grid flex-1 gap-1 text-[13px]">
          Word
          <input className={field} required value={draft.word} onChange={(e) => setDraft({ ...draft, word: e.target.value })} placeholder="Raghunathan" />
        </label>
        <label className="grid flex-1 gap-1 text-[13px]">
          Replace this (optional)
          <input className={field} value={draft.heard ?? ""} onChange={(e) => setDraft({ ...draft, heard: e.target.value })} placeholder="Gunathan" />
        </label>
        <FormButtons editing={draft.id !== 0} onCancel={() => setDraft(newWord)} />
      </form>
      {status}
      {items?.length === 0 && <Empty title="No words yet">Add a name that gets misspelled. If it still comes out wrong, add the wrong spelling too.</Empty>}
      <ul>
        {items?.map((w) => (
          <li key={w.id} className={row}>
            <span className="min-w-0 wrap-anywhere">
              {w.heard && <span className="text-muted">{w.heard} → </span>}
              {w.word}
            </span>
            <span className={actions}>
              <Button onClick={() => setDraft({ ...w, heard: w.heard ?? "" })}>Edit</Button>
              <Button onClick={() => remove(w.id)}>Delete</Button>
            </span>
          </li>
        ))}
      </ul>
    </Page>
  );
}

const newSnippet: Snippet = { id: 0, trigger: "", body: "" };

export function Snippets() {
  const { items, change, status } = useList(api.snippets);
  const [draft, setDraft] = useState(newSnippet);
  const save = async (e: FormEvent) => {
    e.preventDefault();
    if (await change(() => api.saveSnippet(draft))) setDraft(newSnippet);
  };
  const remove = async (id: number) => {
    if ((await change(() => api.deleteSnippet(id))) && draft.id === id) setDraft(newSnippet);
  };
  return (
    <Page title="Snippets" note="Say a short phrase and VoiceFlow writes the full text.">
      <form className={`${card} grid gap-3`} onSubmit={save}>
        <label className="grid gap-1 text-[13px]">
          When you say
          <input className={field} required value={draft.trigger} onChange={(e) => setDraft({ ...draft, trigger: e.target.value })} placeholder="my calendar link" />
        </label>
        <label className="grid gap-1 text-[13px]">
          Write
          <textarea
            className={`${field} resize-y`}
            required
            rows={3}
            value={draft.body}
            onChange={(e) => setDraft({ ...draft, body: e.target.value })}
            placeholder="You can book a time with me here: …"
          />
        </label>
        <div className="justify-self-end">
          <FormButtons editing={draft.id !== 0} onCancel={() => setDraft(newSnippet)} />
        </div>
      </form>
      {status}
      {items?.length === 0 && <Empty title="No snippets yet">Good first ones: your address, a meeting link or an email sign-off.</Empty>}
      <ul>
        {items?.map((s) => (
          <li key={s.id} className={row}>
            <span className="min-w-0 wrap-anywhere">
              {s.trigger}
              <small className={`${note} whitespace-pre-wrap`}>{s.body}</small>
            </span>
            <span className={actions}>
              <Button onClick={() => setDraft(s)}>Edit</Button>
              <Button onClick={() => remove(s.id)}>Delete</Button>
            </span>
          </li>
        ))}
      </ul>
    </Page>
  );
}

function FormButtons({ editing, onCancel }: { editing: boolean; onCancel: () => void }) {
  return (
    <span className={actions}>
      {editing && <Button onClick={onCancel}>Cancel</Button>}
      <Button type="submit" variant="primary">
        {editing ? "Save" : "Add"}
      </Button>
    </span>
  );
}
