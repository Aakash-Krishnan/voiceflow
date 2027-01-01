import { expect, test, type Page } from "@playwright/test";
import catalog from "../../src-tauri/catalog.json" with { type: "json" };
import type { Pack, Status } from "../../src/api";
import { calls, fail, lastCall, open } from "./helpers";

test.use({ viewport: { width: 600, height: 440 } });

const pack = (file: string, langs: string[], installed: boolean, megabytes = 32): Pack => ({
  file,
  name: file,
  langs,
  bytes: megabytes * 1_000_000,
  installed,
  bundled: installed,
  damaged: false,
});
const packs = [
  pack("en.gz", ["en", "ru", "uk"], true, 33),
  pack("es.gz", ["es", "it", "pt"], true, 32),
  pack("hi.gz", ["hi", "mr", "ur"], false),
  pack("fr.gz", ["fr", "de"], false),
  pack("big.gz", ["gu", "bn"], false, 38),
  pack("bn.gz", ["bn"], false, 36),
  pack("more.gz", ["ja", "ko", "nl", "sv", "ta", "th", "vi"], false),
];

const pill = (page: Page) => page.getByTestId("pill");
const root = (page: Page) => page.getByTestId("bar");
const mark = (page: Page) => page.getByRole("img", { name: /^VoiceFlow/ });
const button = (page: Page) => page.getByRole("button", { name: /^Language: / });
const list = (page: Page) => page.getByTestId("languages");
const search = (page: Page) => page.getByRole("combobox", { name: "Search languages" });
const row = (page: Page, name: string) => list(page).getByRole("listitem").filter({ hasText: new RegExp(`^${name}`) });
const names = (page: Page, of: string) => list(page).getByRole("list", { name: of }).getByTestId("name").allTextContents();
const box = async (page: Page, of = root(page)) => (await of.boundingBox())!;
const status = (page: Page, phase: Status["phase"]) => page.evaluate((p) => window.mock.emit("status", { phase: p, level: 0, seconds: 0, message: "", sounds: false, preview: false, language: null }), phase);
const count = async (page: Page, cmd: string) => (await calls(page, cmd)).length;

async function start(page: Page, options: Parameters<typeof open>[1] = {}) {
  const errors = await open(page, { packs, ...options }, "/bar.html");
  await expect(mark(page)).toBeVisible();
  return errors;
}
async function openList(page: Page, options: Parameters<typeof open>[1] = {}) {
  const errors = await start(page, options);
  await button(page).click();
  await expect(row(page, "English")).toBeVisible();
  return errors;
}

test("the language has a shape of its own, not one inside the pill", async ({ page }) => {
  await start(page, { settings: { language: "pt" } });
  await expect(button(page)).toHaveText("PT");
  await expect(button(page)).toHaveAccessibleName("Language: Portuguese. Choose a language");
  await expect(button(page)).toHaveAttribute("aria-expanded", "false");
  await expect(pill(page).getByRole("button")).toHaveCount(0);
  await mark(page).hover();
  await expect(pill(page).getByRole("button")).toHaveCount(1);
  await expect(pill(page)).toHaveText("Hold Ctrl Shift to dictate");
});

test("opening the list takes the keyboard for the search box, and closing gives it back", async ({ page }) => {
  await start(page);
  expect(await count(page, "open_list")).toBe(0);
  await button(page).click();
  await expect(search(page)).toBeFocused();
  await expect.poll(() => count(page, "open_list")).toBe(1);
  // the box stays while the list scrolls
  const at = await box(page, search(page));
  await list(page).locator(".slim").evaluate((el) => (el.scrollTop = 500));
  expect(await box(page, search(page))).toEqual(at);
  await button(page).click();
  await expect(list(page)).toHaveCount(0);
  await expect.poll(() => count(page, "close_list")).toBe(1);
});

test("lists the ready languages first with a check on the current one, then the rest by name", async ({ page }) => {
  const errors = await openList(page);
  expect(await names(page, "Ready to use")).toEqual(["English", "Italian", "Portuguese", "Russian", "Spanish", "Ukrainian"]);
  const more = await names(page, "More languages");
  expect(more).toEqual([...more].sort((a, b) => a.localeCompare(b)));
  // each language once, also the one two models have
  expect(more.filter((n) => n === "Bengali")).toHaveLength(1);
  await expect(row(page, "Bengali")).toContainText("36 MB");
  await expect(row(page, "French").getByRole("img", { name: "Download" })).toBeVisible();
  await expect(row(page, "English").getByRole("button")).toHaveAttribute("aria-current", "true");
  await expect(list(page).locator("[aria-current]")).toHaveCount(1);
  // the language's own name, where that is another
  await expect(row(page, "Italian")).toContainText("italiano");
  await expect(row(page, "English")).toHaveText("English");
  const size = await box(page, list(page));
  expect(size.width).toBe(260);
  expect(size.height).toBeLessThanOrEqual(320);
  expect(errors).toEqual([]);
});

