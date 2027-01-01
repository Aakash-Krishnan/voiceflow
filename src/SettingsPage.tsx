import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { api, type Settings } from "./api";
import type { useModels } from "./downloads";
import { drafts } from "./drafts";
import { autoName, detectable, isMac, languageName, languageOptions, megabytes, modifierName, modifierShortcut, modifiersOnly, PLUS, plusNote, shortcutFrom } from "./format";
import { actions, Button, card, field, heading, Keys, note, Page, row, Toggle, useRun } from "./ui";

type Models = ReturnType<typeof useModels>;
type Props = { settings: Settings; onChange: (change: Partial<Settings>) => Promise<boolean>; models: Models };

export function SettingsPage({ settings, onChange, models }: Props) {
  const run = useRun();
  const [devices, setDevices] = useState<string[] | null>(null);
  useEffect(() => void run(async () => setDevices(await api.devices())), [run]);
  const missing = settings.device && !devices?.includes(settings.device);
  const hold = settings.hold_shortcut;
  const tappable = modifiersOnly(hold);
  // With a main key, the modifiers stay down while it is held, so nothing can be typed until it is let go.
  const typesWhileHeld = hold === "Fn" || !hold.includes("+") || (tappable && !isMac);

  return (
    <Page title="Settings">
      <h2 className={heading}>Speech</h2>
      <Languages settings={settings} models={models} />
      <label className={row}>
        Microphone
        <select className={`${field} max-w-80`} value={settings.device} onChange={(e) => onChange({ device: e.target.value })}>
          <option value="">System default</option>
          {missing && (
            <option value={settings.device}>
              {settings.device}
              {devices && " (not connected)"}
            </option>
          )}
          {devices?.map((d) => <option key={d}>{d}</option>)}
        </select>
      </label>
      <Toggle label="Type while I speak" note={typesWhileHeld ? "Otherwise the text is inserted when you finish." : "Hands-free only. Otherwise the text is inserted when you finish."} value={settings.live_typing} onChange={(live_typing) => onChange({ live_typing })} />
      <Toggle label="Clean up my words" note="Removes hesitations such as “um” and “uh” in English." value={settings.cleanup} onChange={(cleanup) => onChange({ cleanup })} />
      <Toggle label="Smart formatting" note="Say “bullet point”, “new line” or “no, I meant Friday” and it is written that way. English only." value={settings.smart_format} onChange={(smart_format) => onChange({ smart_format })} />

      <Toggle label="Press Enter when I say so" note="End with “press enter” and Enter is pressed after the text, which sends a chat message. English only." value={settings.press_enter} onChange={(press_enter) => onChange({ press_enter })} />
      <Toggle label="Suggest words from my corrections" note="After you edit a dictation in History, offers to add the fix to your dictionary. Only edits made there are looked at." value={settings.learn_words} onChange={(learn_words) => onChange({ learn_words })} />

      <h2 className={heading}>Shortcuts</h2>
      <Shortcut
        label="Push to talk"
        hint={tappable ? "Hold it while you speak. Or tap it twice to talk hands-free, and once to finish." : "Hold it while you speak."}
        modifiers
        value={hold}
        onChange={(hold_shortcut) => onChange({ hold_shortcut })}
      />
      <label className={row}>
        <span>
          Mouse button
          <small className={note}>Hold it to talk, or double-click it for hands-free and click once to finish. {isMac ? "It still does its usual job as well." : "The button then no longer does its usual job."}</small>
        </span>
        <select className={`${field} max-w-80`} value={settings.mouse_button} onChange={(e) => onChange({ mouse_button: e.target.value as Settings["mouse_button"] })}>
          <option value="">Off</option>
          <option value="middle">Middle button</option>
          <option value="back">Back button</option>
          <option value="forward">Forward button</option>
        </select>
      </label>
      <Shortcut label="Hands-free" hint="Press to start, press again to finish." value={settings.toggle_shortcut} onChange={(toggle_shortcut) => onChange({ toggle_shortcut })} />
      <Shortcut label="Paste last dictation" value={settings.paste_shortcut} onChange={(paste_shortcut) => onChange({ paste_shortcut })} />
      <Shortcut label="Copy last dictation" value={settings.copy_shortcut} onChange={(copy_shortcut) => onChange({ copy_shortcut })} />
      <p className="text-muted">Esc cancels a dictation.</p>

      <h2 className={heading}>App</h2>
      <Toggle label="Always show the bar" note="A small pill that shows VoiceFlow is ready. Drag it to the bottom, left or right." value={settings.always_show_bar} onChange={(always_show_bar) => onChange({ always_show_bar })} />
      <Toggle label="Start when I sign in" value={settings.autostart} onChange={(autostart) => onChange({ autostart })} />
      <Toggle label="Play sounds" value={settings.sounds} onChange={(sounds) => onChange({ sounds })} />
      <Toggle label="Mute other audio while I dictate" value={settings.mute_others} onChange={(mute_others) => onChange({ mute_others })} />

      <h2 className={heading}>Privacy</h2>
      <p className="text-muted">Speech is recognized on this computer. VoiceFlow goes online only to download a language you choose.</p>
      <Toggle label="Keep recordings for 14 days" note="Needed to play or retry a dictation. They stay on this computer." value={settings.keep_audio} onChange={(keep_audio) => onChange({ keep_audio })} />
      <ClearHistory />
      <div className={row}>
        <span>
          Log for problem reports
          <small className={note}>Errors and version numbers, never what you said or wrote.</small>
        </span>
        <Button onClick={() => void run(api.showLog)}>Show log</Button>
      </div>
    </Page>
  );
}

