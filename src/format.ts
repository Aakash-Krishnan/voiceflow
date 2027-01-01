import type { Pack } from "./api";

/** The bigger English model, chosen like a language. Rust treats what is dictated in it as English. */
export const PLUS = "en-plus";
export const plusNote = "More accurate than English. English only, and uses about 1 GB of memory.";

export const isMac = typeof navigator !== "undefined" && navigator.userAgent.includes("Mac");

/** "Ctrl+Shift+Space" as the key names on this keyboard. */
export function keyNames(shortcut: string, mac = isMac): string[] {
  const names: Record<string, string> = mac
    ? { Ctrl: "⌃", Alt: "⌥", Shift: "⇧", Super: "⌘" }
    : { Super: "Win" };
  return shortcut.split("+").map((k) => names[k] ?? k.replace(/^(Key|Digit)/, "").replace(/^Arrow/, ""));
}

const modifierNames = ["Ctrl", "Alt", "Shift", "Super"];
const modifierCodes: Record<string, string> = { Control: "Ctrl", Alt: "Alt", Shift: "Shift", Meta: "Super", OS: "Super" };

/** "Ctrl", "Alt", "Shift" or "Super" for the code of a modifier key, such as "ControlLeft". */
export const modifierName = (code: string): string | undefined => modifierCodes[code.replace(/(Left|Right)$/, "")];

/** The shortcut made of these modifiers alone, or null if there are not enough: one by itself is never a shortcut. */
export function modifierShortcut(held: ReadonlySet<string>): string | null {
  return held.size < 2 ? null : modifierNames.filter((m) => held.has(m)).join("+");
}

/** Whether the shortcut has no main key, such as "Ctrl+Shift" or "Fn". Such a one can also be tapped twice. */
export const modifiersOnly = (shortcut: string) => shortcut.split("+").every((k) => k === "Fn" || modifierNames.includes(k));

type KeyPress = Pick<KeyboardEvent, "ctrlKey" | "altKey" | "shiftKey" | "metaKey" | "code">;

/** The shortcut a key press stands for, or null while only modifiers are held. */
export function shortcutFrom(e: KeyPress): string | null {
  if (/^(Control|Shift|Alt|Meta|OS)/.test(e.code) || !e.code) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", e.metaKey && "Super"];
  return [...mods.filter(Boolean), e.code].join("+");
}

/** Every language once, by name, with the model for it: the one that is here, else the smaller one. */
export function languageOptions(packs: readonly Pack[]) {
  const best = new Map<string, Pack>();
  for (const pack of packs) {
    for (const code of pack.langs) {
      const had = best.get(code);
      if (!had || (pack.installed !== had.installed ? pack.installed : pack.bytes < had.bytes)) best.set(code, pack);
    }
  }
  return [...best].map(([code, pack]) => ({ code, name: languageName(code), pack })).sort((a, b) => a.name.localeCompare(b.name, "en"));
}

/** A language's name in that language, such as "Deutsch", or null if there is none to be had. */
export function ownName(code: string): string | null {
  if (code === PLUS) return null;
  // Those Edge has no name for, or none that fits this variant.
  const known: Record<string, string> = {
    "uz-Cyrl": "ўзбек",
    km: "ខ្មែរ",
    "zh-Hans": "简体中文",
    "zh-Hant": "繁體中文",
    sr_latn: "srpski",
    mk: "македонски",
    is: "íslenska",
    lo: "ລາວ",
    my: "မြန်မာ",
    or: "ଓଡ଼ିଆ",
    as: "অসমীয়া",
    ka: "ქართული",
    yue: "粵語",
    "ku-Kurmanji": "kurdî (kurmancî)",
    "ku-Sorani": "کوردیی ناوەندی",
    tt: "татар",
    ba: "башҡорт",
    mn: "монгол",
    tg: "тоҷикӣ",
    be: "беларуская",
  };
  if (known[code]) return known[code];
  const base = code.split("-")[0];
  // Without this, a language the browser can't write in would be named in the user's own.
  if (!Intl.DisplayNames.supportedLocalesOf([base]).length) return null;
  const name = new Intl.DisplayNames([base], { type: "language" }).of(base);
  return name && name !== base ? name : null;
}

/** For comparing what is typed: without case or accents. */
const fold = (text: string) => text.normalize("NFD").replace(/[\u0300-\u036f]/g, "").toLowerCase();

/** The languages matching `query` by English name, own name or code, the closest first. */
export function searchLanguages<T extends { code: string; name: string; own: string | null }>(options: readonly T[], query: string): T[] {
  const wanted = fold(query.trim());
  if (!wanted) return [...options];
  const rank = ({ code, name, own }: T) => {
    const names = [name, own ?? ""].map(fold);
    const codes = [code, shortCode(code)].map(fold);
    if (codes.includes(wanted)) return 0;
    if (names.some((n) => n.startsWith(wanted))) return 1;
    if (names.some((n) => n.split(/[\s()]+/).some((word) => word.startsWith(wanted)))) return 2;
    if (names.some((n) => n.includes(wanted))) return 3;
    return codes.some((c) => c.startsWith(wanted)) ? 4 : null;
  };
  return options
    .flatMap((option) => {
      const at = rank(option);
      return at === null ? [] : [{ option, at }];
    })
    .sort((a, b) => a.at - b.at)
    .map(({ option }) => option);
}

