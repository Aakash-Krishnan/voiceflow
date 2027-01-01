import { describe, expect, it, test } from "vitest";
import catalog from "../src-tauri/catalog.json";
import { autoName, clock, dayLabel, dayStarts, daysThisWeek, detectable, duration, keyNames, languageName, languageOptions, modifierName, modifierShortcut, modifiersOnly, noteTitle, ownName, shortCode, shortDate, shortcutFrom } from "./format";

const press = (code: string, mods = {}) => ({ code, ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...mods });

test("a shortcut is recorded only once a real key is down", () => {
  expect(shortcutFrom(press("ControlLeft", { ctrlKey: true }))).toBeNull();
  expect(shortcutFrom(press("KeyD", { ctrlKey: true, shiftKey: true }))).toBe("Ctrl+Shift+KeyD");
  expect(shortcutFrom(press("F8"))).toBe("F8");
});

test("modifiers alone make a shortcut from two on", () => {
  expect(modifierName("ControlRight")).toBe("Ctrl");
  expect(modifierName("MetaLeft")).toBe("Super");
  expect(modifierName("KeyA")).toBeUndefined();
  expect(modifierShortcut(new Set(["Shift"]))).toBeNull();
  expect(modifierShortcut(new Set(["Shift", "Ctrl"]))).toBe("Ctrl+Shift");
  expect(modifiersOnly("Ctrl+Shift")).toBe(true);
  expect(modifiersOnly("Fn")).toBe(true);
  expect(modifiersOnly("Ctrl+Shift+Space")).toBe(false);
  expect(modifiersOnly("F8")).toBe(false);
});

test("shortcuts read like the keyboard", () => {
  expect(keyNames("Ctrl+Shift+KeyD", false)).toEqual(["Ctrl", "Shift", "D"]);
  expect(keyNames("Super+Space", true)).toEqual(["⌘", "Space"]);
});

test("every language in the catalog has its own readable name", () => {
  const codes = catalog.packs.flatMap((p) => p.langs);
  const names = codes.map(languageName);
  names.forEach((n, i) => expect(n, codes[i]).toMatch(/^\p{Lu}/u));
  // Bengali is in two packs
  expect(new Set(names).size).toBe(new Set(codes).size);
});

test("times", () => {
  expect(clock(59.6)).toBe("1:00");
  const now = new Date(2026, 0, 2, 0, 5).getTime();
  expect(dayLabel(new Date(2026, 0, 1, 23, 59).getTime(), now)).toBe("Yesterday");
  expect(dayLabel(now, now)).toBe("Today");
});

describe("the list of languages", () => {
  const all = languageOptions(catalog.packs.map((p) => ({ ...p, installed: false, bundled: false, damaged: false })));

  it("names every language of the catalog, each once", () => {
    expect(all.length).toBeGreaterThan(70);
    expect(new Set(all.map((o) => o.name)).size).toBe(all.length);
    expect(new Set(all.map((o) => o.code)).size).toBe(all.length);
    for (const { code, name } of all) {
      expect(name, code).not.toBe(code);
      expect(name, code).toMatch(/^\p{Lu}[\p{L} ()-]+$/u);
    }
  });

  it("has a short code of its own for each", () => {
    const short = all.map((o) => shortCode(o.code));
    expect(new Set(short).size).toBe(all.length);
    for (const code of short) expect(code.length).toBeLessThanOrEqual(5);
  });

  it("takes a language in two models from the one that is here, else the smaller", () => {
    const bengali = (installed: string) =>
      languageOptions(catalog.packs.map((p) => ({ ...p, installed: p.file === installed, bundled: false, damaged: false }))).find((o) => o.code === "bn")?.pack.file;
    expect(bengali("")).toBe("bn.tzf.gz");
    expect(bengali("gu-bn-pa-si-or-as.tzf.gz")).toBe("gu-bn-pa-si-or-as.tzf.gz");
  });
});

