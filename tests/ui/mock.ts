/** A pretend Rust backend for the interface tests. It is loaded only by `vite --mode ui-test`. */
import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import type { BarState, Downloads, Entry, Note, Offer, Pack, Settings, Snippet, Statistics, Word } from "../../src/api";

export type Backend = {
  settings: Settings;
  entries: Entry[];
  words: Word[];
  snippets: Snippet[];
  notes: Note[];
  packs: Pack[];
  downloads: Downloads;
  devices: string[];
  startupProblem: string | null;
  /** The side of the screen the pill is kept at. */
  edge: BarState["edge"];
  /** What saving a correction suggests. The comparison proper is Rust's, and tested there. */
  offers: Offer[];
};

/** What a test starts with. `settings` may name only what differs from the usual. */
export type MockOptions = Partial<Omit<Backend, "settings">> & { settings?: Partial<Settings> };

type Mock = {
  calls: { cmd: string; args: unknown }[];
  /** Commands that should fail, with the sentence they fail with. */
  fail: Record<string, string>;
  /** Commands that answer only after this many milliseconds. */
  slow: Record<string, number>;
  state: Backend;
  emit: typeof emit;
  /** A running download gets this far. Without a file, every one. */
  progress: (percent: number, file?: string) => Promise<void>;
  /** Ends a download, with the sentence it failed with if it did. Without a file, the first one running. */
  finishDownload: (error?: string, file?: string) => Promise<void>;
  /** As the Rust side does when the other window or a finished download changes something. */
  setLanguage: (language: string) => Promise<void>;
  /** A download started from the other window. */
  download: (file: string, language: string) => Promise<unknown>;
};

declare global {
  interface Window {
    mock: Mock;
    mockOptions?: MockOptions;
  }
}

const settings: Settings = {
  language: "en",
  auto_language: false,
  languages: ["en"],
  device: "",
  hold_shortcut: "Ctrl+Shift",
  toggle_shortcut: "Ctrl+Alt+Shift+Space",
  paste_shortcut: "Ctrl+Alt+Shift+V",
  copy_shortcut: "Ctrl+Alt+Shift+C",
  mouse_button: "",
  cleanup: true,
  smart_format: true,
  press_enter: false,
  learn_words: true,
  sounds: true,
  mute_others: true,
  keep_audio: true,
  autostart: false,
  live_typing: true,
  always_show_bar: true,
};

const state: Backend = {
  entries: [],
  words: [],
  snippets: [],
  notes: [],
  packs: [
    { file: "en.gz", name: "English", langs: ["en"], bytes: 33_000_000, installed: true, bundled: true, damaged: false },
    { file: "fr-de.gz", name: "French, German", langs: ["fr", "de"], bytes: 32_000_000, installed: false, bundled: false, damaged: false },
  ],
  downloads: { packs: {}, wanted: null },
  devices: ["Desk microphone"],
  startupProblem: null,
  edge: "bottom",
  offers: [],
  ...window.mockOptions,
  settings: { ...settings, ...window.mockOptions?.settings },
};

const running = () => Object.entries(state.downloads.packs).filter(([, d]) => d.error === null);
const announce = () => emit("downloads", structuredClone(state.downloads));

async function setLanguage(language: string) {
  const { auto_language: auto, languages } = state.settings;
  const spoken = languages.includes(language) ? languages : [...languages, language];
  // As in Rust: a download that finishes while auto-detect is on only adds its language.
  state.settings = { ...state.settings, languages: spoken, language: auto ? state.settings.language : language };
  await emit("settings", { ...state.settings });
  await emit("bar", barState());
}

window.mock = {
  calls: [],
  fail: {},
  slow: {},
  state,
  emit,
  setLanguage,
  download: (file, language) => answer("download_pack", { file, language } as Args),
  async progress(percent, file) {
    for (const [f, d] of running()) if (!file || f === file) d.percent = percent;
    await announce();
  },
  async finishDownload(error, file = running()[0]?.[0]) {
    const download = state.downloads.packs[file];
    const pack = state.packs.find((p) => p.file === file);
    if (!download || !pack) return;
    const { wanted } = state.downloads;
    if (wanted && pack.langs.includes(wanted)) state.downloads.wanted = null;
    if (error) download.error = error;
    else {
      delete state.downloads.packs[file];
      state.packs = state.packs.map((p) => (p.file === file ? { ...p, installed: true, damaged: false } : p));
    }
    await announce();
    if (!error && wanted && pack.langs.includes(wanted)) await setLanguage(wanted);
  },
};

type Args = {
  settings: Settings;
  query: string;
  before?: number;
  id: number;
  word: Word;
  snippet: Snippet;
  file: string;
  language: string;
  spoken: boolean;
  text: string;
  focused: boolean;
  days: number[];
};

const nextId = (items: { id: number }[]) => Math.max(0, ...items.map((i) => i.id)) + 1;

function save<T extends { id: number }>(items: T[], item: T): T[] {
  return item.id ? items.map((i) => (i.id === item.id ? item : i)) : [{ ...item, id: nextId(items) }, ...items];
}