/** The part of a code before "-" or "_": variants such as "ar-EG" and "ar" sound the same to auto-detect. */
const base = (code: string) => code.split(/[-_]/)[0];

/**
 * The languages auto-detect can choose between: those the user speaks whose model is here, one of each that sounds
 * different. It needs two.
 */
export function detectable(spoken: readonly string[], options: ReturnType<typeof languageOptions>): string[] {
  const here = spoken.filter((code) => options.some((o) => o.code === code && o.pack.installed));
  // Auto-detect knows only English: with English Plus, that is what English means.
  const ready = here.filter((code) => code !== "en" || !here.includes(PLUS));
  return ready.filter((code, i) => ready.findIndex((other) => base(other) === base(code)) === i);
}

/** "Auto-detect (English, Hindi)", or what it lacks. */
export const autoName = (candidates: readonly string[]) =>
  `Auto-detect (${candidates.length < 2 ? "add another language first" : candidates.map(languageName).join(", ")})`;

/** A few letters for a language, to fit on the pill. */
export function shortCode(code: string): string {
  const own: Record<string, string> = {
    [PLUS]: "EN+",
    "uz-Latn": "UZ",
    "uz-Latin-Russian": "UZ-R",
    "uz-Cyrl": "UZ-C",
    "ar-Levantine": "AR-LV",
    "ar-Gulf": "AR-GF",
    "zh-Hans": "ZH-S",
    "zh-Hant": "ZH-T",
    sr_latn: "SR-L",
    "hi-Deva": "HI-D",
    "mr-Deva": "MR-D",
    "ja-Hira": "JA-H",
    "ja-Kana": "JA-K",
    "no-Bokmål": "NB",
    "no-Nynorsk": "NN",
    "ku-Kurmanji": "KU-K",
    "ku-Sorani": "KU-S",
  };
  return own[code] ?? code.toUpperCase();
}

/** Model codes mix real language tags ("zh-Hans") with their own ("ar-Levantine", "sr_latn"). */
export function languageName(code: string): string {
  const names = new Intl.DisplayNames(["en"], { type: "language" });
  const own: Record<string, string> = {
    [PLUS]: "English Plus",
    // Edge, which draws the app on Windows, has no name for this one.
    ba: "Bashkir",
    bn: "Bengali",
    sr_latn: "Serbian (Latin)",
    "ja-Hira": "Japanese (Hiragana)",
    "ja-Kana": "Japanese (Katakana)",
    "hi-Deva": "Hindi (Devanagari only)",
    "mr-Deva": "Marathi (Devanagari only)",
  };
  if (own[code]) return own[code];
  const [base, ...rest] = code.split("-");
  if (/^([A-Z]{2}|[A-Z][a-z]{3})?$/.test(rest.join("-"))) return names.of(code) ?? code;
  return `${names.of(base)} (${rest.join(" ")})`;
}

export function clock(seconds: number): string {
  const s = Math.round(seconds);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

export function dayLabel(time: number, now = Date.now()): string {
  const midnight = (t: number) => new Date(t).setHours(0, 0, 0, 0);
  const days = Math.round((midnight(now) - midnight(time)) / 86_400_000);
  if (days === 0) return "Today";
  if (days === 1) return "Yesterday";
  return new Date(time).toLocaleDateString(undefined, { day: "numeric", month: "long", year: "numeric" });
}

/** The starts of the last `count` local days, the oldest first and today's last. */
export function dayStarts(count: number, now = Date.now()): number[] {
  const today = new Date(now);
  // By date, not by 24 hours: a day with a clock change is shorter or longer.
  return Array.from({ length: count }, (_, i) => new Date(today.getFullYear(), today.getMonth(), today.getDate() - (count - 1 - i)).getTime());
}

/** How many days of this week, which begins on Monday, there have been, today included. */
export const daysThisWeek = (now = Date.now()) => ((new Date(now).getDay() + 6) % 7) + 1;

/** A time saved, to the minute. */
export function duration(seconds: number): string {
  const minutes = Math.floor(seconds / 60);
  if (minutes < 1) return seconds > 0 ? "Under 1 min" : "0 min";
  const hours = Math.floor(minutes / 60);
  return hours ? `${hours.toLocaleString("en")} h ${minutes % 60} min` : `${minutes} min`;
}

/** A note's title: its first line that says something. */
export const noteTitle = (text: string) => /\S.*/.exec(text)?.[0].trimEnd() ?? "New note";

/** "Today", or a date short enough for a narrow list. */
export function shortDate(time: number, now = Date.now()): string {
  const date = new Date(time);
  if (date.toDateString() === new Date(now).toDateString()) return "Today";
  const year = date.getFullYear() === new Date(now).getFullYear() ? undefined : "numeric";
  return date.toLocaleDateString(undefined, { day: "numeric", month: "short", year });
}

export const megabytes = (bytes: number) => `${Math.round(bytes / 1e6)} MB`;
