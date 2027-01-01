import { expect, test, type Page } from "@playwright/test";
import type { Entry } from "../../src/api";
import { calls, entry, fail, open, tab } from "./helpers";

/** Friday 1 January 2027, at noon. */
const NOW = new Date(2027, 0, 1, 12).getTime();

/** A dictation of `words` words, `ago` days before today, said at 120 words a minute. */
const said = (id: number, words: number, ago = 0): Entry => ({
  ...entry(id, Array(words).fill("word").join(" ")),
  created: new Date(2027, 0, 1 - ago, 9).getTime(),
  seconds: words / 2,
});

// Today 100, Monday 28 December 200, Sunday 27 December 300, and one from long ago.
const entries = [said(1, 4000, 100), said(2, 300, 5), said(3, 200, 4), said(4, 50, 1), said(5, 100)];

const figure = (page: Page, name: string) => page.locator("dl > div").filter({ has: page.getByText(name, { exact: true }) }).locator("dd > span");
const bars = (page: Page) => page.getByRole("list", { name: "Words a day, last 14 days" }).getByRole("img");

async function show(page: Page, list: Entry[] = entries, at = NOW) {
  await page.clock.install({ time: at });
  const errors = await open(page, { entries: list });
  await tab(page, "Statistics");
  return errors;
}

test("the numbers are shown, with what time saved is compared with", async ({ page }) => {
  const errors = await show(page);
  await expect(figure(page, "Words today")).toHaveText("100");
  await expect(figure(page, "Words this week")).toHaveText("350");
  await expect(figure(page, "Words in total")).toHaveText("4,650");
  await expect(figure(page, "Dictations")).toHaveText("5");
  await expect(figure(page, "Speaking speed")).toHaveText("120");
  await expect(figure(page, "Days in a row")).toHaveText("2");
  // 4,650 words: 116 minutes to type, 39 to say
  await expect(figure(page, "Time saved")).toHaveText("1 h 17 min");
  await expect(page.getByText("Compared with typing the same words at 40 words a minute")).toBeVisible();
  await expect(page.getByText("deleting dictations there lowers them")).toBeVisible();
  expect(errors).toEqual([]);
});

test("the chart names each day and shows its value on hover and focus", async ({ page }) => {
  await show(page);
  await expect(bars(page)).toHaveCount(14);
  await expect(bars(page).first()).toHaveAccessibleName("Saturday, December 19: 0 words");
  await expect(bars(page).nth(8)).toHaveAccessibleName("Sunday, December 27: 300 words");
  await expect(bars(page).last()).toHaveAccessibleName("Friday, January 1: 100 words");
  await expect(bars(page).last()).toContainText("Fri1");
  const value = bars(page).nth(8).getByText("300");
  await expect(value).toBeHidden();
  await bars(page).nth(8).hover();
  await expect(value).toBeVisible();
  await page.mouse.move(0, 0);
  await bars(page).nth(7).focus();
  await page.keyboard.press("Tab");
  await expect(bars(page).nth(8)).toBeFocused();
  await expect(value).toBeVisible();
});

test("the days asked for are local midnights up to today", async ({ page }) => {
  await show(page);
  await expect(bars(page)).toHaveCount(14);
  const [{ days }] = (await calls(page, "statistics")) as [{ days: number[] }];
  expect(days.at(-1)).toBe(new Date(2027, 0, 1).getTime());
  expect(days.at(-2)).toBe(new Date(2026, 11, 31).getTime());
  expect(days.every((d, i) => i === 0 || d > days[i - 1])).toBe(true);
});

test("there is an empty state", async ({ page }) => {
  await show(page, []);
  await expect(page.getByRole("heading", { name: "Nothing to count yet" })).toBeVisible();
  await expect(page.getByRole("list", { name: "Words a day, last 14 days" })).toHaveCount(0);
});

test("a dictation that ends while the page is open is counted", async ({ page }) => {
  await show(page, []);
  await expect(page.getByRole("heading", { name: "Nothing to count yet" })).toBeVisible();
  await page.evaluate((e) => {
    window.mock.state.entries.push(e);
    return window.mock.emit("history");
  }, said(1, 7));
  await expect(figure(page, "Words today")).toHaveText("7");
});

test("a new day begins while the page is open", async ({ page }) => {
  await show(page, entries, new Date(2027, 0, 1, 23, 59, 50).getTime());
  await expect(figure(page, "Words today")).toHaveText("100");
  await page.clock.fastForward(40_000);
  await expect(figure(page, "Words today")).toHaveText("0");
  await expect(figure(page, "Words this week")).toHaveText("350");
  await expect(figure(page, "Days in a row")).toHaveText("2");
  await expect(bars(page).last()).toHaveAccessibleName("Saturday, January 2: 0 words");
});

test("showing the window again counts again", async ({ page }) => {
  await show(page);
  await expect(figure(page, "Words today")).toHaveText("100");
  await page.evaluate((e) => window.mock.state.entries.push(e), said(6, 11));
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(figure(page, "Words today")).toHaveText("111");
});

test("a failure says what to do", async ({ page }) => {
  await page.clock.install({ time: NOW });
  await open(page);
  await fail(page, "statistics", "Couldn't count your dictations. Open this screen again to retry.");
  await tab(page, "Statistics");
  await expect(page.getByRole("heading", { name: "Couldn't count your dictations" })).toBeVisible();
});

test("the page fits the smallest window", async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 520 });
  await show(page);
  await expect(bars(page)).toHaveCount(14);
  expect(await page.locator("main").evaluate((m) => m.scrollWidth - m.clientWidth)).toBe(0);
});
