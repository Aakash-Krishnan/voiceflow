//! A small log in the app's data folder, so that a problem can be reported: warnings, errors and panics, with the
//! version of VoiceFlow and of the system. It stays on this computer.
//!
//! Privacy: nothing of the user's goes in. No dictated text, notes, dictionary, snippets, window titles, app names or
//! names of their files. Messages are cut before anything that could be a path or quoted text, and a panic's more
//! strictly, as unwrapping or slicing can put the text at hand into it.
use crate::{lock::Locked, platform};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "voiceflow.log";
/// What the log held before it was last full.
const OLDER: &str = "voiceflow.old.log";
const LARGEST: u64 = 256 * 1024;
/// A message is cut off after this many characters.
const LONGEST: usize = 160;

struct Log {
    dir: PathBuf,
    /// The versions.
    about: String,
    writing: Mutex<()>,
}

static LOG: OnceLock<Log> = OnceLock::new();

/// Opens the log in `dir`, and has every panic written to it. Until then, nothing is written.
pub fn start(dir: &Path) {
    let about = format!("VoiceFlow {} on {}", env!("CARGO_PKG_VERSION"), platform::os_version());
    if fs::create_dir_all(dir).is_err() || LOG.set(Log { dir: dir.into(), about, writing: Mutex::new(()) }).is_err() {
        return;
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let message = panic.payload().downcast_ref::<&str>().copied();
        let message = message.or_else(|| panic.payload().downcast_ref::<String>().map(String::as_str));
        let place = panic.location().map_or_else(String::new, |at| place(at.file(), at.line()));
        write("PANIC", &format!("at {place}: {}", of_a_panic(message.unwrap_or_default())));
        before(panic);
    }));
}

/// Something went wrong that the app gets around.
pub fn warn(what: &str, detail: &str) {
    write("WARN ", &format!("{what}: {}", cleaned(detail)));
}

/// Something the user asked for could not be done.
pub fn error(what: &str, detail: &str) {
    write("ERROR", &format!("{what}: {}", cleaned(detail)));
}

/// The log file, made now if there is none, so that there is something to show.
pub fn file() -> io::Result<PathBuf> {
    let log = LOG.get().ok_or(io::ErrorKind::NotFound)?;
    let path = log.dir.join(FILE);
    OpenOptions::new().create(true).append(true).open(&path)?;
    Ok(path)
}

/// Runs `work`, and says whether it came to its end: a panic is kept from ending the thread. The panic itself is in the
/// log already, and `what` says what it stopped.
pub fn survive(what: &str, work: impl FnOnce()) -> bool {
    let survived = catch_unwind(AssertUnwindSafe(work)).is_ok();
    if !survived {
        error(what, "stopped by a panic, and carried on");
    }
    survived
}

fn write(level: &str, message: &str) {
    if cfg!(debug_assertions) {
        eprintln!("{level} {message}");
    }
    let Some(log) = LOG.get() else { return };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let line = format!("{} {} {level} {message}\n", time(now), log.about);
    let _writing = log.writing.locked();
    // There is nowhere to say that the log can't be written.
    let _ = append(&log.dir, &line);
}

fn append(dir: &Path, line: &str) -> io::Result<()> {
    let path = dir.join(FILE);
    if fs::metadata(&path).is_ok_and(|m| m.len() + line.len() as u64 > LARGEST) {
        fs::rename(&path, dir.join(OLDER))?;
    }
    OpenOptions::new().create(true).append(true).open(path)?.write_all(line.as_bytes())
}

/// One line, ending before the first word with a slash in it, which may begin a path, and before quoted text.
fn cleaned(message: &str) -> String {
    let line = message.lines().next().unwrap_or_default();
    let path = line.find(['/', '\\']).map(|at| line[..at].rfind(' ').map_or(0, |space| space + 1));
    let quoted = line.find(['"', '`']);
    let end = path.into_iter().chain(quoted).min();
    let mut out: String = line[..end.unwrap_or(line.len())].chars().take(LONGEST).collect();
    if out.len() < message.len() {
        out.push_str("...");
    }
    out
}

/// Only the words a panic's message begins with: what follows a colon, a quote or a bracket may be the text that was
/// being worked on.
fn of_a_panic(message: &str) -> String {
    let end = message.find([':', '\'', '"', '`', '(', '[', '{']).unwrap_or(message.len());
    cleaned(message[..end].trim_end())
}

/// The last parts of a source file's path: a dependency's begins in the builder's home folder.
fn place(file: &str, line: u32) -> String {
    let mut parts: Vec<&str> = file.rsplit(['/', '\\']).take(3).collect();
    parts.reverse();
    format!("{}:{line}", parts.join("/"))
}

/// `seconds` since 1970 as a date and time in UTC.
fn time(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Howard Hinnant's "civil_from_days": years that begin in March, in eras of 400 years.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    let march = (5 * of_year + 2) / 153;
    let date = of_year - (153 * march + 2) / 5 + 1;
    let month = if march < 10 { march + 3 } else { march - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    let (h, m, s) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{date:02} {h:02}:{m:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_is_written_as_a_date() {
        assert_eq!(time(0), "1970-01-01 00:00:00Z");
        assert_eq!(time(951_827_696), "2000-02-29 12:34:56Z");
        assert_eq!(time(1_798_761_599), "2026-12-31 23:59:59Z");
    }

    #[test]
    fn paths_and_quoted_text_are_left_out_of_messages() {
        for secret in [
            r"cannot read C:\Users\Jane Doe\secret.txt",
            "cannot read /Users/jane/secret.txt",
            r#"bad value "my secret words""#,
            "bad value `secret`",
            "first line\nsecret",
        ] {
            let kept = cleaned(secret);
            assert!(!kept.contains("secret") && !kept.contains("Jane") && !kept.contains("jane"), "{kept}");
        }
        assert_eq!(cleaned("Access is denied. (os error 5)"), "Access is denied. (os error 5)");
        assert_eq!(cleaned("Its model isn't downloaded"), "Its model isn't downloaded");
    }

    #[test]
    fn a_panic_is_written_without_the_text_it_was_working_on() {
        let failed: Result<(), &str> = std::hint::black_box(Err("secret words"));
        let unwrapped = catch_unwind(|| failed.unwrap());
        let message = *unwrapped.expect_err("unwraps an error").downcast::<String>().expect("a message");
        assert!(message.contains("secret"), "{message}");
        assert!(!of_a_panic(&message).contains("secret"), "{}", of_a_panic(&message));
        assert_eq!(of_a_panic("unknown word: secret"), "unknown word");
        assert_eq!(of_a_panic("attempt to subtract with overflow"), "attempt to subtract with overflow");
        assert_eq!(place(r"C:\Users\jane\.cargo\registry\src\x-1\regex-1.0\src\lib.rs", 7), "regex-1.0/src/lib.rs:7");
    }

    #[test]
    fn the_log_keeps_to_its_size_with_one_older_file() {
        let dir = std::env::temp_dir().join(format!("voiceflow-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let line = format!("{}\n", "x".repeat(999));
        for _ in 0..600 {
            append(&dir, &line).unwrap();
        }
        let size = |name| fs::metadata(dir.join(name)).unwrap().len();
        assert!(size(FILE) <= LARGEST && size(OLDER) <= LARGEST);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
    }
}
