import { expect, test, type Page } from "@playwright/test";
import { calls, entry, fail, lastCall, open, tab } from "./helpers";

const entries = [entry(1, "Buy oat milk"), entry(2, "Send the report on Friday")];

test("history lists dictations, newest first, and searches them", async ({ page }) => {
  const errors = await open(page, { entries });
  await expect(page.getByRole("article")).toHaveText([/Send the report/, /Buy oat milk/]);
  await expect(page.getByRole("heading", { name: "Today" })).toHaveCount(1);
  await page.getByLabel("Search your dictations").fill("OAT");
  await expect(page.getByRole("article")).toHaveText([/Buy oat milk/]);
  await page.getByLabel("Search your dictations").fill("zebra");
  await expect(page.getByRole("heading", { name: "Nothing found" })).toBeVisible();
  expect(errors).toEqual([]);
});

test("an empty history says how to start", async ({ page }) => {
  await open(page);
  await expect(page.getByRole("heading", { name: "No dictations yet" })).toBeVisible();
});

test("copy, delete and the dictate button", async ({ page }) => {
  await open(page, { entries });
  const first = page.getByRole("article").first();
  await first.getByRole("button", { name: "Copy" }).click();
  await lastCall(page, "copy").toEqual({ text: "Send the report on Friday" });
  await expect(page.getByText("Copied", { exact: true })).toBeVisible();
  await first.getByRole("button", { name: "Delete" }).click();
  await expect(page.getByRole("article")).toHaveText([/Buy oat milk/]);
  await page.getByRole("button", { name: "Dictate" }).click();
  await lastCall(page, "dictate").toEqual({ action: "toggle" });
});

test("a failed retry says why and keeps the text", async ({ page }) => {
  await open(page, { entries });
  await fail(page, "retry", "The recording is no longer available");
  const first = page.getByRole("article").first();
  await first.getByRole("button", { name: "Retry" }).click();
  await expect(page.getByText("The recording is no longer available")).toBeVisible();
  await expect(first).toContainText("Send the report on Friday");
  await expect(first.getByRole("button", { name: "Retry" })).toBeEnabled();
});

test("retrying an old dictation keeps the pages that were opened", async ({ page }) => {
  await open(page, { entries: Array.from({ length: 60 }, (_, i) => entry(i + 1, `Dictation number ${i + 1}.`)) });
  await expect(page.getByRole("article")).toHaveCount(50);
  await page.getByRole("button", { name: "Show more" }).click();
  await expect(page.getByRole("article")).toHaveCount(60);
  await page.getByRole("article").last().getByRole("button", { name: "Retry" }).click();
  await expect(page.getByRole("article").last()).toContainText("(again)");
  await expect(page.getByRole("article")).toHaveCount(60);
  expect((await calls(page, "history")).length).toBeGreaterThan(2);
});

test("deleting all history asks first", async ({ page }) => {
  await open(page, { entries });
  await tab(page, "Settings");
  await page.getByRole("button", { name: "Delete all…" }).click();
  expect(await calls(page, "clear_history")).toHaveLength(0);
  await page.getByRole("button", { name: "Delete everything" }).click();
  await expect(page.getByText("History deleted")).toBeVisible();
  await tab(page, "History");
  await expect(page.getByRole("heading", { name: "No dictations yet" })).toBeVisible();
});

const heard = [entry(1, "Buy oat milk"), entry(2, "Ask Gunathan to push to get hub")];
const offers = [
  { heard: "Gunathan", word: "Raghunathan" },
  { heard: "get hub", word: "GitHub" },
];
const corrected = "Ask Raghunathan to push to GitHub";

/** Opens the editor of the newest dictation. */
async function edit(page: Page) {
  await page.getByRole("article").first().getByRole("button", { name: "Edit" }).click();
  return page.getByRole("textbox", { name: "Text of this dictation" });
}

test("an edited dictation is saved, keeping its recording", async ({ page }) => {
  const errors = await open(page, { entries: heard });
  const first = page.getByRole("article").first();
  const box = await edit(page);
  await expect(box).toBeFocused();
  await expect(box).toHaveValue("Ask Gunathan to push to get hub");
  await box.fill(corrected);
  await first.getByRole("button", { name: "Save" }).click();
  await lastCall(page, "edit_history").toEqual({ id: 2, text: corrected });
  await expect(box).toHaveCount(0);
  await expect(first).toContainText(corrected);
  await expect(first.getByRole("button", { name: "Play" })).toBeVisible();
  await expect(first.getByRole("button", { name: "Edit" })).toBeFocused();
  await first.getByRole("button", { name: "Copy" }).click();
  await lastCall(page, "copy").toEqual({ text: corrected });
  expect(errors).toEqual([]);
});

test("Esc and Cancel keep the old text, and Ctrl+Enter and Cmd+Enter save", async ({ page }) => {
  await open(page, { entries: heard });
  const first = page.getByRole("article").first();
  let box = await edit(page);
  await box.fill("Something else");
  await box.press("Escape");
  await expect(box).toHaveCount(0);
  await expect(first).toContainText("Ask Gunathan to push to get hub");
  box = await edit(page);
  await expect(box).toHaveValue("Ask Gunathan to push to get hub");
  await box.fill("Something else");
  await first.getByRole("button", { name: "Cancel" }).click();
  await expect(first).toContainText("Ask Gunathan to push to get hub");
  expect(await calls(page, "edit_history")).toHaveLength(0);
  box = await edit(page);
  await box.fill("Saved with Control");
  await box.press("Control+Enter");
  await expect(first).toContainText("Saved with Control");
  box = await edit(page);
  await box.fill("Saved with Command");
  await box.press("Meta+Enter");
  await expect(first).toContainText("Saved with Command");
});

