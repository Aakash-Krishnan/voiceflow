//! Speech recognition. The rest of the app only uses [`Recognizer`], so another engine can replace tinyasr.
use crate::{
    auto,
    live::{self, Piece, Update},
    text::Word,
};
use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, OnceLock,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    time::{Duration, Instant},
};
use tinyasr::{Event, Files, Models, Options, Session, Transcription, lid};

const VAD: &str = "silero_vad.onnx.gz";
const DETECTOR: &str = "tinylid.bin.gz";

#[derive(Clone, Serialize, Deserialize)]
pub struct Pack {
    pub file: String,
    pub name: String,
    pub langs: Vec<String>,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Catalog {
    revision: String,
    packs: Vec<Pack>,
}

static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(include_str!("../catalog.json")).expect("catalog.json is valid"));

pub fn packs() -> &'static [Pack] {
    &CATALOG.packs
}

/// Where model files are: shipped with the app, or downloaded later.
#[derive(Clone)]
pub struct Dirs {
    pub bundled: PathBuf,
    pub downloaded: PathBuf,
}

/// The model to use for `lang`. Some languages are in two: one that is here already, else the smaller.
pub fn pack_for(lang: &str, here: impl Fn(&Pack) -> bool) -> Option<&'static Pack> {
    packs().iter().filter(|p| p.langs.iter().any(|l| l == lang)).min_by_key(|p| (!here(p), p.bytes))
}

impl Dirs {
    /// A downloaded copy comes first: it replaces a shipped one that got damaged.
    pub fn find(&self, file: &str) -> Option<PathBuf> {
        [&self.downloaded, &self.bundled].into_iter().map(|d| d.join(file)).find(|p| p.is_file())
    }

    pub fn download(&self, pack: &Pack, progress: impl FnMut(u64)) -> Result<(), String> {
        fs::create_dir_all(&self.downloaded).map_err(|e| e.to_string())?;
        let url =
            format!("https://raw.githubusercontent.com/dkaraush/tinyasr/{}/models/{}", CATALOG.revision, pack.file);
        // Without limits a stalled connection would keep the model "downloading" for ever.
        let request = ureq::get(&url)
            .config()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_recv_body(Some(Duration::from_secs(20 * 60)))
            .build();
        let mut response = request.call().map_err(|_| "Couldn't download. Check your internet connection.")?;
        save_checked(response.body_mut().as_reader(), &self.downloaded.join(&pack.file), &pack.sha256, progress)
    }
}

