import { expect, test, type Page } from "@playwright/test";
import type { Note } from "../../src/api";
import { calls, fail, lastCall, open, tab } from "./helpers";

const note = (id: number, text: string): Note => ({ id, created: id, updated: Date.now() - (1000 - id) * 1000, text });
const notes = [note(1, "Shopping\nmilk and eggs"), note(2, "Ideas for Friday")];

const box = (page: Page) => page.getByRole("textbox", { name: "Note" });
const list = (page: Page) => page.getByRole("list", { name: "Notes" }).getByRole("button");
const stored = (page: Page) => page.evaluate(() => [...window.mock.state.notes].sort((a, b) => a.id - b.id).map((n) => n.text));

test("notes are listed newest first and the newest is open", async ({ page }) => {
  const errors = await open(page, { notes });
  await tab(page, "Scratchpad");
  await expect(list(page)).toHaveText([/Ideas for Friday.*Today/, /Shopping.*Today/]);
  await expect(box(page)).toHaveValue("Ideas for Friday");
  expect(errors).toEqual([]);
});

test("a new note is saved once typing stops, and an empty one is not kept", async ({ page }) => {
  await open(page);
  await tab(page, "Scratchpad");
  await expect(page.getByRole("heading", { name: "No notes yet" })).toBeVisible();
  await page.getByRole("button", { name: "New note" }).click();
  await expect(box(page)).toBeFocused();
  await expect(list(page)).toHaveText([/New note/]);
  await box(page).pressSequentially("Call Sam");
  await expect.poll(() => stored(page)).toEqual(["Call Sam"]);
  await page.keyboard.press("Enter");
  await page.keyboard.type("on Monday");
  await expect.poll(() => stored(page)).toEqual(["Call Sam\non Monday"]);
  await expect(list(page)).toHaveText([/^Call Sam/]);
  // left without a word
  await page.getByRole("button", { name: "New note", exact: true }).click();
  await box(page).fill("\n\n");
  await page.getByRole("button", { name: "New note", exact: true }).click();
  await expect(box(page)).toHaveValue("");
  await expect(list(page)).toHaveCount(2);
  await list(page).filter({ hasText: "Call Sam" }).click();
  await expect(list(page)).toHaveCount(1);
  expect(await stored(page)).toEqual(["Call Sam\non Monday"]);
  // nor is one left behind by going to another tab
  await page.getByRole("button", { name: "New note", exact: true }).click();
  await tab(page, "History");
  await tab(page, "Scratchpad");
  await expect(list(page)).toHaveText([/^Call Sam/]);
});

test("switching note or tab, or leaving the window, saves at once", async ({ page }) => {
  await open(page, { notes });
  await tab(page, "Scratchpad");
  await page.clock.install(); // the pause after typing never comes
  await box(page).fill("Ideas, changed");
  expect(await calls(page, "save_note")).toHaveLength(0);
  await list(page).filter({ hasText: "Shopping" }).click();
  await lastCall(page, "save_note").toEqual({ id: 2, text: "Ideas, changed" });
  await box(page).fill("Shopping, changed");
  await tab(page, "History");
  await lastCall(page, "save_note").toEqual({ id: 1, text: "Shopping, changed" });
  // back again: the note that was open
  await tab(page, "Scratchpad");
  await expect(box(page)).toHaveValue("Shopping, changed");
  await box(page).fill("Shopping, again");
  await page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await lastCall(page, "save_note").toEqual({ id: 1, text: "Shopping, again" });
});

test("a slow save is not overtaken, and a new note is added once", async ({ page }) => {
  await open(page);
  await tab(page, "Scratchpad");
  await page.evaluate(() => void (window.mock.slow.save_note = 300));
  await page.getByRole("button", { name: "New note" }).click();
  await box(page).fill("first");
  const leave = () => page.evaluate(() => window.dispatchEvent(new Event("blur")));
  await leave();
  await box(page).fill("second");
  await leave();
  await expect.poll(() => stored(page)).toEqual(["second"]);
  expect(await calls(page, "save_note")).toEqual([
    { id: 0, text: "first" },
    { id: 1, text: "second" },
  ]);
});

test("a failed save says so and keeps the text, also after another tab", async ({ page }) => {
  await open(page, { notes });
  await tab(page, "Scratchpad");
  await fail(page, "save_note", "Couldn't save your note. Copy it to keep it safe.");
  await box(page).fill("not to be lost");
  await expect(page.getByText("Not saved. Couldn't save your note.")).toBeVisible();
  await tab(page, "History");
  await tab(page, "Scratchpad");
  await expect(box(page)).toHaveValue("not to be lost");
  await page.evaluate(() => {
    delete window.mock.fail.save_note;
  });
  await page.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByText(/Not saved/)).toHaveCount(0);
  expect(await stored(page)).toEqual(["Shopping\nmilk and eggs", "not to be lost"]);
});

test("copy, and deleting asks first", async ({ page }) => {
  await open(page, { notes });
  await tab(page, "Scratchpad");
  await page.getByRole("button", { name: "Copy" }).click();
  await lastCall(page, "copy").toEqual({ text: "Ideas for Friday" });
  await page.getByRole("button", { name: "Delete…" }).click();
  await page.getByRole("button", { name: "Cancel" }).click();
  expect(await calls(page, "delete_note")).toHaveLength(0);
  await box(page).fill("changed just before");
  await page.getByRole("button", { name: "Delete…" }).click();
  await page.getByRole("button", { name: "Delete note" }).click();
  await lastCall(page, "delete_note").toEqual({ id: 2 });
  await expect(list(page)).toHaveText([/Shopping/]);
  await expect(box(page)).toHaveValue("Shopping\nmilk and eggs");
  expect(await stored(page)).toEqual(["Shopping\nmilk and eggs"]);
});

test("the backend is told when the note's text has the focus", async ({ page }) => {
  await open(page, { notes });
  await tab(page, "Scratchpad");
  expect(await calls(page, "scratchpad_focus")).not.toContainEqual({ focused: true });
  await box(page).click();
  await lastCall(page, "scratchpad_focus").toEqual({ focused: true });
  await list(page).first().click();
  await lastCall(page, "scratchpad_focus").toEqual({ focused: false });
  await box(page).click();
  await lastCall(page, "scratchpad_focus").toEqual({ focused: true });
  await tab(page, "History");
  await lastCall(page, "scratchpad_focus").toEqual({ focused: false });
});

test("it fits the smallest window", async ({ page }) => {
  await page.setViewportSize({ width: 720, height: 520 });
  await open(page, { notes: [note(1, `A very long first line ${"without end ".repeat(20)}`)] });
  await tab(page, "Scratchpad");
  await expect(page.getByRole("button", { name: "Delete…" })).toBeInViewport({ ratio: 1 });
  expect(await page.locator("main").evaluate((m) => m.scrollWidth <= m.clientWidth)).toBe(true);
});