/** A simple stand-in: the counting proper is Rust's, and tested there. */
function statistics(days: number[]): Statistics {
  const words = (e: Entry) => e.text.split(/\s+/).filter(Boolean).length;
  const on = (i: number) => state.entries.filter((e) => e.created >= days[i] && !(e.created >= days[i + 1]));
  const total = state.entries.reduce((sum, e) => sum + words(e), 0);
  const seconds = state.entries.reduce((sum, e) => sum + e.seconds, 0);
  let last = days.length - (on(days.length - 1).length ? 1 : 2);
  let streak = 0;
  while (last >= 0 && on(last--).length) streak++;
  return {
    words: total,
    dictations: state.entries.length,
    speed: seconds ? Math.round((total * 60) / seconds) : null,
    streak,
    saved_seconds: Math.max(0, total * 1.5 - seconds),
    daily: days.slice(-14).map((_, i) => on(days.length - 14 + i).reduce((sum, e) => sum + words(e), 0)),
  };
}

function barState(): BarState {
  const { always_show_bar: pill, hold_shortcut: shortcut, language, auto_language: auto, languages: spoken } = state.settings;
  return { pill, edge: state.edge, shortcut, language, auto, spoken, problem: state.startupProblem };
}

async function answer(cmd: string, args: Args): Promise<unknown> {
  switch (cmd) {
    case "get_settings":
      return { ...state.settings };
    case "save_settings":
      // As in Rust: everything but the choice of languages.
      state.settings = { ...args.settings, language: state.settings.language, auto_language: state.settings.auto_language, languages: state.settings.languages };
      await emit("settings", { ...state.settings });
      await emit("bar", barState());
      return;
    case "set_language":
      state.downloads.wanted = null;
      for (const [file, d] of Object.entries(state.downloads.packs)) if (d.error !== null) delete state.downloads.packs[file];
      await announce();
      state.settings.auto_language = false;
      await setLanguage(args.language);
      return;
    case "set_auto":
      state.settings = { ...state.settings, auto_language: true };
      await emit("settings", { ...state.settings });
      await emit("bar", barState());
      return;
    case "set_spoken": {
      const others = state.settings.languages.filter((l) => l !== args.language);
      state.settings = { ...state.settings, languages: args.spoken ? [...others, args.language] : others };
      await emit("settings", { ...state.settings });
      await emit("bar", barState());
      return;
    }
    case "downloads":
      return structuredClone(state.downloads);
    case "bar_ready":
      return barState();
    case "show_log":
      return;
    case "startup_problem":
      return state.startupProblem;
    case "devices":
      return state.devices;
    case "packs":
      return state.packs.map((p) => ({ ...p }));
    case "download_pack":
      state.downloads.wanted = args.language;
      if (state.downloads.packs[args.file]?.error !== null) state.downloads.packs[args.file] = { percent: 0, language: args.language, error: null };
      await announce();
      return;
    case "remove_pack":
      state.packs = state.packs.map((p) => (p.file === args.file ? { ...p, installed: false } : p));
      await announce();
      return;
    case "history":
      return state.entries
        .filter((e) => e.id < (args.before ?? Infinity) && e.text.toLowerCase().includes(args.query.trim().toLowerCase()))
        .sort((a, b) => b.id - a.id)
        .slice(0, 50);
    case "statistics":
      return statistics(args.days);
    case "delete_history":
      state.entries = state.entries.filter((e) => e.id !== args.id);
      return;
    case "edit_history": {
      const text = args.text.trim();
      if (!text) throw "A dictation can't be empty. Use Delete to remove it.";
      if (!state.entries.some((e) => e.id === args.id)) throw "This dictation has been deleted";
      state.entries = state.entries.map((e) => (e.id === args.id ? { ...e, text } : e));
      return state.settings.learn_words ? structuredClone(state.offers) : [];
    }
    case "clear_history":
      state.entries = [];
      return;
    case "retry":
      state.entries = state.entries.map((e) => (e.id === args.id ? { ...e, text: `${e.text} (again)` } : e));
      await emit("history");
      return state.entries.find((e) => e.id === args.id) ?? null;
    case "words":
      return state.words;
    case "save_word":
      state.words = save(state.words, args.word);
      return;
    case "delete_word":
      state.words = state.words.filter((w) => w.id !== args.id);
      return;
    case "snippets":
      return state.snippets;
    case "save_snippet":
      state.snippets = save(state.snippets, args.snippet);
      return;
    case "delete_snippet":
      state.snippets = state.snippets.filter((s) => s.id !== args.id);
      return;
    case "notes":
      return [...state.notes].sort((a, b) => b.updated - a.updated || b.id - a.id);
    case "save_note": {
      if (!args.id && !args.text.trim()) throw "There is nothing to save yet";
      const old = state.notes.find((n) => n.id === args.id);
      if (args.id && !old) throw "This note has been deleted. Copy the text into a new note.";
      const now = Date.now();
      const note = { id: args.id || nextId(state.notes), created: old?.created ?? now, updated: now, text: args.text };
      state.notes = [note, ...state.notes.filter((n) => n.id !== note.id)];
      return { ...note };
    }
    case "delete_note":
      state.notes = state.notes.filter((n) => n.id !== args.id);
      return;
    case "scratchpad_focus":
    case "copy":
    case "dictate":
    case "fit_bar":
    case "drag_bar":
    case "pause_shortcuts":
    case "open_list":
    case "close_list":
      return;
    default:
      throw `The pretend backend doesn't know "${cmd}"`;
  }
}

mockIPC(
  (cmd, args) => {
    window.mock.calls.push({ cmd, args });
    const failure = window.mock.fail[cmd];
    if (failure) return Promise.reject(failure);
    const wait = window.mock.slow[cmd];
    if (wait) return new Promise((done) => setTimeout(done, wait)).then(() => answer(cmd, args as Args));
    return answer(cmd, args as Args);
  },
  { shouldMockEvents: true },
);
