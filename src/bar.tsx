import { listen } from "@tauri-apps/api/event";
import { memo, useEffect, useLayoutEffect, useRef, useState, type ButtonHTMLAttributes, type PointerEvent, type WheelEvent } from "react";
import { createRoot } from "react-dom/client";
import { api, type BarState, type Preview, type Status } from "./api";
import { useModels } from "./downloads";
import { clock, detectable, keyNames, languageName, languageOptions, megabytes, shortCode } from "./format";
import { LanguageList } from "./LanguageList";
import "./bar.css";

const BARS = 18;
// As wide as its content whatever the window's size, which is then made to fit it.
const shape = "flex w-max items-center gap-2.5 rounded-full border px-[7px]";
const round = "size-[30px] shrink-0 cursor-pointer rounded-full";

/** Keeps the window as big as the bar. In screen pixels, so that the system's text size is taken into account. */
function fit(bar: HTMLElement | null) {
  if (!bar) return;
  const send = () => {
    const { width, height } = bar.getBoundingClientRect();
    void api.fitBar(Math.ceil(width * devicePixelRatio), Math.ceil(height * devicePixelRatio));
  };
  const observer = new ResizeObserver(send);
  observer.observe(bar, { box: "border-box" });
  // Moved to a screen with another scale: the same size on the page is another number of screen pixels.
  let scale: MediaQueryList;
  const rescaled = () => {
    send();
    watch();
  };
  const watch = () => {
    scale = matchMedia(`(resolution: ${devicePixelRatio}dppx)`);
    scale.addEventListener("change", rescaled, { once: true });
  };
  watch();
  return () => {
    observer.disconnect();
    scale.removeEventListener("change", rescaled);
  };
}

/** The text as paragraphs, each with its settled words and those that may still change. */
function paragraphs({ settled, changing }: Preview) {
  const lines = settled.split(/\n+/).map((text) => [text, ""]);
  const [first, ...more] = changing.split(/\n+/);
  lines[lines.length - 1][1] = first;
  return [...lines, ...more.map((text) => ["", text])];
}

/**
 * The words heard so far: a few lines high, then scrolling. It follows the newest words until the user scrolls up, and
 * again once they are back at the bottom.
 */
const Words = memo(function Words({ settled, changing }: Preview) {
  const box = useRef<HTMLDivElement>(null);
  const following = useRef(true);
  const top = useRef(0);
  const [view, setView] = useState({ above: false, away: false });

  const toBottom = () => {
    if (box.current) box.current.scrollTop = box.current.scrollHeight;
  };
  useLayoutEffect(() => {
    const el = box.current!;
    // Words that are heard again can take a line less. Shrinking for that would make the bar bounce.
    el.style.minHeight = settled || changing ? `${el.offsetHeight}px` : "";
    if (following.current) toBottom();
  }, [settled, changing]);

  const scrolled = () => {
    const el = box.current!;
    const gap = el.scrollHeight - el.clientHeight - el.scrollTop;
    if (el.scrollTop < top.current && gap >= 1) following.current = false;
    else if (gap < 4) following.current = true;
    top.current = el.scrollTop;
    setView({ above: el.scrollTop > 0, away: !following.current });
  };

  // Noticed before the scrolling itself, or words arriving in between would pull the user back down.
  const wheeled = (e: WheelEvent) => {
    if (e.deltaY < 0 && top.current > 0) {
      following.current = false;
      setView({ above: true, away: true });
    }
  };

  return (
    <div className="relative">
      <div
        ref={box}
        onScroll={scrolled}
        onWheel={wheeled}
        className={`words slim max-h-[5lh] overflow-y-auto px-2 text-sm leading-5 wrap-break-word whitespace-pre-wrap ${view.above ? "[mask-image:linear-gradient(to_bottom,transparent,black_0.5rem)]" : ""}`}
        data-testid="preview"
      >
        {settled || changing ? (
          paragraphs({ settled, changing }).map(([done, open], i) => (
            <p key={i} className="not-first:mt-1.5">
              <span>{done}</span>
              <span className="opacity-50">{open}</span>
            </p>
          ))
        ) : (
          <p className="opacity-50">Listening…</p>
        )}
      </div>
      {view.away && (
        <button
          type="button"
          className="absolute right-3 bottom-0 cursor-pointer rounded-full border border-bar-line bg-bar-button px-2.5 py-0.5 text-xs hover:bg-bar-hover"
          onClick={() => {
            following.current = true;
            toBottom();
          }}
        >
          Jump to latest
        </button>
      )}
    </div>
  );
});

