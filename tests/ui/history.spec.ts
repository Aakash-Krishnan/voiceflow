import { expect, test } from "@playwright/test";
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