test("an empty text can't be saved", async ({ page }) => {
  await open(page, { entries: heard });
  const box = await edit(page);
  await box.fill("  \n ");
  await expect(page.getByRole("button", { name: "Save" })).toBeDisabled();
  await box.press("Control+Enter");
  await expect(box).toBeVisible();
  expect(await calls(page, "edit_history")).toHaveLength(0);
});

test("a new dictation while editing keeps the edit", async ({ page }) => {
  await open(page, { entries: heard });
  const box = await edit(page);
  await box.fill("Half an edit");
  await page.evaluate(async (added) => {
    window.mock.state.entries = [...window.mock.state.entries, added];
    await window.mock.emit("history");
  }, entry(3, "A new dictation"));
  await expect(page.getByRole("article")).toHaveCount(3);
  await expect(box).toHaveValue("Half an edit");
  await expect(box).toBeFocused();
});

test("an edit at the end of a page survives new dictations and a search", async ({ page }) => {
  await open(page, { entries: Array.from({ length: 50 }, (_, i) => entry(i + 1, `Dictation number ${i + 1}.`)) });
  await page.getByRole("article").last().getByRole("button", { name: "Edit" }).click();
  const box = page.getByRole("textbox", { name: "Text of this dictation" });
  await box.fill("Half an edit");
  await page.evaluate(async (added) => {
    window.mock.state.entries = [...window.mock.state.entries, added];
    await window.mock.emit("history");
  }, entry(51, "A new dictation"));
  await expect(page.getByRole("article")).toHaveCount(51);
  await expect(box).toHaveValue("Half an edit");

  const search = page.getByLabel("Search your dictations");
  await search.fill("new dictation");
  await expect(box).toHaveCount(0);
  await search.fill("");
  await expect(box).toHaveValue("Half an edit");
  await expect(search).toBeFocused();
});

test("an unsaved edit is still there after another tab", async ({ page }) => {
  await open(page, { entries: heard });
  const box = await edit(page);
  await box.fill("Half an edit");
  await tab(page, "Settings");
  await tab(page, "History");
  await expect(box).toHaveValue("Half an edit");
});

test("a failed save says why and keeps the edit", async ({ page }) => {
  await open(page, { entries: heard });
  const box = await edit(page);
  await box.fill(corrected);
  await fail(page, "edit_history", "Couldn't save your change. Try again.");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText("Couldn't save your change. Try again.")).toBeVisible();
  await expect(box).toHaveValue(corrected);
  await expect(page.getByRole("button", { name: "Save" })).toBeEnabled();
});

test("a suggested word is added only when accepted, and can be declined", async ({ page }) => {
  await open(page, { entries: heard, offers });
  const box = await edit(page);
  await box.fill(corrected);
  await box.press("Control+Enter");
  const first = page.getByRole("article").first();
  await expect(first.getByText("Always write “Raghunathan” instead of “Gunathan”?")).toBeVisible();
  await expect(first.getByText("Always write “GitHub” instead of “get hub”?")).toBeVisible();
  expect(await calls(page, "save_word")).toHaveLength(0);

  await first.getByRole("button", { name: "Add to dictionary" }).first().click();
  await lastCall(page, "save_word").toEqual({ word: { id: 0, word: "Raghunathan", heard: "Gunathan" } });
  await expect(first.getByText("instead of “Gunathan”")).toHaveCount(0);
  await expect(first.getByRole("button", { name: "Edit" })).toBeFocused();
  await first.getByRole("button", { name: "No thanks" }).press("Enter");
  await expect(first.getByText("Always write")).toHaveCount(0);
  await expect(first.getByRole("button", { name: "Edit" })).toBeFocused();
  expect(await calls(page, "save_word")).toHaveLength(1);
  await tab(page, "Dictionary");
  await expect(page.getByRole("listitem")).toContainText("Gunathan → Raghunathan");
});

test("a word that couldn't be added is still offered", async ({ page }) => {
  await open(page, { entries: heard, offers: offers.slice(0, 1) });
  await (await edit(page)).press("Control+Enter");
  await fail(page, "save_word", "The disk is full");
  await page.getByRole("button", { name: "Add to dictionary" }).click();
  await expect(page.getByText("The disk is full")).toBeVisible();
  await expect(page.getByRole("button", { name: "Add to dictionary" })).toBeEnabled();
});

test("retrying an edited dictation replaces the text and drops its suggestions", async ({ page }) => {
  await open(page, { entries: heard, offers });
  const box = await edit(page);
  await box.fill(corrected);
  await box.press("Control+Enter");
  const first = page.getByRole("article").first();
  await first.getByRole("button", { name: "Retry" }).click();
  await expect(first).toContainText(`${corrected} (again)`);
  await expect(first.getByText("Always write")).toHaveCount(0);
});

test("editing and suggestions fit the smallest window", async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 520 });
  const long = "Raghunathanraghunathanraghunathanraghunathan";
  await open(page, { entries: heard, offers: [{ heard: long.toLowerCase(), word: long }] });
  const box = await edit(page);
  const overflows = () => page.locator("main").evaluate((m) => m.scrollWidth > m.clientWidth);
  expect(await overflows()).toBe(false);
  await box.press("Control+Enter");
  await expect(page.getByRole("button", { name: "Add to dictionary" })).toBeInViewport();
  expect(await overflows()).toBe(false);
});
