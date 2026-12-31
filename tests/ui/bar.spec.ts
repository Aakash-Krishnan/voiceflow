import { expect, test, type Page } from "@playwright/test";
import type { Preview, Status } from "../../src/api";
import { lastCall, open } from "./helpers";

test.use({ viewport: { width: 260, height: 64 } });

const status = (page: Page, change: Partial<Status>) =>
  page.evaluate((s) => window.mock.emit("status", s), { phase: "idle", level: 0, seconds: 0, message: "", sounds: true, preview: true, language: null, ...change });

test("the Flow Bar in each phase", async ({ page }) => {
  // Without the resting pill, which has tests of its own, nothing is left between dictations.
  const errors = await open(page, { settings: { always_show_bar: false } }, "/bar.html");
  await expect(page.locator("#root")).toBeEmpty();
  // the first event can arrive before the bar is listening
  await expect(async () => {
    await status(page, { phase: "listening", seconds: 65, level: 0.5 });
    await expect(page.locator("time")).toHaveText("1:05", { timeout: 200 });
  }).toPass();
  await page.getByRole("button", { name: "Finish and paste" }).click();
  await lastCall(page, "dictate").toEqual({ action: "finish" });
  await page.getByRole("button", { name: "Cancel" }).click();
  await lastCall(page, "dictate").toEqual({ action: "cancel" });

  for (const [change, text] of [
    [{ phase: "working" }, "Writing…"],
    [{ phase: "pasted" }, "Done"],
    [{ phase: "copied", message: "Copied. Paste it where you want." }, "Copied. Paste it where you want."],
    [{ phase: "error", message: "No sound from the microphone. Is it muted?" }, "No sound from the microphone. Is it muted?"],
  ] as const) {
    await status(page, change);
    await expect(page.getByRole("status")).toHaveText(text);
  }
  await status(page, { phase: "idle" });
  await expect(page.locator("#root")).toBeEmpty();
  // the window stays see-through around the bar
  expect(await page.evaluate(() => getComputedStyle(document.body).backgroundColor)).toBe("rgba(0, 0, 0, 0)");
  expect(errors).toEqual([]);
});

test("Writing can still be cancelled", async ({ page }) => {
  await open(page, {}, "/bar.html");
  await expect(async () => {
    await status(page, { phase: "working" });
    await expect(page.getByRole("status")).toHaveText("Writing…", { timeout: 200 });
  }).toPass();
  await page.getByRole("button", { name: "Cancel" }).click();
  await lastCall(page, "dictate").toEqual({ action: "cancel" });
});

test.describe("at a larger text size", () => {
  test.use({ deviceScaleFactor: 1.5 });

  test("the window is made to fit the bar, however small it was", async ({ page }) => {
    await page.setViewportSize({ width: 40, height: 20 });
    await open(page, {}, "/bar.html");
    const bar = page.locator("#root > div");
    const fits = async () => {
      const box = (await bar.boundingBox())!;
      await lastCall(page, "fit_bar").toEqual({ width: Math.ceil(box.width * 1.5), height: Math.ceil(box.height * 1.5) });
      return box;
    };
    await expect(async () => {
      await status(page, { phase: "listening" });
      await expect(bar).toBeVisible({ timeout: 200 });
    }).toPass();
    expect((await fits()).width).toBeCloseTo(420, 0);
    await status(page, { phase: "pasted" });
    await expect(bar).toHaveText("Done");
    expect((await fits()).width).toBeLessThan(100);
    await status(page, { phase: "error", message: "The speech model for this language isn't downloaded. ".repeat(2) });
    await expect(bar).toContainText("speech model");
    const long = await fits();
    expect(long.width).toBeCloseTo(250, 0);
    expect(long.height).toBeGreaterThan(44);
  });
});

const heard = (page: Page, preview: Preview) => page.evaluate((p) => window.mock.emit("preview", p), preview);

