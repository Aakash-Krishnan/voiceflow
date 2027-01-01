//! The one thread that records, and inserts what the recognizer hears. Everything else sends it a [`Cmd`].
use crate::{
    App, audio,
    engine::Listening,
    hold::{Action, Running},
    live::{self, Live, Outbox, Update},
    lock::Locked,
    log,
    platform::{
        Mute, Paste, Watch, foreground, in_front, may_insert, press_enter, release_for_typing, set_running,
        type_secret, types_while_held,
    },
    plus,
    route::{Class, Route},
    text,
};
use serde::Serialize;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        atomic::Ordering,
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

const MAX_SECONDS: usize = 20 * 60;
/// The start sound plays before other audio is muted.
const MUTE_AFTER: Duration = Duration::from_millis(250);
/// How long a finished dictation waits for the first answer about what has the keyboard: a password box must not be
/// found out only after the text is in History.
const ANSWER_BY: Duration = Duration::from_secs(1);
const NO_PLUS: &str = "English Plus didn't work, so plain English was used. Check it in Settings.";
const BROKE: &str = "Something went wrong. Try again.";
const BROKE_KEPT: &str = "Something went wrong. What was heard is in History.";
const NOT_RETRIED: &str = "English Plus didn't work, so this dictation was left as it was. Check it in Settings.";
const NO_ENTER: &str = "Your text is in, but Enter wasn't pressed.";
const COPIED: &str = if cfg!(target_os = "macos") {
    "Copied. Click a text box and press Cmd+V."
} else {
    "Copied. Click a text box and press Ctrl+V."
};

pub enum Cmd {
    /// The keyboard's push to talk.
    Hold(bool),
    /// The mouse button's. Apart from the keyboard's, so that letting one go doesn't end what the other began.
    ButtonHold(bool),
    Toggle,
    Finish,
    Cancel,
    /// The "Copy" button beside "Done".
    Copy,
    /// The push to talk that just began was another shortcut after all. Other dictations go on.
    Abort,
}

impl From<Action> for Cmd {
    fn from(action: Action) -> Self {
        match action {
            Action::Start => Cmd::Hold(true),
            Action::Finish => Cmd::Hold(false),
            Action::HandsFree => Cmd::Toggle,
            Action::StopHandsFree => Cmd::Finish,
            Action::Abort => Cmd::Abort,
            Action::Cancel => Cmd::Cancel,
        }
    }
}

