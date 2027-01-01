import { expect, test, type Page } from "@playwright/test";
import { calls, fail, lastCall, open, tab } from "./helpers";

const record = (name: string) => `Change the shortcut for ${name}`;

test("changing a setting saves it", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  await page.getByRole("switch", { name: "Play sounds" }).click();
  await expect(page.getByRole("switch", { name: "Play sounds" })).not.toBeChecked();
  await lastCall(page, "save_settings").toMatchObject({ settings: { sounds: false, cleanup: true } });
  await page.getByLabel("Microphone").selectOption("Desk microphone");
  await lastCall(page, "save_settings").toMatchObject({ settings: { sounds: false, device: "Desk microphone" } });
});

test("the pill can be turned off and on again", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const toggle = page.getByRole("switch", { name: "Always show the bar" });
  await expect(toggle).toBeChecked();
  await expect(page.getByText("A small pill that shows VoiceFlow is ready. Drag it to the bottom, left or right.")).toBeVisible();
  await toggle.click();
  await lastCall(page, "save_settings").toMatchObject({ settings: { always_show_bar: false } });
  await toggle.click();
  await lastCall(page, "save_settings").toMatchObject({ settings: { always_show_bar: true } });
});

test("typing while speaking can be turned off", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const toggle = page.getByRole("switch", { name: "Type while I speak" });
  await expect(toggle).toBeChecked();
  await expect(page.getByText("Otherwise the text is inserted when you finish.", { exact: true })).toBeVisible();
  await toggle.click();
  await lastCall(page, "save_settings").toMatchObject({ settings: { live_typing: false } });
});

test("smart formatting is on, and can be turned off", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const toggle = page.getByRole("switch", { name: "Smart formatting" });
  await expect(toggle).toBeChecked();
  await expect(page.getByText("Say “bullet point”, “new line” or “no, I meant Friday” and it is written that way. English only.")).toBeVisible();
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await lastCall(page, "save_settings").toMatchObject({ settings: { smart_format: false, cleanup: true } });
});

test("a mouse button can be chosen for push to talk, and turned off again", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const select = page.getByRole("combobox", { name: "Mouse button" });
  await expect(select).toHaveValue("");
  await expect(select.getByRole("option")).toHaveText(["Off", "Middle button", "Back button", "Forward button"]);
  await expect(page.getByText("The button then no longer does its usual job.")).toBeVisible();
  await select.selectOption("back");
  await lastCall(page, "save_settings").toMatchObject({ settings: { mouse_button: "back", hold_shortcut: "Ctrl+Shift" } });
  await expect(select).toHaveValue("back");
  await select.selectOption("Off");
  await lastCall(page, "save_settings").toMatchObject({ settings: { mouse_button: "" } });
});

test("pressing Enter by voice is off, and can be turned on", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const toggle = page.getByRole("switch", { name: "Press Enter when I say so" });
  await expect(toggle).not.toBeChecked();
  await expect(page.getByText("End with “press enter” and Enter is pressed after the text")).toBeVisible();
  await toggle.click();
  await expect(toggle).toBeChecked();
  await lastCall(page, "save_settings").toMatchObject({ settings: { press_enter: true, smart_format: true } });
});

test("suggesting words from corrections is on, and can be turned off", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const toggle = page.getByRole("switch", { name: "Suggest words from my corrections" });
  await expect(toggle).toBeChecked();
  await expect(page.getByText("Only edits made there are looked at.")).toBeVisible();
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await lastCall(page, "save_settings").toMatchObject({ settings: { learn_words: false, cleanup: true } });
});

test("a new shortcut is recorded while the old ones are paused", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const button = page.getByRole("button", { name: record("Push to talk") });
  await button.click();
  await expect(button).toHaveText("Press the new shortcut…");
  await lastCall(page, "pause_shortcuts").toEqual({ paused: true });
  await page.keyboard.press("Control+Shift+KeyD");
  await lastCall(page, "save_settings").toMatchObject({ settings: { hold_shortcut: "Ctrl+Shift+KeyD" } });
  await lastCall(page, "pause_shortcuts").toEqual({ paused: false });
  await expect(button).toHaveText("CtrlShiftD");
});

