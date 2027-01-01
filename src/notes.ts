/**
 * The scratchpad's notes and their saving. Kept outside the screen, so that text which couldn't be saved is still there
 * after another tab has been looked at.
 */
import { api, type Note } from "./api";

/** How long typing must have stopped before a note is saved. */
const PAUSE = 500;

export type Draft = {
  /** Tells this note from the others, also before it has been saved. */
  key: number;
  /** 0 until it has been saved. */
  id: number;
  updated: number;
  text: string;
  /** The text as last saved. */
  saved: string;
};

type State = {
  /** The newest change first. Null until loaded. */
  notes: Draft[] | null;
  /** The key of the open note. */
  open: number | null;
  loadFailed: boolean;
  /** Why the last save didn't work. */
  error: string | null;
};

let state: State = { notes: null, open: null, loadFailed: false, error: null };
const listeners = new Set<() => void>();
let keys = 0;
let timer: ReturnType<typeof setTimeout> | undefined;
/** Saves and deletes, one after the other, so that an older text never overtakes a newer one. */
let queue = Promise.resolve();

export const snapshot = () => state;

export function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

function set(change: Partial<State>) {
  state = { ...state, ...change };
  for (const listener of listeners) listener();
}

const byNewest = (notes: Draft[]) => [...notes].sort((a, b) => b.updated - a.updated);
const find = (key: number) => state.notes?.find((n) => n.key === key);
const change = (key: number, to: Partial<Draft>) => set({ notes: byNewest((state.notes ?? []).map((n) => (n.key === key ? { ...n, ...to } : n))) });
/** A new note with nothing in it, which is not worth keeping. */
const blank = (n: Draft) => n.id === 0 && !n.text.trim();

const draft = ({ id, updated, text }: Note): Draft => ({ key: ++keys, id, updated, text, saved: text });

/** Loads the notes, once: after that this screen is the only thing that changes them. */
export async function load() {
  if (state.notes) return;
  set({ loadFailed: false });
  try {
    const notes = (await api.notes()).map(draft);
    if (!state.notes) set({ notes, open: notes[0]?.key ?? null });
  } catch {
    set({ loadFailed: true });
  }
}

export function edit(key: number, text: string) {
  change(key, { text, updated: Date.now() });
  clearTimeout(timer);
  timer = setTimeout(() => void flush(), PAUSE);
}

async function saveAll() {
  let error: string | null = null;
  for (const { key } of state.notes ?? []) {
    // Looked up again: it may have changed while another was being saved.
    const note = find(key);
    if (!note || note.text === note.saved || blank(note)) continue;
    const { id, text } = note;
    try {
      const saved = await api.saveNote(id, text);
      change(key, { id: saved.id, saved: text });
    } catch (e) {
      error = String(e);
    }
  }
  set({ error });
}

/** Saves what has changed, now. */
export function flush() {
  clearTimeout(timer);
  queue = queue.then(saveAll);
  return queue;
}

export function select(key: number) {
  void flush();
  set({ notes: (state.notes ?? []).filter((n) => n.key === key || !blank(n)), open: key });
}

/** The screen is being left: what is new is saved, and a note with nothing in it is dropped. */
export function leave() {
  void flush();
  const notes = state.notes?.filter((n) => !blank(n));
  if (!notes || notes.length === state.notes?.length) return;
  set({ notes, open: notes.some((n) => n.key === state.open) ? state.open : (notes[0]?.key ?? null) });
}

export function add() {
  const empty = state.notes?.find(blank);
  if (empty) {
    change(empty.key, { text: "" }); // blank lines left in it don't come along
    return select(empty.key);
  }
  void flush();
  const note: Draft = { key: ++keys, id: 0, updated: Date.now(), text: "", saved: "" };
  set({ notes: [note, ...(state.notes ?? [])], open: note.key });
}

/** Rejects with the reason if the note couldn't be deleted. It is then still there. */
export function remove(key: number) {
  void flush();
  const done = queue.then(async () => {
    const id = find(key)?.id;
    if (id) await api.deleteNote(id);
    const notes = (state.notes ?? []).filter((n) => n.key !== key);
    set({ notes, open: state.open === key ? (notes[0]?.key ?? null) : state.open });
  });
  // A message about the note that is gone goes with it.
  queue = done.then(saveAll, () => {});
  return done;
}
