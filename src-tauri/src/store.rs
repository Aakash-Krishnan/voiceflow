//! Everything kept on disk: settings, history, recordings, dictionary, snippets and notes.
use crate::{
    hold,
    spot::Place,
    stats::Spoken,
    text::{Options, Snippet, Word},
};
use rusqlite::{Connection, OptionalExtension, Result as Sql, params};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

const AUDIO_DAYS: i64 = 14;
/// Written into the settings file. Files without it are from before push to talk could be modifiers only.
const SETTINGS_VERSION: u32 = 1;
const OLD_HOLD: &str = "Ctrl+Shift+Space";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The language chosen by hand. With auto-detect, the one to fall back on.
    pub language: String,
    /// Find out which of `languages` is spoken, at each dictation.
    pub auto_language: bool,
    /// The languages the user speaks.
    pub languages: Vec<String>,
    /// Empty: the system's default microphone.
    pub device: String,
    pub hold_shortcut: String,
    pub toggle_shortcut: String,
    pub paste_shortcut: String,
    pub copy_shortcut: String,
    /// Push to talk with the mouse too: "middle", "back" or "forward". Empty: off.
    pub mouse_button: String,
    pub cleanup: bool,
    /// Spoken lists, line breaks and corrections become written text.
    pub smart_format: bool,
    /// "Press enter" at the end of a dictation presses Enter. English only.
    pub press_enter: bool,
    /// Offer dictionary words after a dictation is edited in History.
    pub learn_words: bool,
    pub sounds: bool,
    pub mute_others: bool,
    pub keep_audio: bool,
    pub autostart: bool,
    /// Insert text while the user is still speaking.
    pub live_typing: bool,
    /// Keep the resting pill on screen between dictations.
    pub always_show_bar: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: "en".into(),
            auto_language: false,
            languages: vec!["en".into()],
            device: String::new(),
            hold_shortcut: hold::DEFAULT.into(),
            toggle_shortcut: "Ctrl+Alt+Shift+Space".into(),
            paste_shortcut: "Ctrl+Alt+Shift+V".into(),
            copy_shortcut: "Ctrl+Alt+Shift+C".into(),
            mouse_button: String::new(),
            cleanup: true,
            smart_format: true,
            press_enter: false,
            learn_words: true,
            sounds: true,
            mute_others: true,
            keep_audio: true,
            autostart: false,
            live_typing: true,
            always_show_bar: true,
        }
    }
}

impl Settings {
    /// Adds a language to those the user speaks.
    pub fn speaks(&mut self, language: &str) {
        if !self.languages.iter().any(|l| l == language) {
            self.languages.push(language.into());
        }
    }

    pub fn text_options(&self) -> Options {
        Options { cleanup: self.cleanup, smart_format: self.smart_format, press_enter: self.press_enter }
    }

    /// Push to talk, hands-free, paste last and copy last.
    pub fn shortcuts(&self) -> [&str; 4] {
        [&self.hold_shortcut, &self.toggle_shortcut, &self.paste_shortcut, &self.copy_shortcut]
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub id: i64,
    /// Unix time in milliseconds.
    pub created: i64,
    pub text: String,
    pub language: String,
    pub seconds: f64,
    pub has_audio: bool,
}

/// A note in the scratchpad.
#[derive(Clone, Debug, Serialize)]
pub struct Note {
    pub id: i64,
    /// Unix time in milliseconds, as is `updated`.
    pub created: i64,
    pub updated: i64,
    pub text: String,
}

pub struct Store {
    db: Mutex<Connection>,
    dir: PathBuf,
}

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn entry(r: &rusqlite::Row) -> Sql<Entry> {
    Ok(Entry {
        id: r.get(0)?,
        created: r.get(1)?,
        text: r.get(2)?,
        language: r.get(3)?,
        seconds: r.get(4)?,
        has_audio: r.get(5)?,
    })
}
const ENTRY: &str = "SELECT id, created, text, language, seconds, has_audio FROM history";

const NOTE: &str = "id, created, updated, text";

fn note(r: &rusqlite::Row) -> Sql<Note> {
    Ok(Note { id: r.get(0)?, created: r.get(1)?, updated: r.get(2)?, text: r.get(3)? })
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir.join("audio")).map_err(|e| e.to_string())?;
        let db = Connection::open(dir.join("voiceflow.db")).map_err(|e| e.to_string())?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS history (
               id INTEGER PRIMARY KEY AUTOINCREMENT, created INTEGER NOT NULL, text TEXT NOT NULL,
               language TEXT NOT NULL, seconds REAL NOT NULL, has_audio INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS words (id INTEGER PRIMARY KEY, word TEXT NOT NULL, heard TEXT);
             CREATE TABLE IF NOT EXISTS snippets (id INTEGER PRIMARY KEY, trigger TEXT NOT NULL, body TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS notes (
               id INTEGER PRIMARY KEY AUTOINCREMENT, created INTEGER NOT NULL, updated INTEGER NOT NULL,
               text TEXT NOT NULL);",
        )
        .map_err(|e| e.to_string())?;
        Ok(Self { db: Mutex::new(db), dir: dir.to_path_buf() })
    }