test("auto-detect chooses among the languages spoken that are here, and needs two", () => {
  const pack = (langs: string[], installed: boolean) => ({ file: langs.join(), name: "", langs, bytes: 1, installed, bundled: installed, damaged: false });
  const options = languageOptions([pack(["en", "ru"], true), pack(["ar", "ar-EG"], true), pack(["hi"], false)]);
  // Hindi's model is not here, and the two Arabics sound the same
  expect(detectable(["en", "hi", "ar-EG", "ar"], options)).toEqual(["en", "ar-EG"]);
  expect(autoName(["en", "ar-EG"])).toBe("Auto-detect (English, Arabic (Egypt))");
  expect(autoName(detectable(["en"], options))).toBe("Auto-detect (add another language first)");
});

test("a note is titled by its first line, and dated briefly", () => {
  expect(noteTitle("\n  Shopping  \nmilk")).toBe("Shopping");
  expect(noteTitle(" \n ")).toBe("New note");
  const now = new Date(2026, 5, 10, 12).getTime();
  expect(shortDate(now - 3_600_000, now)).toBe("Today");
  expect(shortDate(new Date(2026, 0, 2).getTime(), now)).not.toContain("2026");
  expect(shortDate(new Date(2025, 0, 2).getTime(), now)).toContain("2025");
});

test("local days begin at midnight, also when the clocks change", () => {
  const zone = process.env.TZ;
  process.env.TZ = "Europe/Berlin";
  try {
    const days = dayStarts(4, new Date(2026, 2, 31, 0, 0).getTime());
    expect(days).toEqual([28, 29, 30, 31].map((d) => new Date(2026, 2, d).getTime()));
    expect(days.slice(1).map((d, i) => (d - days[i]) / 3_600_000)).toEqual([24, 23, 24]);
    const late = new Date(2026, 9, 25, 23, 59).getTime();
    expect(dayStarts(2, late)).toEqual([new Date(2026, 9, 24).getTime(), new Date(2026, 9, 25).getTime()]);
  } finally {
    if (zone === undefined) delete process.env.TZ;
    else process.env.TZ = zone;
  }
});

test("the week begins on Monday", () => {
  expect(daysThisWeek(new Date(2026, 11, 28, 0, 0).getTime())).toBe(1); // a Monday
  expect(daysThisWeek(new Date(2027, 0, 1, 12).getTime())).toBe(5); // a Friday
  expect(daysThisWeek(new Date(2027, 0, 3, 23, 59).getTime())).toBe(7); // a Sunday
});

test("a time saved is told to the minute", () => {
  expect(duration(0)).toBe("0 min");
  expect(duration(59)).toBe("Under 1 min");
  expect(duration(61)).toBe("1 min");
  expect(duration(3 * 3600 + 25 * 60)).toBe("3 h 25 min");
});

test("English Plus is named, fits on the pill, and stands in for English with auto-detect", () => {
  expect(languageName("en-plus")).toBe("English Plus");
  expect(shortCode("en-plus")).toBe("EN+");
  expect(ownName("en-plus")).toBeNull();
  const pack = (langs: string[], installed: boolean) => ({ file: langs[0]!, name: "", langs, bytes: 1, installed, bundled: installed, damaged: false });
  const options = languageOptions([pack(["en-plus"], true), pack(["en"], true), pack(["es"], true)]);
  expect(options.map((o) => o.name)).toEqual(["English", "English Plus", "Spanish"]);
  expect(detectable(["en", "es", "en-plus"], options)).toEqual(["es", "en-plus"]);
  expect(detectable(["en", "en-plus"], options)).toEqual(["en-plus"]);
  expect(detectable(["en", "es"], options)).toEqual(["en", "es"]);
  const absent = languageOptions([pack(["en-plus"], false), pack(["en"], true)]);
  expect(detectable(["en", "en-plus"], absent)).toEqual(["en"]);
});
