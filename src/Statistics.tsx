import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { api, type Statistics as Numbers } from "./api";
import { dayStarts, daysThisWeek, duration } from "./format";
import { card, Empty, heading, note, Page, useRun } from "./ui";

/** How far back a streak is followed: longer than anyone's history. */
const DAYS = 3660;
/** How often it is checked whether another day has begun. Sleep and clock changes would upset a single long timer. */
const CHECK = 30_000;

export function Statistics() {
  /** The numbers and the days they were counted over. */
  const [result, setResult] = useState<{ numbers: Numbers; days: number[] } | null>(null);
  const [failed, setFailed] = useState(false);
  const run = useRun();

  useEffect(() => {
    let turn = 0;
    let today = 0;
    let gone = false;
    const load = () => {
      const mine = ++turn;
      const days = dayStarts(DAYS);
      today = days[DAYS - 1];
      void run(async () => {
        const numbers = await api.statistics(days);
        // Not an older answer over a newer one.
        if (mine === turn && !gone) setResult({ numbers, days });
      }).then((ok) => {
        if (mine === turn && !gone) setFailed(!ok);
      });
    };
    load();
    const unlisten = listen("history", load);
    const newDay = setInterval(() => dayStarts(1)[0] !== today && load(), CHECK);
    // In case something was missed. Not told of a window shown again from the tray, where the above are enough.
    const shown = () => {
      if (document.visibilityState === "visible") load();
    };
    window.addEventListener("focus", load);
    document.addEventListener("visibilitychange", shown);
    return () => {
      gone = true;
      clearInterval(newDay);
      window.removeEventListener("focus", load);
      document.removeEventListener("visibilitychange", shown);
      void unlisten.then((stop) => stop());
    };
  }, [run]);

  return (
    <Page title="Statistics" note="How you have used VoiceFlow. Counted on this computer and sent nowhere.">
      {failed && <Empty title="Couldn't count your dictations">Open this screen again to retry.</Empty>}
      {!failed && !result && <p className="text-muted">Loading…</p>}
      {!failed && result?.numbers.dictations === 0 && <Empty title="Nothing to count yet">Dictate something and your numbers appear here.</Empty>}
      {!failed && result && result.numbers.dictations > 0 && <Figures {...result} />}
    </Page>
  );
}

const count = (n: number) => n.toLocaleString("en");

function Figures({ numbers, days }: { numbers: Numbers; days: number[] }) {
  const { daily } = numbers;
  const week = daily.slice(-daysThisWeek(days.at(-1))).reduce((sum, n) => sum + n, 0);
  return (
    <>
      <dl className="grid grid-cols-3 gap-3">
        <Figure name="Words today" value={count(daily.at(-1) ?? 0)} />
        <Figure name="Words this week" value={count(week)} hint="Since Monday" />
        <Figure name="Words in total" value={count(numbers.words)} />
        <Figure name="Dictations" value={count(numbers.dictations)} />
        <Figure
          name="Speaking speed"
          value={numbers.speed === null ? "–" : count(numbers.speed)}
          hint={numbers.speed === null ? "Not enough to tell yet" : "Words a minute, pauses included"}
        />
        <Figure name="Days in a row" value={count(numbers.streak)} hint="With a dictation" />
        <Figure name="Time saved" value={duration(numbers.saved_seconds)} hint="Compared with typing the same words at 40 words a minute" wide />
      </dl>
      <h2 className={heading}>Words a day, last 14 days</h2>
      <Chart daily={daily} days={days.slice(-daily.length)} />
      <p className={note}>These numbers come from History, so deleting dictations there lowers them.</p>
    </>
  );
}

function Figure({ name, value, hint, wide }: { name: string; value: string; hint?: string; wide?: boolean }) {
  return (
    <div className={`${card} ${wide ? "col-span-3" : ""}`}>
      <dt className="text-[13px] text-muted">{name}</dt>
      <dd>
        <span className="block text-[clamp(18px,2.6vw,24px)] leading-snug font-bold tabular-nums">{value}</span>
        {hint && <small className={note}>{hint}</small>}
      </dd>
    </div>
  );
}

function Chart({ daily, days }: { daily: number[]; days: number[] }) {
  const most = Math.max(1, ...daily);
  return (
    <ul aria-label="Words a day, last 14 days" className={`${card} grid grid-cols-14`}>
      {daily.map((words, i) => {
        const date = new Date(days[i]);
        const label = `${date.toLocaleDateString("en", { weekday: "long", day: "numeric", month: "long" })}: ${count(words)} ${words === 1 ? "word" : "words"}`;
        return (
          <li key={days[i]} className="min-w-0">
            <div className="group relative cursor-default rounded-md text-center hover:bg-bg" tabIndex={0} role="img" aria-label={label}>
              {/* Room above the tallest bar for its value. */}
              <div className="flex h-40 flex-col justify-end border-b border-line px-[3px] pt-6">
                <div className="relative bg-accent" style={{ height: `${(words / most) * 100}%`, minHeight: words ? 2 : 0 }}>
                  <span className="invisible absolute bottom-full left-1/2 -translate-x-1/2 z-10 mb-0.5 rounded bg-panel px-0.5 text-xs font-semibold tabular-nums group-hover:visible group-focus:visible">
                    {count(words)}
                  </span>
                </div>
              </div>
              <div className="py-1 text-[11px] leading-tight text-muted">
                {date.toLocaleDateString("en", { weekday: "short" })}
                <span className="block">{date.getDate()}</span>
              </div>
            </div>
          </li>
        );
      })}
    </ul>
  );
}