    pub fn settings(&self) -> Settings {
        let saved = fs::read(self.dir.join("settings.json"));
        let Some(saved) = saved.ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else {
            return Settings::default();
        };
        let old = saved.get("version").is_none();
        let unlisted = saved.get("languages").is_none();
        let mut settings: Settings = serde_json::from_value(saved).unwrap_or_default();
        // From before there was a list: the language in use, and English.
        if unlisted {
            settings.languages = vec![settings.language.clone()];
            settings.speaks("en");
        }
        // The old default moves to the new one, once. A shortcut the user chose stays.
        if old && settings.hold_shortcut == OLD_HOLD {
            settings.hold_shortcut = hold::DEFAULT.into();
            let _ = self.save_settings(&settings);
        }
        settings
    }

    pub fn save_settings(&self, s: &Settings) -> Result<(), String> {
        let part = self.dir.join("settings.json.part");
        let mut value = serde_json::to_value(s).map_err(|e| e.to_string())?;
        value["version"] = SETTINGS_VERSION.into();
        let bytes = serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?;
        fs::write(&part, bytes)
            .and_then(|()| fs::rename(&part, self.dir.join("settings.json")))
            .map_err(|e| e.to_string())
    }

    /// Where the user put the bar. Kept apart from the settings, which the main window saves as a whole.
    pub fn bar_place(&self) -> Place {
        let saved = fs::read(self.dir.join("bar.json"));
        saved.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save_bar_place(&self, place: &Place) -> Result<(), String> {
        let part = self.dir.join("bar.json.part");
        let bytes = serde_json::to_vec_pretty(place).map_err(|e| e.to_string())?;
        fs::write(&part, bytes).and_then(|()| fs::rename(&part, self.dir.join("bar.json"))).map_err(|e| e.to_string())
    }

    pub fn audio_path(&self, id: i64) -> PathBuf {
        self.dir.join("audio").join(format!("{id}.wav"))
    }

    /// Also drops recordings that are now too old: the app can run for weeks without restarting.
    pub fn add_history(&self, text: &str, language: &str, seconds: f64, audio: Option<&[f32]>) -> Sql<i64> {
        let id = {
            let db = self.db.lock().unwrap();
            db.execute(
                "INSERT INTO history (created, text, language, seconds, has_audio) VALUES (?, ?, ?, ?, 0)",
                params![now(), text, language, seconds],
            )?;
            db.last_insert_rowid()
        };
        if let Some(samples) = audio
            && crate::audio::write_wav(&self.audio_path(id), samples).is_ok()
        {
            self.db.lock().unwrap().execute("UPDATE history SET has_audio = 1 WHERE id = ?", [id])?;
        }
        self.expire_audio()?;
        Ok(id)
    }

    pub fn update_history(&self, id: i64, text: &str, language: &str) -> Sql<usize> {
        self.db
            .lock()
            .unwrap()
            .execute("UPDATE history SET text = ?, language = ? WHERE id = ?", params![text, language, id])
    }

    /// Saves the text the user corrected. Gives the entry as it was, or None if it has been deleted.
    pub fn edit_history(&self, id: i64, text: &str) -> Sql<Option<Entry>> {
        let old = self.entry(id)?;
        if let Some(old) = &old
            && self.update_history(id, text, &old.language)? == 0
        {
            return Ok(None);
        }
        Ok(old)
    }

    /// The newest 50 entries containing `query`, older than the entry `before`.
    pub fn history(&self, query: &str, before: Option<i64>) -> Sql<Vec<Entry>> {
        // Matched here because SQLite's LIKE ignores case only for English letters.
        let needle = query.trim().to_lowercase();
        let db = self.db.lock().unwrap();
        let mut q = db.prepare(&format!("{ENTRY} WHERE id < ? ORDER BY id DESC"))?;
        q.query_map([before.unwrap_or(i64::MAX)], entry)?
            .filter(|e| e.as_ref().ok().is_none_or(|e| e.text.to_lowercase().contains(&needle)))
            .take(50)
            .collect()
    }

    /// All of the history, as far as the statistics need it.
    pub fn spoken(&self) -> Sql<Vec<Spoken>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare("SELECT created, text, seconds FROM history")?;
        q.query_map([], |r| Ok(Spoken { created: r.get(0)?, text: r.get(1)?, seconds: r.get(2)? }))?.collect()
    }