// In the browser, whose language names differ from those the unit tests see.
test("every language of the catalog has a readable name of its own", async ({ page }) => {
  const all = catalog.packs.map((p) => ({ ...p, installed: false, bundled: false, damaged: false }));
  await start(page, { packs: all });
  await button(page).click();
  await expect(row(page, "English(?! Plus)")).toBeVisible();
  const shown = await names(page, "More languages");
  expect(shown).toHaveLength(new Set(all.flatMap((p) => p.langs)).size);
  expect(new Set(shown).size).toBe(shown.length);
  for (const name of shown) expect(name).toMatch(/^\p{Lu}[\p{L} ()-]+$/u);
  // and each can be found by its own name
  const own = await list(page).locator("[lang]").evaluateAll((els) => els.map((e) => e.textContent!));
  expect(own.length).toBeGreaterThan(75);
  for (const [query, name] of [["íslenska", "Icelandic"], ["башҡорт", "Bashkir"], ["繁體", "Chinese (Traditional)"]]) {
    await search(page).fill(query!);
    expect((await names(page, "Matching languages"))[0]).toBe(name);
  }
});

for (const [what, query, found] of [
  ["English name", "germ", "German"],
  ["own name", "Deutsch", "German"],
  ["own name in its script", "हिन्दी", "Hindi"],
  ["own name without its accents", "francais", "French"],
  ["English name typed with accents and capitals", "JAPÁNESE", "Japanese"],
  ["code", "nl", "Dutch"],
] as const) {
  test(`search finds a language by ${what}`, async ({ page }) => {
    await openList(page);
    await search(page).fill(query);
    expect((await names(page, "Matching languages"))[0]).toBe(found);
  });
}

test("says when nothing matches", async ({ page }) => {
  await openList(page);
  await search(page).fill("klingon");
  await expect(list(page).getByRole("status")).toHaveText("No language matches “klingon”.");
  await expect(list(page).getByRole("listitem")).toHaveCount(0);
  await page.keyboard.press("Enter");
  expect(await count(page, "set_language")).toBe(0);
});

test("the arrows move and Enter chooses", async ({ page }) => {
  await openList(page);
  await expect(search(page)).toHaveAttribute("aria-activedescendant", "language-en");
  await page.keyboard.press("ArrowDown");
  await expect(search(page)).toHaveAttribute("aria-activedescendant", "language-it");
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowUp");
  // above the first language is auto-detect, and nothing above that
  await expect(search(page)).toHaveAttribute("aria-activedescendant", "language-auto");
  for (let i = 0; i < 12; i++) await page.keyboard.press("ArrowDown");
  const active = list(page).locator(`#${await search(page).getAttribute("aria-activedescendant")}`);
  await expect(active).toBeInViewport();
  await search(page).fill("port");
  await page.keyboard.press("Enter");
  await lastCall(page, "set_language").toEqual({ language: "pt" });
  await expect(list(page)).toHaveCount(0);
});

test("Enter downloads a language that isn't here", async ({ page }) => {
  await openList(page);
  await page.keyboard.type("deutsch");
  await page.keyboard.press("Enter");
  await lastCall(page, "download_pack").toEqual({ file: "fr.gz", language: "de" });
  await expect(row(page, "German").getByRole("progressbar")).toBeVisible();
});

