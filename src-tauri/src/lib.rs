mod audio;
mod bar;
mod dictation;
mod downloads;
mod engine;
mod focus;
mod hold;
mod keyboard;
mod live;
mod platform;
mod route;
mod spot;
mod store;
mod text;

use dictation::Cmd;
use downloads::Downloads;
use engine::{Dirs, Pack, Recognizer};
use platform::Clipboard;
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{Mutex, mpsc},
    time::{Duration, Instant},
};
use store::{Entry, Settings, Store};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalSize, State, WebviewWindowBuilder, WindowEvent,
    ipc::Response,
    menu::{MenuBuilder, MenuItemBuilder},
    tray::TrayIconBuilder,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};
use text::{Snippet, Word};

pub struct App {
    settings: Mutex<Settings>,
    store: Store,
    clipboard: Clipboard,
    dirs: Dirs,
    recognizer: Recognizer,
    commands: Mutex<mpsc::Sender<Cmd>>,
    /// True while dictating, which is when Escape is registered. Held while shortcuts are being registered, so
    /// that saving settings in the middle of a dictation doesn't lose Escape.
    recording: Mutex<bool>,
    bar: Mutex<bar::BarWindow>,
    /// Never held together with another lock. Events about it are sent while it is held, so they arrive in order.
    downloads: Mutex<Downloads>,
    /// Held while settings are changed, so that two changes can't overwrite each other.
    writing: Mutex<()>,
}

impl App {
    fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }
    /// The model is on the computer and, as far as is known, sound.
    fn installed(&self, pack: &Pack) -> bool {
        self.dirs.find(&pack.file).is_some() && !self.downloads.lock().unwrap().damaged(&pack.file)
    }
    /// Whether the chosen language can be spoken.
    fn model_ready(&self) -> bool {
        let language = self.settings().language;
        engine::pack_for(&language, |p| self.installed(p)).is_some_and(|p| self.installed(p))
    }
    fn send(&self, cmd: Cmd) {
        let _ = self.commands.lock().unwrap().send(cmd);
    }
}

type Reply<T = ()> = Result<T, String>;