function Cancel() {
  return (
    <button type="button" className={`${round} bg-bar-button hover:bg-bar-hover`} aria-label="Cancel" title="Cancel (Esc)" onClick={() => api.dictate("cancel")}>
      ✕
    </button>
  );
}

/** How loud the voice is, how long it has been going on, and the button that ends it. */
function Recording({ levels, seconds }: { levels: number[]; seconds: number }) {
  return (
    <>
      <div className="flex h-[26px] items-center gap-0.5" aria-hidden>
        {levels.map((l, i) => (
          <i key={i} className="w-[3px] rounded-sm bg-amber transition-[height] duration-[60ms] ease-linear motion-reduce:transition-none" style={{ height: `${10 + l * 90}%` }} />
        ))}
      </div>
      <time className="min-w-8 text-center tabular-nums">{clock(seconds)}</time>
      <button type="button" className={`${round} bg-amber text-bar hover:bg-amber-hover`} aria-label="Finish and paste" title="Finish and paste" onClick={() => api.dictate("finish")}>
        ✓
      </button>
    </>
  );
}

/** Bars like a voice at rest, for the pill. */
const WAVE = [3, 5, 7, 5, 3];
/** How far the pointer moves with the button down before it is a drag rather than a click. */
const DRAG_AFTER = 4;
/** The pill stays open this long after the pointer leaves it. */
const CLOSE_AFTER = 350;
/** How long the language just switched to is named. */
const CONFIRM = 1600;

function Microphone() {
  return (
    <svg viewBox="0 0 16 16" className="size-4" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" aria-hidden>
      <rect x="5.75" y="1.75" width="4.5" height="7.5" rx="2.25" fill="currentColor" />
      <path d="M3.25 7.5a4.75 4.75 0 0 0 9.5 0M8 12.25v2" />
    </svg>
  );
}

/** The language auto-detect found, said calmly, so that a wrong guess is noticed. */
function Detected({ code }: { code: string | null }) {
  return (
    code && (
      <span className="shrink-0 text-xs opacity-70" data-testid="detected">
        {languageName(code)}
      </span>
    )
  );
}

/**
 * The language being spoken, in a shape of its own beside the pill. A download shows as a ring around it, and trouble
 * as a "!" on it.
 */
function LanguageIcon({ code, percent, alert, ...button }: { code: string; percent?: number; alert: boolean } & ButtonHTMLAttributes<HTMLButtonElement>) {
  const short = code === "auto" ? "Auto" : shortCode(code);
  const running = percent !== undefined;
  return (
    <span
      className="relative flex shrink-0 rounded-full p-0.5"
      style={running ? { background: `conic-gradient(var(--color-amber) ${percent}%, var(--color-bar-hover) 0)` } : undefined}
      data-testid={running ? "ring" : undefined}
    >
      <button
        type="button"
        className={`flex h-[26px] min-w-[26px] cursor-pointer items-center justify-center rounded-full border border-bar-text/55 bg-bar px-1 font-semibold hover:border-bar-text hover:bg-bar-button aria-expanded:border-amber ${short.length > 3 ? "text-[9px]" : "text-[11px]"}`}
        {...button}
      >
        {short}
      </button>
      {alert && (
        <i className="pointer-events-none absolute -top-0.5 -right-0.5 grid size-3 place-items-center rounded-full border border-bar-text bg-bar-alert text-[9px] leading-none font-bold not-italic" data-testid="alert" aria-hidden>
          !
        </i>
      )}
    </span>
  );
}

