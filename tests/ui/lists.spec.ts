import { expect, test } from "@playwright/test";
import { open, tab } from "./helpers";

test("add, edit and delete a word", async ({ page }) => {
  await open(page);
  await tab(page, "Dictionary");
  await expect(page.getByRole("heading", { name: "No words yet" })).toBeVisible();
  await page.getByLabel("Word", { exact: true }).fill("Raghunathan");
  await page.getByLabel("Replace this (optional)").fill("Gunathan");
  await page.getByRole("button", { name: "Add" }).click();
  const item = page.getByRole("listitem");
  await expect(item).toContainText("Gunathan → Raghunathan");
  await expect(page.getByLabel("Word", { exact: true })).toHaveValue("");

  await item.getByRole("button", { name: "Edit" }).click();
  await page.getByLabel("Word", { exact: true }).fill("Priyanka");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(item).toContainText("Gunathan → Priyanka");

  // deleting the word being edited must not leave it in the form, where Save would bring it back
  await item.getByRole("button", { name: "Edit" }).click();
  await item.getByRole("button", { name: "Delete" }).click();
  await expect(item).toHaveCount(0);
  await expect(page.getByLabel("Word", { exact: true })).toHaveValue("");
  await expect(page.getByRole("button", { name: "Add" })).toBeVisible();
});

test("add, edit and delete a snippet", async ({ page }) => {
  await open(page);
  await tab(page, "Snippets");
  await page.getByLabel("When you say").fill("my email");
  await page.getByLabel("Write").fill("me@example.com");
  await page.getByRole("button", { name: "Add" }).click();
  const item = page.getByRole("listitem");
  await expect(item).toContainText("me@example.com");
  await item.getByRole("button", { name: "Edit" }).click();
  await page.getByLabel("Write").fill("you@example.com");
  await page.getByRole("button", { name: "Save" }).click();
  await expect(item).toContainText("you@example.com");
  await item.getByRole("button", { name: "Delete" }).click();
  await expect(page.getByRole("heading", { name: "No snippets yet" })).toBeVisible();
});
