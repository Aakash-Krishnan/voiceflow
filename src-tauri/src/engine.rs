//! Speech recognition. The rest of the app only uses [`Recognizer`], so another engine can replace tinyasr.
use crate::{
    auto,
    live::{self, Piece, Update},
    plus::{self, Stretches, Timed},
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
use tinyasr::{Event, Files, Models, Options, Session, Transcription, Vad, VadState, lid};

const VAD: &str = "silero_vad.onnx.gz";
const DETECTOR: &str = "tinylid.bin.gz";

#[derive(Clone, Serialize, Deserialize)]
pub struct Pack {
    pub file: String,
    pub name: String,
    pub langs: Vec<String>,
    pub bytes: u64,
    pub sha256: String,
    /// Where to download it from, if not from tinyasr's repository.
    #[serde(default, skip_serializing)]
    pub url: Option<String>,
}

impl Pack {
    /// English Plus, which another engine runs.
    pub fn is_plus(&self) -> bool {
        self.langs.iter().any(|l| l == plus::CODE)
    }
}

#[derive(Deserialize)]
struct Catalog {
    revision: String,
    packs: Vec<Pack>,
}

static CATALOG: LazyLock<Catalog> =
    LazyLock::new(|| serde_json::from_str(include_str!("../catalog.json")).expect("catalog.json is valid"));

/// Those this computer can run.
static PACKS: LazyLock<Vec<Pack>> = LazyLock::new(|| offered(&CATALOG.packs, plus::supported()));

fn offered(packs: &[Pack], plus: bool) -> Vec<Pack> {
    packs.iter().filter(|p| plus || !p.is_plus()).cloned().collect()
}

pub fn packs() -> &'static [Pack] {
    &PACKS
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

    /// Removes what is left of downloads that quitting cut off. Only before any download can start.
    pub fn remove_partial(&self) {
        let Ok(files) = fs::read_dir(&self.downloaded) else { return };
        for path in files.flatten().map(|f| f.path()) {
            if path.extension().is_some_and(|e| e == "part")
                && let Err(e) = fs::remove_file(path)
            {
                crate::log::warn("leftover download", &e.to_string());
            }
        }
    }

    pub fn download(&self, pack: &Pack, progress: impl FnMut(u64)) -> Result<(), String> {
        fs::create_dir_all(&self.downloaded).map_err(|e| e.to_string())?;
        let url = pack.url.clone().unwrap_or_else(|| {
            format!("https://raw.githubusercontent.com/dkaraush/tinyasr/{}/models/{}", CATALOG.revision, pack.file)
        });
        // 20 minutes, and longer for a big file: as long as it takes at 100 kB a second.
        let body = Duration::from_secs((pack.bytes / 100_000).max(20 * 60));
        // Without limits a stalled connection would keep the model "downloading" for ever.
        let request = ureq::get(&url)
            .config()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .timeout_recv_body(Some(body))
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
    // Read bit by bit: a model can be half a gigabyte.
    let mut hash = Sha256::new();
    let read = File::open(path).and_then(|mut file| std::io::copy(&mut file, &mut hash));
    read.is_ok() && hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() != sha256
}

fn gunzip(path: &Path) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let file = File::open(path).map_err(|e| e.to_string())?;
    GzDecoder::new(file).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

/// Told which model file turned out to be damaged, or sound after all.
type Report = Arc<dyn Fn(&str, bool) + Send + Sync>;

/// Loads English Plus for its thread.
fn load_plus(dirs: &Dirs, report: &Report) -> Result<Box<dyn plus::Hears>, String> {
    let pack = packs().iter().find(|p| p.is_plus()).ok_or("This computer's processor can't run it")?;
    let path = dirs.find(&pack.file).ok_or("Its model isn't downloaded")?;
    load_checked(pack, path, report, |path| plus::open(path, plus_threads()))
}

/// Loads a downloaded model with `open`, and says whether its file turned out to be damaged.
fn load_checked<T>(
    pack: &Pack,
    path: PathBuf,
    report: &Report,
    open: impl FnOnce(&Path) -> Result<T, String>,
) -> Result<T, String> {
    // A file cut short is not given to the loader at all.
    let whole = fs::metadata(&path).is_ok_and(|m| m.len() == pack.bytes);
    let loaded = if whole { open(&path) } else { Err("Its model is damaged".into()) };
    match &loaded {
        Ok(_) => report(&pack.file, false),
        Err(_) if !whole => report(&pack.file, true),
        // Hashing half a gigabyte takes long, and a dictation is waiting to hear that it can't have the model.
        Err(_) => {
            let (report, file, sha256) = (report.clone(), pack.file.clone(), pack.sha256.clone());
            std::thread::spawn(move || {
                if altered(&path, &sha256) {
                    report(&file, true);
                }
            });
        }
    }
    loaded
}

/// Whether anyone is speaking in `audio`, at whatever level the microphone is.
fn speaking(vad: &Vad, audio: &[f32]) -> bool {
    let peak = audio.iter().fold(0f32, |peak, s| peak.max(s.abs()));
    if peak < 1e-4 {
        return false;
    }
    let gain = (0.5 / peak).max(1.0);
    let mut state = VadState::new();
    let loud = audio.as_chunks::<512>().0.iter().map(|c| c.iter().map(|s| s * gain).collect::<Vec<f32>>());
    loud.filter(|chunk| vad.chunk(&mut state, chunk) > 0.5).nth(2).is_some()
}

pub struct Engine {
    dirs: Dirs,
    loaded: Option<(String, Models)>,
    /// Tells languages apart, for auto-detect. Loaded when first wanted, then kept (about 30 MB of memory).
    detector: Option<lid::Model>,
    /// Finds speech, for English Plus.
    vad: Option<Arc<Vad>>,
    report: Report,
}

impl Engine {
    pub fn new(dirs: Dirs, report: Report) -> Self {
        Self { dirs, loaded: None, detector: None, vad: None, report }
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

    fn vad(&mut self) -> Option<Arc<Vad>> {
        if self.vad.is_none() {
            let bytes = gunzip(&self.dirs.find(VAD)?).ok()?;
            let vad = catch_unwind(AssertUnwindSafe(|| Vad::from_onnx(&bytes).ok())).ok()??;
            self.vad = Some(Arc::new(vad));
        }
        self.vad.clone()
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

/// For tinyasr. Half the processors, leaving the rest to what the user is doing.
fn threads() -> usize {
    half(processors(), 4)
}

/// For English Plus, which is slower and gains from more: its words are typed that much sooner.
fn plus_threads() -> usize {
    half(processors(), 6)
}

fn processors() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

fn half(processors: usize, most: usize) -> usize {
    (processors / 2).clamp(1, most)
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

fn timed(words: Vec<tinyasr::Word>) -> impl Iterator<Item = Timed> {
    words.into_iter().map(|w| Timed { piece: Piece { text: w.text, join: w.join }, start: w.start, end: w.end })
}

/// Passes tinyasr's news on to English Plus.
fn tell(stretches: &mut Stretches, events: Vec<Event>) {
    for event in events {
        match event {
            Event::Commit(words) => stretches.commit(timed(words).collect()),
            Event::Replace(words) => stretches.replace(timed(words).collect()),
            Event::Partial { open, tail } => stretches.open(timed(open).chain(timed(tail)).collect()),
            Event::Eou { .. } => {}
        }
    }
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
    /// Holds English Plus.
    writer: plus::Writer,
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

    fn may_be_plus(&self) -> bool {
        match self {
            Speech::One(lang) => lang == plus::CODE,
            Speech::Auto(candidates) => candidates.iter().any(|c| c == plus::CODE),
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
    writer: plus::Writer,
    /// Set if English Plus was to be used and plain English was.
    fell_back: Arc<AtomicBool>,
    /// Words are typed while the user speaks: English Plus then writes as it goes.
    typing: bool,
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
        if lang == plus::CODE {
            return self.recognize_plus(engine, dictations, audio);
        }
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
        self.whole(engine, dictations, lang, audio)
    }

    /// Recognizes audio whose words are wanted only at the end.
    fn whole(
        &self,
        engine: &mut Engine,
        dictations: &AtomicU64,
        lang: &str,
        audio: impl Iterator<Item = Vec<f32>>,
    ) -> Result<String, String> {
        let mut job = engine.job(lang, &self.words)?;
        for samples in audio {
            self.check(dictations)?;
            job.push(&samples);
        }
        self.check(dictations)?;
        Ok(job.finish())
    }

    /// English with the big model, and tinyasr alone if that can't be used.
    fn recognize_plus(
        &self,
        engine: &mut Engine,
        dictations: &AtomicU64,
        audio: impl Iterator<Item = Vec<f32>>,
    ) -> Result<String, String> {
        let lang = plus::written(plus::CODE);
        let vad = engine.vad();
        let speech = move |audio: &[f32]| vad.as_ref().is_none_or(|vad| speaking(vad, audio));
        let mut stretches = Stretches::new(&self.writer, &speech);
        // Waits for the big model's last words, but not past a cancel.
        let wait = |stretches: &mut Stretches| {
            stretches.end();
            while stretches.waiting() {
                self.check(dictations)?;
                std::thread::sleep(Duration::from_millis(5));
                stretches.advance();
            }
            self.check(dictations)
        };
        let Some(updates) = &self.updates else {
            // A retry: the whole recording is there.
            let recording: Vec<f32> = audio.flatten().collect();
            stretches.hear(&recording);
            wait(&mut stretches)?;
            if stretches.failed() {
                self.fell_back.store(true, Ordering::Release);
                return self.whole(engine, dictations, lang, recording.chunks(1600).map(<[f32]>::to_vec));
            }
            return Ok(live::join(&stretches.update().committed));
        };
        let mut live = engine.live(lang, &self.words)?;
        stretches.typing = self.typing;
        for samples in audio {
            self.check(dictations)?;
            stretches.hear(&samples);
            tell(&mut stretches, live.session.push(&samples));
            stretches.advance();
            if let Some(update) = stretches.news() {
                let _ = updates.send(update);
            }
        }
        self.check(dictations)?;
        // The rest of the audio goes to the big model first. Then tinyasr's last words, which take the place of any
        // that the big model doesn't come up with.
        stretches.end();
        tell(&mut stretches, live.session.finish());
        wait(&mut stretches)?;
        if stretches.failed() {
            self.fell_back.store(true, Ordering::Release);
        }
        Ok(live::join(&stretches.update().committed))
    }
}

/// Handles one request after another. After a panic the state is made anew; whatever the panicking request held is
/// dropped, which tells its sender that it failed.
fn serve<S, R>(requests: Receiver<R>, fresh: impl Fn() -> S, handle: impl Fn(&mut S, R)) {
    let mut state = fresh();
    for request in requests {
        if !crate::log::survive("speech recognition", || handle(&mut state, request)) {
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
        let writer = {
            let (dirs, report) = (dirs.clone(), report.clone());
            plus::Writer::new(move || load_plus(&dirs, &report), plus::IDLE)
        };
        std::thread::spawn(move || {
            serve(
                received,
                || Engine::new(dirs.clone(), report.clone()),
                |engine, request| match request {
                    // A failure shows up again, with its message, at the next dictation.
                    Request::Warm(lang, detector) => {
                        drop(engine.load(plus::written(&lang)));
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
        Self { requests, writer, dictations }
    }

    /// Loads the model, and the detector for auto-detect, so that the first dictation doesn't wait for them.
    pub fn warm(&self, speech: &Speech) {
        // Its memory is given back when another language is chosen.
        if speech.likely() == plus::CODE {
            drop(self.writer.load());
        } else if !speech.may_be_plus() {
            drop(self.writer.unload());
        }
        let _ = self.requests.send(Request::Warm(speech.likely().into(), matches!(speech, Speech::Auto(_))));
    }

    /// Lets go of English Plus and its file, waiting a little for a stretch being written.
    pub fn free_plus(&self) {
        let _ = self.writer.unload().recv_timeout(Duration::from_secs(10));
    }

    /// Starts a dictation, which gives up any retry. Returns at once: audio waits until the model is ready. `typing`:
    /// words are typed while the user speaks.
    pub fn listen(&self, speech: Speech, words: Vec<Word>, typing: bool) -> Listening {
        self.dictations.fetch_add(1, Ordering::AcqRel);
        let (updates, heard) = mpsc::channel();
        let mut listening = self.start(speech, words, None, Some(updates), typing);
        listening.updates = Some(heard);
        listening
    }

    /// Recognizes a saved recording, unless a dictation starts first.
    pub fn transcribe(&self, speech: Speech, words: Vec<Word>, samples: &[f32]) -> Listening {
        let mut listening = self.start(speech, words, Some(self.dictations.load(Ordering::Acquire)), None, false);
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
        typing: bool,
    ) -> Listening {
        let (audio, received) = mpsc::channel();
        let (reply, text) = mpsc::channel();
        let abandoned = Arc::new(AtomicBool::new(false));
        let chosen = Arc::new(OnceLock::new());
        let fell_back = Arc::new(AtomicBool::new(false));
        let task = Task {
            speech,
            chosen: chosen.clone(),
            words,
            audio: received,
            abandoned: abandoned.clone(),
            retry_of,
            reply,
            updates,
            writer: self.writer.clone(),
            fell_back: fell_back.clone(),
            typing,
        };
        let _ = self.requests.send(Request::Listen(task));
        Listening { audio: Some(audio), abandoned, text, updates: None, chosen, fell_back }
    }
}

/// One recognition. Dropping it gives it up.
pub struct Listening {
    audio: Option<Sender<Vec<f32>>>,
    abandoned: Arc<AtomicBool>,
    text: Receiver<Result<String, String>>,
    updates: Option<Receiver<Update>>,
    chosen: Arc<OnceLock<Chosen>>,
    fell_back: Arc<AtomicBool>,
}

impl Listening {
    /// English Plus couldn't be used, and plain English was. Known when the text is.
    pub fn fell_back(&self) -> bool {
        self.fell_back.load(Ordering::Acquire)
    }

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
    fn english_plus_gets_half_the_processors_up_to_six_and_tinyasr_up_to_four() {
        assert_eq!([1, 4, 8, 12, 32].map(|n| half(n, 6)), [1, 2, 4, 6, 6]);
        assert_eq!(half(32, 4), 4);
    }

    #[test]
    fn a_download_cut_off_by_quitting_is_removed_and_nothing_else() {
        let dir = folder("leftovers");
        for name in ["a.tzf.0.part", "b.3.part", "a.tzf.gz", "b.gguf"] {
            fs::write(dir.join(name), b"x").unwrap();
        }
        let dirs = Dirs { bundled: dir.clone(), downloaded: dir.clone() };
        dirs.remove_partial();
        assert_eq!(files(&dir), 2);
        assert!(dir.join("a.tzf.gz").is_file() && dir.join("b.gguf").is_file());
        // before the first download there is no folder
        Dirs { bundled: dir.clone(), downloaded: dir.join("none") }.remove_partial();
    }

    #[test]
    fn a_full_disk_is_said_in_plain_words() {
        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert!(write_error(full).contains("space on your disk"));
        assert!(!write_error(std::io::Error::other("os error 5")).contains("os error"));
    }

    #[test]
    fn a_model_damaged_inside_is_refused_before_its_file_has_been_hashed() {
        let path = folder("inside").join("model.gguf");
        fs::write(&path, b"wrong").unwrap();
        let pack = CATALOG.packs.iter().find(|p| p.is_plus()).unwrap();
        let pack = Pack { bytes: 5, sha256: SHA.into(), ..pack.clone() };
        let (told, reports) = mpsc::channel();
        let report: Report = Arc::new(move |_: &str, damaged| {
            told.send((damaged, std::thread::current().id())).unwrap();
        });
        let loaded = load_checked(&pack, path, &report, |_| Err::<(), _>("can't".into()));
        assert_eq!(loaded, Err("can't".into()));
        let (damaged, thread) = reports.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(damaged && thread != std::thread::current().id());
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
        let mut listening = recognizer.listen(one("en"), vec![], true);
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
        let mut dictation = recognizer.listen(one("en"), vec![], true);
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
        let mut listening = recognizer.listen(one("en"), vec![], true);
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
        let listening = recognizer.listen(one("en"), vec![], true);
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

    #[test]
    fn english_plus_is_left_out_where_the_processor_cannot_run_it() {
        assert!(offered(&CATALOG.packs, true).iter().any(Pack::is_plus));
        let without = offered(&CATALOG.packs, false);
        assert!(!without.iter().any(Pack::is_plus));
        assert_eq!(without.len() + 1, CATALOG.packs.len());
    }

    #[test]
    fn english_plus_is_pinned_to_one_version_and_downloaded_from_there() {
        let pack = CATALOG.packs.iter().find(|p| p.is_plus()).unwrap();
        let url = pack.url.as_deref().unwrap();
        assert!(url.contains("/resolve/e964315c3683c5c767418452ccce0819f455ac11/"), "{url}");
        assert_eq!(pack.bytes, 527_797_280);
        assert_eq!(pack_for("en", |_| true).unwrap().file, "en-ru-uk.tzf.gz");
    }

    #[test]
    fn without_english_plus_a_dictation_in_it_still_gives_text() {
        let pack = CATALOG.packs.iter().find(|p| p.is_plus()).unwrap();
        for (name, damaged) in [("no-plus", false), ("cut-short-plus", true)] {
            let dir = folder(name);
            for file in ["en-ru-uk.tzf.gz", VAD] {
                fs::copy(bundled().bundled.join(file), dir.join(file)).unwrap();
            }
            if damaged {
                fs::write(dir.join(&pack.file), b"GGUF, but only its beginning").unwrap();
            }
            let reports = Arc::new(std::sync::Mutex::new(Vec::new()));
            let seen = reports.clone();
            let recognizer = Recognizer::new(Dirs { bundled: dir.clone(), downloaded: dir }, move |file, damaged| {
                seen.lock().unwrap().push((file.to_string(), damaged));
            });
            let mut dictation = recognizer.listen(one(plus::CODE), vec![], true);
            dictation.push(vec![0.0; 16_000]);
            dictation.finish();
            assert_eq!(result(&dictation), Ok(String::new()), "{name}");
            assert!(dictation.fell_back(), "{name}");
            let retry = recognizer.transcribe(one(plus::CODE), vec![], &[0.0; 16_000]);
            assert_eq!(result(&retry), Ok(String::new()), "{name}");
            if plus::supported() {
                assert_eq!(reports.lock().unwrap().contains(&(pack.file.clone(), true)), damaged, "{name}");
            }
        }
        // plain English doesn't ask for it
        let recognizer = Recognizer::new(bundled(), |_, _| {});
        let mut dictation = recognizer.listen(one("en"), vec![], true);
        dictation.finish();
        assert_eq!(result(&dictation), Ok(String::new()));
        assert!(!dictation.fell_back());
    }

    #[test]
    fn speech_is_found_at_any_level_and_not_in_silence() {
        let vad = Engine::new(bundled(), Arc::new(|_, _| {})).vad().expect("the bundled detector of speech loads");
        assert!(!speaking(&vad, &[0.0; 32_000]));
        let mut seed = 1u32;
        let noise: Vec<f32> = (0..32_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                ((seed >> 16) as f32 / 32_768.0 - 1.0) * 0.002
            })
            .collect();
        assert!(!speaking(&vad, &noise));
    }

    /// Seconds of processor time this program has used.
    fn processor_seconds() -> f64 {
        #[cfg(windows)]
        {
            use windows::Win32::{Foundation::FILETIME, System::Threading};
            let mut times = [FILETIME::default(); 4];
            let [created, exited, kernel, user] = &mut times;
            // SAFETY: the pseudo handle needs no closing, and each time has room to be written to.
            let read =
                unsafe { Threading::GetProcessTimes(Threading::GetCurrentProcess(), created, exited, kernel, user) };
            let seconds = |t: &FILETIME| (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 / 1e7;
            read.map_or(0.0, |()| seconds(kernel) + seconds(user))
        }
        #[cfg(not(windows))]
        {
            0.0
        }
    }

    /// The recordings in `folder` whose speech fills about `seconds`, one after another with a pause between, and
    /// where each one's speech ends.
    fn joined(folder: &Path, seconds: f32) -> (Vec<f32>, Vec<f32>) {
        let mut files: Vec<PathBuf> = fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()).collect();
        files.retain(|p| p.extension().is_some_and(|e| e == "wav"));
        files.sort();
        let (mut audio, mut ends) = (Vec::new(), Vec::new());
        for file in files.iter().cycle() {
            let clip = crate::audio::read_wav(file).unwrap();
            let loud = |s: &f32| s.abs() > 0.005;
            let (Some(from), Some(to)) = (clip.iter().position(loud), clip.iter().rposition(loud)) else { continue };
            if !audio.is_empty() {
                // stop at whichever end of a recording is nearer to the length asked for
                if (audio.len() + (to - from) / 2) as f32 / 16_000.0 > seconds {
                    break;
                }
                audio.extend([0.0; 11_200]);
            }
            audio.extend_from_slice(&clip[from..=to]);
            ends.push(audio.len() as f32 / 16_000.0);
        }
        (audio, ends)
    }

    /// Runs the real model: VOICEFLOW_PLUS_MODEL=<its file> VOICEFLOW_BENCH=<folder of 16 kHz WAV files of speech>
    /// cargo test english_plus_with_the_real_model -- --ignored --nocapture
    #[test]
    #[ignore]
    fn english_plus_with_the_real_model() {
        let model = PathBuf::from(std::env::var("VOICEFLOW_PLUS_MODEL").expect("VOICEFLOW_PLUS_MODEL"));
        let folder = PathBuf::from(std::env::var("VOICEFLOW_BENCH").expect("VOICEFLOW_BENCH"));
        // VOICEFLOW_PLUS_SHORTEST and VOICEFLOW_PLUS_QUIET, in seconds, try other lengths of stretches than 9 and 5.
        let seconds = |name: &str, usual: f32| std::env::var(name).map_or(usual, |v| v.parse().expect("seconds"));
        let tried = (seconds("VOICEFLOW_PLUS_SHORTEST", 9.0), seconds("VOICEFLOW_PLUS_QUIET", 5.0));
        println!("stretches of at least {} s, or after {} s of quiet", tried.0, tried.1);
        let samples = |s: f32| (s * 16_000.0) as usize;
        if std::env::vars().any(|(k, _)| k == "VOICEFLOW_PLUS_SHORTEST" || k == "VOICEFLOW_PLUS_QUIET") {
            plus::TRIED.set((samples(tried.0), samples(tried.1))).unwrap();
        }
        let pack = packs().iter().find(|p| p.is_plus()).expect("this processor can run it");
        let dir = folder_for_real_model(&model, &pack.file);
        let recognizer = Recognizer::new(Dirs { bundled: dir.clone(), downloaded: dir }, |file, damaged| {
            assert!(!damaged, "{file}");
        });
        recognizer.warm(&one(plus::CODE));
        std::thread::sleep(Duration::from_secs(3));

        // The word times of the whole recording, to measure from.
        let mut judge = plus::open(&model, plus_threads()).unwrap();
        let options = crate::text::Options { cleanup: true, smart_format: true, press_enter: false };
        let (mut delays, mut typed_in_all, mut differing) = (Vec::new(), 0, 0);
        for wanted in [5.0, 10.0, 30.0, 90.0] {
            let (audio, ends) = joined(&folder, wanted);
            let seconds = audio.len() as f32 / 16_000.0;
            println!("\n== {seconds:.1} s of audio, sentences of the recordings end at {ends:.1?}");
            let spoken = judge.hear(&audio, &Default::default()).unwrap();
            let (start, used) = (Instant::now(), processor_seconds());
            let mut listening = recognizer.listen(one(plus::CODE), vec![], true);
            let mut typing = crate::live::Live::new("en", options, vec![], vec![]);
            // What is typed, and when each of its words was.
            let (mut typed, mut times) = (String::new(), Vec::new());
            let mut news = |listening: &Listening, typed: &mut String, times: &mut Vec<f32>| {
                for update in listening.updates() {
                    assert!(update.open.is_empty(), "tinyasr's words must not be typed");
                    let more = typing.update(&update);
                    if !more.is_empty() {
                        typed.push_str(&more);
                        let now = start.elapsed().as_secs_f32();
                        println!("  at {now:5.1} s: {}", more.trim());
                        times.resize(typed.split_whitespace().count(), now);
                    }
                }
            };
            for (i, chunk) in audio.chunks(1600).enumerate() {
                listening.push(chunk.to_vec());
                let next = Duration::from_micros(62_500 * (i as u64 * 1600 + chunk.len() as u64) / 1000);
                while start.elapsed() < next {
                    std::thread::sleep(Duration::from_millis(5));
                    news(&listening, &mut typed, &mut times);
                }
            }
            let stopped = Instant::now();
            listening.finish();
            let text = result(&listening).unwrap();
            let after = stopped.elapsed();
            news(&listening, &mut typed, &mut times);
            let busy = processor_seconds() - used;
            let spent = start.elapsed().as_secs_f64();
            assert!(!listening.fell_back() && !text.is_empty());
            let while_speaking = times.len();
            typed.push_str(&typing.finish(&text));
            times.resize(typed.split_whitespace().count(), start.elapsed().as_secs_f32());
            let last = crate::text::process(&text, "en", options, &[], &[]);

            let keys = |text: &str| text.split_whitespace().map(word_key).collect::<Vec<_>>();
            let had = keys(&typed);
            let kept = matching(&had, &keys(&last)).len();
            let heard: Vec<String> = spoken.iter().map(|w| word_key(&w.text)).collect();
            let late: Vec<f32> =
                matching(&had, &heard).into_iter().map(|(i, j)| times[i] - spoken[j].end as f32 / 16_000.0).collect();
            println!("  words typed while speaking: {while_speaking} of {}", had.len());
            println!("  delay of a word, median and slowest tenth: {}", spread(&late));
            println!("  typed words that are not in the final text: {} of {}", had.len() - kept, had.len());
            println!("  from the end of speech to the final text: {after:?}");
            let cores = busy / spent;
            println!("  processor: {busy:.1} s over {spent:.1} s, {cores:.2} cores busy on average");
            println!("  typed: {typed:?}");
            println!("  final: {last:?}");
            delays.extend(late);
            typed_in_all += had.len();
            differing += had.len() - kept;
        }
        println!("\nin all: delay, median and slowest tenth: {}", spread(&delays));
        let share = 100.0 * differing as f32 / typed_in_all as f32;
        println!("in all: {differing} of {typed_in_all} typed words are not in the final text ({share:.1}%)");

        // Whether tinyasr keeps up while the big model never rests.
        let (audio, _) = joined(&folder, 30.0);
        let mut engine = Engine::new(bundled(), Arc::new(|_, _| {}));
        engine.load("en").unwrap();
        for busy in [None, Some(2), Some(threads()), Some(plus_threads())] {
            let stop = Arc::new(AtomicBool::new(false));
            let other = busy.map(|big| {
                let (stop, audio, model) = (stop.clone(), audio.clone(), model.clone());
                std::thread::spawn(move || {
                    let mut model = plus::open(&model, big).unwrap();
                    while !stop.load(Ordering::Acquire) {
                        model.hear(&audio[..160_000.min(audio.len())], &Default::default()).unwrap();
                    }
                })
            });
            let mut live = engine.live("en", &[]).unwrap();
            let start = Instant::now();
            let (mut working, mut longest) = (Duration::ZERO, Duration::ZERO);
            for (i, chunk) in audio.chunks(1600).enumerate() {
                std::thread::sleep(Duration::from_millis(100 * i as u64).saturating_sub(start.elapsed()));
                let t = Instant::now();
                live.session.push(chunk);
                working += t.elapsed();
                longest = longest.max(t.elapsed());
            }
            let seconds = audio.len() as f64 / 16_000.0;
            println!(
                "\ntinyasr, with the big model busy on {busy:?} threads: {:.3} x real time, longest piece {longest:?}",
                working.as_secs_f64() / seconds
            );
            stop.store(true, Ordering::Release);
            if let Some(other) = other {
                other.join().unwrap();
            }
        }
    }

    fn word_key(word: &str) -> String {
        word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
    }

    /// Which words of `a` and `b` are the same ones: as many as can be matched in order.
    fn matching(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
        let mut most = vec![vec![0u32; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                most[i][j] = if a[i] == b[j] { most[i + 1][j + 1] + 1 } else { most[i + 1][j].max(most[i][j + 1]) };
            }
        }
        let (mut i, mut j, mut out) = (0, 0, Vec::new());
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                out.push((i, j));
                (i, j) = (i + 1, j + 1);
            } else if most[i + 1][j] >= most[i][j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
        out
    }

    fn spread(seconds: &[f32]) -> String {
        let mut sorted = seconds.to_vec();
        sorted.sort_by(f32::total_cmp);
        let at = |share: usize| sorted.get(sorted.len().saturating_sub(1) * share / 10).copied().unwrap_or(0.0);
        format!("{:.1} s and {:.1} s", at(5), at(9))
    }

    fn folder_for_real_model(model: &Path, name: &str) -> PathBuf {
        let dir = folder("real-plus");
        for file in ["en-ru-uk.tzf.gz", VAD] {
            fs::copy(bundled().bundled.join(file), dir.join(file)).unwrap();
        }
        if fs::hard_link(model, dir.join(name)).is_err() {
            fs::copy(model, dir.join(name)).unwrap();
        }
        dir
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
        let mut listening = recognizer.listen(auto(&["ru", "en"]), vec![], true);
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
            let mut listening = recognizer.listen(auto(&["en", "ru"]), vec![], true);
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
                let mut listening = recognizer.listen(speech.clone(), vec![], true);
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