/**
 * What is on screen between dictations: a small mark that VoiceFlow is ready and, beside it, the language being spoken.
 * The mark opens under the pointer; the language opens the list. Either can be used to drag both to the bottom, left or
 * right of the screen. Nothing moves by itself, so it costs nothing while it rests.
 */
function Pill({ edge, shortcut, problem, language, auto, spoken }: BarState) {
  /** Which of the two the pointer is on. */
  const [over, setOver] = useState<"pill" | "icon" | null>(null);
  const [dragging, setDragging] = useState(false);
  const [listed, setListed] = useState(false);
  /** Said beside the language for a moment: the one switched to, or why it couldn't be. */
  const [said, setSaid] = useState<string | null>(null);
  const leaving = useRef(0);
  const press = useRef<{ x: number; y: number } | null>(null);
  const dragged = useRef(false);
  const chosen = auto ? "auto" : language;
  const before = useRef(chosen);
  useEffect(() => () => clearTimeout(leaving.current), []);
  // Asked again when the language changes: its model is what matters here.
  const { packs, downloads } = useModels(language);

  // Also when it was changed in the main window, or by a download that finished.
  useEffect(() => {
    if (before.current === chosen) return;
    before.current = chosen;
    setSaid(chosen === "auto" ? "Auto-detect" : languageName(chosen));
  }, [chosen]);
  useEffect(() => {
    if (said === null) return;
    const timer = setTimeout(() => setSaid(null), CONFIRM);
    return () => clearTimeout(timer);
  }, [said]);
  // The user went elsewhere, or a dictation is starting.
  useEffect(() => {
    const unlisten = listen("close-list", () => setListed(false));
    return () => void unlisten.then((stop) => stop());
  }, []);

  const enter = (which: "pill" | "icon") => {
    clearTimeout(leaving.current);
    if (!dragging) setOver(which);
  };
  const leave = () => {
    clearTimeout(leaving.current);
    leaving.current = window.setTimeout(() => setOver(null), CLOSE_AFTER);
  };
  const down = (e: PointerEvent) => {
    dragged.current = false;
    if (e.button !== 0) return;
    press.current = { x: e.screenX, y: e.screenY };
    // Moves must still arrive once the pointer is outside this small window.
    (e.target as Element).setPointerCapture(e.pointerId);
  };
  const move = (which: "pill" | "icon") => (e: PointerEvent) => {
    if (!(e.buttons & 1)) {
      press.current = null;
      return enter(which);
    }
    const from = press.current;
    if (!from || Math.hypot(e.screenX - from.x, e.screenY - from.y) <= DRAG_AFTER) return;
    press.current = null;
    dragged.current = true;
    clearTimeout(leaving.current);
    setOver(null);
    setListed(false);
    setDragging(true);
    // The native side moves the window: it knows the screens, and moving it that way never takes the keyboard.
    void api.dragBar().finally(() => setDragging(false));
  };
  /** What makes each of the two shapes react to the pointer. */
  const shape = (which: "pill" | "icon") => ({
    onPointerEnter: () => enter(which),
    onPointerLeave: leave,
    onPointerDown: down,
    onPointerMove: move(which),
    onPointerUp: () => (press.current = null),
  });

  const options = languageOptions(packs ?? []);
  // The model of the chosen language, or with auto-detect of one spoken, is gone or damaged: it is offered again.
  const lacking = (auto ? [language, ...spoken] : [language]).map((code) => options.find((o) => o.code === code)).find((o) => o && !o.pack.installed);
  const missing = lacking?.pack ?? null;
  const troubled = lacking?.code ?? language;
  const name = languageName(troubled);
  const spokenAs = auto ? `Auto-detect (${detectable(spoken, options).map(languageName).join(", ")})` : languageName(language);
  const all = Object.entries(downloads.packs);
  const running = all.filter(([, d]) => d.error === null);
  const shown = running.find(([, d]) => d.language === downloads.wanted) ?? running[0];
  const percent = shown?.[1].percent;
  const downloading = shown && `Downloading ${languageName(shown[1].language)}, ${percent}%`;
  const failure = all.find(([, d]) => d.error !== null)?.[1];
  const failed = failure && `Couldn't download ${languageName(failure.language)}`;
  const retrieving = missing ? downloads.packs[missing.file] : undefined;
  const trouble = missing
    ? missing.damaged
      ? `The ${name} speech model is damaged`
      : `${name} needs its speech model`
    : problem;
  const news = [missing && trouble, downloading, failed].filter(Boolean);

  const download = (file: string, code: string) => void api.downloadPack(file, code).catch((e) => setSaid(String(e)));
  const choose = ({ code, pack }: { code: string; pack: (typeof options)[number]["pack"] }) => {
    if (!pack.installed) return download(pack.file, code);
    setListed(false);
    // Choosing the current one again also means: don't switch when a download ends.
    if (auto || code !== language || downloads.wanted) void api.setLanguage(code).catch((e) => setSaid(String(e)));
  };
  const chooseAuto = () => {
    setListed(false);
    if (!auto) void api.setAuto().catch((e) => setSaid(String(e)));
  };

  const side = edge !== "bottom";
  const open = over === "pill" && !listed && !dragging;
  const label = listed || dragging ? null : (said ?? (over === "icon" ? [spokenAs, ...news].join(" · ") : null));
  const colors = trouble ? "border-bar-text/70 bg-bar-alert" : "border-bar-text/55 bg-bar";
  const room = Math.min(320, window.screen.availHeight - (side ? 24 : 80));

  const pill = (
    <div
      // At the bottom it grows to the left, away from the language, which stays where it is.
      // A fixed height, so that nothing shifts as it opens.
      className={`flex cursor-grab items-center justify-center px-1 ${side ? "h-14 min-w-9" : "-mr-3 h-10 justify-self-end"}`}
      {...shape("pill")}
      onClick={() => setListed(false)}
      data-testid="pill"
    >
      {open ? (
        // At the right edge it is the other way round, so that the microphone stays at the edge, under the pointer.
        <div className={`flex min-h-9 w-max max-w-[400px] items-center gap-2 rounded-full border p-[3px] text-xs leading-tight ${edge === "right" ? "flex-row-reverse" : ""} ${colors}`}>
          <button
            type="button"
            className="grid size-7 shrink-0 cursor-pointer place-items-center rounded-full bg-amber text-bar hover:bg-amber-hover"
            aria-label="Start dictating"
            title="Start dictating hands-free"
            onClick={() => {
              if (dragged.current) return;
              setOver(null);
              void api.dictate("toggle");
            }}
          >
            <Microphone />
          </button>
          <div className={`flex items-center gap-2 ${edge === "right" ? "pl-2.5" : "pr-2.5"}`}>
            {missing ? (
              <>
                <span role="status">{retrieving?.error === null ? `Downloading ${name}…` : (retrieving?.error ?? trouble)}</span>
                {retrieving?.error !== null && (
                  <button
                    type="button"
                    className="shrink-0 cursor-pointer rounded-full bg-bar-text px-2.5 py-1 font-semibold text-bar"
                    onClick={() => {
                      if (!dragged.current) download(missing.file, troubled);
                    }}
                  >
                    {retrieving ? "Try again" : `Download ${megabytes(missing.bytes)}`}
                  </button>
                )}
              </>
            ) : problem ? (
              <span role="status">{problem}</span>
            ) : (
              <span>
                Hold <b className="font-semibold text-amber">{keyNames(shortcut).join(" ")}</b> to dictate
              </span>
            )}
          </div>
        </div>
      ) : (
        <div
          role="img"
          aria-label={trouble ? `VoiceFlow needs attention: ${trouble}` : "VoiceFlow is ready"}
          className={`flex shrink-0 items-center justify-center gap-0.5 rounded-full border ${side ? "h-12 w-2.5 flex-col" : "h-2.5 w-12"} ${colors}`}
        >
          {WAVE.map((length, i) => (
            <i key={i} className={`rounded-full ${trouble ? "bg-bar-text" : "bg-amber"}`} style={side ? { width: length, height: 2 } : { width: 2, height: length }} />
          ))}
        </div>
      )}
    </div>
  );

  const picker = (
    <div className={`flex items-center ${side ? "" : "ml-3 justify-self-start"} ${edge === "right" ? "flex-row-reverse" : ""}`}>
      <div className={`flex cursor-grab items-center justify-center ${side ? "h-9 min-w-9" : "h-10 min-w-8"}`} {...shape("icon")} data-testid="language">
        <LanguageIcon
          code={chosen}
          percent={percent}
          alert={Boolean(missing || failure)}
          aria-label={[`Language: ${spokenAs}. Choose a language`, ...news].join(". ")}
          aria-expanded={listed}
          onClick={() => {
            if (dragged.current) return;
            setSaid(null);
            setListed(!listed);
          }}
        />
      </div>
      {label && (
        <div className="mx-1 w-max max-w-[220px] rounded-full border border-bar-text/55 bg-bar px-2.5 py-1 text-xs leading-tight" role={said ? "status" : "tooltip"}>
          {label}
        </div>
      )}
    </div>
  );

  return (
    <div
      ref={fit}
      className={`flex items-center ${side ? (edge === "left" ? "flex-row-reverse" : "flex-row") : "flex-col"}`}
      // Beside the shapes and the list, inside the window, is elsewhere too.
      onPointerDown={(e) => {
        if (e.target === e.currentTarget) setListed(false);
      }}
      data-testid="bar"
    >
      {listed && !dragging && (
        <div className="p-1">
          <LanguageList
            packs={packs}
            downloads={downloads}
            current={language}
            auto={auto}
            spoken={spoken}
            height={room}
            onChoose={choose}
            onAuto={chooseAuto}
            onSpoken={(code, on) => void api.setSpoken(code, on).catch((e) => setSaid(String(e)))}
            onClose={() => setListed(false)}
          />
        </div>
      )}
      {side ? (
        <div className={`flex flex-col ${edge === "left" ? "items-start" : "items-end"}`}>
          {pill}
          {picker}
        </div>
      ) : (
        // Two equal columns: whichever grows, the point between them stays in the middle of the window.
        <div className="grid h-10 w-max grid-cols-[1fr_1fr] items-center">
          {pill}
          {picker}
        </div>
      )}
    </div>
  );
}