fn text_of(e: impl ToString) -> String {
    e.to_string()
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Makes the bar's window exactly as big as what it shows, in screen pixels. Only the page knows that: it depends on
/// the message and on the system's text size.
#[tauri::command]
fn fit_bar(handle: AppHandle, width: u32, height: u32) {
    if (1..=4000).contains(&width) && (1..=4000).contains(&height) {
        bar::fit(&handle, PhysicalSize::new(width, height));
    }
}

/// The bar's page has loaded and asks what to show.
#[tauri::command(async)]
fn bar_ready(handle: AppHandle) -> bar::BarState {
    bar::ready(&handle);
    bar::state(&handle)
}

// The next two are not async: they run on the main thread, in the order the page asked.
#[tauri::command]
fn open_list(handle: AppHandle) {
    bar::open_list(&handle);
}

#[tauri::command]
fn close_list(handle: AppHandle) {
    bar::end_list(&handle);
}

#[tauri::command(async)]
fn drag_bar(handle: AppHandle) {
    bar::drag(&handle);
}

/// The four shortcuts. The first is None if push to talk is modifiers only, which the plugin can't do: the watcher
/// gets them instead.
fn parse_shortcuts(s: &Settings) -> Reply<(u8, [Option<Shortcut>; 4])> {
    let parse = |name: &str, keys: &str| -> Reply<Shortcut> {
        let shortcut: Shortcut = keys.parse().map_err(|_| format!("{name}: this shortcut can't be used"))?;
        // Shift alone would take a capital letter or symbol away from every app.
        if (shortcut.mods - Modifiers::SHIFT).is_empty() && !shortcut.key.to_string().starts_with('F') {
            return Err(format!("{name}: add Ctrl, Alt or the Windows/Command key"));
        }
        Ok(shortcut)
    };
    let modifiers = hold::modifiers_only(&s.hold_shortcut);
    if modifiers.is_none() && ["Ctrl", "Alt", "Shift", "Super"].contains(&s.hold_shortcut.as_str()) {
        return Err("Push to talk: use two or more of these keys together".into());
    }
    let all = [
        match modifiers {
            Some(_) => None,
            None => Some(parse("Push to talk", &s.hold_shortcut)?),
        },
        Some(parse("Hands-free", &s.toggle_shortcut)?),
        Some(parse("Paste last", &s.paste_shortcut)?),
        Some(parse("Copy last", &s.copy_shortcut)?),
    ];
    if (1..4).any(|i| all[..i].contains(&all[i])) {
        return Err("Two actions have the same shortcut".into());
    }
    Ok((modifiers.unwrap_or(0), all))
}

/// Registers every shortcut it can. Says for each one whether it worked: another app may already have it.
fn register(app: &AppHandle, s: &Settings) -> Reply<[bool; 4]> {
    let (modifiers, shortcuts) = parse_shortcuts(s)?;
    let state = app.state::<App>();
    let recording = state.recording.lock().unwrap();
    let keys = app.global_shortcut();
    let _ = keys.unregister_all();
    // A watcher that couldn't start is not another app's doing: `startup_problem` says what to do.
    let worked = shortcuts.map(|shortcut| shortcut.is_none_or(|shortcut| keys.register(shortcut).is_ok()));
    platform::watch_for(modifiers);
    if *recording {
        let _ = keys.register("Escape");
    }
    Ok(worked)
}

/// The shortcut the user just chose that another app already has. One that was taken before doesn't stop
/// other settings from being saved.
fn newly_taken<'a>(old: &Settings, new: &'a Settings, worked: [bool; 4]) -> Option<&'a str> {
    let changed = old.shortcuts().into_iter().zip(new.shortcuts()).zip(worked);
    changed.into_iter().find_map(|((old, new), worked)| (!worked && old != new).then_some(new))
}

/// Registers Escape for as long as a dictation is being recorded.
fn set_recording(app: &AppHandle, on: bool) {
    let state = app.state::<App>();
    let mut recording = state.recording.lock().unwrap();
    *recording = on;
    let keys = app.global_shortcut();
    let _ = if on { keys.register("Escape") } else { keys.unregister("Escape") };
}

/// Ends a dictation before quitting, so that muted sound is restored.
fn quit_app(app: AppHandle) {
    // Not on the main thread: ending a dictation needs it.
    std::thread::spawn(move || {
        let state = app.state::<App>();
        bar::end_list_now(&app);
        state.send(Cmd::Cancel);
        let end = Instant::now() + Duration::from_secs(2);
        while *state.recording.lock().unwrap() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(20));
        }
        app.exit(0);
    });
}

fn on_shortcut(app: &AppHandle, pressed: &Shortcut, down: bool) {
    let state = app.state::<App>();
    let Ok((_, [hold, toggle, paste, copy])) = parse_shortcuts(&state.settings()) else { return };
    let pressed = Some(*pressed);
    if pressed == hold {
        state.send(Cmd::Hold(down));
    } else if !down {
    } else if pressed == toggle {
        state.send(Cmd::Toggle);
    } else if pressed == paste || pressed == copy {
        let (app, paste) = (app.clone(), pressed == paste);
        std::thread::spawn(move || {
            bar::end_list_now(&app);
            let state = app.state::<App>();
            if let Some(text) = state.store.last_text() {
                if paste {
                    state.clipboard.paste(&text, platform::foreground(), &mut || false);
                } else {
                    state.clipboard.set(&text);
                }
            }
        });
    } else {
        state.send(Cmd::Cancel); // Escape, registered only while recording
    }
}

#[tauri::command]
fn get_settings(app: State<App>) -> Settings {
    app.settings()
}

/// These settings with `language` as the one spoken.
fn in_language(settings: Settings, language: &str) -> Settings {
    Settings { language: language.into(), ..settings }
}