/// Writes `body` to `dest`, keeping it only if its SHA-256 matches.
fn save_checked(mut body: impl Read, dest: &Path, sha256: &str, mut progress: impl FnMut(u64)) -> Result<(), String> {
    // Its own name, so a second download of the same file can't write into this one.
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let part = dest.with_extension(format!("{}.part", COUNT.fetch_add(1, Ordering::Relaxed)));
    let result = (|| {
        let mut file = File::create(&part).map_err(write_error)?;
        let (mut hash, mut buf, mut done) = (Sha256::new(), vec![0; 1 << 16], 0);
        loop {
            let n = body.read(&mut buf).map_err(|_| "The download was interrupted. Try again.")?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(write_error)?;
            done += n as u64;
            progress(done);
        }
        drop(file);
        let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if sum != sha256 {
            return Err("The download was damaged. Try again.".to_string());
        }
        fs::rename(&part, dest).map_err(write_error)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Why a model couldn't be written to disk, in words for the user.
fn write_error(e: std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::StorageFull => "Not enough space on your disk. Free some and try again.".into(),
        _ => "Couldn't save the download. Try again.".into(),
    }
}

/// Whether the file is not what was published.
fn altered(path: &Path, sha256: &str) -> bool {
    let Ok(bytes) = fs::read(path) else { return false };
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>() != sha256
}

fn gunzip(path: &Path) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let file = File::open(path).map_err(|e| e.to_string())?;
    GzDecoder::new(file).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Told which model file turned out to be damaged, or sound after all.
type Report = Arc<dyn Fn(&str, bool) + Send + Sync>;

pub struct Engine {
    dirs: Dirs,
    loaded: Option<(String, Models)>,
    /// Tells languages apart, for auto-detect. Loaded when first wanted, then kept (about 30 MB of memory).
    detector: Option<lid::Model>,
    report: Report,
}

impl Engine {
    pub fn new(dirs: Dirs, report: Report) -> Self {
        Self { dirs, loaded: None, detector: None, report }
    }

    pub fn load(&mut self, lang: &str) -> Result<(), String> {
        let pack = pack_for(lang, |p| self.dirs.find(&p.file).is_some()).ok_or("Unknown language")?;
        if self.loaded.as_ref().is_some_and(|(file, _)| *file == pack.file) {
            return Ok(());
        }
        self.loaded = None; // free the old model first
        let path = self.dirs.find(&pack.file).ok_or("The speech model for this language isn't downloaded")?;
        let vad = gunzip(&self.dirs.find(VAD).ok_or("The app's files are damaged. Reinstall it.")?)?;
        // A damaged model can also make the recognizer panic.
        let load = || Models::load(Files { asr: &gunzip(&path)?, vad: &vad }).map_err(|e| e.to_string());
        let loaded = catch_unwind(AssertUnwindSafe(load)).unwrap_or_else(|_| Err(FAILED.into()));
        let mut models = match loaded {
            Ok(models) => models,
            Err(_) if altered(&path, &pack.sha256) => {
                (self.report)(&pack.file, true);
                return Err("The speech model for this language is damaged. Download it again.".into());
            }
            Err(error) => return Err(error),
        };
        (self.report)(&pack.file, false);
        models.set_threads(threads());
        self.loaded = Some((pack.file.clone(), models));
        Ok(())
    }

    /// The language detector, or None if its file is missing or damaged.
    fn detector(&mut self) -> Option<&lid::Model> {
        if self.detector.is_none() {
            let load = || -> Option<lid::Model> {
                let bytes = |file| gunzip(&self.dirs.find(file)?).ok();
                let mut model = lid::Model::from_bytes(&bytes(DETECTOR)?).ok()?;
                model.set_vad(&bytes(VAD)?).ok()?;
                model.set_threads(threads());
                Some(model)
            };
            self.detector = catch_unwind(AssertUnwindSafe(load)).ok().flatten();
        }
        self.detector.as_ref()
    }

    fn models(&mut self, lang: &str) -> Result<&Models, String> {
        self.load(lang)?;
        Ok(&self.loaded.as_ref().expect("just loaded").1)
    }

    /// Recognizes speech as it comes, reporting words before their sentence has ended.
    fn live(&mut self, lang: &str, words: &[Word]) -> Result<Live<'_>, String> {
        let started = Instant::now();
        // With a clock it works less often on a slow computer, so that it keeps up.
        let options = Options { clock: Some(Box::new(move || started.elapsed().as_secs_f64())), ..Options::default() };
        let mut session = Session::new(self.models(lang)?, lang, options)?;
        session.set_context_phrases(&phrases(words), tinyasr::DEFAULT_CONTEXT_SCORE);
        Ok(Live { session, heard: Update::default() })
    }

    /// Starts recognizing a finished recording in `lang`, listening for the user's own words.
    pub fn job(&mut self, lang: &str, words: &[Word]) -> Result<Job<'_>, String> {
        let models = self.models(lang)?;
        let mut inner = Transcription::new(models, lang, tinyasr::DEFAULT_BEAM)?;
        inner.set_context_phrases(&phrases(words), tinyasr::DEFAULT_CONTEXT_SCORE);
        Ok(Job { inner, text: String::new() })
    }
}

/// One recognition. Sentences are decoded as soon as they are complete, so little is left to do at the end.
pub struct Job<'a> {
    inner: Transcription<'a>,
    text: String,
}