type ShortcutProps = {
  label: string;
  hint?: string;
  value: string;
  onChange: (v: string) => Promise<boolean>;
  /** Modifiers alone can be chosen too. */
  modifiers?: boolean;
};

function Shortcut({ label, hint, value, onChange, modifiers }: ShortcutProps) {
  const [recording, setRecording] = useState(false);
  /** The modifiers pressed so far, while no other key has been. */
  const held = useRef(new Set<string>());
  const save = (shortcut: string) => {
    held.current.clear();
    void onChange(shortcut).then(() => setRecording(false));
  };
  useEffect(() => {
    if (!recording) return;
    held.current.clear();
    void api.pauseShortcuts(true);
    return () => void api.pauseShortcuts(false);
  }, [recording]);
  const onKeyDown = (e: KeyboardEvent) => {
    if (!recording) return;
    e.preventDefault();
    if (e.code === "Escape") return setRecording(false);
    const modifier = modifierName(e.code);
    if (modifier) return void held.current.add(modifier);
    held.current.clear();
    const shortcut = shortcutFrom(e);
    if (shortcut && !e.repeat) save(shortcut);
  };
  // Modifiers alone are accepted when the first of them is let go.
  const onKeyUp = (e: KeyboardEvent) => {
    if (!recording || !modifiers || !modifierName(e.code)) return;
    e.preventDefault();
    const shortcut = modifierShortcut(held.current);
    held.current.clear();
    if (shortcut) save(shortcut);
  };
  return (
    <div className={row}>
      <span>
        {label}
        {hint && <small className={note}>{hint}</small>}
      </span>
      <span className={actions}>
        {/* A web page can't see the Fn key, so it is offered instead. */}
        {modifiers && isMac && value !== "Fn" && <Button onClick={() => save("Fn")}>Use Fn</Button>}
        <Button
          aria-label={`Change the shortcut for ${label}`}
          onClick={(e) => {
            e.currentTarget.focus(); // macOS doesn't focus a clicked button
            setRecording(!recording);
          }}
          onKeyDown={onKeyDown}
          onKeyUp={onKeyUp}
          onBlur={() => setRecording(false)}
        >
          {recording ? "Press the new shortcut…" : <Keys shortcut={value} />}
        </Button>
      </span>
    </div>
  );
}

