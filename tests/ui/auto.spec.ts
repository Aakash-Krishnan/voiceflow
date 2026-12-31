import { expect, test, type Page } from "@playwright/test";
import type { Pack, Status } from "../../src/api";
import { calls, lastCall, open } from "./helpers";

const pack = (file: string, langs: string[], installed: boolean): Pack => ({ file, name: file, langs, bytes: 32_000_000, installed, bundled: installed, damaged: false });
const packs = [pack("en.gz", ["en", "ru", "uk"], true), pack("hi.gz", ["hi", "mr"], true), pack("fr.gz", ["fr", "de"], false)];
const two = { languages: ["en", "hi"] };
const auto = { ...two, auto_language: true };

const button = (page: Page) => page.getByRole("button", { name: /^Language: / });
const list = (page: Page) => page.getByTestId("languages");
const autoRow = (page: Page) => list(page).getByRole("button", { name: /^Auto-detect/ });
const search = (page: Page) => page.getByRole("combobox", { name: "Search languages" });
const status = (page: Page, change: Partial<Status>) =>
  page.evaluate((s) => window.mock.emit("status", s), { phase: "listening", level: 0, seconds: 0, message: "", sounds: false, preview: false, language: null, ...change });

test.describe("the list on the pill", () => {
  test.use({ viewport: { width: 600, height: 440 } });

  async function openList(page: Page, settings: Parameters<typeof open>[1] = {}) {
    const errors = await open(page, { packs, ...settings }, "/bar.html");
    await button(page).click();
    await expect(list(page).getByRole("listitem").first()).toBeVisible();
    return errors;
  }

  test("has auto-detect at the top, with the languages it chooses among", async ({ page }) => {
    const errors = await openList(page, { settings: two });
    await expect(list(page).getByRole("listitem").first()).toHaveText("Auto-detectEnglish, Hindi");
    await autoRow(page).click();
    await lastCall(page, "set_auto").toEqual({});
    await expect(list(page)).toHaveCount(0);
    await expect(page.getByRole("status")).toHaveText("Auto-detect");
    await expect(button(page)).toHaveText("Auto");
    await expect(button(page)).toHaveAccessibleName("Language: Auto-detect (English, Hindi). Choose a language");
    // it is what is checked now, and choosing a language by hand turns it off
    await button(page).click();
    await expect(autoRow(page)).toHaveAttribute("aria-current", "true");
    await expect(list(page).locator("[aria-current]")).toHaveCount(1);
    await expect(search(page)).toHaveAttribute("aria-activedescendant", "language-auto");
    await list(page).getByRole("button", { name: /^Russian/ }).click();
    await lastCall(page, "set_language").toEqual({ language: "ru" });
    await expect(button(page)).toHaveText("RU");
    expect(errors).toEqual([]);
  });

  test("is reached with the arrows and found by searching", async ({ page }) => {
    await openList(page, { settings: two });
    await page.keyboard.press("ArrowUp");
    await expect(search(page)).toHaveAttribute("aria-activedescendant", "language-auto");
    await search(page).fill("auto");
    await page.keyboard.press("Enter");
    await lastCall(page, "set_auto").toEqual({});
  });

  test("with one language it says what to do, and leads there", async ({ page }) => {
    await openList(page);
    await expect(autoRow(page)).toContainText("Add another language you speak first");
    await autoRow(page).click();
    await expect(list(page).getByRole("status")).toHaveText("Add another language you speak first.");
    const use = list(page).getByRole("button", { name: "Use auto-detect" });
    await expect(use).toBeDisabled();
    expect(await calls(page, "set_auto")).toEqual([]);
    await expect(list(page).getByRole("checkbox", { name: "English" })).toBeDisabled();
    await list(page).getByRole("checkbox", { name: "Hindi" }).check();
    await lastCall(page, "set_spoken").toEqual({ language: "hi", spoken: true });
    await use.click();
    await lastCall(page, "set_auto").toEqual({});
    await expect(button(page)).toHaveText("Auto");
  });

  test("Esc goes back from the languages spoken", async ({ page }) => {
    await openList(page);
    await autoRow(page).click();
    await page.keyboard.press("Escape");
    await expect(search(page)).toBeFocused();
  });

  test("a language spoken whose model is gone is offered again", async ({ page }) => {
    await open(page, { packs: [packs[0], { ...packs[1], installed: false }], settings: auto }, "/bar.html");
    await expect(button(page)).toHaveAccessibleName("Language: Auto-detect (English). Choose a language. Hindi needs its speech model");
    await page.getByRole("img").hover();
    await page.getByRole("button", { name: "Download 32 MB" }).click();
    await lastCall(page, "download_pack").toEqual({ file: "hi.gz", language: "hi" });
    await page.evaluate(() => window.mock.finishDownload());
    await expect(button(page)).toHaveText("Auto");
    await expect(page.getByTestId("alert")).toHaveCount(0);
  });

  test("a finished download joins the languages spoken and auto-detect stays", async ({ page }) => {
    await openList(page, { settings: auto });
    await list(page).getByRole("button", { name: /^German/ }).click();
    await page.evaluate(() => window.mock.finishDownload());
    await expect(autoRow(page)).toContainText("English, Hindi, German");
    await expect(button(page)).toHaveText("Auto");
  });
});