impl Job<'_> {
    pub fn push(&mut self, samples: &[f32]) {
        self.inner.push(samples);
        self.drain();
    }

    pub fn finish(mut self) -> String {
        self.inner.finish();
        self.drain();
        self.text
    }

    fn drain(&mut self) {
        for piece in self.inner.by_ref() {
            for word in piece {
                if !word.join && !self.text.is_empty() {
                    self.text.push(' ');
                }
                self.text.push_str(&word.text);
            }
        }
    }
}

/// Half the cores, leaving the rest to what the user is doing.
fn threads() -> usize {
    (std::thread::available_parallelism().map_or(1, |n| n.get()) / 2).clamp(1, 4)
}

/// Which of `candidates` is heard in `speech`.
fn guess(detector: &lid::Model, speech: &[f32], candidates: &[String]) -> Option<auto::Guess> {
    if speech.is_empty() {
        return None;
    }
    let allowed: Vec<&str> = candidates.iter().map(String::as_str).collect();
    let probabilities = detector.restrict(&detector.predict_parallel(speech, lid::Mode::Fast), &allowed);
    auto::guess(detector.languages(), &probabilities, candidates)
}

fn phrases(words: &[Word]) -> Vec<&str> {
    words.iter().map(|w| w.word.as_str()).collect()
}

fn pieces(words: Vec<tinyasr::Word>) -> impl Iterator<Item = Piece> {
    words.into_iter().map(|w| Piece { text: w.text, join: w.join })
}

/// A dictation being recognized.
struct Live<'a> {
    session: Session<'a>,
    heard: Update,
}

impl Live<'_> {
    /// Whether the words changed.
    fn apply(&mut self, events: Vec<Event>) -> bool {
        let mut changed = false;
        for event in events {
            match event {
                Event::Commit(words) => self.heard.committed.extend(pieces(words)),
                Event::Replace(words) => self.heard.committed = pieces(words).collect(),
                Event::Partial { open, tail } => self.heard.open = pieces(open).chain(pieces(tail)).collect(),
                Event::Eou { .. } => continue,
            }
            changed = true;
        }
        changed
    }

    fn finish(mut self) -> String {
        let events = self.session.finish();
        self.apply(events);
        live::join(&self.heard.committed)
    }
}

const FAILED: &str = "Speech recognition failed. Try again.";
const INTERRUPTED: &str = "Retry stopped because you started dictating. Try it again when you're done.";

/// Runs the [`Engine`] on its own thread, so that recording never waits for a model to load or for another
/// recognition to end.
pub struct Recognizer {
    requests: Sender<Request>,
    /// How many dictations have started. A retry is given up when this changes.
    dictations: Arc<AtomicU64>,
}

/// The language a recording is in.
#[derive(Clone, Debug, PartialEq)]
pub enum Speech {
    One(String),
    /// Whichever of these is heard, at least two, the one used last first.
    Auto(Vec<String>),
}

impl Speech {
    /// The language to count on before the recording says otherwise.
    pub fn likely(&self) -> &str {
        match self {
            Speech::One(lang) => lang,
            Speech::Auto(candidates) => candidates.first().map_or("en", String::as_str),
        }
    }
}

/// The language a recording was recognized in.
#[derive(Debug, PartialEq)]
pub struct Chosen {
    pub language: String,
    /// The detector couldn't be loaded, so it is the one used last.
    pub undetected: bool,
}

enum Request {
    Warm(String, bool),
    Listen(Task),
}

struct Task {
    speech: Speech,
    /// Set before the first words are sent.
    chosen: Arc<OnceLock<Chosen>>,
    words: Vec<Word>,
    audio: Receiver<Vec<f32>>,
    /// Set when nobody wants the text any more.
    abandoned: Arc<AtomicBool>,
    /// For a retry: how many dictations had started when it was asked for.
    retry_of: Option<u64>,
    reply: Sender<Result<String, String>>,
    /// For a dictation: where the words go as they are heard.
    updates: Option<Sender<Update>>,
}

impl Task {
    fn check(&self, dictations: &AtomicU64) -> Result<(), String> {
        if self.retry_of.is_some_and(|n| n != dictations.load(Ordering::Acquire)) {
            return Err(INTERRUPTED.into());
        }
        if self.abandoned.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        Ok(())
    }