    pub fn entry(&self, id: i64) -> Sql<Option<Entry>> {
        self.db.lock().unwrap().query_row(&format!("{ENTRY} WHERE id = ?"), [id], entry).optional()
    }

    pub fn last_text(&self) -> Option<String> {
        let db = self.db.lock().unwrap();
        db.query_row("SELECT text FROM history WHERE text <> '' ORDER BY id DESC LIMIT 1", [], |r| r.get(0)).ok()
    }

    pub fn delete_history(&self, id: i64) -> Sql<()> {
        self.db.lock().unwrap().execute("DELETE FROM history WHERE id = ?", [id])?;
        let _ = fs::remove_file(self.audio_path(id));
        Ok(())
    }

    pub fn clear_history(&self) -> Sql<()> {
        self.drop_audio(i64::MAX)?;
        self.db.lock().unwrap().execute("DELETE FROM history", [])?;
        Ok(())
    }

    pub fn expire_audio(&self) -> Sql<()> {
        self.drop_audio(now() - AUDIO_DAYS * 86_400_000)
    }

    fn drop_audio(&self, before: i64) -> Sql<()> {
        let ids: Vec<i64> = self
            .db
            .lock()
            .unwrap()
            .prepare("SELECT id FROM history WHERE has_audio = 1 AND created < ?")?
            .query_map([before], |r| r.get(0))?
            .collect::<Sql<_>>()?;
        // Files are removed without holding the database lock.
        for id in ids {
            let _ = fs::remove_file(self.audio_path(id));
            self.db.lock().unwrap().execute("UPDATE history SET has_audio = 0 WHERE id = ?", [id])?;
        }
        Ok(())
    }