/// Whether `language` can be switched to: it is a known one and its model is here.
fn can_speak(language: &str, installed: impl Fn(&Pack) -> bool) -> Reply {
    let pack = engine::pack_for(language, &installed).ok_or("Unknown language")?;
    installed(pack).then_some(()).ok_or("Download this language first".into())
}

/// Saves everything but the language, which only [`set_language`] changes: the settings page sends its whole copy,
/// which must not undo a language chosen on the pill.
#[tauri::command(async)]
fn save_settings(handle: AppHandle, app: State<App>, settings: Settings) -> Reply {
    let writing = app.writing.lock().unwrap();
    let old = app.settings();
    let settings = in_language(settings, &old.language);
    let worked = register(&handle, &settings)?;
    let undo = |error: String| {
        let _ = register(&handle, &old);
        error
    };
    if let Some(taken) = newly_taken(&old, &settings, worked) {
        return Err(undo(format!("Another app is already using {taken}")));
    }
    if settings.autostart != old.autostart {
        let auto = handle.autolaunch();
        let changed = if settings.autostart { auto.enable() } else { auto.disable() };
        changed.map_err(|_| undo("Couldn't change whether VoiceFlow starts when you sign in".into()))?;
    }
    app.store.save_settings(&settings).map_err(undo)?;
    *app.settings.lock().unwrap() = settings.clone();
    app.recognizer.warm(settings.language.clone());
    let _ = handle.emit("settings", settings);
    drop(writing);
    bar::changed(&handle);
    Ok(())
}

/// Changes the language and nothing else. The caller holds `writing`.
fn apply_language(handle: &AppHandle, language: &str) -> Reply {
    let app = handle.state::<App>();
    let settings = in_language(app.settings(), language);
    app.store.save_settings(&settings)?;
    *app.settings.lock().unwrap() = settings.clone();
    app.recognizer.warm(settings.language.clone());
    let _ = handle.emit("settings", settings);
    Ok(())
}

/// Changes what is known about downloads and tells both windows.
fn downloads_changed<T>(handle: &AppHandle, change: impl FnOnce(&mut Downloads) -> T) -> T {
    let app = handle.state::<App>();
    let mut downloads = app.downloads.lock().unwrap();
    let out = change(&mut downloads);
    let _ = handle.emit("downloads", &*downloads);
    out
}

/// Switches to a language whose model is here. A download still running no longer changes it afterwards.
#[tauri::command(async)]
fn set_language(handle: AppHandle, app: State<App>, language: String) -> Reply {
    let writing = app.writing.lock().unwrap();
    can_speak(&language, |p| app.installed(p))?;
    apply_language(&handle, &language)?;
    downloads_changed(&handle, Downloads::chosen);
    drop(writing);
    bar::changed(&handle);
    Ok(())
}

#[tauri::command(async)]
fn downloads(app: State<App>) -> Downloads {
    app.downloads.lock().unwrap().clone()
}

/// Frees the shortcuts while the user records a new one, so pressing the old one doesn't start a dictation.
#[tauri::command(async)]
fn pause_shortcuts(handle: AppHandle, app: State<App>, paused: bool) {
    if paused {
        let _ = handle.global_shortcut().unregister_all();
        platform::watch_for(0);
    } else {
        let _ = register(&handle, &app.settings());
        bar::changed(&handle);
    }
}

#[tauri::command(async)]
fn devices() -> Vec<String> {
    audio::devices()
}

#[derive(Serialize)]
struct PackInfo {
    #[serde(flatten)]
    pack: Pack,
    installed: bool,
    bundled: bool,
    damaged: bool,
}

#[tauri::command(async)]
fn packs(app: State<App>) -> Vec<PackInfo> {
    let info = |p: &Pack| PackInfo {
        installed: app.installed(p),
        bundled: app.dirs.bundled.join(&p.file).is_file(),
        damaged: app.downloads.lock().unwrap().damaged(&p.file),
        pack: p.clone(),
    };
    engine::packs().iter().map(info).collect()
}

