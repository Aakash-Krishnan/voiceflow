import { expect, test, type Page } from "@playwright/test";
import type { BarState, Status } from "../../src/api";
import { calls, lastCall, open } from "./helpers";

test.use({ viewport: { width: 400, height: 140 } });

const status = (page: Page, change: Partial<Status>) =>
  page.evaluate((s) => window.mock.emit("status", s), { phase: "idle", level: 0, seconds: 0, message: "", sounds: false, preview: true, language: null, ...change });
const change = (page: Page, state: Partial<BarState>) =>
  page.evaluate((s) => window.mock.emit("bar", s), { pill: true, edge: "bottom", shortcut: "Ctrl+Shift", language: "en", auto: false, spoken: ["en"], problem: null, ...state });

const pill = (page: Page) => page.getByTestId("pill");
const mark = (page: Page) => page.getByRole("img");
const mic = (page: Page) => page.getByRole("button", { name: "Start dictating" });
const language = (page: Page) => page.getByRole("button", { name: /^Language: / });
const root = (page: Page) => page.getByTestId("bar");
const box = async (page: Page, of = mark(page)) => (await of.boundingBox())!;
const away = (page: Page) => page.mouse.move(2, 2);

async function start(page: Page, options: Parameters<typeof open>[1] = {}) {
  const errors = await open(page, options, "/bar.html");
  await expect(pill(page)).toBeVisible();
  return errors;
}

test("a small still pill is there from the start", async ({ page }) => {
  const errors = await start(page);
  await expect(mark(page)).toHaveAccessibleName("VoiceFlow is ready");
  // the only button at rest is the language's, beside it
  await expect(page.getByRole("button")).toHaveCount(1);
  await expect(language(page)).toHaveText("EN");
  expect(await box(page)).toMatchObject({ width: 48, height: 10 });
  const [mine, other] = [await box(page), await box(page, language(page))];
  expect(other).toMatchObject({ width: 26, height: 26 });
  // to the right, with a small gap, both on one line
  expect(other.x - (mine.x + mine.width)).toBeGreaterThanOrEqual(6);
  expect(other.x - (mine.x + mine.width)).toBeLessThanOrEqual(12);
  expect(other.y + other.height / 2).toBe(mine.y + mine.height / 2);
  // the window is made to fit both, held at the bottom of the screen, the pair in the middle
  await lastCall(page, "fit_bar").toEqual({ width: 88, height: 40 });
  expect(await box(page, root(page))).toMatchObject({ x: 156, y: 100 });
  expect(await page.evaluate(() => document.getAnimations().length)).toBe(0);
  expect(errors).toEqual([]);
});

test("opens under the pointer, with a hint and a microphone, and closes after it leaves", async ({ page }) => {
  await start(page);
  const [resting, mine, icon] = [await box(page, pill(page)), await box(page), await box(page, language(page))];
  await mark(page).hover();
  await expect(mic(page)).toBeVisible();
  await expect(pill(page)).toHaveText("Hold Ctrl Shift to dictate");
  const open = await box(page, pill(page));
  // whoever pointed at the pill is still over it, and the language has not moved
  expect(open.x).toBeLessThanOrEqual(mine.x);
  expect(open.x + open.width).toBeGreaterThanOrEqual(mine.x + mine.width);
  expect(open.x + open.width).toBe(resting.x + resting.width);
  expect(await box(page, language(page))).toEqual(icon);
  const all = await box(page, root(page));
  await lastCall(page, "fit_bar").toEqual({ width: Math.ceil(all.width), height: 40 });

  // leaving for a moment doesn't close it
  await away(page);
  await mic(page).hover();
  await page.waitForTimeout(500);
  await expect(mic(page)).toBeVisible();

  await away(page);
  await expect(mic(page)).toHaveCount(0);
  await lastCall(page, "fit_bar").toEqual({ width: 88, height: 40 });
});

