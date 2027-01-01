import { invoke } from "@tauri-apps/api/core";

export type Settings = {
  /** The one chosen by hand. With auto-detect, the one to fall back on. */
  language: string;
  auto_language: boolean;
  /** The languages the user speaks: what auto-detect chooses among. */
  languages: string[];
  device: string;
  hold_shortcut: string;
  toggle_shortcut: string;
  paste_shortcut: string;
  copy_shortcut: string;
  /** Push to talk with the mouse too. Empty: off. */
  mouse_button: "" | "middle" | "back" | "forward";
  cleanup: boolean;
  smart_format: boolean;
  /** "Press enter" at the end of a dictation presses Enter. */
  press_enter: boolean;
  /** Offer dictionary words after a dictation is edited in History. */
  learn_words: boolean;
  sounds: boolean;
  mute_others: boolean;
  keep_audio: boolean;
  autostart: boolean;
  live_typing: boolean;
  always_show_bar: boolean;
};
export type Entry = { id: number; created: number; text: string; language: string; seconds: number; has_audio: boolean };
/** How VoiceFlow has been used, counted from the history. */
export type Statistics = {
  words: number;
  dictations: number;
  /** Words per minute, or null when there is nothing to go by. */
  speed: number | null;
  /** Days in a row with a dictation. */
  streak: number;
  /** Against typing at 40 words a minute. */
  saved_seconds: number;
  /** Words on each of the last 14 days, today last. */
  daily: number[];
};
export type Word = { id: number; word: string; heard: string | null };
/** "Always write `word` instead of `heard`?", after a correction in History. */
export type Offer = { heard: string; word: string };
export type Snippet = { id: number; trigger: string; body: string };
/** A note in the scratchpad. `created` and `updated` are Unix time in milliseconds. */
export type Note = { id: number; created: number; updated: number; text: string };
/** A speech model. `installed` is false for a damaged one too. */
export type Pack = { file: string; name: string; langs: string[]; bytes: number; installed: boolean; bundled: boolean; damaged: boolean };
/** A model being downloaded, or one that failed to (`error`). `language` is the one that was asked for. */
export type Download = { percent: number; language: string; error: string | null };
/** By model file, and the language to switch to once its model is here. Comes as "downloads" events too. */
export type Downloads = { packs: Record<string, Download>; wanted: string | null };
export type Status = {
  phase: "listening" | "working" | "pasted" | "check" | "copied" | "error" | "idle";
  level: number;
  seconds: number;
  message: string;
  sounds: boolean;
  /** The bar is to show the words: they are not, or may not be, going into a text box as they come. */
  preview: boolean;
  /** With auto-detect, the language it found, once it has. */
  language: string | null;
};

/** The words heard so far, while listening: those that have settled and those that may still change. */
export type Preview = { settled: string; changing: string };

/** What the Flow Bar needs to know besides the dictation. */
export type BarState = {
  /** The pill is shown between dictations. */
  pill: boolean;
  edge: "bottom" | "left" | "right";
  /** Push to talk. */
  shortcut: string;
  /** The language to be spoken. */
  language: string;
  /** It is found out at each dictation, among `spoken`. */
  auto: boolean;
  /** The languages the user speaks. */
  spoken: string[];
  /** Why VoiceFlow can't be used as set up, in a few words. */
  problem: string | null;
};

export const api = {
  settings: () => invoke<Settings>("get_settings"),
  /** Saves everything but the choice of languages. Every change to the settings also comes as a "settings" event. */
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  setLanguage: (language: string) => invoke<void>("set_language", { language }),
  /** Turns auto-detect on: each dictation finds out which of the languages spoken it is in. */
  setAuto: () => invoke<void>("set_auto"),
  /** Adds a language to those the user speaks, or takes it off. */
  setSpoken: (language: string, spoken: boolean) => invoke<void>("set_spoken", { language, spoken }),
  pauseShortcuts: (paused: boolean) => invoke<void>("pause_shortcuts", { paused }),
  startupProblem: () => invoke<string | null>("startup_problem"),
  showLog: () => invoke<void>("show_log"),
  devices: () => invoke<string[]>("devices"),
  packs: () => invoke<Pack[]>("packs"),
  downloads: () => invoke<Downloads>("downloads"),
  /** Returns once it has started: "downloads" events say how it goes. `language` is switched to when it is here. */
  downloadPack: (file: string, language: string) => invoke<void>("download_pack", { file, language }),
  removePack: (file: string) => invoke<void>("remove_pack", { file }),
  history: (query: string, before?: number) => invoke<Entry[]>("history", { query, before }),
  deleteHistory: (id: number) => invoke<void>("delete_history", { id }),
  /** Saves the corrected text of a dictation. Answers with the words it suggests for the dictionary. */
  editHistory: (id: number, text: string) => invoke<Offer[]>("edit_history", { id, text }),
  clearHistory: () => invoke<void>("clear_history"),
  /** `days` are the starts of the local days in Unix milliseconds, the oldest first and today's last. */
  statistics: (days: number[]) => invoke<Statistics>("statistics", { days }),
  recording: (id: number) => invoke<ArrayBuffer>("recording", { id }),
  retry: (id: number) => invoke<Entry | null>("retry", { id }),
  copy: (text: string) => invoke<void>("copy", { text }),
  words: () => invoke<Word[]>("words"),
  saveWord: (word: Word) => invoke<void>("save_word", { word }),
  deleteWord: (id: number) => invoke<void>("delete_word", { id }),
  snippets: () => invoke<Snippet[]>("snippets"),
  saveSnippet: (snippet: Snippet) => invoke<void>("save_snippet", { snippet }),
  deleteSnippet: (id: number) => invoke<void>("delete_snippet", { id }),
  /** The newest change first. */
  notes: () => invoke<Note[]>("notes"),
  /** An id of 0 adds a new one, which must have some text. */
  saveNote: (id: number, text: string) => invoke<Note>("save_note", { id, text }),
  deleteNote: (id: number) => invoke<void>("delete_note", { id }),
  /** Says whether the scratchpad's text area has the focus: only then can dictated text go into our own window. */
  scratchpadFocus: (focused: boolean) => invoke<void>("scratchpad_focus", { focused }),
  /** The Flow Bar's window, in screen pixels. */
  fitBar: (width: number, height: number) => invoke<void>("fit_bar", { width, height }),
  /** Says the Flow Bar's page has loaded. Later changes come as "bar" events. */
  barReady: () => invoke<BarState>("bar_ready"),
  /** Moves the pill with the pointer until the mouse button is let go. */
  dragBar: () => invoke<void>("drag_bar"),
  /** The list of languages has opened: the bar takes the keyboard, so that it can be typed in. */
  openList: () => invoke<void>("open_list"),
  /** It has closed: the keyboard goes back. Rust can ask for this too, with a "close-list" event. */
  closeList: () => invoke<void>("close_list"),
  dictate: (action: "toggle" | "finish" | "cancel" | "copy") => invoke<void>("dictate", { action }),
};