let sound: AudioContext | null = null;
function beep(from: number, to: number) {
  sound ??= new AudioContext();
  void sound.resume();
  const now = sound.currentTime;
  const tone = sound.createOscillator();
  const gain = sound.createGain();
  tone.frequency.setValueAtTime(from, now);
  tone.frequency.linearRampToValueAtTime(to, now + 0.1);
  gain.gain.setValueAtTime(0.0001, now);
  gain.gain.exponentialRampToValueAtTime(0.12, now + 0.02);
  gain.gain.exponentialRampToValueAtTime(0.0001, now + 0.16);
  tone.connect(gain).connect(sound.destination);
  tone.start(now);
  tone.stop(now + 0.18);
}

function Bar() {
  const [status, setStatus] = useState<Status | null>(null);
  const [levels, setLevels] = useState<number[]>(() => Array(BARS).fill(0));
  const phase = useRef<Status["phase"]>("idle");
  const [preview, setPreview] = useState<Preview>({ settled: "", changing: "" });
  const [bar, setBar] = useState<BarState | null>(null);
  const edge = bar?.pill ? bar.edge : "bottom";

  useEffect(() => {
    const unlisten = listen<BarState>("bar", ({ payload }) => setBar(payload));
    // Asked once it is listening, so that no change is missed in between.
    void unlisten.then(async () => setBar(await api.barReady()));
    return () => void unlisten.then((stop) => stop());
  }, []);

  // The window keeps one side of the screen, and what it shows keeps the same side of the window.
  useLayoutEffect(() => void (document.documentElement.dataset.edge = edge), [edge]);

  useEffect(() => {
    const unlisten = listen<Preview>("preview", ({ payload }) => setPreview(payload));
    return () => void unlisten.then((stop) => stop());
  }, []);

  useEffect(() => {
    const unlisten = listen<Status>("status", ({ payload }) => {
      const changed = payload.phase !== phase.current;
      phase.current = payload.phase;
      // a new dictation starts with no words
      if (changed && payload.phase === "listening") setPreview({ settled: "", changing: "" });
      if (changed && payload.sounds) {
        if (payload.phase === "listening") beep(520, 780);
        if (payload.phase === "working") beep(780, 520);
        if (payload.phase === "error") beep(300, 220);
      }
      setStatus(payload);
      // An audio context left running would use the sound device while the pill rests.
      if (payload.phase === "idle") void sound?.suspend();
      if (payload.phase === "listening") {
        setLevels((old) => (changed ? Array(BARS).fill(0) : [...old.slice(1), payload.level]));
      }
    });
    return () => void unlisten.then((stop) => stop());
  }, []);

  if (!status || status.phase === "idle") return bar?.pill ? <Pill {...bar} /> : null;
  const listening = status.phase === "listening";
  // The words stay while they are being written down.
  if (status.preview && (listening || (status.phase === "working" && (preview.settled || preview.changing)))) {
    return (
      <div key="words" ref={fit} className="flex w-[420px] flex-col gap-1.5 rounded-2xl border border-bar-line bg-bar px-[7px] pt-2 pb-[7px]">
        {status.message && (
          <p className="px-2 text-xs leading-snug" role="alert">
            {status.message}
          </p>
        )}
        <Words {...preview} />
        <div className="flex items-center justify-between gap-2.5">
          <Cancel />
          <Detected code={status.language} />
          {listening ? (
            <Recording levels={levels} seconds={status.seconds} />
          ) : (
            <>
              <span className="text-xs" role="status">
                Writing…
              </span>
              <span className="w-[30px]" />
            </>
          )}
        </div>
      </div>
    );
  }
  // The words are going into a text box: there is no need to show them here too.
  if (listening) {
    return (
      <div key="compact" ref={fit} className={`${shape} min-h-11 border-bar-line bg-bar py-1`}>
        <Cancel />
        <Detected code={status.language} />
        {status.message && (
          <span className="max-w-[200px] text-xs leading-tight" role="alert">
            {status.message}
          </span>
        )}
        <Recording levels={levels} seconds={status.seconds} />
      </div>
    );
  }
  const said = status.phase === "copied" || status.phase === "error";
  const done = status.phase === "pasted" ? "Done" : status.phase === "check" ? "Done. Not there?" : "Writing…";
  // A finished dictation can have something to add, such as that auto-detect doesn't work.
  const text = said || (status.phase !== "working" && status.message) ? status.message : done;
  const colors = status.phase === "error" ? "border-bar-error-line bg-bar-error" : "border-bar-line bg-bar";
  return (
    <div key="note" ref={fit} className={`${shape} min-h-11 max-w-[250px] justify-center py-1 text-center text-xs leading-tight ${colors}`}>
      <span className="px-2" role="status">
        {text}
      </span>
      {status.phase !== "error" && <Detected code={status.language} />}
      {status.phase === "working" && <Cancel />}
      {status.phase === "check" && (
        <button type="button" className="shrink-0 cursor-pointer rounded-full bg-bar-text px-2.5 py-1 font-semibold text-bar" title="Copy the text" onClick={() => api.dictate("copy")}>
          Copy
        </button>
      )}
    </div>
  );
}

createRoot(document.getElementById("root")!).render(<Bar />);