test("pointing at the language names it, beside it, and leaves the pill closed", async ({ page }) => {
  await start(page);
  const icon = await box(page, language(page));
  await language(page).hover();
  await expect(page.getByRole("tooltip")).toHaveText("English");
  await expect(mic(page)).toHaveCount(0);
  expect(await box(page, language(page))).toEqual(icon);
  expect((await box(page, page.getByRole("tooltip"))).x).toBeGreaterThan(icon.x + icon.width);
  // from one to the other: each opens only itself
  await mark(page).hover();
  await expect(mic(page)).toBeVisible();
  await expect(page.getByRole("tooltip")).toHaveCount(0);
  expect(await box(page, language(page))).toEqual(icon);
  await language(page).hover();
  await expect(mic(page)).toHaveCount(0);
  await away(page);
  await expect(page.getByRole("tooltip")).toHaveCount(0);
});

test("the language drags both, without opening the list", async ({ page }) => {
  await start(page);
  const at = await box(page, language(page));
  await page.mouse.move(at.x + 13, at.y + 13);
  await page.mouse.down();
  await page.mouse.move(at.x - 60, at.y - 40, { steps: 6 });
  await page.mouse.up();
  await expect.poll(async () => (await calls(page, "drag_bar")).length).toBe(1);
  await expect(page.getByTestId("languages")).toHaveCount(0);
});

test("the microphone starts a hands-free dictation", async ({ page }) => {
  await start(page);
  await mark(page).hover();
  await mic(page).click();
  await lastCall(page, "dictate").toEqual({ action: "toggle" });
  expect(await calls(page, "drag_bar")).toHaveLength(0);
});

test("a click that trembles is still a click, a longer move drags", async ({ page }) => {
  await start(page);
  await mark(page).hover();
  const at = await box(page, mic(page));
  const [x, y] = [at.x + at.width / 2, at.y + at.height / 2];
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 2, y + 2);
  await page.mouse.up();
  await lastCall(page, "dictate").toEqual({ action: "toggle" });
  expect(await calls(page, "drag_bar")).toHaveLength(0);

  await away(page);
  await mark(page).hover();
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x - 40, y - 30, { steps: 8 });
  await page.mouse.up();
  await expect.poll(async () => (await calls(page, "drag_bar")).length).toBe(1);
  expect(await calls(page, "dictate")).toHaveLength(1);
});

test("the pill itself can be dragged, but not with the right button", async ({ page }) => {
  await start(page);
  const drag = async (button: "left" | "right") => {
    await away(page);
    await expect(mic(page)).toHaveCount(0);
    const at = await box(page, pill(page));
    await page.mouse.move(at.x + at.width / 2, at.y + at.height / 2);
    await page.mouse.down({ button });
    await page.mouse.move(at.x - 60, at.y - 40, { steps: 6 });
    await page.mouse.up({ button });
  };
  await drag("right");
  expect(await calls(page, "drag_bar")).toHaveLength(0);
  await drag("left");
  await expect.poll(async () => (await calls(page, "drag_bar")).length).toBe(1);
  expect(await calls(page, "dictate")).toHaveLength(0);
});

for (const edge of ["left", "right"] as const) {
  test(`at the ${edge} side it stands upright with the language below, and opens inwards`, async ({ page }) => {
    await start(page, { edge });
    await expect.poll(async () => (await box(page)).height).toBe(48);
    expect((await box(page)).width).toBe(10);
    await lastCall(page, "fit_bar").toEqual({ width: 36, height: 92 });
    const [resting, mine, icon] = [await box(page, pill(page)), await box(page), await box(page, language(page))];
    expect(resting.x).toBe(edge === "left" ? 0 : 364);
    expect(icon.x + icon.width / 2).toBe(mine.x + mine.width / 2);
    expect(icon.y - (mine.y + mine.height)).toBeGreaterThanOrEqual(6);

    await mark(page).hover();
    await expect(mic(page)).toBeVisible();
    const open = await box(page, pill(page));
    // the side stays put, the pointer is still over the pill, and the language has not moved
    expect(edge === "left" ? open.x : open.x + open.width).toBe(edge === "left" ? 0 : 400);
    expect(open.x).toBeLessThanOrEqual(mine.x);
    expect(open.x + open.width).toBeGreaterThanOrEqual(mine.x + mine.width);
    expect(open.y).toBe(resting.y);
    expect(await box(page, language(page))).toEqual(icon);

    await language(page).hover();
    const tip = await box(page, page.getByRole("tooltip"));
    if (edge === "left") expect(tip.x).toBeGreaterThanOrEqual(icon.x + icon.width);
    else expect(tip.x + tip.width).toBeLessThanOrEqual(icon.x);
    expect(await box(page, language(page))).toEqual(icon);
  });
}