/// Starts downloading a model and returns at once; "downloads" events say how it goes. `language` is switched to when
/// it is here, unless the user has chosen another meanwhile.
#[tauri::command(async)]
fn download_pack(handle: AppHandle, app: State<App>, file: String, language: String) -> Reply {
    let pack = engine::packs().iter().find(|p| p.file == file).ok_or("Unknown model")?;
    if !pack.langs.contains(&language) {
        return Err("Unknown language".into());
    }
    if app.installed(pack) {
        return set_language(handle.clone(), app, language);
    }
    if downloads_changed(&handle, |d| d.start(&pack.file, &language)) {
        std::thread::spawn(move || download(&handle, pack));
    }
    Ok(())
}

fn download(handle: &AppHandle, pack: &'static Pack) {
    let app = handle.state::<App>();
    let mut shown = 0;
    let result = app.dirs.download(pack, |done| {
        let percent = (done * 100 / pack.bytes).min(100) as u8;
        if percent > shown {
            shown = percent;
            downloads_changed(handle, |d| d.progress(&pack.file, percent));
        }
    });
    {
        // Held from deciding to switch until switched, so that a choice made meanwhile isn't undone.
        let _writing = app.writing.lock().unwrap();
        let wanted = downloads_changed(handle, |d| d.finish(&pack.file, result, &pack.langs));
        if let Some(language) = wanted
            && let Err(e) = apply_language(handle, &language)
        {
            eprintln!("language: {e}");
        }
    }
    // The model of the chosen language may just have arrived again.
    app.recognizer.warm(app.settings().language);
    bar::changed(handle);
}

#[tauri::command(async)]
fn remove_pack(handle: AppHandle, app: State<App>, file: String) -> Reply {
    let _writing = app.writing.lock().unwrap();
    let pack = engine::packs().iter().find(|p| p.file == file).ok_or("Unknown model")?;
    if pack.langs.contains(&app.settings().language) {
        return Err("Choose another language first".into());
    }
    std::fs::remove_file(app.dirs.downloaded.join(&pack.file)).map_err(text_of)?;
    downloads_changed(&handle, |d| d.set_damaged(&pack.file, false));
    Ok(())
}

#[tauri::command(async)]
fn history(app: State<App>, query: String, before: Option<i64>) -> Reply<Vec<Entry>> {
    app.store.history(&query, before).map_err(text_of)
}

#[tauri::command(async)]
fn delete_history(app: State<App>, id: i64) -> Reply {
    app.store.delete_history(id).map_err(text_of)
}

#[tauri::command(async)]
fn clear_history(app: State<App>) -> Reply {
    app.store.clear_history().map_err(text_of)
}

#[tauri::command(async)]
fn recording(app: State<App>, id: i64) -> Reply<Response> {
    std::fs::read(app.store.audio_path(id))
        .map(Response::new)
        .map_err(|_| "The recording is no longer available".into())
}

#[tauri::command(async)]
fn retry(handle: AppHandle, app: State<App>, id: i64) -> Reply<Option<Entry>> {
    let result = dictation::retry(&handle, id);
    let _ = handle.emit("history", ());
    result?;
    app.store.entry(id).map_err(text_of)
}

#[tauri::command(async)]
fn copy(app: State<App>, text: String) -> Reply {
    app.clipboard.set(&text).then_some(()).ok_or("Couldn't use the clipboard".into())
}

#[tauri::command(async)]
fn words(app: State<App>) -> Reply<Vec<Word>> {
    app.store.words().map_err(text_of)
}

#[tauri::command(async)]
fn save_word(app: State<App>, word: Word) -> Reply {
    if word.word.trim().is_empty() {
        return Err("Enter a word".into());
    }
    app.store.save_word(&word).map_err(text_of)
}

#[tauri::command(async)]
fn delete_word(app: State<App>, id: i64) -> Reply {
    app.store.delete_word(id).map_err(text_of)
}

