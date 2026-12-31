import { createContext, useCallback, useContext, useEffect, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import { keyNames } from "./format";

export const field = "rounded-lg border border-line bg-panel px-3 py-1.5";
export const card = "rounded-xl border border-line bg-panel px-4 py-3.5";
export const row = "flex items-center justify-between gap-4 border-b border-line py-2.5";
export const actions = "inline-flex shrink-0 gap-1.5";
export const heading = "mt-5 text-[15px] font-bold";
export const note = "block text-xs text-muted";

const variants = {
  default: "border-line bg-panel enabled:hover:border-accent",
  primary: "border-accent bg-accent font-semibold text-on-accent",
  danger: "border-bad bg-panel text-bad",
};

type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> & { variant?: keyof typeof variants; small?: boolean };

export function Button({ variant = "default", small, type = "button", ...props }: ButtonProps) {
  const size = small ? "px-2.5 py-0.5" : "px-3 py-1.5";
  return (
    <button
      type={type}
      className={`cursor-pointer whitespace-nowrap rounded-lg border disabled:cursor-default disabled:opacity-50 ${size} ${variants[variant]}`}
      {...props}
    />
  );
}

export function Keys({ shortcut }: { shortcut: string }) {
  return (
    <span className="inline-flex gap-1">
      {keyNames(shortcut).map((k) => (
        <kbd key={k} className="rounded-[5px] border border-b-2 border-line bg-panel px-1.5 py-px font-sans text-xs">
          {k}
        </kbd>
      ))}
    </span>
  );
}

export function Page({ title, note, action, children }: { title: string; note?: ReactNode; action?: ReactNode; children: ReactNode }) {
  return (
    <section className="mx-auto grid max-w-[720px] gap-3.5">
      <header className="flex items-start justify-between gap-4">
        <div>
          <h1 className="text-2xl leading-tight font-bold">{title}</h1>
          {note && <p className="mt-1.5 text-muted">{note}</p>}
        </div>
        {action}
      </header>
      {children}
    </section>
  );
}

export function Empty({ title, children }: { title: string; children: ReactNode }) {
  return (
    <div className="py-12 text-center">
      <h2 className="mb-1 text-[15px] font-bold">{title}</h2>
      <p className="text-muted">{children}</p>
    </div>
  );
}

export function Toggle({ label, note: hint, value, onChange }: { label: string; note?: string; value: boolean; onChange: (v: boolean) => void }) {
  return (
    <label className={row}>
      <span>
        {label}
        {hint && <small className={note}>{hint}</small>}
      </span>
      <input
        type="checkbox"
        role="switch"
        className="relative h-6 w-10 shrink-0 cursor-pointer appearance-none rounded-full bg-line after:absolute after:top-0.5 after:left-0.5 after:size-[18px] after:rounded-full after:bg-white after:transition-[translate] after:duration-100 after:content-[''] checked:bg-accent checked:after:translate-x-4"
        checked={value}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

type Notice = { text: string; bad: boolean };
const NoticeContext = createContext<(text: string, bad?: boolean) => void>(() => {});

/** `run` awaits an action and shows its error, if any. It resolves to whether the action worked. */
export function useRun() {
  const notify = useContext(NoticeContext);
  return useCallback(
    async (action: () => Promise<unknown>, done?: string) => {
      try {
        await action();
        if (done) notify(done);
        return true;
      } catch (e) {
        notify(String(e), true);
        return false;
      }
    },
    [notify],
  );
}

export function Notices({ children }: { children: ReactNode }) {
  const [notice, setNotice] = useState<Notice | null>(null);
  const notify = useCallback((text: string, bad = false) => setNotice({ text, bad }), []);
  useEffect(() => {
    if (!notice) return;
    const timer = setTimeout(() => setNotice(null), notice.bad ? 6000 : 2000);
    return () => clearTimeout(timer);
  }, [notice]);
  return (
    <NoticeContext value={notify}>
      {children}
      <div aria-live="polite">
        {notice && (
          <div className={`fixed right-5 bottom-5 max-w-[380px] rounded-[10px] px-4 py-2.5 ${notice.bad ? "bg-alert text-white" : "bg-ink text-bg"}`}>
            {notice.text}
          </div>
        )}
      </div>
    </NoticeContext>
  );
}