test("turns upright when it is moved to a side", async ({ page }) => {
  await start(page);
  await change(page, { edge: "right" });
  await lastCall(page, "fit_bar").toEqual({ width: 36, height: 92 });
  await change(page, { edge: "bottom" });
  await lastCall(page, "fit_bar").toEqual({ width: 88, height: 40 });
});

test("the hint follows the push-to-talk shortcut", async ({ page }) => {
  await start(page, { settings: { hold_shortcut: "F8" } });
  await mark(page).hover();
  await expect(pill(page)).toHaveText("Hold F8 to dictate");
  await change(page, { shortcut: "Ctrl+Super+KeyD" });
  await expect(pill(page)).toHaveText("Hold Ctrl Win D to dictate");
});

test("says when something is wrong", async ({ page }) => {
  const problem = "Can't watch for Ctrl+Shift. Open VoiceFlow.";
  await start(page, { startupProblem: problem });
  await expect(mark(page)).toHaveAccessibleName(`VoiceFlow needs attention: ${problem}`);
  await expect(mark(page)).toHaveCSS("background-color", "rgb(169, 58, 58)");
  await mark(page).hover();
  await expect(page.getByRole("status")).toHaveText(problem);
  await expect(page.getByText("to dictate")).toHaveCount(0);
  // and stops saying it once put right
  await change(page, {});
  await expect(pill(page)).toHaveText("Hold Ctrl Shift to dictate");
});

test("comes back to rest after each way a dictation ends", async ({ page }) => {
  await start(page);
  for (const [end, text] of [
    [{ phase: "pasted" }, "Done"],
    [{ phase: "copied", message: "Copied. Paste it where you want." }, "Copied. Paste it where you want."],
    [{ phase: "error", message: "No sound from the microphone. Is it muted?" }, "No sound from the microphone. Is it muted?"],
    [null, null], // cancelled
  ] as const) {
    await mark(page).hover();
    await mic(page).click();
    await status(page, { phase: "listening" });
    await expect(page.getByTestId("preview")).toBeVisible();
    await expect(pill(page)).toHaveCount(0);
    if (end) {
      await status(page, { phase: "working" });
      await status(page, end);
      await expect(page.getByRole("status")).toHaveText(text);
    }
    await away(page);
    await status(page, { phase: "idle" });
    // resting, not still open
    await expect(mark(page)).toHaveAccessibleName("VoiceFlow is ready");
    await lastCall(page, "fit_bar").toEqual({ width: 88, height: 40 });
  }
});

test("turned off, it shows nothing between dictations", async ({ page }) => {
  await open(page, { settings: { always_show_bar: false } }, "/bar.html");
  await expect.poll(async () => (await calls(page, "bar_ready")).length).toBe(1);
  await expect(page.locator("#root")).toBeEmpty();
  await change(page, {});
  await expect(mark(page)).toBeVisible();
  await change(page, { pill: false, edge: "left" });
  await expect(page.locator("#root")).toBeEmpty();
  // the bar of a dictation is at the bottom then, as it always was
  await expect(page.locator("html")).toHaveAttribute("data-edge", "bottom");
});