impl Cmd {
    pub fn from_button(action: Action) -> Self {
        match action {
            Action::Start => Cmd::ButtonHold(true),
            Action::Finish => Cmd::ButtonHold(false),
            other => other.into(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Phase {
    Listening,
    Working,
    Pasted,
    /// Typed or pasted where it could not be told whether it would show.
    Check,
    Copied,
    Error,
    Idle,
}

#[derive(Clone, Serialize)]
struct Status {
    phase: Phase,
    level: f32,
    seconds: u64,
    message: String,
    sounds: bool,
    /// The bar is to show the words.
    preview: bool,
    /// With auto-detect, the language it found, once it has.
    language: Option<String>,
}

/// What the Flow Bar is told about auto-detect during one dictation.
#[derive(Default)]
struct Told {
    language: Option<String>,
    /// Said once: it doesn't work.
    notice: String,
    /// What has been heard and is not in History yet, should the dictation break off.
    unsaved: Option<Unsaved>,
}

#[derive(Debug, PartialEq)]
struct Unsaved {
    text: String,
    language: String,
    seconds: f64,
}

/// What may be kept if the dictation breaks off: nothing while it isn't known what has the keyboard, and nothing of a
/// password.
fn unsaved(route: &Route, watch: &Watch, text: String, language: &str, samples: usize) -> Option<Unsaved> {
    let known = watch.latest().is_some() && !route.secret();
    let seconds = samples as f64 / f64::from(audio::RATE);
    (known && !text.is_empty()).then(|| Unsaved { text, language: language.into(), seconds })
}

/// All the words of an update, as the recognizer has them.
fn all_heard(update: &Update) -> String {
    live::join(&[&update.committed[..], &update.shown, &update.open].concat())
}

/// One dictation. A panic in it becomes an error like any other, after what had been heard has been given to `keep`:
/// the thread lives on, and what the dictation held, such as the microphone and the muting, is let go as it unwinds.
fn guarded(
    told: &mut Told,
    dictation: impl FnOnce(&mut Told) -> Result<Done, String>,
    keep: impl FnOnce(Unsaved) -> bool,
) -> Result<Done, String> {
    catch_unwind(AssertUnwindSafe(|| dictation(told))).unwrap_or_else(|_| {
        // Keeping it must not end the thread either.
        let kept = told.unsaved.take().is_some_and(|u| catch_unwind(AssertUnwindSafe(|| keep(u))).unwrap_or(false));
        Err(if kept { BROKE_KEPT } else { BROKE }.into())
    })
}

const UNDETECTED: &str = "Auto-detect isn't working, so the language you spoke last is used. Reinstall VoiceFlow.";

/// What the Flow Bar shows of the words: those that have settled, and those that may still change.
#[derive(Clone, Default, PartialEq, Serialize)]
struct Preview {
    settled: String,
    changing: String,
}

/// How a dictation ended.
#[derive(Debug, PartialEq)]
enum Done {
    Cancelled,
    Pasted,
    /// Pasted, but perhaps nowhere to be seen: here is the whole text, to copy if the user asks.
    Check(String),
    /// The text is on the clipboard only.
    Copied,
    /// Its beginning was inserted while speaking; the rest is on the clipboard.
    RestCopied,
}

/// How a recording was started, which decides what ends it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Hold,
    ButtonHold,
    Toggle,
}

#[derive(PartialEq, Debug)]
enum Step {
    Continue,
    Finish,
    Cancel,
}

fn step(mode: Mode, cmd: &Cmd) -> Step {
    match (cmd, mode) {
        (Cmd::Cancel, _) | (Cmd::Abort, Mode::Hold) => Step::Cancel,
        (Cmd::Finish | Cmd::Toggle, _) => Step::Finish,
        (Cmd::Hold(false), Mode::Hold) | (Cmd::Hold(true), Mode::Toggle) => Step::Finish,
        (Cmd::ButtonHold(false), Mode::ButtonHold) => Step::Finish,
        _ => Step::Continue,
    }
}

pub fn run(app: AppHandle, commands: Receiver<Cmd>) {
    let mut next = None;
    while let Some(cmd) = next.take().or_else(|| commands.recv().ok()) {
        let mode = match cmd {
            Cmd::Hold(true) => Mode::Hold,
            Cmd::ButtonHold(true) => Mode::ButtonHold,
            Cmd::Toggle => Mode::Toggle,
            _ => continue,
        };
        let sounds = app.state::<App>().settings().sounds;
        set_running(if mode == Mode::Toggle { Running::HandsFree } else { Running::Hold });
        // First, so that the text goes to the app the user was in, not to the search box.
        crate::bar::end_list_now(&app);
        crate::bar::dictation_started(&app);
        crate::set_recording(&app, true);
        let mut told = Told::default();
        let result = guarded(
            &mut told,
            |told| dictate(&app, &commands, &mut next, mode, told),
            |heard| {
                let state = app.state::<App>();
                let kept = state.store.add_history(&heard.text, &heard.language, heard.seconds, None).is_ok();
                let _ = app.emit("history", ());
                kept
            },
        );
        let send = |phase, message: &str| {
            let (message, language) = (message.into(), told.language.clone());
            let status = Status { phase, level: 0.0, seconds: 0, message, sounds, preview: false, language };
            let _ = app.emit("status", status);
        };
        crate::set_recording(&app, false);
        set_running(Running::Idle);
        // What the "Copy" button beside "Done" copies.
        let mut unseen = None;
        let mut linger = match result {
            Ok(Done::Pasted) => {
                send(Phase::Pasted, &told.notice);
                if told.notice.is_empty() { 700 } else { 3500 }
            }
            Ok(Done::Check(text)) => {
                unseen = Some(text);
                send(Phase::Check, &told.notice);
                4000
            }
            Ok(Done::Copied) => {
                send(Phase::Copied, COPIED);
                4000
            }
            Ok(Done::RestCopied) => {
                send(Phase::Copied, "The rest is copied. Paste it where you want.");
                3500
            }
            Ok(Done::Cancelled) => 0,
            Err(message) => {
                log::error("dictation", &message);
                send(Phase::Error, &message);
                3500
            }
        };
        // Keep the result on screen, unless the user starts again.
        let mut end = Instant::now() + Duration::from_millis(linger);
        while next.is_none() {
            let Ok(cmd) = commands.recv_timeout(end.saturating_duration_since(Instant::now())) else { break };
            if matches!(cmd, Cmd::Finish | Cmd::Cancel) {
                break;
            }
            if matches!(cmd, Cmd::Copy) {
                let Some(text) = unseen.take() else { continue };
                if app.state::<App>().clipboard.set(&text) {
                    send(Phase::Copied, COPIED);
                    linger = 2500;
                } else {
                    send(Phase::Error, "Couldn't use the clipboard. Your text is in History.");
                    linger = 3500;
                }
                end = Instant::now() + Duration::from_millis(linger);
            } else if !matches!(cmd, Cmd::Hold(false) | Cmd::ButtonHold(false) | Cmd::Abort) {
                next = Some(cmd);
                break;
            }
        }
        send(Phase::Idle, "");
        crate::bar::dictation_ended(&app);
    }
}

/// How what is still missing from the app gets there.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Delivery {
    /// Typed into a password box, never copied.
    Secret,
    /// Left on the clipboard: there is nowhere to type it.
    Copy,
    /// The rest of what was typed while speaking.
    Rest,
    /// All of it, pasted.
    Whole,
}

/// `partly`: some of the text was typed already. `missing`: there is something left to write.
fn delivery(class: Class, partly: bool, missing: bool) -> Delivery {
    match class {
        Class::Secret => Delivery::Secret,
        Class::Away if missing => Delivery::Copy,
        _ if partly => Delivery::Rest,
        _ => Delivery::Whole,
    }
}

/// Where it could not be told whether the text would show, "Done" comes with a button to copy it all.
fn offering_copy(done: Result<Done, String>, class: Class, text: String) -> Result<Done, String> {
    match done {
        Ok(Done::Pasted) if class == Class::Unsure && !text.is_empty() => Ok(Done::Check(text)),
        done => done,
    }
}

/// Puts `missing` on the clipboard, where it stays: the user may paste it much later.
fn copy_out(missing: &str, cancelled: bool, set: impl FnOnce(&str) -> bool) -> Paste {
    if cancelled {
        Paste::Cancelled
    } else if set(missing) {
        Paste::Copied
    } else {
        Paste::NotSet
    }
}

/// True if Esc or ✕ was pressed. A new start pressed meanwhile goes to `next`, and what follows it stays queued.
fn cancelled(commands: &Receiver<Cmd>, next: &mut Option<Cmd>) -> bool {
    while next.is_none() {
        match commands.try_recv() {
            Ok(Cmd::Cancel) => return true,
            Ok(start @ (Cmd::Hold(true) | Cmd::ButtonHold(true) | Cmd::Toggle)) => *next = Some(start),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    false
}

/// What the Flow Bar says after pasting. `partly`: some of the text was already inserted. `saved`: the text reached
/// History.
fn outcome(paste: Paste, partly: bool, saved: bool) -> Result<Done, String> {
    match paste {
        Paste::Pasted => Ok(Done::Pasted),
        Paste::Copied if partly => Ok(Done::RestCopied),
        Paste::Copied => Ok(Done::Copied),
        Paste::Cancelled => Ok(Done::Cancelled),
        Paste::NotSet if saved => Err("Couldn't use the clipboard. Your text is in History.".into()),
        Paste::NotSet => Err("Couldn't use the clipboard or save to History. Try again.".into()),
    }
}

/// Takes note of the language once the recognizer knows it.
fn learn(app: &App, listening: &Listening, auto: bool, live: &mut Live, language: &mut String, told: &mut Told) {
    let Some(chosen) = listening.chosen() else { return };
    *language = plus::written(&chosen.language).into();
    live.set_language(language);
    if auto {
        told.language = Some(chosen.language.clone());
    }
    if chosen.undetected && !app.warned.swap(true, Ordering::Relaxed) {
        told.notice = UNDETECTED.into();
    }
}

fn dictate(
    app: &AppHandle,
    commands: &Receiver<Cmd>,
    next: &mut Option<Cmd>,
    mode: Mode,
    told: &mut Told,
) -> Result<Done, String> {
    let state = app.state::<App>();
    let settings = state.settings();
    // Whether words are typed while the user speaks. If not, the bar is the only place to see them.
    // A mouse button that is held turns no typing into a shortcut.
    let typing = settings.live_typing && (mode != Mode::Hold || types_while_held(&settings.hold_shortcut));
    let mut route = Route::new(foreground());
    let watch = Watch::start();
    // Record first: the recognizer may still be loading its model, and takes the audio when it is ready.
    let mic = audio::start(&settings.device)?;
    let start = Instant::now();
    let status = |phase, level, preview, told: &Told| {
        let seconds = start.elapsed().as_secs();
        let (message, sounds, language) = (told.notice.clone(), settings.sounds, told.language.clone());
        let _ = app.emit("status", Status { phase, level, seconds, message, sounds, preview, language });
    };
    let follow = |route: &mut Route| {
        let secret = route.secret();
        route.update(start.elapsed().as_millis() as u64, in_front(), watch.latest());
        // A password box: what the bar already shows goes at once.
        if route.secret() && !secret {
            let _ = app.emit_to("bar", "preview", Preview::default());
        }
    };
    status(Phase::Listening, 0.0, route.shows_words(typing), told);
    let mut preview_open = route.shows_words(typing);

    let words = state.store.words().unwrap_or_default();
    let snippets = state.store.snippets().unwrap_or_default();
    // With auto-detect, the language is a guess until the recognizer has heard enough.
    let speech = state.speech();
    let mut language = plus::written(speech.likely()).to_string();
    let mut live = Live::new(&language, settings.text_options(), words.clone(), snippets.clone());
    let mut outbox = Outbox::default();
    let mut shown = Preview::default();
    let mut listening = state.recognizer.listen(speech, words.clone(), settings.live_typing);
    let mut recording: Vec<f32> = Vec::new();
    let (mut mute, mut mute_tried) = (None, !settings.mute_others);
    let (mut heard, mut drawn, mut level) = (Instant::now(), Instant::now(), 0f32);

    'recording: loop {
        while let Ok(cmd) = commands.try_recv() {
            match step(mode, &cmd) {
                Step::Continue => {}
                Step::Finish => break 'recording,
                Step::Cancel => return Ok(Done::Cancelled),
            }
        }
        if !mute_tried && start.elapsed() > MUTE_AFTER {
            mute_tried = true;
            mute = Mute::new();
        }
        match mic.samples.recv_timeout(Duration::from_millis(20)) {
            Ok(samples) => {
                heard = Instant::now();
                level = level.max(audio::level(&samples));
                recording.extend_from_slice(&samples);
                listening.push(samples);
            }
            Err(RecvTimeoutError::Timeout) if heard.elapsed() < Duration::from_secs(3) => {}
            Err(_) => return Err("The microphone stopped working".into()),
        }
        if mic.failed.load(Ordering::Acquire) {
            return Err("The microphone was disconnected".into());
        }
        // Such as a model that isn't downloaded: no point in going on.
        if let Some(Err(error)) = listening.text(Duration::ZERO) {
            return Err(error);
        }
        if told.language.is_none() {
            learn(&state, &listening, settings.auto_language, &mut live, &mut language, told);
        }
        for update in listening.updates() {
            // Known before the first words are sent.
            learn(&state, &listening, settings.auto_language, &mut live, &mut language, told);
            let settled = live.update(&update);
            if settings.live_typing {
                outbox.add(&settled);
            }
            told.unsaved = unsaved(&route, &watch, all_heard(&update), &language, recording.len());
            let (settled, changing) = live.preview(&update);
            let preview = Preview { settled, changing };
            if preview != shown && !route.secret() {
                let _ = app.emit_to("bar", "preview", &preview);
                shown = preview;
            }
        }
        follow(&mut route);
        if route.secret() {
            told.unsaved = None;
        }
        // Modifier keys held for push to talk are released for the system, so that the text can go in meanwhile, and
        // so that clicking a text box is not taken for another shortcut.
        if mode == Mode::Hold && !outbox.rest().is_empty() {
            release_for_typing();
        }
        // Held back while no text box has the keyboard, another window is in front or a key such as Ctrl is down.
        let target = route.target();
        outbox.send(route.may_type() && may_insert(target), |text| state.clipboard.insert(text, target));
        if outbox.inserted {
            route.inserted();
        }
        let preview = route.shows_words(typing);
        if preview != preview_open || drawn.elapsed() > Duration::from_millis(50) {
            drawn = Instant::now();
            preview_open = preview;
            status(Phase::Listening, std::mem::take(&mut level), preview, told);
        }
        if recording.len() >= MAX_SECONDS * audio::RATE as usize {
            break;
        }
    }
    for samples in mic.samples.try_iter() {
        recording.extend_from_slice(&samples);
        listening.push(samples);
    }
    set_running(Running::Writing);
    drop(mic);
    drop(mute);
    status(Phase::Working, 0.0, preview_open, told);

    listening.finish();
    let mut heard_all = None;
    let raw = loop {
        if cancelled(commands, next) {
            return Ok(Done::Cancelled);
        }
        follow(&mut route);
        if route.shows_words(typing) != preview_open {
            preview_open = !preview_open;
            status(Phase::Working, 0.0, preview_open, told);
        }
        if told.language.is_none() {
            learn(&state, &listening, settings.auto_language, &mut live, &mut language, told);
            if told.language.is_some() {
                status(Phase::Working, 0.0, preview_open, told);
            }
        }
        if heard_all.is_none() {
            heard_all = listening.text(Duration::from_millis(20));
        } else {
            std::thread::sleep(Duration::from_millis(20));
        }
        if (watch.latest().is_some() || start.elapsed() > ANSWER_BY)
            && let Some(text) = heard_all.take()
        {
            break text?;
        }
    };
    learn(&state, &listening, settings.auto_language, &mut live, &mut language, told);
    if listening.fell_back() && told.notice.is_empty() {
        told.notice = NO_PLUS.into();
    }
    told.unsaved = unsaved(&route, &watch, raw.clone(), &language, recording.len());
    let (text, enter) = text::process_ending(&raw, &language, settings.text_options(), &words, &snippets);
    // The next recording is likely to be in the same language.
    if settings.auto_language && !text.is_empty() {
        *state.last.locked() = listening.chosen().map(|c| c.language.clone());
    }
    let partly = outbox.inserted;
    if text.is_empty() && !partly && !enter {
        return Err(nothing_heard(&recording).into());
    }
    let mut stop = || cancelled(commands, next);
    let class = route.finish(in_front(), watch.latest());
    let target = route.target();
    // The finished text is what is kept from here on, and never a password.
    told.unsaved = unsaved(&route, &watch, text.clone(), &language, recording.len());
    // Only "press enter" was said.
    if text.is_empty() && !partly {
        if class == Class::Secret {
            return Err("VoiceFlow doesn't press Enter in a password box. Press it yourself.".into());
        }
        let pressed = if enter_follows(class, Paste::Pasted) { press_enter(target, &mut stop) } else { Paste::NotSet };
        return match pressed {
            Paste::Pasted => Ok(Done::Pasted),
            Paste::Cancelled => Ok(Done::Cancelled),
            _ => Err("Didn't press Enter. Click a text box and try again.".into()),
        };
    }
    if partly {
        outbox.add(&live.finish(&raw));
    }
    let missing = if partly { outbox.rest() } else { text.as_str() };
    let paste = match delivery(class, partly, !missing.is_empty()) {
        // Not kept in History, and no recording.
        Delivery::Secret => {
            let _ = app.emit_to("bar", "preview", Preview::default());
            return match type_secret(missing, target, &mut stop) {
                Paste::Pasted => telling_of_enter(Ok(Done::Pasted), enter),
                Paste::Cancelled => Ok(Done::Cancelled),
                _ => Err("Couldn't type into the password box. Click it and dictate again.".into()),
            };
        }
        Delivery::Copy => copy_out(missing, stop(), |text| state.clipboard.set(text)),
        Delivery::Rest => state.clipboard.deliver(missing, target, &mut stop),
        Delivery::Whole => state.clipboard.paste(&text, target, &mut stop),
    };
    if paste == Paste::Cancelled {
        return Ok(Done::Cancelled);
    }
    // The text is in, so it is kept in History whether or not Enter can follow it.
    let missed = enter && enter_missed(class, paste, || press_enter(target, &mut stop));
    let mut saved = true;
    // A line break asked for by itself is nothing to keep.
    if !text.trim().is_empty() {
        let seconds = recording.len() as f64 / f64::from(audio::RATE);
        let audio = settings.keep_audio.then_some(&recording[..]);
        if let Err(e) = state.store.add_history(&text, &language, seconds, audio) {
            // Only SQLite's kind of failure: nothing of the text.
            log::error("history", &format!("{:?}", e.sqlite_error_code()));
            saved = false;
        }
        told.unsaved = None;
        let _ = app.emit("history", ());
    }
    telling_of_enter(offering_copy(outcome(paste, partly, saved), class, text), missed)
}

/// Whether Enter may be pressed: only after text that is in the app. Not after a copy, not where there is no text box,
/// such as on a button that Enter would press, and never in a password box.
fn enter_follows(class: Class, paste: Paste) -> bool {
    matches!(class, Class::Here | Class::Unsure) && paste == Paste::Pasted
}

/// Whether Enter was to follow text that went in, and didn't. `press` presses it. A cancel is the user's own doing.
fn enter_missed(class: Class, paste: Paste, press: impl FnOnce() -> Paste) -> bool {
    paste == Paste::Pasted && (!enter_follows(class, paste) || press() == Paste::NotSet)
}

/// A missed Enter is not to look like success.
fn telling_of_enter(done: Result<Done, String>, missed: bool) -> Result<Done, String> {
    match done {
        Ok(Done::Pasted | Done::Check(_)) if missed => Err(NO_ENTER.into()),
        done => done,
    }
}

/// Why a recording gave no text.
fn nothing_heard(recording: &[f32]) -> &'static str {
    if recording.len() < audio::RATE as usize * 3 / 10 {
        "Too short. Hold the shortcut while you speak."
    } else if recording.iter().all(|s| s.abs() < 0.002) {
        "No sound from the microphone. Is it muted?"
    } else {
        "Didn't catch any words"
    }
}

/// A retry that fell back to the small model must not replace what may be the big model's text.
fn keeps_entry(fell_back: bool) -> Result<(), String> {
    if fell_back { Err(NOT_RETRIED.into()) } else { Ok(()) }
}

/// Recognizes a saved recording again.
pub fn retry(app: &AppHandle, id: i64) -> Result<(), String> {
    let state = app.state::<App>();
    if *state.recording.locked() {
        return Err("Finish the current dictation first".into());
    }
    let settings = state.settings();
    let samples = audio::read_wav(&state.store.audio_path(id)).map_err(|_| "The recording is no longer available")?;
    let words = state.store.words().unwrap_or_default();
    let speech = state.speech();
    let listening = state.recognizer.transcribe(speech.clone(), words.clone(), &samples);
    let raw = loop {
        if let Some(text) = listening.text(Duration::from_secs(1)) {
            break text?;
        }
    };
    keeps_entry(listening.fell_back())?;
    let language = plus::written(listening.chosen().map_or(speech.likely(), |c| &c.language));
    let snippets = state.store.snippets().unwrap_or_default();
    let text = text::process(&raw, language, settings.text_options(), &words, &snippets);
    if text.trim().is_empty() {
        return Err("Didn't catch any words".into());
    }
    state.store.update_history(id, &text, language).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_in_a_dictation_is_an_error_and_what_was_heard_is_kept() {
        let heard = || Unsaved { text: "hello".into(), language: "en".into(), seconds: 1.0 };
        let mut kept = Vec::new();
        let mut told = Told::default();
        let broke = |told: &mut Told| {
            told.unsaved = Some(heard());
            panic!("a test panic");
        };
        let done = guarded(&mut told, broke, |u| {
            kept.push(u);
            true
        });
        assert_eq!((done, kept), (Err(BROKE_KEPT.to_string()), vec![heard()]));
        // nothing heard, or History fails too: not said to be kept, and still no panic
        let nothing = |_: &mut Told| panic!("a test panic");
        assert_eq!(guarded(&mut told, nothing, |_| panic!("nothing to keep")), Err(BROKE.to_string()));
        assert_eq!(guarded(&mut told, broke, |_| panic!("and History")), Err(BROKE.to_string()));
        assert_eq!(guarded(&mut told, |_| Ok(Done::Pasted), |_| panic!("all is well")), Ok(Done::Pasted));
    }

    #[test]
    fn everything_heard_is_joined_for_keeping() {
        let piece = |text: &str| live::Piece { text: text.into(), join: false };
        let update = Update { committed: vec![piece("one")], shown: vec![piece("two")], open: vec![piece("three")] };
        assert_eq!(all_heard(&update), "one two three");
    }

    #[test]
    fn a_retry_without_english_plus_leaves_the_entry_alone() {
        assert!(keeps_entry(true).unwrap_err().contains("left as it was"));
        assert_eq!(keeps_entry(false), Ok(()));
    }

    #[test]
    fn each_mode_ends_its_own_way() {
        assert_eq!(step(Mode::Hold, &Cmd::Hold(false)), Step::Finish);
        assert_eq!(step(Mode::Hold, &Cmd::Hold(true)), Step::Continue); // key repeat
        assert_eq!(step(Mode::Toggle, &Cmd::Hold(false)), Step::Continue);
        assert_eq!(step(Mode::Toggle, &Cmd::Toggle), Step::Finish);
        assert_eq!(step(Mode::Hold, &Cmd::Cancel), Step::Cancel);
        assert_eq!(step(Mode::Toggle, &Cmd::Hold(true)), Step::Finish);
    }

    #[test]
    fn another_shortcut_drops_only_the_push_to_talk_it_began() {
        assert_eq!(step(Mode::Hold, &Cmd::Abort), Step::Cancel);
        assert_eq!(step(Mode::Toggle, &Cmd::Abort), Step::Continue);
        // one that was still waiting for the last to be written: that one is still written
        let (tx, rx) = std::sync::mpsc::channel();
        let mut next = None;
        tx.send(Cmd::Hold(true)).unwrap();
        tx.send(Cmd::Abort).unwrap();
        assert!(!cancelled(&rx, &mut next));
        assert!(matches!(rx.try_recv(), Ok(Cmd::Abort)));
    }

    #[test]
    fn neither_the_keys_nor_the_button_ends_what_the_other_began() {
        assert_eq!(step(Mode::ButtonHold, &Cmd::ButtonHold(false)), Step::Finish);
        for cmd in [Cmd::Hold(true), Cmd::Hold(false), Cmd::Abort, Cmd::ButtonHold(true)] {
            assert_eq!(step(Mode::ButtonHold, &cmd), Step::Continue);
        }
        for held in [false, true] {
            assert_eq!(step(Mode::Hold, &Cmd::ButtonHold(held)), Step::Continue);
            assert_eq!(step(Mode::Toggle, &Cmd::ButtonHold(held)), Step::Continue);
        }
        assert_eq!(step(Mode::ButtonHold, &Cmd::Cancel), Step::Cancel); // Escape
        assert_eq!(step(Mode::ButtonHold, &Cmd::Toggle), Step::Finish);
    }

    #[test]
    fn the_buttons_actions_are_told_apart_from_the_keys() {
        assert!(matches!(Cmd::from_button(Action::Start), Cmd::ButtonHold(true)));
        assert!(matches!(Cmd::from_button(Action::Finish), Cmd::ButtonHold(false)));
        assert!(matches!(Cmd::from_button(Action::HandsFree), Cmd::Toggle));
        assert!(matches!(Cmd::from_button(Action::StopHandsFree), Cmd::Finish));
    }

    #[test]
    fn a_button_held_while_the_last_text_is_written_starts_the_next() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut next = None;
        tx.send(Cmd::ButtonHold(true)).unwrap();
        tx.send(Cmd::ButtonHold(false)).unwrap();
        assert!(!cancelled(&rx, &mut next));
        assert!(matches!(next, Some(Cmd::ButtonHold(true))));
        assert!(matches!(rx.try_recv(), Ok(Cmd::ButtonHold(false))));
    }

    #[test]
    fn enter_follows_only_text_that_is_in_the_app() {
        for class in [Class::Here, Class::Unsure] {
            assert!(enter_follows(class, Paste::Pasted));
            for paste in [Paste::Copied, Paste::NotSet, Paste::Cancelled] {
                assert!(!enter_follows(class, paste));
            }
        }
        assert!(!enter_follows(Class::Away, Paste::Pasted));
        assert!(!enter_follows(Class::Secret, Paste::Pasted));
    }

    #[test]
    fn a_missed_enter_is_not_called_done() {
        let never = || panic!("Enter must not be pressed");
        assert!(!enter_missed(Class::Here, Paste::Pasted, || Paste::Pasted));
        assert!(enter_missed(Class::Here, Paste::Pasted, || Paste::NotSet));
        assert!(!enter_missed(Class::Here, Paste::Pasted, || Paste::Cancelled));
        assert!(enter_missed(Class::Away, Paste::Pasted, never));
        assert!(!enter_missed(Class::Here, Paste::Copied, never)); // "Copied" says enough
        for done in [Done::Pasted, Done::Check("Hello".into())] {
            assert_eq!(telling_of_enter(Ok(done), true), Err(NO_ENTER.to_string()));
        }
        assert_eq!(telling_of_enter(Ok(Done::Pasted), false), Ok(Done::Pasted));
        assert_eq!(telling_of_enter(Ok(Done::Copied), true), Ok(Done::Copied));
        assert!(telling_of_enter(Err("History".into()), true).unwrap_err().contains("History"));
    }

    #[test]
    fn escape_is_noticed_while_writing() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut next = None;
        assert!(!cancelled(&rx, &mut next));
        tx.send(Cmd::Hold(false)).unwrap();
        tx.send(Cmd::Cancel).unwrap();
        assert!(cancelled(&rx, &mut next));
    }

