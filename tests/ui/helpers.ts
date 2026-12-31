import { expect, type Page } from "@playwright/test";
import type { Entry } from "../../src/api";
import type { MockOptions } from "./mock";

export async function open(page: Page, options: MockOptions = {}, path = "/") {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.addInitScript((o) => (window.mockOptions = o), options);
  await page.goto(path);
  return errors;
}

export const tab = (page: Page, name: string) => page.getByRole("navigation").getByRole("button", { name }).click();

export const entry = (id: number, text: string): Entry => ({
  id,
  created: Date.now() - (1000 - id) * 1000,
  text,
  language: "en",
  seconds: 3,
  has_audio: true,
});

/** The arguments of every call to one command so far. */
export const calls = (page: Page, cmd: string) =>
  page.evaluate((c) => window.mock.calls.filter((call) => call.cmd === c).map((call) => call.args), cmd);

export const lastCall = (page: Page, cmd: string) => expect.poll(async () => (await calls(page, cmd)).at(-1));

export const fail = (page: Page, cmd: string, message: string) =>
  page.evaluate(([c, m]) => void (window.mock.fail[c] = m), [cmd, message]);