#[tauri::command(async)]
fn snippets(app: State<App>) -> Reply<Vec<Snippet>> {
    app.store.snippets().map_err(text_of)
}

#[tauri::command(async)]
fn save_snippet(app: State<App>, snippet: Snippet) -> Reply {
    if snippet.trigger.trim().is_empty() || snippet.body.trim().is_empty() {
        return Err("Enter both the phrase and the text".into());
    }
    app.store.save_snippet(&snippet).map_err(text_of)
}

#[tauri::command(async)]
fn delete_snippet(app: State<App>, id: i64) -> Reply {
    app.store.delete_snippet(id).map_err(text_of)
}

#[tauri::command]
fn dictate(app: State<App>, action: &str) {
    app.send(match action {
        "toggle" => Cmd::Toggle,
        "finish" => Cmd::Finish,
        "copy" => Cmd::Copy,
        _ => Cmd::Cancel,
    });
}

/// Why the app can't be used as it is set up: for the main window, and in a few words for the bar.
struct Problem {
    long: String,
    short: String,
}

fn problem(handle: &AppHandle) -> Option<Problem> {
    let app = handle.state::<App>();
    let _registering = app.recording.lock().unwrap();
    let keys = handle.global_shortcut();
    let settings = app.settings();
    let watched = hold::modifiers_only(&settings.hold_shortcut).is_some();
    if watched && !platform::watcher_ready() {
        let long = if cfg!(target_os = "macos") {
            format!(
                "To use {} for push to talk, allow VoiceFlow in System Settings > Privacy & Security > Accessibility, \
                 then quit VoiceFlow and open it again.",
                settings.hold_shortcut
            )
        } else {
            format!("VoiceFlow can't watch for {}. Choose a different shortcut in Settings.", settings.hold_shortcut)
        };
        return Some(Problem { long, short: bar::watcher_reason(&settings.hold_shortcut) });
    }
    let taken = settings.shortcuts().into_iter().skip(watched.into()).find(|s| !keys.is_registered(*s))?;
    Some(Problem {
        long: format!("Another app is already using {taken}. Choose a different shortcut in Settings."),
        short: format!("{taken} is used by another app. Open VoiceFlow."),
    })
}

/// A shortcut problem found at startup, for the window to show.
#[tauri::command(async)]
fn startup_problem(handle: AppHandle) -> Option<String> {
    problem(&handle).map(|p| p.long)
}

/// Debug builds only: `VOICEFLOW_DATA_DIR` keeps a test run away from the user's data and lets it run beside their app.
#[cfg(debug_assertions)]
fn test_data_dir() -> Option<PathBuf> {
    std::env::var_os("VOICEFLOW_DATA_DIR").map(PathBuf::from)
}

#[cfg(not(debug_assertions))]
fn test_data_dir() -> Option<PathBuf> {
    None
}