test("push to talk can be modifiers alone, accepted when they are let go", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const button = page.getByRole("button", { name: record("Push to talk") });
  await button.click();
  // one modifier by itself is not enough
  await page.keyboard.press("Control");
  await expect(button).toHaveText("Press the new shortcut…");
  await page.keyboard.down("Alt");
  await page.keyboard.down("Control");
  expect(await calls(page, "save_settings")).toHaveLength(0);
  await page.keyboard.up("Control");
  await page.keyboard.up("Alt");
  await lastCall(page, "save_settings").toMatchObject({ settings: { hold_shortcut: "Ctrl+Alt" } });
  await expect(button).toHaveText("CtrlAlt");
  expect(await calls(page, "save_settings")).toHaveLength(1);
  await expect(page.getByText("Or tap it twice to talk hands-free")).toBeVisible();
});

test("the other shortcuts need a main key", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const button = page.getByRole("button", { name: record("Hands-free") });
  await button.click();
  await page.keyboard.press("Control+Shift");
  await expect(button).toHaveText("Press the new shortcut…");
  expect(await calls(page, "save_settings")).toHaveLength(0);
});

test("a shortcut with a main key says that typing waits", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const button = page.getByRole("button", { name: record("Push to talk") });
  await button.click();
  await page.keyboard.press("Control+Shift+Space");
  await expect(page.getByText("Hands-free only. Otherwise the text is inserted when you finish.")).toBeVisible();
  await expect(page.getByText("Or tap it twice")).toHaveCount(0);
});

test.describe("on a Mac", () => {
  test.use({ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0) AppleWebKit/605.1.15" });

  test("a mouse button is said to keep its usual job", async ({ page }) => {
    await open(page);
    await tab(page, "Settings");
    await expect(page.getByText("It still does its usual job as well.")).toBeVisible();
  });

  test("Fn is offered, since the page can't record it", async ({ page }) => {
    await open(page);
    await tab(page, "Settings");
    await page.getByRole("button", { name: "Use Fn" }).click();
    await lastCall(page, "save_settings").toMatchObject({ settings: { hold_shortcut: "Fn" } });
    await expect(page.getByRole("button", { name: record("Push to talk") })).toHaveText("Fn");
    await expect(page.getByRole("button", { name: "Use Fn" })).toHaveCount(0);
  });
});

test("Escape and leaving the button stop recording", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const button = page.getByRole("button", { name: record("Hands-free") });
  await button.click();
  await page.keyboard.press("Escape");
  await expect(button).toHaveText("CtrlAltShiftSpace");
  await button.press("Enter");
  await expect(button).toHaveText("Press the new shortcut…");
  await page.getByRole("heading", { name: "Settings" }).click();
  await expect(button).toHaveText("CtrlAltShiftSpace");
  await lastCall(page, "pause_shortcuts").toEqual({ paused: false });
  expect(await calls(page, "save_settings")).toHaveLength(0);
});

test("a rejected shortcut says why and keeps the old one", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  await fail(page, "save_settings", "Another app is already using F8");
  const button = page.getByRole("button", { name: record("Push to talk") });
  await button.click();
  await page.keyboard.press("F8");
  await expect(page.getByText("Another app is already using F8")).toBeVisible();
  await expect(button).toHaveText("CtrlShift");
});

test("a shortcut that was taken at startup is pointed out", async ({ page }) => {
  await open(page, { startupProblem: "Another app is already using Ctrl+Shift+Space." });
  await expect(page.getByRole("alert")).toContainText("Another app is already using");
});

test("the log can be shown, and its place is said if it can't", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  await page.getByRole("button", { name: "Show log" }).click();
  await lastCall(page, "show_log").toBeDefined();
  await fail(page, "show_log", "Couldn't open the folder. The log is at C:\\data\\voiceflow.log");
  await page.getByRole("button", { name: "Show log" }).click();
  await expect(page.getByText("The log is at")).toBeVisible();
});

test("a language that needs a download shows progress, then is chosen", async ({ page }) => {
  await open(page);
  await tab(page, "Settings");
  const language = page.getByLabel("Language I speak");
  await language.selectOption("fr");
  await expect(page.getByText("French needs a 32 MB speech model.")).toBeVisible();
  expect(await calls(page, "save_settings")).toHaveLength(0);
  await page.getByRole("button", { name: "Download" }).click();
  await lastCall(page, "download_pack").toEqual({ file: "fr-de.gz", language: "fr" });
  await page.evaluate(() => window.mock.progress(40));
  await expect(page.getByRole("progressbar")).toHaveAttribute("value", "40");
  // a setting changed while the download runs must survive it
  await page.getByRole("switch", { name: "Play sounds" }).click();
  await expect(page.getByRole("switch", { name: "Play sounds" })).not.toBeChecked();
  await page.evaluate(() => window.mock.finishDownload());
  await expect(page.getByRole("progressbar")).toHaveCount(0);
  await expect(language).toHaveValue("fr");
  expect(await page.evaluate(() => window.mock.state.settings)).toMatchObject({ language: "fr", sounds: false });
  await expect(language).toHaveValue("fr");
  await expect(page.getByText("Downloaded, 32 MB")).toBeVisible();
});