test.describe("the live text", () => {
  test.use({ viewport: { width: 420, height: 200 } });

  const listening = (page: Page) =>
    expect(async () => {
      await status(page, { phase: "listening" });
      await expect(page.getByTestId("preview")).toBeVisible({ timeout: 200 });
    }).toPass();

  const sentences = (from: number, to: number) =>
    Array.from({ length: to - from }, (_, i) => `This is sentence number ${from + i} of a long dictation.`).join(" ");
  const scroll = (page: Page) =>
    page.getByTestId("preview").evaluate((el) => ({
      top: el.scrollTop,
      gap: el.scrollHeight - el.clientHeight - el.scrollTop,
      height: el.clientHeight,
      mask: getComputedStyle(el).maskImage,
    }));
  const atBottom = (page: Page) => expect.poll(async () => (await scroll(page)).gap).toBeLessThan(1);
  const latest = (page: Page) => page.getByRole("button", { name: "Jump to latest" });

  async function start(page: Page) {
    const errors = await open(page, {}, "/bar.html");
    await listening(page);
    return errors;
  }

  test("wraps, dimming the words that may change", async ({ page }) => {
    await start(page);
    const words = page.getByTestId("preview");
    await expect(words).toHaveText("Listening…");
    expect((await scroll(page)).height).toBe(20);
    await heard(page, { settled: "Can you send", changing: " me the" });
    await expect(words).toHaveText("Can you send me the");
    await expect(words.getByText("me the")).toHaveCSS("opacity", "0.5");
    await expect(words.getByText("Can you send")).toHaveCSS("opacity", "1");
    expect((await scroll(page)).height).toBe(20);
    // no announcement for every update
    await expect(page.locator("[aria-live], [role=status]")).toHaveCount(0);
  });

  test("grows to five lines and no further, its bottom staying put", async ({ page }) => {
    const errors = await start(page);
    const bar = page.locator("#root > div");
    const one = (await bar.boundingBox())!;
    expect(one.width).toBe(420);
    await heard(page, { settled: sentences(0, 3), changing: "" });
    await expect.poll(async () => (await scroll(page)).height).toBeGreaterThan(20);
    await heard(page, { settled: sentences(0, 40), changing: " the newest ones" });
    await expect.poll(async () => (await scroll(page)).height).toBe(100);
    const full = (await bar.boundingBox())!;
    expect(full.y + full.height).toBe(one.y + one.height);
    expect(full.height).toBe(one.height + 80);
    await lastCall(page, "fit_bar").toEqual({ width: 420, height: Math.ceil(full.height) });
    await atBottom(page);
    await expect(page.getByText("the newest ones")).toBeInViewport();
    expect((await scroll(page)).mask).toContain("gradient");
    await expect(latest(page)).toHaveCount(0);
    await heard(page, { settled: sentences(0, 500), changing: "" });
    await atBottom(page);
    expect((await bar.boundingBox())!.height).toBe(full.height);
    expect(errors).toEqual([]);
  });

  test("does not get shorter while words are being corrected", async ({ page }) => {
    await start(page);
    const height = () => page.getByTestId("preview").evaluate((el) => el.clientHeight);
    await heard(page, { settled: "", changing: sentences(0, 2) });
    const tall = await height();
    await heard(page, { settled: "", changing: "Fewer words" });
    await expect(page.getByTestId("preview")).toHaveText("Fewer words");
    expect(await height()).toBe(tall);
  });

  test("words arriving just as the user scrolls up do not pull them back", async ({ page }) => {
    await start(page);
    await heard(page, { settled: sentences(0, 20), changing: "" });
    await atBottom(page);
    // the wheel has turned, but the page has not scrolled yet
    await page.getByTestId("preview").evaluate((el) => el.dispatchEvent(new WheelEvent("wheel", { deltaY: -100, bubbles: true })));
    await heard(page, { settled: sentences(0, 30), changing: "" });
    await expect(latest(page)).toBeVisible();
    await expect.poll(async () => (await scroll(page)).gap).toBeGreaterThan(20);
  });

  test("stays where the user scrolled up to, until they come back down", async ({ page }) => {
    await start(page);
    await heard(page, { settled: sentences(0, 20), changing: "" });
    await atBottom(page);
    await page.getByTestId("preview").hover();
    await page.mouse.wheel(0, -120);
    await expect(latest(page)).toBeVisible();
    await expect.poll(async () => (await scroll(page)).gap).toBeGreaterThan(100);
    const { top } = await scroll(page);
    await heard(page, { settled: sentences(0, 30), changing: " still talking" });
    await expect(page.getByTestId("preview")).toContainText("still talking");
    await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
    expect((await scroll(page)).top).toBe(top);

    await latest(page).click();
    await atBottom(page);
    await expect(latest(page)).toHaveCount(0);
    await heard(page, { settled: sentences(0, 40), changing: "" });
    await atBottom(page);

    // scrolling back to the bottom by hand follows again too
    await page.getByTestId("preview").hover();
    await page.mouse.wheel(0, -120);
    await expect(latest(page)).toBeVisible();
    await page.mouse.wheel(0, 2000);
    await expect(latest(page)).toHaveCount(0);
    await heard(page, { settled: sentences(0, 50), changing: "" });
    await atBottom(page);

    // the top has no fade: there is nothing above
    await page.mouse.wheel(0, -20000);
    await expect.poll(async () => (await scroll(page)).top).toBe(0);
    await expect.poll(async () => (await scroll(page)).mask).toBe("none");
  });

  test("keeps line breaks, with room between paragraphs", async ({ page }) => {
    await start(page);
    await heard(page, { settled: "Thanks,\nSam", changing: " and\n\nnext part" });
    const lines = page.getByTestId("preview").locator("p");
    await expect(lines).toHaveText(["Thanks,", "Sam and", "next part"]);
    const [first, second, third] = await Promise.all([0, 1, 2].map(async (i) => (await lines.nth(i).boundingBox())!));
    expect(second.y - first.y - first.height).toBeGreaterThan(3);
    expect(third.y - second.y - second.height).toBeGreaterThan(3);
    await expect(lines.nth(1).getByText("and")).toHaveCSS("opacity", "0.5");
  });

  test("keeps the text while writing, and starts over for the next dictation", async ({ page }) => {
    await start(page);
    await heard(page, { settled: sentences(0, 20), changing: "" });
    await atBottom(page);
    await page.getByTestId("preview").hover();
    await page.mouse.wheel(0, -120);
    await expect(latest(page)).toBeVisible();
    const { top } = await scroll(page);

    await status(page, { phase: "working" });
    await expect(page.getByRole("status")).toHaveText("Writing…");
    await expect(page.getByTestId("preview")).toContainText("sentence number 19");
    expect((await scroll(page)).top).toBe(top);
    await expect(page.getByRole("button", { name: "Finish and paste" })).toHaveCount(0);
    await page.getByRole("button", { name: "Cancel" }).click();
    await lastCall(page, "dictate").toEqual({ action: "cancel" });

    await status(page, { phase: "pasted" });
    await expect(page.getByTestId("preview")).toHaveCount(0);
    await status(page, { phase: "idle" });
    await status(page, { phase: "listening" });
    await expect(page.getByTestId("preview")).toHaveText("Listening…");
    await expect(latest(page)).toHaveCount(0);
    await heard(page, { settled: sentences(0, 20), changing: "" });
    await atBottom(page);
  });
});