    pub fn words(&self) -> Sql<Vec<Word>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare("SELECT id, word, heard FROM words ORDER BY id DESC")?;
        q.query_map([], |r| Ok(Word { id: r.get(0)?, word: r.get(1)?, heard: r.get(2)? }))?.collect()
    }

    /// An id of 0 adds a new one.
    pub fn save_word(&self, w: &Word) -> Sql<()> {
        let id = (w.id != 0).then_some(w.id);
        let heard = w.heard.as_deref().map(str::trim).filter(|h| !h.is_empty());
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO words (id, word, heard) VALUES (?, ?, ?)",
            params![id, w.word.trim(), heard],
        )?;
        Ok(())
    }

    pub fn delete_word(&self, id: i64) -> Sql<()> {
        self.db.lock().unwrap().execute("DELETE FROM words WHERE id = ?", [id]).map(|_| ())
    }

    pub fn snippets(&self) -> Sql<Vec<Snippet>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare("SELECT id, trigger, body FROM snippets ORDER BY id DESC")?;
        q.query_map([], |r| Ok(Snippet { id: r.get(0)?, trigger: r.get(1)?, body: r.get(2)? }))?.collect()
    }

    pub fn save_snippet(&self, s: &Snippet) -> Sql<()> {
        let id = (s.id != 0).then_some(s.id);
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO snippets (id, trigger, body) VALUES (?, ?, ?)",
            params![id, s.trigger.trim(), s.body],
        )?;
        Ok(())
    }

    pub fn delete_snippet(&self, id: i64) -> Sql<()> {
        self.db.lock().unwrap().execute("DELETE FROM snippets WHERE id = ?", [id]).map(|_| ())
    }

    /// The newest change first.
    pub fn notes(&self) -> Sql<Vec<Note>> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare(&format!("SELECT {NOTE} FROM notes ORDER BY updated DESC, id DESC"))?;
        q.query_map([], note)?.collect()
    }

    /// An id of 0 adds a new one. None if the note is no longer there.
    pub fn save_note(&self, id: i64, text: &str) -> Sql<Option<Note>> {
        let (db, now) = (self.db.lock().unwrap(), now());
        if id == 0 {
            let add = format!("INSERT INTO notes (created, updated, text) VALUES (?, ?, ?) RETURNING {NOTE}");
            return db.query_row(&add, params![now, now, text], note).map(Some);
        }
        let change = format!("UPDATE notes SET updated = ?, text = ? WHERE id = ? RETURNING {NOTE}");
        db.query_row(&change, params![now, text, id], note).optional()
    }

    pub fn delete_note(&self, id: i64) -> Sql<()> {
        self.db.lock().unwrap().execute("DELETE FROM notes WHERE id = ?", [id]).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("voiceflow-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store::open(&dir).unwrap()
    }

    #[test]
    fn history_searches_literally_and_pages() {
        let s = store("history");
        s.add_history("half is 50% done", "en", 1.0, None).unwrap();
        let id = s.add_history("fifty five", "en", 1.0, Some(&[0.0; 160])).unwrap();
        assert_eq!(s.history("50%", None).unwrap().len(), 1);
        assert_eq!(s.history("_", None).unwrap().len(), 0);
        assert_eq!(s.history("", Some(id)).unwrap().len(), 1);
        assert!(s.entry(id).unwrap().unwrap().has_audio);
        assert_eq!(s.last_text().unwrap(), "fifty five");
        s.clear_history().unwrap();
        assert!(!s.audio_path(id).exists());
        assert!(s.history("", None).unwrap().is_empty());
        // a new recording must never pick up an old one's id
        assert!(s.add_history("next", "en", 1.0, None).unwrap() > id);
    }

    #[test]
    fn an_edit_changes_the_text_and_nothing_else() {
        let s = store("edit");
        let id = s.add_history("ask gunathan", "ru", 2.5, Some(&[0.0; 160])).unwrap();
        let other = s.add_history("untouched", "en", 1.0, None).unwrap();
        let before = s.entry(id).unwrap().unwrap();
        assert_eq!(s.edit_history(id, "Ask Raghunathan").unwrap().unwrap().text, "ask gunathan");
        let after = s.entry(id).unwrap().unwrap();
        assert_eq!(after.text, "Ask Raghunathan");
        assert_eq!((after.created, after.language.as_str(), after.seconds), (before.created, "ru", 2.5));
        assert!(after.has_audio && s.audio_path(id).exists());
        assert_eq!(s.entry(other).unwrap().unwrap().text, "untouched");
        assert_eq!(s.history("raghu", None).unwrap().len(), 1);
    }

    #[test]
    fn editing_a_deleted_dictation_does_not_bring_it_back() {
        let s = store("edit-deleted");
        let id = s.add_history("gone", "en", 1.0, None).unwrap();
        s.delete_history(id).unwrap();
        assert!(s.edit_history(id, "back").unwrap().is_none());
        assert!(s.history("", None).unwrap().is_empty());
    }

    #[test]
    fn suggestions_are_on_for_old_settings_and_stay_off_once_turned_off() {
        let s = store("learn-words");
        fs::write(s.dir.join("settings.json"), r#"{"version":1,"sounds":false}"#).unwrap();
        assert!(s.settings().learn_words);
        s.save_settings(&Settings { learn_words: false, ..Default::default() }).unwrap();
        assert!(!s.settings().learn_words);
    }

    #[test]
    fn statistics_are_counted_from_the_whole_history_and_drop_what_is_deleted() {
        let s = store("statistics");
        let first = s.add_history("one two", "en", 2.0, None).unwrap();
        for _ in 0..60 {
            s.add_history("three", "en", 1.0, None).unwrap();
        }
        let count = || crate::stats::count(&s.spoken().unwrap(), &[0]);
        assert_eq!((count().dictations, count().words), (61, 62));
        s.delete_history(first).unwrap();
        assert_eq!((count().dictations, count().words), (60, 60));
    }

    #[test]
    fn history_search_ignores_case_in_any_alphabet() {
        let s = store("case");
        s.add_history("Привет, Zoë", "ru", 1.0, None).unwrap();
        assert_eq!(s.history("привет", None).unwrap().len(), 1);
        assert_eq!(s.history("ZOË", None).unwrap().len(), 1);
    }

    #[test]
    fn old_recordings_expire_while_the_app_runs() {
        let s = store("expiry");
        let old = s.add_history("old", "en", 1.0, Some(&[0.0; 160])).unwrap();
        let month_ago = now() - 30 * 86_400_000;
        s.db.lock().unwrap().execute("UPDATE history SET created = ? WHERE id = ?", params![month_ago, old]).unwrap();
        let new = s.add_history("new", "en", 1.0, Some(&[0.0; 160])).unwrap();
        assert!(!s.audio_path(old).exists() && s.audio_path(new).exists());
        assert!(!s.entry(old).unwrap().unwrap().has_audio);
    }

    #[test]
    fn the_old_push_to_talk_default_is_moved_once() {
        let s = store("hold-default");
        let file = s.dir.join("settings.json");
        fs::write(&file, r#"{"hold_shortcut":"Ctrl+Shift+Space","sounds":false}"#).unwrap();
        let settings = s.settings();
        assert_eq!((settings.hold_shortcut.as_str(), settings.sounds), (hold::DEFAULT, false));
        // chosen again afterwards, it stays
        s.save_settings(&Settings { hold_shortcut: OLD_HOLD.into(), ..settings }).unwrap();
        assert_eq!(s.settings().hold_shortcut, OLD_HOLD);
        // any other choice was never the default
        fs::write(&file, r#"{"hold_shortcut":"F8"}"#).unwrap();
        assert_eq!(s.settings().hold_shortcut, "F8");
    }

    #[test]
    fn settings_saved_before_live_typing_turn_it_on() {
        let s = store("old-settings");
        fs::write(s.dir.join("settings.json"), r#"{"language":"ru","cleanup":false}"#).unwrap();
        let settings = s.settings();
        assert!(settings.live_typing && settings.language == "ru" && !settings.cleanup);
    }

    #[test]
    fn smart_formatting_is_on_for_old_settings_and_stays_off_once_turned_off() {
        let s = store("smart-format");
        assert!(s.settings().smart_format);
        fs::write(s.dir.join("settings.json"), r#"{"version":1,"cleanup":false}"#).unwrap();
        assert!(s.settings().smart_format);
        s.save_settings(&Settings { smart_format: false, ..Default::default() }).unwrap();
        assert!(!s.settings().smart_format);
    }

    #[test]
    fn the_mouse_button_and_press_enter_are_off_for_old_settings_and_are_kept() {
        let s = store("mouse-enter");
        fs::write(s.dir.join("settings.json"), r#"{"version":1,"sounds":false}"#).unwrap();
        let old = s.settings();
        assert!(old.mouse_button.is_empty() && !old.press_enter && !old.sounds);
        let chosen = Settings { mouse_button: "back".into(), press_enter: true, ..Default::default() };
        s.save_settings(&chosen).unwrap();
        assert_eq!(s.settings(), chosen);
    }

    #[test]
    fn settings_saved_before_auto_detect_list_the_language_in_use_and_english() {
        let s = store("old-languages");
        let file = s.dir.join("settings.json");
        fs::write(&file, r#"{"version":1,"language":"hi"}"#).unwrap();
        let settings = s.settings();
        assert_eq!((settings.languages.as_slice(), settings.auto_language), (&["hi".into(), "en".into()][..], false));
        fs::write(&file, r#"{"version":1}"#).unwrap();
        assert_eq!(s.settings().languages, ["en"]);
        // a list the user made stays, also without English
        let mine = Settings { language: "fr".into(), languages: vec!["fr".into(), "de".into()], ..Default::default() };
        s.save_settings(&mine).unwrap();
        assert_eq!(s.settings(), mine);
    }

    #[test]
    fn settings_saved_before_the_pill_turn_it_on() {
        let s = store("old-pill");
        fs::write(s.dir.join("settings.json"), r#"{"version":1,"sounds":false}"#).unwrap();
        assert!(s.settings().always_show_bar && !s.settings().sounds);
    }

    #[test]
    fn the_bar_stays_where_it_was_put() {
        let s = store("bar-place");
        assert_eq!(s.bar_place(), Place::default());
        let place = Place { edge: crate::spot::Edge::Left, monitor: Some(r"\\.\DISPLAY2".into()) };
        s.save_bar_place(&place).unwrap();
        assert_eq!(s.bar_place(), place);
        // a damaged file means the usual place
        fs::write(s.dir.join("bar.json"), "{").unwrap();
        assert_eq!(s.bar_place(), Place::default());
    }

    #[test]
    fn notes_are_added_changed_listed_newest_change_first_and_deleted() {
        let s = store("notes");
        let first = s.save_note(0, "Shopping\nmilk").unwrap().unwrap();
        let second = s.save_note(0, "Ideas").unwrap().unwrap();
        let ids = |s: &Store| s.notes().unwrap().iter().map(|n| n.id).collect::<Vec<_>>();
        assert_eq!(ids(&s), [second.id, first.id]);
        s.db.lock().unwrap().execute("UPDATE notes SET created = 1, updated = 1", []).unwrap();
        let changed = s.save_note(first.id, "Shopping\neggs").unwrap().unwrap();
        assert!(changed.created == 1 && changed.updated > 1 && changed.text == "Shopping\neggs");
        assert_eq!(ids(&s), [first.id, second.id]);
        s.delete_note(first.id).unwrap();
        assert_eq!(ids(&s), [second.id]);
        // a late save doesn't bring a deleted note back, and a new one never takes its id
        assert!(s.save_note(first.id, "again").unwrap().is_none());
        assert!(s.save_note(0, "third").unwrap().unwrap().id > second.id);
    }

    #[test]
    fn a_database_from_before_notes_gets_the_table_and_keeps_the_rest() {
        let s = store("notes-old");
        s.add_history("kept", "en", 1.0, None).unwrap();
        s.db.lock().unwrap().execute("DROP TABLE notes", []).unwrap();
        let dir = s.dir.clone();
        drop(s);
        let s = Store::open(&dir).unwrap();
        assert!(s.notes().unwrap().is_empty());
        s.save_note(0, "new").unwrap();
        assert_eq!(s.last_text().unwrap(), "kept");
    }

    #[test]
    fn clearing_history_leaves_the_notes() {
        let s = store("notes-clear");
        s.add_history("said", "en", 1.0, None).unwrap();
        s.save_note(0, "written").unwrap();
        s.clear_history().unwrap();
        assert!(s.history("", None).unwrap().is_empty());
        assert_eq!(s.notes().unwrap()[0].text, "written");
    }

    #[test]
    fn words_and_settings_round_trip() {
        let s = store("words");
        s.save_word(&Word { id: 0, word: " GitHub ".into(), heard: Some(" ".into()) }).unwrap();
        let mut w = s.words().unwrap().remove(0);
        assert_eq!((w.word.as_str(), w.heard.as_deref()), ("GitHub", None));
        w.word = "GitLab".into();
        s.save_word(&w).unwrap();
        assert_eq!(s.words().unwrap().len(), 1);
        let set = Settings { language: "ru".into(), ..Default::default() };
        s.save_settings(&set).unwrap();
        assert_eq!(s.settings(), set);
    }
}