const english = { file: "en.gz", name: "English and Russian", langs: ["en", "ru"], bytes: 33_000_000, installed: true, bundled: true, damaged: false };
const french = { file: "fr-de.gz", name: "French, German", langs: ["fr", "de"], bytes: 32_000_000, installed: false, bundled: false, damaged: false };

async function startFrench(page: Page) {
  await open(page, { packs: [english, french] });
  await tab(page, "Settings");
  await page.getByLabel("Language I speak").selectOption("fr");
  await page.getByRole("button", { name: "Download" }).click();
  await page.evaluate(() => window.mock.progress(40));
  await expect(page.getByRole("progressbar")).toHaveAttribute("value", "40");
}

test("a language picked during a download is not overridden", async ({ page }) => {
  await startFrench(page);
  await page.getByLabel("Language I speak").selectOption("ru");
  await lastCall(page, "set_language").toEqual({ language: "ru" });
  await page.evaluate(() => window.mock.finishDownload());
  await expect(page.getByRole("progressbar")).toHaveCount(0);
  await expect(page.getByLabel("Language I speak")).toHaveValue("ru");
});

test("a download keeps its progress when the screen is left, and isn't started again", async ({ page }) => {
  await startFrench(page);
  await tab(page, "History");
  await tab(page, "Settings");
  await expect(page.getByRole("progressbar")).toHaveAttribute("value", "40");
  await expect(page.getByRole("button", { name: "Download" })).toHaveCount(0);
  // another language of the same pack
  await page.getByLabel("Language I speak").selectOption("de");
  await expect(page.getByRole("button", { name: "Download" })).toHaveCount(0);
  await lastCall(page, "download_pack").toEqual({ file: "fr-de.gz", language: "de" });
  await tab(page, "History");
  await page.evaluate(() => window.mock.finishDownload());
  await tab(page, "Settings");
  await expect(page.getByRole("progressbar")).toHaveCount(0);
  await expect(page.getByLabel("Language I speak")).toHaveValue("de");
  expect(await page.evaluate(() => window.mock.state.downloads.packs)).toEqual({});
});

test("follows a language chosen on the pill, and a download started there", async ({ page }) => {
  await open(page, { packs: [english, french] });
  await tab(page, "Settings");
  const language = page.getByLabel("Language I speak");
  await page.evaluate(() => window.mock.setLanguage("ru"));
  await expect(language).toHaveValue("ru");
  // saving another setting afterwards must not bring the old language back
  await page.getByRole("switch", { name: "Play sounds" }).click();
  await lastCall(page, "save_settings").toMatchObject({ settings: { language: "ru", sounds: false } });

  await page.evaluate(() => window.mock.download("fr-de.gz", "de"));
  await page.evaluate(() => window.mock.progress(70));
  await expect(page.getByRole("progressbar")).toHaveAttribute("value", "70");
  await expect(language).toHaveValue("de");
  await page.evaluate(() => window.mock.finishDownload("Couldn't download. Check your internet connection."));
  await expect(page.getByRole("alert")).toContainText("German: Couldn't download.");
  await expect(language).toHaveValue("ru");
  await page.getByRole("button", { name: "Try again" }).click();
  await page.evaluate(() => window.mock.finishDownload());
  await expect(language).toHaveValue("de");
  await expect(page.getByText("Downloaded, 32 MB")).toBeVisible();
});

test("a chosen language whose model is damaged can be downloaded again", async ({ page }) => {
  await open(page, { settings: { language: "fr" }, packs: [english, { ...french, damaged: true }] });
  await tab(page, "Settings");
  await expect(page.getByRole("alert")).toContainText("The speech model for French is damaged.");
  await page.getByRole("button", { name: "Download" }).click();
  await lastCall(page, "download_pack").toEqual({ file: "fr-de.gz", language: "fr" });
});

test("dark and light use different colours", async ({ page }) => {
  await open(page);
  const colour = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  await page.emulateMedia({ colorScheme: "light" });
  await expect.poll(colour).toBe("rgb(247, 245, 240)");
  await page.emulateMedia({ colorScheme: "dark" });
  await expect.poll(colour).toBe("rgb(22, 27, 25)");
});