    /// Which of `candidates` the recording is in. What it reads of the recording is left in `taken`.
    fn identify(
        &self,
        engine: &mut Engine,
        dictations: &AtomicU64,
        candidates: &[String],
        taken: &mut Vec<f32>,
    ) -> Result<Chosen, String> {
        let last = self.speech.likely();
        let Some(detector) = engine.detector() else {
            return Ok(Chosen { language: last.into(), undetected: true });
        };
        let seconds = |samples: usize| samples as f32 / tinyasr::SAMPLE_RATE as f32;
        let (mut looks, mut heard) = (auto::Looks::default(), 0);
        let found = |language| Chosen { language, undetected: false };
        for samples in &self.audio {
            self.check(dictations)?;
            taken.extend(samples);
            // A retry has the whole recording, and looks once at all of it. Otherwise every fifth of a second.
            if self.retry_of.is_some() || seconds(taken.len() - heard) < 0.2 {
                continue;
            }
            heard = taken.len();
            let speech = detector.speech(taken).unwrap_or_default();
            let (amount, long) = (seconds(speech.len()), seconds(taken.len()) >= auto::AUDIO_LIMIT);
            if looks.due(amount) || long {
                let guess = guess(detector, &speech, candidates);
                if let Some(language) = auto::judge(guess.as_ref(), amount, long, last) {
                    return Ok(found(language));
                }
            }
        }
        self.check(dictations)?;
        let speech = detector.speech(taken).unwrap_or_default();
        let guess = guess(detector, &speech, candidates);
        let language = auto::judge(guess.as_ref(), seconds(speech.len()), true, last);
        Ok(found(language.unwrap_or_else(|| last.into())))
    }

    fn recognize(&self, engine: &mut Engine, dictations: &AtomicU64) -> Result<String, String> {
        self.check(dictations)?;
        // What was recorded while the language was being found.
        let mut taken = Vec::new();
        let chosen = match &self.speech {
            Speech::One(lang) => Chosen { language: lang.clone(), undetected: false },
            Speech::Auto(candidates) => self.identify(engine, dictations, candidates, &mut taken)?,
        };
        let lang = self.chosen.get_or_init(|| chosen).language.as_str();
        let audio = taken.chunks(1600).map(<[f32]>::to_vec).chain(self.audio.iter());
        if let Some(updates) = &self.updates {
            let mut live = engine.live(lang, &self.words)?;
            for samples in audio {
                self.check(dictations)?;
                let events = live.session.push(&samples);
                if live.apply(events) {
                    let _ = updates.send(live.heard.clone());
                }
            }
            self.check(dictations)?;
            return Ok(live.finish());
        }
        let mut job = engine.job(lang, &self.words)?;
        for samples in audio {
            self.check(dictations)?;
            job.push(&samples);
        }
        self.check(dictations)?;
        Ok(job.finish())
    }
}

/// Handles one request after another. After a panic the state is made anew; whatever the panicking request held is
/// dropped, which tells its sender that it failed.
fn serve<S, R>(requests: Receiver<R>, fresh: impl Fn() -> S, handle: impl Fn(&mut S, R)) {
    let mut state = fresh();
    for request in requests {
        if catch_unwind(AssertUnwindSafe(|| handle(&mut state, request))).is_err() {
            state = fresh();
        }
    }
}

impl Recognizer {
    pub fn new(dirs: Dirs, report: impl Fn(&str, bool) + Send + Sync + 'static) -> Self {
        let report: Report = Arc::new(report);
        let (requests, received) = mpsc::channel();
        let dictations = Arc::new(AtomicU64::new(0));
        let started = dictations.clone();
        std::thread::spawn(move || {
            serve(
                received,
                || Engine::new(dirs.clone(), report.clone()),
                |engine, request| match request {
                    // A failure shows up again, with its message, at the next dictation.
                    Request::Warm(lang, detector) => {
                        drop(engine.load(&lang));
                        if detector {
                            engine.detector();
                        }
                    }
                    Request::Listen(task) => {
                        let text = task.recognize(engine, &started);
                        let _ = task.reply.send(text);
                    }
                },
            );
        });
        Self { requests, dictations }
    }

