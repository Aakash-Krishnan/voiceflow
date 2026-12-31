import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { api, type Downloads, type Pack } from "./api";

const NONE: Downloads = { packs: {}, wanted: null };

/** Whether nothing but how far the downloads are has changed, so that the models are the same. */
function onlyProgress(before: Downloads, now: Downloads) {
  const files = Object.keys(now.packs);
  const same = files.join() === Object.keys(before.packs).join() && files.every((f) => now.packs[f].error === before.packs[f].error);
  return same && files.some((f) => now.packs[f].percent !== before.packs[f].percent);
}

/**
 * The speech models, and what is being downloaded. Rust keeps both, so that the pill and the main window show the same.
 * `packs` is null until loaded. They are asked for again when a download starts or ends, or a model is removed or found
 * to be damaged, and when `refresh` changes.
 */
export function useModels(refresh?: unknown) {
  const [downloads, setDownloads] = useState(NONE);
  const [packs, setPacks] = useState<Pack[] | null>(null);
  /** Counts the events that may have changed which models are here: not each step of a download. */
  const [changes, setChanges] = useState(0);

  useEffect(() => {
    let before = NONE;
    let heard = false;
    const show = (now: Downloads) => {
      setDownloads(now);
      if (!onlyProgress(before, now)) setChanges((n) => n + 1);
      before = now;
    };
    const unlisten = listen<Downloads>("downloads", ({ payload }) => {
      heard = true;
      show(payload);
    });
    // Asked once it is listening, so that no change is missed in between. A newer event wins.
    void unlisten.then(async () => {
      const now = await api.downloads();
      if (!heard) show(now);
    });
    return () => void unlisten.then((stop) => stop());
  }, []);

  useEffect(() => {
    let current = true;
    void api.packs().then(
      (loaded) => current && setPacks(loaded),
      () => current && setPacks((old) => old ?? []),
    );
    return () => void (current = false);
  }, [changes, refresh]);

  return { packs, downloads };
}