function Languages({ settings, models: { packs, downloads } }: { settings: Settings; models: Models }) {
  const { language, auto_language: auto, languages: spoken } = settings;
  const run = useRun();
  /** Auto-detect was asked for with one language only: the list below says what to do. */
  const [wanting, setWanting] = useState(false);
  const list = useRef<HTMLFieldSetElement>(null);
  /** A language picked whose model isn't here, before "Download" is pressed. */
  const [picked, setPicked] = useState<string | null>(null);
  const options = useMemo(() => languageOptions(packs ?? []), [packs]);
  const running = Object.entries(downloads.packs);
  const asked = options.find((o) => o.code === picked);
  const offered = asked && !asked.pack.installed && !(asked.pack.file in downloads.packs) ? asked : null;
  const chosen = options.find((o) => o.code === language);
  const missing = !offered && chosen && !chosen.pack.installed && !(chosen.pack.file in downloads.packs) ? chosen : null;
  const download = (file: string, code: string) => void run(() => api.downloadPack(file, code));

  const candidates = detectable(spoken, options);
  const choose = (code: string) => {
    setWanting(false);
    if (code === "auto") {
      setPicked(null);
      if (candidates.length >= 2) return void run(api.setAuto);
      setWanting(true);
      return list.current?.querySelector<HTMLInputElement>("input:not(:disabled)")?.focus();
    }
    const option = options.find((o) => o.code === code);
    if (!option) return;
    setPicked(null);
    if (option.pack.installed) void run(() => api.setLanguage(code));
    // Its model is already on the way: only what to switch to changes.
    else if (downloads.packs[option.pack.file]?.error === null) download(option.pack.file, code);
    else setPicked(code);
  };
  const extra = (packs ?? []).filter((p) => p.installed && !p.bundled);
  const banner = `${card} flex items-center justify-between gap-4`;

  return (
    <>
      <label className={row}>
        <span>
          Language I speak
          <small className={note}>{auto ? "Found out at the start of each dictation, which uses one language." : "Each dictation uses one language."}</small>
        </span>
        <select className={`${field} max-w-80`} value={offered?.code ?? downloads.wanted ?? (auto ? "auto" : language)} onChange={(e) => choose(e.target.value)}>
          <option value="auto">{autoName(candidates)}</option>
          {options.map(({ code, name, pack }) => (
            <option key={code} value={code}>
              {name}
              {pack.installed ? "" : ` (${megabytes(pack.bytes)} download)`}
            </option>
          ))}
        </select>
      </label>
      <fieldset ref={list} className={`${card} flex flex-wrap gap-x-4 gap-y-1`}>
        <legend className="sr-only">Languages I speak</legend>
        <span className="w-full" aria-hidden>
          Languages I speak
          <small className={note}>Auto-detect picks only from these.</small>
        </span>
        {wanting && candidates.length < 2 && (
          <p className="w-full" role="alert">
            Add another language you speak first: tick it here, or choose it above to download it.
          </p>
        )}
        {options
          .filter((o) => o.pack.installed)
          .map(({ code, name }) => (
            <label key={code} className="flex cursor-pointer items-center gap-1.5">
              <input type="checkbox" className="accent-accent" checked={spoken.includes(code)} disabled={!auto && code === language} onChange={(e) => void run(() => api.setSpoken(code, e.target.checked))} />
              {name}
            </label>
          ))}
      </fieldset>
      {running.map(([file, d]) => {
        const name = packs?.find((p) => p.file === file)?.name ?? languageName(d.language);
        return d.error === null ? (
          <div key={file} className={banner}>
            Downloading {name}
            <progress className="max-w-[300px] flex-1 accent-accent" aria-label={`Downloading ${name}`} max={100} value={d.percent} />
          </div>
        ) : (
          <div key={file} className={banner} role="alert">
            <span>
              {languageName(d.language)}: {d.error}
            </span>
            <Button onClick={() => download(file, d.language)}>Try again</Button>
          </div>
        );
      })}
      {offered && (
        <div className={banner}>
          <span>
            {offered.name} needs a {megabytes(offered.pack.bytes)} speech model. After that it works offline.
            {offered.code === PLUS && <small className={note}>{plusNote}</small>}
          </span>
          <span className={actions}>
            <Button onClick={() => setPicked(null)}>Cancel</Button>
            <Button variant="primary" onClick={() => download(offered.pack.file, offered.code)}>
              Download
            </Button>
          </span>
        </div>
      )}
      {missing && (
        <div className={banner} role="alert">
          <span>
            {missing.pack.damaged ? `The speech model for ${missing.name} is damaged.` : `The speech model for ${missing.name} is missing.`} Download it again ({megabytes(missing.pack.bytes)}) {missing.code === PLUS ? "to use it. Plain English is used until then." : "to dictate."}
          </span>
          <Button variant="primary" onClick={() => download(missing.pack.file, missing.code)}>
            Download
          </Button>
        </div>
      )}
      {extra.map((p) => (
        <div className={row} key={p.file}>
          <span>
            {p.name}
            <small className={note}>Downloaded, {megabytes(p.bytes)}</small>
            {p.langs.includes(PLUS) && <small className={note}>{plusNote}</small>}
          </span>
          <Button disabled={!auto && p.langs.includes(language)} onClick={() => void run(() => api.removePack(p.file))}>
            Remove
          </Button>
        </div>
      ))}
    </>
  );
}

function ClearHistory() {
  const run = useRun();
  const [asking, setAsking] = useState(false);
  return (
    <div className={row}>
      <span>
        {asking ? "Delete all dictations and recordings?" : "History"}
        {asking && <small className={note}>This can't be undone.</small>}
      </span>
      <span className={actions}>
        {asking && <Button onClick={() => setAsking(false)}>Cancel</Button>}
        <Button variant={asking ? "danger" : "default"} onClick={() => {
            if (!asking) return setAsking(true);
            void run(api.clearHistory, "History deleted").then((deleted) => {
              if (deleted) drafts.clear(); // of dictations that are gone
              setAsking(false);
            });
          }}>
          {asking ? "Delete everything" : "Delete all…"}
        </Button>
      </span>
    </div>
  );
}