    /// Loads the model, and the detector for auto-detect, so that the first dictation doesn't wait for them.
    pub fn warm(&self, speech: &Speech) {
        let _ = self.requests.send(Request::Warm(speech.likely().into(), matches!(speech, Speech::Auto(_))));
    }

    /// Starts a dictation, which gives up any retry. Returns at once: audio waits until the model is ready.
    pub fn listen(&self, speech: Speech, words: Vec<Word>) -> Listening {
        self.dictations.fetch_add(1, Ordering::AcqRel);
        let (updates, heard) = mpsc::channel();
        let mut listening = self.start(speech, words, None, Some(updates));
        listening.updates = Some(heard);
        listening
    }

    /// Recognizes a saved recording, unless a dictation starts first.
    pub fn transcribe(&self, speech: Speech, words: Vec<Word>, samples: &[f32]) -> Listening {
        let mut listening = self.start(speech, words, Some(self.dictations.load(Ordering::Acquire)), None);
        samples.chunks(1600).for_each(|chunk| listening.push(chunk.to_vec()));
        listening.finish();
        listening
    }

    fn start(
        &self,
        speech: Speech,
        words: Vec<Word>,
        retry_of: Option<u64>,
        updates: Option<Sender<Update>>,
    ) -> Listening {
        let (audio, received) = mpsc::channel();
        let (reply, text) = mpsc::channel();
        let abandoned = Arc::new(AtomicBool::new(false));
        let chosen = Arc::new(OnceLock::new());
        let task = Task {
            speech,
            chosen: chosen.clone(),
            words,
            audio: received,
            abandoned: abandoned.clone(),
            retry_of,
            reply,
            updates,
        };
        let _ = self.requests.send(Request::Listen(task));
        Listening { audio: Some(audio), abandoned, text, updates: None, chosen }
    }
}

/// One recognition. Dropping it gives it up.
pub struct Listening {
    audio: Option<Sender<Vec<f32>>>,
    abandoned: Arc<AtomicBool>,
    text: Receiver<Result<String, String>>,
    updates: Option<Receiver<Update>>,
    chosen: Arc<OnceLock<Chosen>>,
}

impl Listening {
    /// The language, once it is known: at the latest when the first words or the text are there.
    pub fn chosen(&self) -> Option<&Chosen> {
        self.chosen.get()
    }

    pub fn push(&self, samples: Vec<f32>) {
        if let Some(audio) = &self.audio {
            let _ = audio.send(samples);
        }
    }

    /// What has been heard since the last call: each update has all the words so far. Only for a dictation.
    pub fn updates(&self) -> impl Iterator<Item = Update> {
        self.updates.iter().flat_map(|u| u.try_iter())
    }

    /// No more audio is coming.
    pub fn finish(&mut self) {
        self.audio = None;
    }

    /// The text, waiting up to `wait` for it. Before [`Self::finish`], only an error can be ready.
    pub fn text(&self, wait: Duration) -> Option<Result<String, String>> {
        match self.text.recv_timeout(wait) {
            Ok(text) => Some(text),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(Err(FAILED.into())),
        }
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.abandoned.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_covers_the_default_language() {
        assert!(packs().iter().any(|p| p.file == "en-ru-uk.tzf.gz" && p.langs.contains(&"en".into())));
        assert!(packs().iter().all(|p| p.sha256.len() == 64 && p.bytes > 1_000_000));
    }

    #[test]
    fn a_language_in_two_models_uses_the_one_that_is_here_else_the_smaller() {
        assert_eq!(pack_for("bn", |_| false).unwrap().file, "bn.tzf.gz");
        assert_eq!(pack_for("bn", |p| p.file.starts_with("gu-")).unwrap().file, "gu-bn-pa-si-or-as.tzf.gz");
        assert!(pack_for("xx", |_| true).is_none());
    }

    #[test]
    fn a_full_disk_is_said_in_plain_words() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert!(write_error(full).contains("space on your disk"));
        assert!(!write_error(std::io::Error::other("os error 5")).contains("os error"));
    }

