// The little of Node that playwright.config.ts uses, so that @types/node isn't needed.
declare module "node:fs" {
  export function existsSync(path: string): boolean;
  export function readdirSync(path: string): string[];
}
declare const process: { env: Record<string, string | undefined> };