test("Esc clears the search, then closes", async ({ page }) => {
  await openList(page);
  await search(page).fill("hin");
  await page.keyboard.press("Escape");
  await expect(search(page)).toHaveValue("");
  await expect(list(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(list(page)).toHaveCount(0);
  await expect.poll(() => count(page, "close_list")).toBe(1);
});

test("closes when the user clicks elsewhere, not when the pointer leaves", async ({ page }) => {
  await openList(page);
  await page.mouse.move(2, 2);
  await page.waitForTimeout(1500);
  await expect(list(page)).toBeVisible();
  // another window: Rust sees that
  await page.evaluate(() => window.mock.emit("close-list"));
  await expect(list(page)).toHaveCount(0);
  await expect.poll(() => count(page, "close_list")).toBe(1);
  // the empty part of its own window
  await button(page).click();
  const all = await box(page);
  await page.mouse.click(all.x + 3, all.y + all.height - 3);
  await expect(list(page)).toHaveCount(0);
  // and the pill
  await button(page).click();
  await mark(page).click();
  await expect(list(page)).toHaveCount(0);
});

test("clicking in the list leaves the keyboard with the search box", async ({ page }) => {
  await openList(page);
  await row(page, "German").getByRole("button").click();
  await expect(search(page)).toBeFocused();
});

test("the wheel scrolls it", async ({ page }) => {
  await openList(page);
  await list(page).locator(".slim").hover();
  await page.mouse.wheel(0, 200);
  await expect.poll(() => list(page).locator(".slim").evaluate((el) => el.scrollTop)).toBeGreaterThan(100);
});

test("choosing a ready language selects it, closes the list and says so", async ({ page }) => {
  await openList(page);
  await row(page, "Italian").getByRole("button").click();
  await lastCall(page, "set_language").toEqual({ language: "it" });
  await expect(list(page)).toHaveCount(0);
  await expect(page.getByRole("status")).toHaveText("Italian");
  await expect(button(page)).toHaveText("IT");
  expect(await count(page, "download_pack")).toBe(0);
});

test("a language that isn't here is downloaded, its progress on the icon, then selected", async ({ page }) => {
  await openList(page);
  await row(page, "German").getByRole("button").click();
  await lastCall(page, "download_pack").toEqual({ file: "fr.gz", language: "de" });
  await page.evaluate(() => window.mock.progress(40));
  await expect(row(page, "German").getByRole("progressbar")).toHaveAttribute("value", "40");
  // the other language of the same model is on its way too
  await expect(row(page, "French")).toContainText("40%");
  await expect(page.getByTestId("ring")).toHaveAttribute("style", /40%/);
  await expect(button(page)).toHaveAccessibleName("Language: English. Choose a language. Downloading German, 40%");
  expect(await count(page, "set_language")).toBe(0);

  // closed and opened again, the progress is still there
  await button(page).click();
  await expect(list(page)).toHaveCount(0);
  await expect(page.getByTestId("ring")).toBeVisible();
  await expect(mark(page)).toHaveAccessibleName("VoiceFlow is ready");
  await button(page).hover();
  await expect(page.getByRole("tooltip")).toHaveText("English · Downloading German, 40%");
  await button(page).click();
  await expect(row(page, "German").getByRole("progressbar")).toHaveAttribute("value", "40");
  await button(page).click();
  // dictating in the current language still works
  await mark(page).hover();
  await page.getByRole("button", { name: "Start dictating" }).click();
  await lastCall(page, "dictate").toEqual({ action: "toggle" });

  await page.evaluate(() => window.mock.finishDownload());
  await expect(page.getByRole("status")).toHaveText("German");
  await expect(button(page)).toHaveText("DE");
  await expect(page.getByTestId("ring")).toHaveCount(0);
  await button(page).click();
  expect(await names(page, "Ready to use")).toContain("French");
  expect(await count(page, "download_pack")).toBe(1);
});

test("a language picked during a download is not overridden", async ({ page }) => {
  await openList(page);
  await row(page, "German").getByRole("button").click();
  await row(page, "English").getByRole("button").click();
  // the current one, chosen again, means: stay with it
  await lastCall(page, "set_language").toEqual({ language: "en" });
  await page.evaluate(() => window.mock.finishDownload());
  await expect(button(page)).toHaveText("EN");
});

test("a failed download is marked on the icon, says why in its row and can be tried again", async ({ page }) => {
  await openList(page);
  await row(page, "Marathi").getByRole("button").click();
  await page.evaluate(() => window.mock.finishDownload("Couldn't download. Check your internet connection."));
  await expect(row(page, "Marathi").getByRole("alert")).toContainText("Check your internet connection.");
  // said once, not for every language of that model
  await expect(list(page).getByRole("alert")).toHaveCount(1);
  await expect(page.getByTestId("alert")).toHaveText("!");
  await expect(button(page)).toHaveAccessibleName("Language: English. Choose a language. Couldn't download Marathi");
  await page.getByRole("button", { name: "Try again" }).click();
  await expect(list(page).getByRole("alert")).toHaveCount(0);
  await expect(page.getByTestId("alert")).toHaveCount(0);
  await expect(row(page, "Marathi").getByRole("progressbar")).toBeVisible();
  // the list stays open while it finishes: the check mark moves there
  await page.evaluate(() => window.mock.finishDownload());
  await expect(row(page, "Marathi").getByRole("button")).toHaveAttribute("aria-current", "true");
  await expect(button(page)).toHaveText("MR");
});

test("a dictation closes it, and so does dragging", async ({ page }) => {
  await openList(page);
  await status(page, "listening");
  await expect(list(page)).toHaveCount(0);
  await expect(button(page)).toHaveCount(0);
  await expect.poll(() => count(page, "close_list")).toBe(1);
  await status(page, "idle");
  await expect(mark(page)).toBeVisible();

  await button(page).click();
  const at = await box(page, button(page));
  await page.mouse.move(at.x + 5, at.y + 5);
  await page.mouse.down();
  await page.mouse.move(at.x - 60, at.y - 40, { steps: 6 });
  await page.mouse.up();
  await expect(list(page)).toHaveCount(0);
  await expect.poll(() => count(page, "drag_bar")).toBe(1);
});

test("dragging in the list does not drag the pill", async ({ page }) => {
  await openList(page);
  const at = await box(page, list(page));
  await page.mouse.move(at.x + 100, at.y + 100);
  await page.mouse.down();
  await page.mouse.move(at.x + 20, at.y + 20, { steps: 6 });
  await page.mouse.up();
  expect(await count(page, "drag_bar")).toBe(0);
});

for (const edge of ["bottom", "left", "right"] as const) {
  test(`at the ${edge} the list is inwards of the pill, and the pill stays put`, async ({ page }) => {
    await start(page, { edge });
    const language = await box(page, button(page));
    const resting = await box(page, mark(page));
    await button(page).click();
    await expect(row(page, "English")).toBeVisible();
    const [all, listed, after] = [await box(page), await box(page, list(page)), await box(page, button(page))];
    // the button is where it was, to be clicked again, and the pill too
    expect(after).toEqual(language);
    expect(await box(page, mark(page))).toEqual(resting);
    if (edge === "bottom") expect(listed.y + listed.height).toBeLessThanOrEqual(after.y);
    if (edge === "left") expect(listed.x).toBeGreaterThanOrEqual(after.x + after.width);
    if (edge === "right") expect(listed.x + listed.width).toBeLessThanOrEqual(after.x);
    // the window is made to fit both
    await lastCall(page, "fit_bar").toEqual({ width: Math.ceil(all.width), height: Math.ceil(all.height) });
    expect(listed.height).toBeLessThanOrEqual(320);
    expect(all.width).toBeLessThanOrEqual(600);
    await button(page).click();
    await expect(list(page)).toHaveCount(0);
  });
}

test("follows a language changed in the main window, and a download started there", async ({ page }) => {
  await openList(page);
  await page.evaluate(() => window.mock.setLanguage("ru"));
  await expect(button(page)).toHaveText("RU");
  await expect(row(page, "Russian").getByRole("button")).toHaveAttribute("aria-current", "true");
  await page.evaluate(() => window.mock.download("hi.gz", "hi"));
  await page.evaluate(() => window.mock.progress(15));
  await expect(row(page, "Hindi").getByRole("progressbar")).toHaveAttribute("value", "15");
});

test("notices a model that went away while another is downloading", async ({ page }) => {
  await openList(page);
  await row(page, "German").getByRole("button").click();
  await page.evaluate(() => window.mock.progress(20));
  await page.evaluate(() => {
    window.mock.state.packs = window.mock.state.packs.map((p) => (p.file === "es.gz" ? { ...p, installed: false } : p));
    return window.mock.emit("downloads", structuredClone(window.mock.state.downloads));
  });
  await expect(row(page, "Italian")).toContainText("32 MB");
});

test("a chosen language whose model is gone says so and offers the download", async ({ page }) => {
  await start(page, { settings: { language: "hi" } });
  await expect(page.getByTestId("alert")).toBeVisible();
  await expect(button(page)).toHaveAccessibleName("Language: Hindi. Choose a language. Hindi needs its speech model");
  await expect(mark(page)).toHaveAccessibleName("VoiceFlow needs attention: Hindi needs its speech model");
  await expect(mark(page)).toHaveCSS("background-color", "rgb(169, 58, 58)");
  await mark(page).hover();
  await page.getByRole("button", { name: "Download 32 MB" }).click();
  await lastCall(page, "download_pack").toEqual({ file: "hi.gz", language: "hi" });
  await expect(pill(page)).toContainText("Downloading Hindi…");
  await page.evaluate(() => window.mock.finishDownload("The download was damaged. Try again."));
  await expect(pill(page)).toContainText("The download was damaged.");
  await page.getByRole("button", { name: "Try again" }).click();
  await page.evaluate(() => window.mock.finishDownload());
  await expect(pill(page)).toContainText("Hold Ctrl Shift to dictate");
});

test("a damaged model is said to be so", async ({ page }) => {
  await start(page, { packs: [{ ...packs[0], installed: false, damaged: true }] });
  await mark(page).hover();
  await expect(pill(page)).toContainText("The English speech model is damaged");
});

test("says why a language couldn't be switched to", async ({ page }) => {
  await openList(page);
  await fail(page, "set_language", "Couldn't save the settings");
  await row(page, "Italian").getByRole("button").click();
  await expect(page.getByRole("status")).toHaveText("Couldn't save the settings");
});