    #[test]
    fn a_dictation_started_while_writing_keeps_its_commands() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut next = None;
        tx.send(Cmd::Hold(true)).unwrap();
        tx.send(Cmd::Hold(false)).unwrap();
        assert!(!cancelled(&rx, &mut next));
        assert!(matches!(next, Some(Cmd::Hold(true))));
        assert!(matches!(rx.try_recv(), Ok(Cmd::Hold(false))));
    }

    #[test]
    fn a_clipboard_failure_is_not_called_copied() {
        assert_eq!(outcome(Paste::Copied, false, true), Ok(Done::Copied));
        assert!(outcome(Paste::NotSet, false, true).unwrap_err().contains("History"));
        assert!(outcome(Paste::NotSet, false, false).is_err());
        // some of it is in the app already: only the rest was copied
        assert_eq!(outcome(Paste::Copied, true, true), Ok(Done::RestCopied));
    }

    #[test]
    fn a_password_is_typed_and_text_with_nowhere_to_go_is_copied() {
        for partly in [false, true] {
            assert_eq!(delivery(Class::Secret, partly, true), Delivery::Secret);
            assert_eq!(delivery(Class::Away, partly, true), Delivery::Copy);
        }
        assert_eq!(delivery(Class::Away, true, false), Delivery::Rest); // all of it is there already
        for class in [Class::Here, Class::Unsure] {
            assert_eq!(delivery(class, false, true), Delivery::Whole);
            assert_eq!(delivery(class, true, true), Delivery::Rest);
        }
    }

    #[test]
    fn the_whole_text_is_copied_unless_cancelled() {
        let mut copied = String::new();
        let set = |text: &str| {
            copied = text.into();
            true
        };
        assert_eq!(copy_out("Two lines.\nHere.", false, set), Paste::Copied);
        assert_eq!(copied, "Two lines.\nHere.");
        assert_eq!(copy_out("x", true, |_| panic!("cancelled")), Paste::Cancelled);
        assert_eq!(copy_out("x", false, |_| false), Paste::NotSet);
    }

    #[test]
    fn a_copy_is_offered_only_where_it_could_not_be_told() {
        let done = |class| offering_copy(Ok(Done::Pasted), class, "Hello".into());
        assert_eq!(done(Class::Unsure), Ok(Done::Check("Hello".into())));
        assert_eq!(done(Class::Here), Ok(Done::Pasted));
        assert_eq!(offering_copy(Ok(Done::Copied), Class::Unsure, "Hello".into()), Ok(Done::Copied));
    }

    #[test]
    fn a_quick_press_is_not_called_a_muted_microphone() {
        assert!(nothing_heard(&[]).starts_with("Too short"));
        assert!(nothing_heard(&[0.0; 1600]).starts_with("Too short"));
        assert!(nothing_heard(&[0.0; 16_000]).contains("muted"));
        assert_eq!(nothing_heard(&[0.5; 16_000]), "Didn't catch any words");
    }
}
