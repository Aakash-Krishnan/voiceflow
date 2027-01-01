import { expect, test, type Page } from "@playwright/test";
import type { Pack } from "../../src/api";
import { lastCall, open, tab } from "./helpers";

test.use({ viewport: { width: 900, height: 700 } });

const english: Pack = { file: "en.gz", name: "English, Russian", langs: ["en", "ru"], bytes: 33_000_000, installed: true, bundled: true, damaged: false };
const spanish: Pack = { file: "es.gz", name: "Spanish", langs: ["es"], bytes: 32_000_000, installed: true, bundled: true, damaged: false };
const plus: Pack = { file: "plus.gguf", name: "English Plus", langs: ["en-plus"], bytes: 527_797_280, installed: false, bundled: false, damaged: false };
const note = "More accurate than English. English only, and uses about 1 GB of memory.";

const here = { ...plus, installed: true };
const row = (page: Page, name: string) => page.getByTestId("languages").getByRole("listitem").filter({ hasText: new RegExp(`^${name}`) });
const names = (page: Page) => page.getByTestId("languages").getByTestId("name").allTextContents();

async function openList(page: Page, options: Parameters<typeof open>[1]) {
  await open(page, options, "/bar.html");
  await page.getByRole("button", { name: /^Language: / }).click();
  await expect(row(page, "English Plus")).toBeVisible();
}

test("the settings offer it directly under English, say what it costs, and download it like a language", async ({ page }) => {
  await open(page, { packs: [english, spanish, plus] });
  await tab(page, "Settings");
  const language = page.getByLabel("Language I speak");
  await expect(language.locator("option").nth(1)).toHaveText("English");
  await expect(language.locator("option").nth(2)).toHaveText("English Plus (528 MB download)");
  await language.selectOption("en-plus");
  await expect(page.getByText("English Plus needs a 528 MB speech model.")).toContainText(note);
  await page.getByRole("button", { name: "Download" }).click();
  await lastCall(page, "download_pack").toEqual({ file: "plus.gguf", language: "en-plus" });
  await page.evaluate(() => window.mock.progress(40));
  await expect(page.getByRole("progressbar", { name: "Downloading English Plus" })).toHaveAttribute("value", "40");
  await page.evaluate(() => window.mock.finishDownload());
  await expect(language).toHaveValue("en-plus");
  await expect(language.locator("option").nth(2)).toHaveText("English Plus");
  await expect(page.getByText("Downloaded, 528 MB")).toBeVisible();
  const spoken = page.getByRole("group", { name: "Languages I speak" }).getByRole("checkbox");
  await expect(spoken.nth(1)).toHaveAccessibleName("English Plus");
});

test("a damaged copy says that plain English is used meanwhile", async ({ page }) => {
  await open(page, { packs: [english, { ...plus, damaged: true }], settings: { language: "en-plus" } });
  await tab(page, "Settings");
  await expect(page.getByRole("alert")).toContainText("The speech model for English Plus is damaged.");
  await expect(page.getByRole("alert")).toContainText("Plain English is used until then.");
});

test("auto-detect names English Plus in English's place", async ({ page }) => {
  await open(page, { packs: [english, spanish, here], settings: { languages: ["en", "es", "en-plus"] } });
  await tab(page, "Settings");
  await expect(page.getByLabel("Language I speak").locator("option").first()).toHaveText("Auto-detect (Spanish, English Plus)");
});

test("the pill's list has it under English once it is downloaded", async ({ page }) => {
  await openList(page, { packs: [english, spanish, here] });
  await expect(page.getByRole("list", { name: "Ready to use" }).getByTestId("name")).toHaveText(["English", "English Plus", "Russian", "Spanish"]);
});

test("the pill's list has it first among those to download, and search finds it", async ({ page }) => {
  const dutch: Pack = { ...spanish, file: "nl.gz", name: "Dutch", langs: ["nl"], installed: false, bundled: false };
  await openList(page, { packs: [english, spanish, dutch, plus] });
  const section = (name: string) => page.getByRole("list", { name }).getByTestId("name");
  await expect(section("More languages")).toHaveText(["English Plus", "Dutch"]);
  await expect(section("Ready to use")).toHaveText(["English", "Russian", "Spanish"]);
  await expect(row(page, "English Plus")).toContainText("528 MB");
  await expect(row(page, "English Plus")).toContainText(note);
  await expect(row(page, "English Plus").getByRole("img", { name: "Download" })).toBeVisible();
  await page.getByRole("combobox", { name: "Search languages" }).fill("english");
  expect(await names(page)).toEqual(["English", "English Plus"]);
  await row(page, "English Plus").getByRole("button").click();
  await lastCall(page, "download_pack").toEqual({ file: "plus.gguf", language: "en-plus" });
  await page.evaluate(() => window.mock.progress(40));
  await expect(row(page, "English Plus")).toContainText("40%");
  await expect(page.getByTestId("ring")).toBeVisible();
});

test("the pill shows EN+ when it is chosen", async ({ page }) => {
  await open(page, { packs: [english, here], settings: { language: "en-plus" } }, "/bar.html");
  await expect(page.getByRole("button", { name: /^Language: / })).toHaveText("EN+");
  await expect(page.getByRole("button", { name: /^Language: / })).toHaveAccessibleName("Language: English Plus. Choose a language");
});
