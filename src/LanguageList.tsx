import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { api, type Downloads, type Pack } from "./api";
import { languageOptions, megabytes, ownName, searchLanguages } from "./format";

type Option = ReturnType<typeof languageOptions>[number] & { own: string | null };
type Props = {
  packs: Pack[] | null;
  downloads: Downloads;
  current: string;
  /** The tallest it may be, in CSS pixels. */
  height: number;
  /** A language was chosen: it is here, or has to be downloaded first. */
  onChoose: (option: Option) => void;
  onClose: () => void;
};

const heading = "px-2.5 pt-1.5 pb-0.5 text-[11px] font-semibold tracking-wide uppercase opacity-55";
const icon = "size-3.5 shrink-0";

/**
 * The languages to speak, with a search box: those whose model is here, then the rest. While it is on screen the bar
 * has the keyboard.
 */
export function LanguageList({ packs, downloads, current, height, onChoose, onClose }: Props) {
  const input = useRef<HTMLInputElement>(null);
  const [query, setQuery] = useState("");
  /** The row the arrows are on. */
  const [at, setAt] = useState(0);

  useEffect(() => {
    input.current?.focus();
    // Again once the window can be typed in.
    void api.openList().then(() => input.current?.focus());
    return () => void api.closeList();
  }, []);

  const options = useMemo(() => languageOptions(packs ?? []).map((o) => ({ ...o, own: ownName(o.code) })), [packs]);
  const searching = query.trim() !== "";
  const ready = options.filter((o) => o.pack.installed);
  const more = options.filter((o) => !o.pack.installed);
  const found = searchLanguages([...ready, ...more], query);
  const active = found[Math.min(at, found.length - 1)];

  const keys = (e: KeyboardEvent) => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === "Escape") {
      e.preventDefault();
      if (query) search("");
      else onClose();
    } else if (e.target !== input.current) return;
    else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const next = Math.max(0, Math.min(found.length - 1, at + (e.key === "ArrowDown" ? 1 : -1)));
      setAt(next);
      document.getElementById(`language-${found[next]?.code}`)?.scrollIntoView({ block: "nearest" });
    } else if (e.key === "Enter" && active) {
      e.preventDefault();
      onChoose(active);
    }
  };
  const search = (text: string) => {
    setQuery(text);
    setAt(0);
  };

  const rows = (list: Option[]) =>
    list.map((option) => {
      const { code, name, own, pack } = option;
      const download = downloads.packs[pack.file];
      const running = download?.error === null ? download : undefined;
      // One model has several languages: the failure is said once, where it was asked for.
      const error = download?.language === code ? download.error : null;
      return (
        <li key={code}>
          <button
            type="button"
            id={`language-${code}`}
            className={`flex min-h-8 w-full cursor-pointer items-center gap-2 rounded-lg px-2.5 py-1 text-left hover:bg-bar-button aria-[current=true]:font-semibold ${code === active?.code ? "bg-bar-button" : ""}`}
            aria-current={code === current && pack.installed ? "true" : undefined}
            // The search box keeps the keyboard.
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => onChoose(option)}
          >
            <span className="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-1.5">
              <span data-testid="name">{name}</span>
              {own && own.toLowerCase() !== name.toLowerCase() && (
                <span className="text-[11px] font-normal opacity-55" lang={code.split(/[-_]/)[0]} dir="auto">
                  {own}
                </span>
              )}
            </span>
            {running ? (
              <span className="text-[11px] text-amber tabular-nums">{running.percent}%</span>
            ) : pack.installed ? (
              code === current && (
                <svg viewBox="0 0 16 16" className={`${icon} text-amber`} fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
                  <path d="m3 8.5 3.25 3.25L13 5" />
                </svg>
              )
            ) : (
              <>
                <span className="shrink-0 text-[11px] tabular-nums opacity-55">{megabytes(pack.bytes)}</span>
                <svg viewBox="0 0 16 16" className={`${icon} opacity-70`} fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" role="img" aria-label="Download">
                  <path d="M8 2.5v7m-3-3 3 3 3-3M3.5 13h9" />
                </svg>
              </>
            )}
          </button>
          {running && <progress className="download block h-[3px] w-full px-2.5" aria-label={`Downloading ${name}`} max={100} value={running.percent} />}
          {error && (
            <div className="mx-1 mb-1 rounded-lg border border-bar-error-line bg-bar-error px-2 py-1.5 text-[11px] leading-snug" role="alert">
              {error}
              <button
                type="button"
                className="mt-1 block cursor-pointer rounded-full border border-bar-text/40 px-2 py-0.5 hover:bg-bar-error-line"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => onChoose(option)}
              >
                Try again
              </button>
            </div>
          )}
        </li>
      );
    });

  const section = (title: string, list: Option[], line = false) =>
    list.length > 0 && (
      <>
        <h2 className={`${heading} ${line ? "mt-1 border-t border-bar-line pt-2" : ""}`}>{title}</h2>
        <ul aria-label={title}>{rows(list)}</ul>
      </>
    );

  return (
    <div className="flex w-[260px] flex-col overflow-hidden rounded-2xl border border-bar-line bg-bar text-xs leading-tight" style={{ height }} data-testid="languages" onKeyDown={keys}>
      <div className="border-b border-bar-line p-1.5">
        <input
          ref={input}
          type="text"
          className="w-full rounded-lg border border-bar-line bg-bar-button px-2.5 py-1.5 text-xs placeholder:text-bar-text/55 focus:border-amber focus:outline-none"
          placeholder="Search languages"
          aria-label="Search languages"
          role="combobox"
          aria-expanded
          aria-controls="language-results"
          aria-activedescendant={active && `language-${active.code}`}
          autoComplete="off"
          spellCheck={false}
          value={query}
          onChange={(e) => search(e.target.value)}
        />
      </div>
      <div id="language-results" className="slim min-h-0 flex-1 overflow-y-auto p-1">
        {!packs ? (
          <p className="p-3 opacity-55">Loading…</p>
        ) : searching ? (
          found.length ? (
            <ul aria-label="Matching languages">{rows(found)}</ul>
          ) : (
            <p className="p-3 leading-snug opacity-70" role="status">
              No language matches “{query.trim()}”.
            </p>
          )
        ) : (
          <>
            {section("Ready to use", ready)}
            {section("More languages", more, ready.length > 0)}
          </>
        )}
      </div>
    </div>
  );
}