    #[test]
    fn a_damaged_model_on_disk_is_reported() {
        let dir = folder("broken");
        fs::write(dir.join("en-ru-uk.tzf.gz"), b"not a model").unwrap();
        let vad = "silero_vad.onnx.gz";
        fs::copy(bundled().bundled.join(vad), dir.join(vad)).unwrap();
        let reports = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = reports.clone();
        let report: Report =
            Arc::new(move |file: &str, damaged| seen.lock().unwrap().push((file.to_string(), damaged)));
        let mut engine = Engine::new(Dirs { bundled: dir.clone(), downloaded: dir }, report);
        assert!(engine.load("en").unwrap_err().contains("damaged"));
        assert_eq!(*reports.lock().unwrap(), [("en-ru-uk.tzf.gz".to_string(), true)]);
    }

    /// SHA-256 of "model".
    const SHA: &str = "9372c470eeadd5ecd9c3c74c2b3cb633f8e2f2fad799250a0f70d652b6b825e4";

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("voiceflow-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn files(dir: &Path) -> usize {
        fs::read_dir(dir).unwrap().count()
    }

    #[test]
    fn a_damaged_download_is_thrown_away() {
        let dir = folder("damaged");
        let dest = dir.join("a.tzf.gz");
        assert!(save_checked(&b"wrong"[..], &dest, SHA, |_| {}).unwrap_err().contains("damaged"));
        assert_eq!(files(&dir), 0);
        save_checked(&b"model"[..], &dest, SHA, |_| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"model");
        assert_eq!(files(&dir), 1);
    }