pub fn run() {
    let mut builder = tauri::Builder::default();
    // Has to be the first plugin.
    if test_data_dir().is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| show_main(app)));
    }
    builder
        .plugin(tauri_plugin_autostart::Builder::new().arg("--hidden").build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| on_shortcut(app, shortcut, event.state == ShortcutState::Pressed))
                .build(),
        )
        .setup(|app| {
            let handle = app.handle().clone();
            let data = match test_data_dir() {
                Some(dir) => dir,
                None => app.path().app_local_data_dir()?,
            };
            let dirs = Dirs { bundled: app.path().resource_dir()?.join("resources"), downloaded: data.join("models") };
            let store = Store::open(&data)?;
            let _ = store.expire_audio();
            let settings = store.settings();
            let mut bar_window = bar::BarWindow::default();
            bar_window.place = store.bar_place();
            let (tx, rx) = mpsc::channel();
            let reporting = handle.clone();
            // Told from the recognizer's thread, which must not wait for the windows.
            let recognizer = Recognizer::new(dirs.clone(), move |file, damaged| {
                let (handle, file) = (reporting.clone(), file.to_string());
                std::thread::spawn(move || {
                    if handle.state::<App>().downloads.lock().unwrap().damaged(&file) != damaged {
                        downloads_changed(&handle, |d| d.set_damaged(&file, damaged));
                        bar::changed(&handle);
                    }
                });
            });
            app.manage(App {
                settings: Mutex::new(settings.clone()),
                store,
                clipboard: Clipboard::default(),
                dirs,
                recognizer,
                commands: Mutex::new(tx),
                recording: Mutex::new(false),
                bar: Mutex::new(bar_window),
                downloads: Mutex::default(),
                writing: Mutex::default(),
            });
            app.state::<App>().recognizer.warm(settings.language.clone());
            for keys in settings.shortcuts() {
                if hold::modifiers_only(keys).is_none() {
                    let _ = handle.global_shortcut().register(keys);
                }
            }
            platform::watch_for(hold::modifiers_only(&settings.hold_shortcut).unwrap_or(0));
            let commands = app.state::<App>().commands.lock().unwrap().clone();
            platform::start_watcher(Box::new(move |action| {
                let _ = commands.send(action.into());
            }));

            let open = MenuItemBuilder::with_id("open", "Open VoiceFlow").build(app)?;
            let toggle = MenuItemBuilder::with_id("toggle", "Start or stop dictating").build(app)?;
            let quit = MenuItemBuilder::with_id("quit", "Quit").build(app)?;
            let menu = MenuBuilder::new(app).items(&[&open, &toggle]).separator().item(&quit).build()?;
            TrayIconBuilder::new()
                .icon(app.default_window_icon().expect("the app has an icon").clone())
                .tooltip("VoiceFlow")
                .menu(&menu)
                .on_menu_event(|app, event| match event.id().as_ref() {
                    "open" => show_main(app),
                    "toggle" => app.state::<App>().send(Cmd::Toggle),
                    "quit" => quit_app(app.clone()),
                    _ => {}
                })
                .build(app)?;
            // The windows are made here, not by Tauri at startup, so that no page can call a command before the
            // state above exists. `--hidden` (start at sign-in) never shows the main window.
            let hidden = std::env::args().any(|a| a == "--hidden");
            for mut window in app.config().app.windows.clone() {
                if hidden && window.label == "main" {
                    window.visible = false;
                    window.focus = false;
                }
                let mut builder = WebviewWindowBuilder::from_config(app, &window)?;
                if let Some(dir) = test_data_dir() {
                    builder = builder.data_directory(dir.join("webview"));
                }
                let built = builder.build()?;
                #[cfg(windows)]
                if built.label() == "bar" {
                    platform::set_bar(built.hwnd()?.0 as usize);
                }
                #[cfg(not(windows))]
                drop(built);
            }
            bar::watch(handle.clone());
            std::thread::spawn(move || dictation::run(handle, rx));
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window keeps the shortcuts working; Quit is in the tray menu.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_settings,
            save_settings,
            pause_shortcuts,
            devices,
            packs,
            download_pack,
            remove_pack,
            downloads,
            set_language,
            history,
            delete_history,
            clear_history,
            recording,
            retry,
            copy,
            words,
            save_word,
            delete_word,
            snippets,
            save_snippet,
            delete_snippet,
            dictate,
            fit_bar,
            bar_ready,
            drag_bar,
            open_list,
            close_list,
            startup_problem
        ])
        .run(tauri::generate_context!())
        .expect("VoiceFlow could not start");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_window_opens_before_the_app_is_ready() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let windows = config["app"]["windows"].as_array().unwrap();
        assert!(!windows.is_empty() && windows.iter().all(|w| w["create"] == false));
    }

    #[test]
    fn shortcuts_are_checked() {
        assert!(parse_shortcuts(&Settings::default()).is_ok());
        let with = |hold: &str| parse_shortcuts(&Settings { hold_shortcut: hold.into(), ..Default::default() });
        assert!(with("F8").is_ok());
        assert!(with("A").is_err());
        assert!(with("Ctrl+Alt+Shift+Space").unwrap_err().contains("same shortcut"));
        assert!(with("nonsense").is_err());
        assert!(with("Shift+KeyA").is_err()); // would stop the user typing a capital A
    }

    #[test]
    fn default_shortcuts_stay_clear_of_other_apps() {
        assert_eq!(
            Settings::default().shortcuts(),
            [hold::DEFAULT, "Ctrl+Alt+Shift+Space", "Ctrl+Alt+Shift+V", "Ctrl+Alt+Shift+C"]
        );
    }

    #[test]
    fn push_to_talk_can_be_modifiers_only() {
        let with = |hold: &str| parse_shortcuts(&Settings { hold_shortcut: hold.into(), ..Default::default() });
        let (modifiers, shortcuts) = with("Ctrl+Shift").unwrap();
        assert_eq!((modifiers, shortcuts[0]), (hold::CTRL | hold::SHIFT, None));
        assert_eq!(with("F8").unwrap().0, 0);
        assert!(with("Shift").unwrap_err().contains("two or more"));
        let toggle = Settings { toggle_shortcut: "Ctrl+Alt".into(), ..Default::default() };
        assert!(parse_shortcuts(&toggle).is_err()); // only push to talk can
    }

    #[test]
    fn keys_the_recorder_can_send_are_understood() {
        // `KeyboardEvent.code` names, as the settings screen records them.
        for code in [
            "KeyD",
            "Digit1",
            "Comma",
            "Period",
            "Slash",
            "Semicolon",
            "Quote",
            "Backquote",
            "Backslash",
            "Minus",
            "Equal",
            "BracketLeft",
            "BracketRight",
            "Space",
            "Enter",
            "Tab",
            "Backspace",
            "Delete",
            "Insert",
            "Home",
            "End",
            "PageUp",
            "PageDown",
            "ArrowUp",
            "ArrowDown",
            "ArrowLeft",
            "ArrowRight",
            "Numpad5",
            "NumpadAdd",
            "NumpadEnter",
            "Pause",
            "ScrollLock",
            "PrintScreen",
            "CapsLock",
            "NumLock",
            "F1",
            "F13",
            "F24",
        ] {
            let settings = Settings { hold_shortcut: format!("Ctrl+Alt+Super+{code}"), ..Default::default() };
            assert!(parse_shortcuts(&settings).is_ok(), "{code}");
        }
    }

    #[test]
    fn choosing_a_language_changes_nothing_else_and_saving_settings_keeps_it() {
        let current = Settings { language: "hi".into(), sounds: false, ..Default::default() };
        assert_eq!(in_language(current.clone(), "fr"), Settings { language: "fr".into(), ..current.clone() });
        // the settings page saves its whole copy, which may still have the language from before
        let page = Settings { language: "en".into(), cleanup: false, ..Default::default() };
        let saved = in_language(page, &current.language);
        assert_eq!((saved.language.as_str(), saved.cleanup, saved.sounds), ("hi", false, true));
    }

    #[test]
    fn only_a_language_whose_model_is_here_can_be_switched_to() {
        let here = |p: &Pack| p.file == "en-ru-uk.tzf.gz";
        assert_eq!(can_speak("uk", here), Ok(()));
        assert!(can_speak("fr", here).unwrap_err().contains("Download"));
        assert!(can_speak("klingon", here).unwrap_err().contains("Unknown"));
    }

    #[test]
    fn only_a_newly_chosen_taken_shortcut_stops_saving() {
        let old = Settings::default();
        let new = Settings { hold_shortcut: "F8".into(), cleanup: false, ..Default::default() };
        // the copy shortcut was already taken: everything else can still be changed
        assert_eq!(newly_taken(&old, &new, [true, true, true, false]), None);
        assert_eq!(newly_taken(&old, &new, [false, true, true, false]), Some("F8"));
    }
}