test.describe("a text box has the keyboard, or not", () => {
  test.use({ viewport: { width: 420, height: 200 } });

  const listening = (page: Page, preview: boolean) =>
    expect(async () => {
      await status(page, { phase: "listening", preview, seconds: 4 });
      await expect(page.locator("time")).toHaveText("0:04", { timeout: 200 });
    }).toPass();
  const words = (page: Page) => page.getByTestId("preview");
  const size = async (page: Page) => (await page.locator("#root > div").boundingBox())!;

  test("with one the bar is small: cancel, waveform, time and finish", async ({ page }) => {
    const errors = await open(page, {}, "/bar.html");
    await listening(page, false);
    await expect(words(page)).toHaveCount(0);
    await heard(page, { settled: "Already in the text box", changing: "" });
    await expect(page.locator("#root")).not.toContainText("Already");
    const box = await size(page);
    expect(box.width).toBeLessThan(240);
    expect(box.height).toBeLessThan(50);
    await lastCall(page, "fit_bar").toEqual({ width: Math.ceil(box.width), height: Math.ceil(box.height) });
    await page.getByRole("button", { name: "Finish and paste" }).click();
    await lastCall(page, "dictate").toEqual({ action: "finish" });
    await page.getByRole("button", { name: "Cancel" }).click();
    await lastCall(page, "dictate").toEqual({ action: "cancel" });
    await status(page, { phase: "working", preview: false });
    await expect(page.getByRole("status")).toHaveText("Writing…");
    await expect(words(page)).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("the words come and go with it, and are all there when they come back", async ({ page }) => {
    await open(page, {}, "/bar.html");
    await listening(page, false);
    await heard(page, { settled: "First part.", changing: " And" });
    await listening(page, true);
    await expect(words(page)).toHaveText("First part. And");
    await expect.poll(async () => (await size(page)).width).toBe(420);
    await listening(page, false);
    await expect(words(page)).toHaveCount(0);
    await heard(page, { settled: "First part. And the second.", changing: "" });
    await listening(page, true);
    await expect(words(page)).toHaveText("First part. And the second.");
  });

  test("copied says how to paste", async ({ page }) => {
    await open(page, {}, "/bar.html");
    await listening(page, true);
    await status(page, { phase: "copied", preview: false, message: "Copied. Click a text box and press Ctrl+V." });
    await expect(page.getByRole("status")).toHaveText("Copied. Click a text box and press Ctrl+V.");
    await expect(words(page)).toHaveCount(0);
  });

  test("done offers a copy where the words may not have appeared", async ({ page }) => {
    await open(page, {}, "/bar.html");
    await listening(page, true);
    await status(page, { phase: "check", preview: false });
    await expect(page.getByRole("status")).toHaveText("Done. Not there?");
    await page.getByRole("button", { name: "Copy" }).click();
    await lastCall(page, "dictate").toEqual({ action: "copy" });
    await status(page, { phase: "pasted", preview: false });
    await expect(page.getByRole("button", { name: "Copy" })).toHaveCount(0);
  });

  test("a password box found late takes the words off the screen at once", async ({ page }) => {
    await open(page, {}, "/bar.html");
    await listening(page, true);
    await heard(page, { settled: "hunter two", changing: "" });
    await expect(words(page)).toHaveText("hunter two");
    // as the Rust side does: no words, and no preview from here on
    await heard(page, { settled: "", changing: "" });
    await listening(page, false);
    await expect(page.locator("#root")).not.toContainText("hunter");
    await status(page, { phase: "working", preview: false });
    await expect(page.getByRole("status")).toHaveText("Writing…");
    await expect(page.locator("#root")).not.toContainText("hunter");
    await status(page, { phase: "pasted", preview: false });
    await expect(page.getByRole("button", { name: "Copy" })).toHaveCount(0);
  });
});