test.describe("the bar while dictating", () => {
  test.use({ viewport: { width: 500, height: 220 } });

  test("names the language that was detected, and says once that it couldn't be", async ({ page }) => {
    await open(page, { packs, settings: auto }, "/bar.html");
    await status(page, {});
    await expect(page.getByTestId("detected")).toHaveCount(0);
    await status(page, { language: "hi" });
    await expect(page.getByTestId("detected")).toHaveText("Hindi");
    await status(page, { language: "hi", preview: true });
    await expect(page.getByTestId("detected")).toHaveText("Hindi");
    await status(page, { phase: "pasted", language: "hi" });
    await expect(page.getByTestId("detected")).toHaveText("Hindi");
    await expect(page.getByRole("status")).toHaveText("Done");
    await status(page, { language: "en", message: "Auto-detect isn't working." });
    await expect(page.getByRole("alert")).toHaveText("Auto-detect isn't working.");
    await status(page, { phase: "pasted", language: "en", message: "Auto-detect isn't working." });
    await expect(page.getByRole("status")).toHaveText("Auto-detect isn't working.");
  });
});

test.describe("in Settings", () => {
  async function settings(page: Page, options: Parameters<typeof open>[1]) {
    const errors = await open(page, { packs, ...options });
    await page.getByRole("navigation").getByRole("button", { name: "Settings" }).click();
    return errors;
  }
  const language = (page: Page) => page.getByLabel("Language I speak");
  const spoken = (page: Page) => page.getByRole("group", { name: "Languages I speak" });

  test("auto-detect is a choice, and the languages spoken can be edited", async ({ page }) => {
    const errors = await settings(page, { settings: two });
    await expect(language(page).locator("option").first()).toHaveText("Auto-detect (English, Hindi)");
    await language(page).selectOption("auto");
    await lastCall(page, "set_auto").toEqual({});
    await expect(language(page)).toHaveValue("auto");
    // only languages whose model is here
    await expect(spoken(page).getByRole("checkbox")).toHaveCount(5);
    await spoken(page).getByRole("checkbox", { name: "Russian" }).check();
    await lastCall(page, "set_spoken").toEqual({ language: "ru", spoken: true });
    await expect(language(page).locator("option").first()).toHaveText("Auto-detect (English, Hindi, Russian)");
    // saving another setting keeps both
    await page.getByRole("switch", { name: "Play sounds" }).click();
    await expect(language(page)).toHaveValue("auto");
    expect(errors).toEqual([]);
  });

  test("with one language, choosing auto-detect says what to do", async ({ page }) => {
    await settings(page, {});
    await language(page).selectOption("auto");
    await expect(spoken(page).getByRole("alert")).toContainText("Add another language you speak first");
    await expect(language(page)).toHaveValue("en");
    expect(await calls(page, "set_auto")).toEqual([]);
    await expect(spoken(page).getByRole("checkbox", { name: "English" })).toBeDisabled();
    await expect(spoken(page).getByRole("checkbox", { name: "Hindi" })).toBeFocused();
  });
});