    #[test]
    fn two_downloads_of_one_model_do_not_mix() {
        let dir = folder("twice");
        let dest = dir.join("a.tzf.gz");
        let mut again = false;
        // The second one runs while the first is half way.
        save_checked(&b"model"[..], &dest, SHA, |_| {
            if !std::mem::replace(&mut again, true) {
                save_checked(&b"model"[..], &dest, SHA, |_| {}).unwrap();
            }
        })
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"model");
        assert_eq!(files(&dir), 1);
    }

    fn bundled() -> Dirs {
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
        Dirs { downloaded: bundled.clone(), bundled }
    }

    fn one(lang: &str) -> Speech {
        Speech::One(lang.into())
    }

    fn result(listening: &Listening) -> Result<String, String> {
        listening.text(Duration::from_secs(60)).expect("an answer")
    }

    #[test]
    fn a_dictation_starts_while_the_model_is_still_loading() {
        let recognizer = Recognizer::new(bundled(), |_, _| {});
        recognizer.warm(&one("en"));
        let started = std::time::Instant::now();
        let mut listening = recognizer.listen(one("en"), vec![]);
        listening.push(vec![0.0; 16_000]);
        assert!(started.elapsed() < Duration::from_millis(100));
        listening.finish();
        assert_eq!(result(&listening), Ok(String::new()));
    }

    #[test]
    fn a_dictation_interrupts_a_retry() {
        let recognizer = Recognizer::new(bundled(), |_, _| {});
        recognizer.warm(&one("en")); // keeps the thread busy, so the retry has not ended yet
        let retry = recognizer.transcribe(one("en"), vec![], &[0.0; 16_000]);
        let mut dictation = recognizer.listen(one("en"), vec![]);
        dictation.finish();
        assert!(result(&retry).unwrap_err().contains("started dictating"));
        assert_eq!(result(&dictation), Ok(String::new()));
    }

    /// Needs recordings, as `bench` does: words arrive before the audio ends.
    #[test]
    #[ignore]
    fn words_are_reported_before_the_recording_ends() {
        let folder = std::env::var("VOICEFLOW_BENCH").unwrap();
        let audio = crate::audio::read_wav(&Path::new(&folder).join("long.wav")).unwrap();
        let recognizer = Recognizer::new(bundled(), |_, _| {});
        let mut listening = recognizer.listen(one("en"), vec![]);
        audio[..audio.len() / 2].chunks(1600).for_each(|c| listening.push(c.to_vec()));
        std::thread::sleep(Duration::from_secs(20));
        let early: Vec<Update> = listening.updates().collect();
        assert!(early.len() > 5 && !early.last().unwrap().committed.is_empty());
        audio[audio.len() / 2..].chunks(1600).for_each(|c| listening.push(c.to_vec()));
        listening.finish();
        let text = result(&listening).unwrap();
        assert!(text.starts_with("Yesterday") && text.ends_with("customers."), "{text}");
    }

    #[test]
    fn a_missing_model_is_reported_while_still_recording() {
        let empty = folder("missing");
        let recognizer = Recognizer::new(Dirs { bundled: empty.clone(), downloaded: empty }, |_, _| {});
        let listening = recognizer.listen(one("en"), vec![]);
        assert!(result(&listening).unwrap_err().contains("isn't downloaded"));
    }

    #[test]
    fn a_panic_does_not_stop_the_recognition_thread() {
        let (requests, received) = mpsc::channel::<(bool, Sender<u32>)>();
        let thread = std::thread::spawn(move || {
            serve(
                received,
                || 0,
                |handled, (fail, reply)| {
                    assert!(!fail, "a test panic");
                    *handled += 1;
                    reply.send(*handled).unwrap();
                },
            );
        });
        let ask = |fail| {
            let (reply, answer) = mpsc::channel();
            requests.send((fail, reply)).unwrap();
            answer.recv()
        };
        assert_eq!(ask(false), Ok(1));
        assert!(ask(true).is_err()); // the sender learns that it failed
        assert_eq!(ask(false), Ok(1)); // on fresh state
        drop(requests);
        thread.join().unwrap();
    }

    fn auto(codes: &[&str]) -> Speech {
        Speech::Auto(codes.iter().map(|c| c.to_string()).collect())
    }

    #[test]
    fn the_detector_knows_every_language_the_models_have() {
        let mut engine = Engine::new(bundled(), Arc::new(|_, _| {}));
        let known = engine.detector().expect("the bundled detector loads").languages().to_vec();
        for code in packs().iter().flat_map(|p| &p.langs) {
            let heard = known.iter().any(|k| auto::base(k).eq_ignore_ascii_case(auto::base(code)));
            assert!(heard, "{code}");
        }
    }

    #[test]
    fn with_no_speech_auto_detect_keeps_the_language_used_last() {
        let recognizer = Recognizer::new(bundled(), |_, _| {});
        let mut listening = recognizer.listen(auto(&["ru", "en"]), vec![]);
        listening.push(vec![0.0; 16_000]);
        listening.finish();
        assert_eq!(result(&listening), Ok(String::new()));
        assert_eq!(listening.chosen(), Some(&Chosen { language: "ru".into(), undetected: false }));
    }

    #[test]
    fn a_missing_or_damaged_detector_falls_back_to_the_language_used_last() {
        for (name, damaged) in [("no-detector", false), ("bad-detector", true)] {
            let dir = folder(name);
            for file in ["en-ru-uk.tzf.gz", VAD] {
                fs::copy(bundled().bundled.join(file), dir.join(file)).unwrap();
            }
            if damaged {
                fs::write(dir.join(DETECTOR), b"not a model").unwrap();
            }
            let recognizer = Recognizer::new(Dirs { bundled: dir.clone(), downloaded: dir }, |_, _| {});
            let mut listening = recognizer.listen(auto(&["en", "ru"]), vec![]);
            listening.push(vec![0.0; 16_000]);
            listening.finish();
            assert_eq!(result(&listening), Ok(String::new()), "{name}");
            assert_eq!(listening.chosen(), Some(&Chosen { language: "en".into(), undetected: true }));
        }
    }

    /// Needs recordings, as `bench` does. Detection at several lengths, and how long the first words take when the
    /// audio arrives as fast as it is spoken. The recordings are English.
    #[test]
    #[ignore]
    fn bench_auto() {
        let folder = PathBuf::from(std::env::var("VOICEFLOW_BENCH").unwrap());
        let mut engine = Engine::new(bundled(), Arc::new(|_, _| {}));
        let t = Instant::now();
        let detector = engine.detector().unwrap();
        println!("detector load {:?}", t.elapsed());
        let sets: [&[&str]; 2] = [&["en", "ru", "uk"], &["en", "hi", "es", "fr", "de"]];
        let names = ["short", "filler", "numbers", "tech", "long"];
        for name in names {
            let audio = crate::audio::read_wav(&folder.join(format!("{name}.wav"))).unwrap();
            for secs in [1.0, 1.5, 2.0, 3.0f32] {
                let audio = &audio[..((secs * 16_000.0) as usize).min(audio.len())];
                for set in sets {
                    let candidates: Vec<String> = set.iter().map(|c| c.to_string()).collect();
                    let t = Instant::now();
                    let speech = detector.speech(audio).unwrap();
                    let g = guess(detector, &speech, &candidates).unwrap();
                    println!(
                        "{name} {secs}s {set:?}: {} p {:.2} share {:.3}, speech {:.1}s, {:?}",
                        g.language,
                        g.p,
                        g.share,
                        speech.len() as f32 / 16_000.0,
                        t.elapsed()
                    );
                }
            }
        }

        let recognizer = Recognizer::new(bundled(), |_, _| {});
        recognizer.warm(&auto(sets[1]));
        std::thread::sleep(Duration::from_secs(3));
        for name in names {
            let audio = crate::audio::read_wav(&folder.join(format!("{name}.wav"))).unwrap();
            for speech in [one("en"), auto(sets[1])] {
                let mut listening = recognizer.listen(speech.clone(), vec![]);
                let start = Instant::now();
                let (mut chosen, mut first) = (None, None);
                for (i, chunk) in audio.chunks(1600).enumerate() {
                    listening.push(chunk.to_vec());
                    let next = Duration::from_millis(100 * (i as u64 + 1));
                    while start.elapsed() < next {
                        std::thread::sleep(Duration::from_millis(5));
                        chosen = chosen.or_else(|| listening.chosen().map(|c| (c.language.clone(), start.elapsed())));
                        if listening.updates().any(|u| !u.committed.is_empty() || !u.open.is_empty()) {
                            first = first.or(Some(start.elapsed()));
                        }
                    }
                }
                listening.finish();
                let text = result(&listening).unwrap();
                let how = if matches!(speech, Speech::Auto(_)) { "auto " } else { "fixed" };
                println!("{name} {how}: chosen {chosen:?}, first words {first:?} | {text}");
            }
        }
    }

    /// Needs recordings: VOICEFLOW_BENCH=<folder of 16 kHz WAV files> cargo test --release -- --ignored --nocapture
    #[test]
    #[ignore]
    fn bench() {
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("resources");
        let mut engine = Engine::new(Dirs { downloaded: bundled.clone(), bundled }, Arc::new(|_, _| {}));
        let t = std::time::Instant::now();
        engine.load("en").unwrap();
        println!("load {:?}", t.elapsed());
        let word = |w: &str| Word { word: w.into(), ..Default::default() };
        for words in [vec![], vec![word("Priyanka Raghunathan")]] {
            for file in fs::read_dir(std::env::var("VOICEFLOW_BENCH").unwrap()).unwrap() {
                let path = file.unwrap().path();
                if path.extension().is_none_or(|e| e != "wav") {
                    continue;
                }
                let audio = crate::audio::read_wav(&path).unwrap();
                let mut job = engine.job("en", &words).unwrap();
                let t = std::time::Instant::now();
                audio.chunks(1600).for_each(|c| job.push(c));
                let during = t.elapsed();
                let t = std::time::Instant::now();
                let text = job.finish();
                let secs = audio.len() as f32 / 16000.0;
                println!(
                    "{:?} {secs:.1}s: {during:?} while speaking, {:?} after | {text}",
                    path.file_stem().unwrap(),
                    t.elapsed()
                );
                assert!(!text.is_empty());
            }
        }
    }
}
