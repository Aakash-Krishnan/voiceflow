//! "English Plus": a bigger, more accurate English model, run beside tinyasr on a thread of its own.
//!
//! The recording is written a stretch at a time. A stretch ends in the middle of a pause: after a sentence once there
//! are enough seconds, after some quiet, or before the model's limit. While text is typed as the user speaks, the model
//! also goes over the growing stretch again and again, and the words two such passes in a row agree on are given out
//! at once. So is a word of one pass that tinyasr heard the same, unless it is among the last.
//!
//! Only the big model's words are ever typed or saved. tinyasr's words are shown for the audio it hasn't got to, and
//! take over if it fails, so that no dictation is lost.
//!
//! Nothing else may use transcribe.cpp.
use crate::live::{Piece, Update};
use std::{
    collections::VecDeque,
    path::Path,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    time::{Duration, Instant},
};
use transcribe_cpp::{CancelToken, Model, RunOptions, SessionOptions, TimestampKind};

/// The language code English Plus is chosen by.
pub const CODE: &str = "en-plus";
/// The model's memory is given back after this long without work.
pub const IDLE: Duration = Duration::from_secs(10 * 60);

const RATE: usize = tinyasr::SAMPLE_RATE as usize;
/// Shorter stretches wait for more sentences: the model does better with more to go on, above all when the speaker
/// pauses often.
const SHORTEST: usize = RATE * 9;
/// But a user who has stopped is not kept waiting: this long after a sentence, with nothing more heard, what there is
/// goes, however short.
const QUIET_AFTER: usize = RATE * 5;
/// The longest stretch. The model takes 30 s at once.
const LONGEST: usize = RATE * 30;
/// The model refuses less than this.
const LEAST: usize = 320;
/// How far after a sentence's last word the pause is looked for.
const PAUSE: usize = RATE;
/// Energy is compared between pieces this long (20 ms).
const FRAME: usize = RATE / 50;
/// A pass over the growing stretch waits for this much new audio, with speech in it.
const EVERY: usize = RATE * 7 / 10;
/// A shorter stretch is not gone over yet: the model guesses.
const FIRST: usize = RATE;
/// A stretch is cut after a sentence the passes agree on once this many words follow it.
const AFTER: usize = 3;
/// tinyasr heard the same word as the big model if its middle is less than this from the big model's. Nearer than the
/// next word would be, and further than the two recognizers' times usually differ.
const SURE_WITHIN: usize = RATE * 4 / 10;
/// But the last words of a pass are never given out on tinyasr's word alone: the model is still hearing them, and with
/// only the very last one held back a wrong word slipped through.
const HELD_BACK: usize = 2;
/// A final pass is given up after this long without an answer, and longer for a long stretch: four times as long as
/// its audio. An ordinary computer needs a fraction of it.
const PATIENCE: Duration = Duration::from_secs(30);

fn limit(patience: Duration, samples: usize) -> Duration {
    patience.max(patience.mul_f32(samples as f32 / RATE as f32 * 4.0 / PATIENCE.as_secs_f32()))
}
/// Spoken formatting commands. The big model often writes something else for them, such as "Gillette pawn", so where
/// tinyasr heard one, its words are taken.
const COMMANDS: [[&str; 2]; 3] = [["bullet", "point"], ["new", "line"], ["new", "paragraph"]];

/// Other values for [`SHORTEST`] and [`QUIET_AFTER`], in samples, for the test that compares them.
#[cfg(test)]
pub static TRIED: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();

fn limits() -> (usize, usize) {
    #[cfg(test)]
    if let Some(&tried) = TRIED.get() {
        return tried;
    }
    (SHORTEST, QUIET_AFTER)
}

/// The language a dictation in `code` is written in: everything that depends on English goes by this.
pub fn written(code: &str) -> &str {
    if code == CODE { "en" } else { code }
}

/// Whether the processor can run the model. It is compiled for these instructions, and crashes without them.
pub fn supported() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::is_x86_feature_detected as has;
        enough([has!("avx2"), has!("fma"), has!("f16c"), has!("bmi2")])
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        true
    }
}

/// AVX2, FMA, F16C and BMI2: all of them.
#[cfg(any(target_arch = "x86_64", test))]
fn enough(features: [bool; 4]) -> bool {
    features.iter().all(|&has| has)
}

/// A word the model wrote, with its punctuation, and where in the audio it is, in samples.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

/// Why a stretch has no final words.
#[derive(Debug)]
pub enum Trouble {
    /// The model stopped before the end of this one, mostly because it kept repeating itself. What it had written.
    CutShort(Vec<Heard>),
    /// It can't be used.
    Broken(String),
}

impl From<String> for Trouble {
    fn from(error: String) -> Self {
        Self::Broken(error)
    }
}

/// A loaded model.
pub trait Hears {
    /// The words in `audio`, 16 kHz mono. Gives up when `cancel` is set.
    fn hear(&mut self, audio: &[f32], cancel: &CancelToken) -> Words;
}

struct Cohere(transcribe_cpp::Session);

impl Hears for Cohere {
    fn hear(&mut self, audio: &[f32], cancel: &CancelToken) -> Words {
        self.0.set_cancel_token(cancel);
        let options = RunOptions { language: Some("en".into()), timestamps: TimestampKind::Word, ..Default::default() };
        let words = |written: &transcribe_cpp::Transcript| {
            let at = |ms: i64| (ms.max(0) as usize * RATE / 1000).min(audio.len());
            let word =
                |w: &transcribe_cpp::Word| Heard { text: w.text.trim().into(), start: at(w.t0_ms), end: at(w.t1_ms) };
            every_word(&written.text, written.words.iter().map(word).collect(), audio.len())
        };
        use transcribe_cpp::Error::{OutputRepetition, OutputTruncated};
        match self.0.run(audio, &options) {
            Ok(written) => Ok(words(&written)),
            Err(e @ (OutputTruncated { .. } | OutputRepetition { .. })) => {
                Err(Trouble::CutShort(e.partial().map(words).unwrap_or_default()))
            }
            Err(e) => Err(Trouble::Broken(e.to_string())),
        }
    }
}

/// How far ahead a word of the text is looked for among the timed ones.
const AHEAD: usize = 4;

/// All of `text`, as words with times. The model's timed `words` leave out those it can't place in the audio, such as
/// "&", and can be missing altogether: each of those gets the time between its neighbours, or a share of the `length`.
fn every_word(text: &str, words: Vec<Heard>, length: usize) -> Vec<Heard> {
    let said: Vec<&str> = text.split_whitespace().collect();
    if said.is_empty() {
        return words.into_iter().filter(|w| !w.text.is_empty()).collect();
    }
    if words.is_empty() {
        let at = |i: usize| i * length / said.len();
        return said.iter().enumerate().map(|(i, &w)| Heard { text: w.into(), start: at(i), end: at(i + 1) }).collect();
    }
    let (mut next, mut end) = (0, 0);
    said.iter()
        .map(|&text| {
            let found = words[next..].iter().take(AHEAD).position(|w| w.text == text);
            let (start, stop) = match found {
                Some(at) => {
                    next += at + 1;
                    end = words[next - 1].end;
                    (words[next - 1].start, end)
                }
                // Several in a row share the time: `end` stays where the last timed word left it.
                None => (end, words.get(next).map_or(length, |w| w.start).max(end)),
            };
            Heard { text: text.into(), start, end: stop }
        })
        .collect()
}

/// A phrase of up to this many words that is said three times or more in a row is a model going round in circles.
const LOOP: usize = 12;

/// `words` with each such run said once.
fn without_loops(mut words: Vec<Heard>) -> Vec<Heard> {
    let same = |a: &[Heard], b: &[Heard]| a.iter().zip(b).all(|(a, b)| key(&a.text).eq(key(&b.text)));
    let mut i = 0;
    while i < words.len() {
        for n in 1..=LOOP {
            let mut times = 1;
            while i + (times + 1) * n <= words.len()
                && same(&words[i..i + n], &words[i + times * n..i + (times + 1) * n])
            {
                times += 1;
            }
            if times >= 3 {
                words.drain(i + n..i + times * n);
                break;
            }
        }
        i += 1;
    }
    words
}

/// Loads the model file.
pub fn open(path: &Path, threads: usize) -> Result<Box<dyn Hears>, String> {
    // It would write its progress to the console.
    transcribe_cpp::disable_logging();
    let model = Model::load(path).map_err(|e| e.to_string())?;
    let session = model.session_with(&SessionOptions { n_threads: threads as i32, ..Default::default() });
    Ok(Box::new(Cohere(session.map_err(|e| e.to_string())?)))
}

enum Job {
    Load(Sender<Result<(), String>>),
    Hear(Vec<f32>, CancelToken, Sender<Words>),
    /// Answers once the model is gone.
    Unload(Sender<()>),
}

pub type Words = Result<Vec<Heard>, Trouble>;

/// The thread that holds the big model and does one thing at a time, in the order asked.
#[derive(Clone)]
pub struct Writer(Sender<Job>);

impl Writer {
    /// `load` makes the model when it is first needed, and again after it has been given up.
    pub fn new(load: impl Fn() -> Result<Box<dyn Hears>, String> + Send + 'static, idle: Duration) -> Self {
        let (jobs, received) = mpsc::channel();
        std::thread::spawn(move || {
            let mut model: Option<Box<dyn Hears>> = None;
            loop {
                let job = match &model {
                    Some(_) => received.recv_timeout(idle),
                    None => received.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                let job = match job {
                    Ok(job) => job,
                    Err(RecvTimeoutError::Timeout) => {
                        model = None;
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                // A panic drops the job's sender, which tells the one waiting. The model is then made anew.
                if !crate::log::survive("english plus", || work(&mut model, &load, job)) {
                    model = None;
                }
            }
        });
        Self(jobs)
    }

    /// Loads the model ahead of the first stretch.
    pub fn load(&self) -> Receiver<Result<(), String>> {
        let (reply, answer) = mpsc::channel();
        let _ = self.0.send(Job::Load(reply));
        answer
    }

    fn hear(&self, audio: Vec<f32>, cancel: CancelToken) -> Receiver<Words> {
        let (reply, answer) = mpsc::channel();
        let _ = self.0.send(Job::Hear(audio, cancel, reply));
        answer
    }

    /// Gives the memory back, and the file, which Windows won't delete while it is in use.
    pub fn unload(&self) -> Receiver<()> {
        let (reply, answer) = mpsc::channel();
        let _ = self.0.send(Job::Unload(reply));
        answer
    }
}

type Loaded = Option<Box<dyn Hears>>;

fn loaded<'a>(
    model: &'a mut Loaded,
    load: &impl Fn() -> Result<Box<dyn Hears>, String>,
) -> Result<&'a mut Box<dyn Hears>, String> {
    let made = match model.take() {
        Some(made) => made,
        None => load()?,
    };
    Ok(model.insert(made))
}

fn work(model: &mut Loaded, load: &impl Fn() -> Result<Box<dyn Hears>, String>, job: Job) {
    match job {
        Job::Load(reply) => {
            let _ = reply.send(loaded(model, load).map(|_| ()));
        }
        Job::Hear(audio, cancel, reply) => {
            let text = if cancel.is_cancelled() {
                Err(Trouble::Broken("Cancelled".into()))
            } else {
                loaded(model, load).map_err(Trouble::Broken).and_then(|m| m.hear(&audio, &cancel))
            };
            let _ = reply.send(text);
        }
        Job::Unload(reply) => {
            *model = None;
            let _ = reply.send(());
        }
    }
}

/// A word tinyasr heard, with when, in seconds from the start of the recording.
#[derive(Clone, Debug)]
pub struct Timed {
    pub piece: Piece,
    pub start: f32,
    pub end: f32,
}

fn sample(seconds: f32) -> usize {
    (seconds.max(0.0) * RATE as f32) as usize
}

fn middle(word: &Timed) -> usize {
    sample((word.start + word.end) / 2.0)
}

/// The middle of the longest quiet between `from` and `to`: where to cut without cutting a word.
fn quiet_middle(audio: &[f32], from: usize, to: usize) -> usize {
    let to = to.min(audio.len());
    let from = from.min(to);
    let energy: Vec<f32> =
        audio[from..to].as_chunks::<FRAME>().0.iter().map(|f| f.iter().map(|s| s * s).sum::<f32>()).collect();
    let floor = energy.iter().copied().fold(f32::MAX, f32::min);
    let peak = energy.iter().copied().fold(0.0, f32::max);
    // Relative to what is there, so that it works at any microphone level.
    let quiet = floor + (peak - floor) * 0.01;
    let (mut best, mut run) = ((0, 0), (0, 0));
    for (i, &e) in energy.iter().enumerate() {
        run = if e <= quiet { (if run.1 == 0 { i } else { run.0 }, run.1 + 1) } else { (0, 0) };
        if run.1 > best.1 {
            best = run;
        }
    }
    if best.1 == 0 { to } else { from + (best.0 * 2 + best.1) * FRAME / 2 }
}

/// Where to cut after a sentence whose last word ends at `end`, the next one beginning at `next`.
fn pause_after(audio: &[f32], end: usize, next: Option<usize>) -> usize {
    // The times are the recognizer's estimates: a little either side of them is looked at too.
    let from = end.saturating_sub(RATE / 10);
    let to = next.map_or(end + PAUSE, |n| n.max(end) + RATE / 20).min(end + PAUSE);
    quiet_middle(audio, from, to)
}

/// The words of the last pass over the growing stretch.
struct Pass {
    /// Placed in the recording.
    words: Vec<Heard>,
    /// How many of the first are given out: the pass before, or tinyasr, heard them too.
    agreed: usize,
    /// Up to which sample of the recording it went.
    upto: usize,
}

/// A pass being made.
struct Running {
    upto: usize,
    since: Instant,
    cancel: CancelToken,
    words: Receiver<Words>,
}

/// The final pass over a stretch that has ended.
struct Ending {
    /// Where the stretch begins: the times of its words count from there.
    start: usize,
    /// Where the stretch ends, in samples of the recording.
    end: usize,
    words: Receiver<Words>,
    /// What the last pass over it wrote: given out, and only shown, until the final words are there.
    agreed: Vec<Heard>,
    rest: Vec<Heard>,
}

/// How far apart the passes are: further on a computer that can't keep up.
struct Pace {
    gap: usize,
    slow: u32,
}

impl Default for Pace {
    fn default() -> Self {
        Self { gap: EVERY, slow: 0 }
    }
}

impl Pace {
    /// A pass over `audio` samples took this long. It is slow at twice the time it takes on an ordinary computer, if
    /// that is more than the usual gap. After three slow ones in a row, the gap is three times what the last one took,
    /// so that the model rests most of the time.
    fn took(&mut self, time: Duration, audio: usize) {
        let time = sample(time.as_secs_f32());
        if time > EVERY && time > audio / 4 {
            self.slow += 1;
        } else {
            *self = Self::default();
        }
        if self.slow >= 3 {
            self.gap = (time * 3).min(LONGEST / 3);
        }
    }
}

/// How many of the first words of a pass are to be given out: those the pass `before` wrote too, punctuation and all,
/// but never its last word, whose full stop is often false.
fn agreement(before: &[Heard], now: &[Heard]) -> usize {
    let same = before.iter().zip(now).take_while(|(a, b)| a.text == b.text).count();
    same.min(now.len().saturating_sub(1))
}

/// A word's letters and digits, in lower case: what two recognizers can agree on.
fn key(word: &str) -> impl Iterator<Item = char> {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase)
}

/// Whether tinyasr heard `word` too, at about the same time.
fn heard_too<'a>(word: &Heard, mut tinyasr: impl Iterator<Item = &'a Timed>) -> bool {
    let at = (word.start + word.end) / 2;
    key(&word.text).next().is_some()
        && tinyasr.any(|w| middle(w).abs_diff(at) < SURE_WITHIN && key(&w.piece.text).eq(key(&word.text)))
}

/// Where tinyasr heard one of [`COMMANDS`] and the big model has two words at the same times, they become the command,
/// with the big model's capital and punctuation. `from`: the sample of the recording where the words' times begin.
fn take_commands(words: &mut [Heard], from: usize, tinyasr: &[&Timed]) {
    for said in tinyasr.windows(2) {
        let is =
            |command: &&[&str; 2]| said.iter().zip(command.iter()).all(|(w, want)| key(&w.piece.text).eq(want.chars()));
        let Some(command) = COMMANDS.iter().find(is) else { continue };
        let near = |w: &Heard, t: &Timed| (from + (w.start + w.end) / 2).abs_diff(middle(t)) < SURE_WITHIN;
        let there = words.windows(2).enumerate().filter(|(_, w)| near(&w[0], said[0]) && near(&w[1], said[1]));
        // The nearest two, as the ones beside them can be near enough too: "a bullet point" must not become
        // "bullet point point".
        let apart = |w: &Heard, t: &Timed| (from + (w.start + w.end) / 2).abs_diff(middle(t));
        let Some((at, _)) = there.min_by_key(|(_, w)| apart(&w[0], said[0]) + apart(&w[1], said[1])) else { continue };
        for (word, want) in words[at..at + 2].iter_mut().zip(command) {
            let punctuation = &word.text[word.text.trim_end_matches(|c: char| !c.is_alphanumeric()).len()..];
            let mut text = want.to_string();
            if word.text.starts_with(char::is_uppercase) {
                text[..1].make_ascii_uppercase();
            }
            text.push_str(punctuation);
            word.text = text;
        }
    }
}

fn ends_sentence(word: &str) -> bool {
    word.ends_with(['.', '!', '?'])
}

fn pieces(words: &[Heard]) -> impl Iterator<Item = Piece> {
    words.iter().map(|w| Piece { text: w.text.clone(), join: false })
}

/// One recording on its way through the big model.
pub struct Stretches<'a> {
    writer: &'a Writer,
    /// Whether there is speech in some audio. The model makes sentences up over silence.
    speech: &'a dyn Fn(&[f32]) -> bool,
    /// For the final passes, which end with the dictation.
    cancel: CancelToken,
    loading: Option<Receiver<Result<(), String>>>,
    /// The audio of the growing stretch: from sample `sent` of the recording on.
    audio: Vec<f32>,
    sent: usize,
    /// What tinyasr has heard.
    committed: Vec<Timed>,
    open: Vec<Timed>,
    /// A sentence has ended at this time, and has not been cut after.
    ended: Option<f32>,
    /// [`SHORTEST`] and [`QUIET_AFTER`].
    shortest: usize,
    quiet_after: usize,
    /// Go over the growing stretch, for words to type while the user speaks.
    pub typing: bool,
    running: Option<Running>,
    last: Option<Pass>,
    pace: Pace,
    /// How much of `audio` the last pass was given, and how much has been looked at for speech since.
    passed: usize,
    looked: usize,
    /// There has been speech since the last pass.
    fresh: bool,
    /// Stretches that have ended and are being written.
    waiting: VecDeque<Ending>,
    written: Vec<Piece>,
    /// Up to which sample `written` goes.
    done: usize,
    failed: bool,
    /// [`PATIENCE`], and since when the first of `waiting` has been waited for.
    patience: Duration,
    since: Option<Instant>,
    /// There is something [`Self::news`] has not told.
    changed: bool,
}

impl<'a> Stretches<'a> {
    pub fn new(writer: &'a Writer, speech: &'a dyn Fn(&[f32]) -> bool) -> Self {
        let (shortest, quiet_after) = limits();
        Self {
            shortest,
            quiet_after,
            writer,
            speech,
            cancel: CancelToken::new(),
            loading: Some(writer.load()),
            audio: Vec::new(),
            sent: 0,
            committed: Vec::new(),
            open: Vec::new(),
            ended: None,
            typing: false,
            running: None,
            last: None,
            pace: Pace::default(),
            passed: 0,
            looked: 0,
            fresh: false,
            waiting: VecDeque::new(),
            written: Vec::new(),
            done: 0,
            failed: false,
            patience: PATIENCE,
            since: None,
            changed: false,
        }
    }

    pub fn hear(&mut self, samples: &[f32]) {
        if !self.failed {
            self.audio.extend_from_slice(samples);
        }
    }

    /// tinyasr's words became final.
    pub fn commit(&mut self, words: Vec<Timed>) {
        self.ended = words.last().map(|w| w.end).or(self.ended);
        self.committed.extend(words);
        self.changed = true;
    }

    /// tinyasr wrote all its final words anew.
    pub fn replace(&mut self, words: Vec<Timed>) {
        self.committed = words;
        self.changed = true;
    }

    /// tinyasr's words that may still change.
    pub fn open(&mut self, words: Vec<Timed>) {
        self.open = words;
        self.changed = true;
    }

    /// Whether the big model could not be used: tinyasr's words are then the ones that count.
    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Takes in what has been written and hands on what is ready.
    pub fn advance(&mut self) {
        self.collect();
        if !self.failed {
            self.cut_after_sentence();
        }
        // No sentence has ended for too long.
        while self.audio.len() > LONGEST {
            self.send(quiet_middle(&self.audio, LONGEST / 2, LONGEST));
        }
        self.go_over();
        self.collect();
    }

    /// Starts a pass over the growing stretch, if one is due. Never a second one, and none while a final pass is
    /// wanted: that one comes first.
    fn go_over(&mut self) {
        if !self.typing || self.failed || self.running.is_some() || !self.waiting.is_empty() {
            return;
        }
        if self.audio.len() >= self.looked + self.pace.gap {
            self.fresh |= (self.speech)(&self.audio[self.looked..]);
            self.looked = self.audio.len();
        }
        if !self.fresh || self.audio.len() < (self.passed + self.pace.gap).max(FIRST) {
            return;
        }
        let cancel = CancelToken::new();
        let words = self.writer.hear(self.audio.clone(), cancel.clone());
        (self.passed, self.looked, self.fresh) = (self.audio.len(), self.audio.len(), false);
        self.running = Some(Running { upto: self.sent + self.audio.len(), since: Instant::now(), cancel, words });
    }

    /// Cuts after the last sentence once the stretch is long enough, or nothing more has been said for a while. A
    /// shorter one waits, and the next sentence joins it.
    fn cut_after_sentence(&mut self) {
        let Some(ended) = self.ended else { return };
        let end = sample(ended).saturating_sub(self.sent);
        if end == 0 {
            self.ended = None;
            return;
        }
        let last = self.committed.iter().chain(&self.open).map(|w| w.end).fold(ended, f32::max);
        let quiet = self.sent + self.audio.len() >= sample(last) + self.quiet_after;
        if !quiet && end + PAUSE < self.shortest {
            return;
        }
        let next = self.open.first().map(|w| sample(w.start).saturating_sub(self.sent));
        let cut = pause_after(&self.audio, end, next);
        if quiet || cut >= self.shortest {
            self.ended = None;
            self.send(cut);
        }
    }

    /// Once the stretch is long enough, cuts it after the last sentence that two passes agree on and that some words
    /// follow. Its words are final as they are: no pass is made over it again.
    fn cut_where_agreed(&mut self) {
        let Some(pass) = &mut self.last else { return };
        if pass.upto < self.sent + self.shortest {
            return;
        }
        let end = (0..pass.agreed).rev().find(|&i| ends_sentence(&pass.words[i].text) && i + AFTER < pass.words.len());
        let Some(end) = end else { return };
        let at = |sample: usize| sample.saturating_sub(self.sent);
        let cut = pause_after(&self.audio, at(pass.words[end].end), Some(at(pass.words[end + 1].start)));
        self.written.extend(pieces(&pass.words[..=end]));
        pass.words.drain(..=end);
        pass.agreed -= end + 1;
        self.audio.drain(..cut);
        self.sent += cut;
        self.done = self.sent;
        self.passed = self.passed.saturating_sub(cut);
        self.looked = self.looked.saturating_sub(cut);
        // tinyasr's end of the same sentence, whose time may differ a little.
        if self.ended.is_some_and(|ended| sample(ended) <= self.sent + PAUSE) {
            self.ended = None;
        }
    }

    /// No more audio is coming: the rest is handed on.
    pub fn end(&mut self) {
        self.typing = false;
        self.advance();
        if !self.audio.is_empty() {
            self.send(self.audio.len());
        }
        self.collect();
    }

    /// Whether some audio is still to have its final words.
    pub fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// The first `n` samples of the growing stretch have ended: they get their final pass.
    fn send(&mut self, n: usize) {
        let mut n = n.min(self.audio.len());
        while n > LONGEST {
            let cut = quiet_middle(&self.audio, LONGEST / 2, LONGEST);
            self.send(cut);
            n -= cut.min(n);
        }
        if n == 0 {
            return;
        }
        // The final pass comes first: one still going over the growing stretch is given up.
        if let Some(running) = self.running.take() {
            running.cancel.cancel();
        }
        let stretch: Vec<f32> = self.audio.drain(..n).collect();
        let range = self.sent..self.sent + n;
        self.sent = range.end;
        (self.passed, self.looked, self.fresh) = (0, 0, false);
        let (mut agreed, mut rest) = (Vec::new(), Vec::new());
        if let Some(mut pass) = self.last.take() {
            rest = pass.words.split_off(pass.agreed);
            agreed = pass.words;
            agreed.retain(|w| (w.start + w.end) / 2 < range.end);
            rest.retain(|w| (w.start + w.end) / 2 < range.end);
        }
        let heard = !agreed.is_empty() || self.committed.iter().chain(&self.open).any(|w| range.contains(&middle(w)));
        let words = if stretch.len() >= LEAST && (heard || (self.speech)(&stretch)) {
            self.writer.hear(stretch, self.cancel.clone())
        } else {
            let (reply, answer) = mpsc::channel();
            let _ = reply.send(Ok(Vec::new()));
            answer
        };
        self.waiting.push_back(Ending { start: range.start, end: range.end, words, agreed, rest });
    }

    fn collect(&mut self) {
        if self.failed {
            return;
        }
        if let Some(loading) = &self.loading {
            match loading.try_recv() {
                Ok(Ok(())) => (self.loading, self.since) = (None, None),
                Ok(Err(error)) => return self.fail(&error),
                Err(TryRecvError::Disconnected) => return self.fail("it stopped"),
                Err(TryRecvError::Empty) => {}
            }
        }
        while let Some(ending) = self.waiting.front() {
            let length = ending.end - ending.start;
            match ending.words.try_recv() {
                Ok(Ok(words)) => self.take_final(words),
                Ok(Err(Trouble::CutShort(partial))) => {
                    crate::log::warn("english plus", "a stretch was cut short");
                    if !self.stand_in(partial) {
                        return self.fail("it was cut short, with nothing to take its place");
                    }
                }
                Ok(Err(Trouble::Broken(error))) => return self.fail(&error),
                Err(TryRecvError::Disconnected) => return self.fail("it stopped"),
                Err(TryRecvError::Empty) => {
                    if self.since.get_or_insert_with(Instant::now).elapsed() < limit(self.patience, length) {
                        break;
                    }
                    crate::log::warn("english plus", "a stretch took too long");
                    // It and any after it: they are waiting behind it.
                    self.cancel.cancel();
                    self.cancel = CancelToken::new();
                    while !self.waiting.is_empty() {
                        if !self.stand_in(Vec::new()) {
                            return self.fail("it took too long");
                        }
                    }
                }
            }
        }
        self.take_pass();
    }

    /// The first stretch that is waited for has its words.
    fn take_final(&mut self, mut words: Vec<Heard>) {
        let Some(ending) = self.waiting.pop_front() else { return };
        let tinyasr: Vec<&Timed> = self.committed.iter().chain(&self.open).collect();
        take_commands(&mut words, ending.start, &tinyasr);
        self.done = ending.end;
        self.written.extend(pieces(&words));
        self.changed = true;
        self.since = None;
    }

    /// The first stretch that is waited for gets no final words: what there is of them if that is about all of it, and
    /// otherwise tinyasr's. False if there is neither, as in a retry, which tinyasr doesn't listen to.
    fn stand_in(&mut self, partial: Vec<Heard>) -> bool {
        let Some(ending) = self.waiting.front() else { return true };
        if self.committed.is_empty() && self.open.is_empty() {
            return false;
        }
        let range = ending.start..ending.end;
        let tinyasr = self.committed.iter().chain(&self.open).filter(|w| range.contains(&middle(w)));
        let tinyasr: Vec<Piece> = tinyasr.map(|w| w.piece.clone()).collect();
        let partial = without_loops(partial);
        if !partial.is_empty() && partial.len() * 10 >= tinyasr.len() * 9 {
            self.take_final(partial);
        } else {
            self.waiting.pop_front();
            self.done = range.end;
            self.written.extend(tinyasr);
            self.changed = true;
            self.since = None;
        }
        true
    }

    fn take_pass(&mut self) {
        let Some(running) = &self.running else { return };
        let words = match running.words.try_recv() {
            Ok(words) => words,
            Err(TryRecvError::Disconnected) => return self.fail("it stopped"),
            Err(TryRecvError::Empty) => return,
        };
        let (upto, since) = (running.upto, running.since);
        self.running = None;
        self.pace.took(since.elapsed(), upto - self.sent);
        // A pass that came to nothing, such as on words repeating over noise, is not held against the model.
        let Ok(mut words) = words else { return };
        for word in &mut words {
            word.start += self.sent;
            word.end += self.sent;
        }
        take_commands(&mut words, 0, &self.committed.iter().chain(&self.open).collect::<Vec<_>>());
        let mut agreed = self.last.as_ref().map_or(0, |last| agreement(&last.words, &words));
        // Words don't have to wait for a second pass where tinyasr, which works on its own, heard the same.
        while agreed + HELD_BACK < words.len() && heard_too(&words[agreed], self.committed.iter().chain(&self.open)) {
            agreed += 1;
        }
        self.last = Some(Pass { words, agreed, upto });
        self.changed = true;
        self.cut_where_agreed();
    }

    /// For the rest of this recording, tinyasr's words count.
    fn fail(&mut self, error: &str) {
        crate::log::warn("english plus", error);
        self.failed = true;
        self.changed = true;
        self.cancel.cancel();
        if let Some(running) = self.running.take() {
            running.cancel.cancel();
        }
        self.loading = None;
        // What has been given out stays, and tinyasr carries on after it.
        let last = self.last.take().map(|mut pass| {
            pass.words.truncate(pass.agreed);
            pass.words
        });
        for words in self.waiting.drain(..).map(|e| e.agreed).chain(last) {
            self.done = words.last().map_or(self.done, |w| w.end);
            self.written.extend(pieces(&words));
        }
        self.audio = Vec::new();
    }

    /// [`Self::update`], if the words may have changed since this was last asked. Not more often: it copies them all.
    pub fn news(&mut self) -> Option<Update> {
        std::mem::take(&mut self.changed).then(|| self.update())
    }

    /// What the dictation is told: the big model's words, then tinyasr's for the audio after them.
    pub fn update(&self) -> Update {
        let mut update = Update { committed: self.written.clone(), ..Update::default() };
        let mut covered = self.done;
        let mut guessed = Vec::new();
        for ending in &self.waiting {
            update.committed.extend(pieces(&ending.agreed));
            guessed.extend(pieces(&ending.rest));
            covered = ending.agreed.iter().chain(&ending.rest).map(|w| w.end).fold(covered, usize::max);
        }
        if let Some(pass) = &self.last {
            update.committed.extend(pieces(&pass.words[..pass.agreed]));
            guessed.extend(pieces(&pass.words[pass.agreed..]));
            covered = covered.max(pass.upto);
        }
        let after = |words: &[Timed]| {
            words.iter().filter(|w| middle(w) >= covered).map(|w| w.piece.clone()).collect::<Vec<_>>()
        };
        if self.failed {
            update.committed.extend(after(&self.committed));
            update.open = after(&self.open);
        } else {
            update.shown = guessed;
            update.shown.extend(after(&self.committed));
            update.shown.extend(after(&self.open));
        }
        update
    }
}

impl Drop for Stretches<'_> {
    /// A cancelled dictation stops the model's work.
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(running) = &self.running {
            running.cancel.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    /// What a pretend model was given, how often it was loaded, and what it is to write.
    #[derive(Clone, Default)]
    struct Seen {
        stretches: Arc<Mutex<Vec<Vec<f32>>>>,
        loads: Arc<AtomicUsize>,
        script: Arc<Mutex<VecDeque<Vec<Heard>>>>,
    }

    /// Writes what its script says next, and without one "Big1.", "Big2.", and so on. A stretch with a sample of 9.0 in it fails, with 8.0 panics, with 7.0 waits
    /// until cancelled.
    struct Pretend(Seen);

    impl Hears for Pretend {
        fn hear(&mut self, audio: &[f32], cancel: &CancelToken) -> Words {
            let n = {
                let mut stretches = self.0.stretches.lock().unwrap();
                stretches.push(audio.to_vec());
                stretches.len()
            };
            match audio.iter().find(|&&s| s >= 7.0) {
                Some(9.0) => Err(Trouble::Broken("a test failure".into())),
                Some(8.5) => {
                    let partial = self.0.script.lock().unwrap().pop_front().unwrap_or_default();
                    Err(Trouble::CutShort(partial))
                }
                Some(8.0) => panic!("a test panic"),
                Some(_) => {
                    let end = Instant::now() + Duration::from_secs(5);
                    while !cancel.is_cancelled() && Instant::now() < end {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    Err(Trouble::Broken("aborted".into()))
                }
                _ => {
                    let scripted = self.0.script.lock().unwrap().pop_front();
                    Ok(scripted.unwrap_or_else(|| vec![Heard { text: format!("Big{n}."), start: 0, end: 1 }]))
                }
            }
        }
    }

    fn pretend(idle: Duration) -> (Writer, Seen) {
        let seen = Seen::default();
        let shared = seen.clone();
        let writer = Writer::new(
            move || {
                shared.loads.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Pretend(shared.clone())) as Box<dyn Hears>)
            },
            idle,
        );
        (writer, seen)
    }

    const ALWAYS: &dyn Fn(&[f32]) -> bool = &|_| true;

    fn word(text: &str, start: f32, end: f32) -> Timed {
        Timed { piece: Piece { text: text.into(), join: false }, start, end }
    }

    /// Cuts after stretches of 1.5 s, so that the recordings here can be short.
    fn short(writer: &Writer) -> Stretches<'_> {
        let mut stretches = Stretches::new(writer, ALWAYS);
        stretches.shortest = sample(1.5);
        stretches
    }

    fn lengths(seen: &Seen) -> Vec<usize> {
        seen.stretches.lock().unwrap().iter().map(Vec::len).collect()
    }

    fn settle(stretches: &mut Stretches) {
        let end = Instant::now() + Duration::from_secs(20);
        while stretches.waiting() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
            stretches.advance();
        }
        assert!(!stretches.waiting());
    }

    /// Speech (a loud, ever different signal) with silence over the given seconds.
    fn recording(seconds: f32, pauses: &[(f32, f32)]) -> Vec<f32> {
        (0..sample(seconds))
            .map(|i| {
                let at = i as f32 / RATE as f32;
                let silent = pauses.iter().any(|&(a, b)| at >= a && at < b);
                if silent { 0.0 } else { 0.3 + (i % 1013) as f32 * 1e-4 }
            })
            .collect()
    }

    fn all_of(seen: &Seen) -> Vec<f32> {
        seen.stretches.lock().unwrap().concat()
    }

    #[test]
    fn a_cut_falls_in_the_middle_of_the_pause() {
        let audio = recording(4.0, &[(2.0, 2.4)]);
        let cut = pause_after(&audio, sample(2.0), Some(sample(2.4)));
        assert!(cut.abs_diff(sample(2.2)) <= FRAME, "{cut}");
        // a pause longer than is looked at, with nothing after it yet
        let audio = recording(3.0, &[(2.0, 3.0)]);
        let cut = pause_after(&audio, sample(1.95), None);
        assert!(cut > sample(2.3) && cut < sample(2.7), "{cut}");
        // the same at a hundredth of the level
        let quiet: Vec<f32> = recording(4.0, &[(2.0, 2.4)]).iter().map(|s| s / 100.0).collect();
        assert!(pause_after(&quiet, sample(2.0), Some(sample(2.4))).abs_diff(sample(2.2)) <= FRAME);
    }

    #[test]
    fn every_sample_is_handed_on_once_and_in_order() {
        let (writer, seen) = pretend(IDLE);
        let mut stretches = short(&writer);
        let audio = recording(12.0, &[(3.0, 3.6), (7.0, 7.6)]);
        let chunks: Vec<&[f32]> = audio.chunks(1600).collect();
        for (i, chunk) in chunks.iter().enumerate() {
            stretches.hear(chunk);
            if i == 38 {
                stretches.commit(vec![word("one.", 2.5, 3.0)]);
            }
            if i == 80 {
                stretches.commit(vec![word("two.", 6.5, 7.0)]);
            }
            stretches.advance();
        }
        stretches.end();
        settle(&mut stretches);
        assert_eq!(all_of(&seen), audio);
        let lengths: Vec<usize> = seen.stretches.lock().unwrap().iter().map(Vec::len).collect();
        assert_eq!(lengths.len(), 3, "{lengths:?}");
        assert!(lengths[0].abs_diff(sample(3.3)) <= 2 * FRAME, "{lengths:?}");
        assert_eq!(live::join(&stretches.update().committed), "Big1. Big2. Big3.");
    }

    #[test]
    fn a_very_short_sentence_joins_the_next() {
        let (writer, seen) = pretend(IDLE);
        let mut stretches = short(&writer);
        let audio = recording(5.0, &[(0.8, 1.2), (3.0, 3.6)]);
        stretches.hear(&audio[..sample(1.3)]);
        stretches.commit(vec![word("Yes.", 0.2, 0.8)]);
        stretches.advance();
        assert!(!stretches.waiting());
        stretches.hear(&audio[sample(1.3)..]);
        stretches.commit(vec![word("Then.", 2.5, 3.0)]);
        stretches.end();
        settle(&mut stretches);
        assert_eq!(all_of(&seen), audio);
        assert!(seen.stretches.lock().unwrap()[0].len() > sample(3.0));
    }

    /// Feeds `audio` up to `seconds`, a tenth of a second at a time, from where it was left.
    fn feed(stretches: &mut Stretches, audio: &[f32], from: &mut usize, seconds: f32) {
        for chunk in audio[*from..sample(seconds)].chunks(1600) {
            stretches.hear(chunk);
            stretches.advance();
        }
        *from = sample(seconds);
    }

    #[test]
    fn sentences_are_gathered_until_there_are_nine_seconds() {
        let (writer, seen) = pretend(IDLE);
        let mut stretches = Stretches::new(&writer, ALWAYS);
        let audio = recording(14.0, &[(3.0, 3.6), (6.0, 6.6), (9.5, 10.1)]);
        let mut at = 0;
        for (heard, start, end) in [(3.3, 2.5, 3.0), (6.3, 5.5, 6.0)] {
            feed(&mut stretches, &audio, &mut at, heard);
            stretches.commit(vec![word("Some.", start, end)]);
            feed(&mut stretches, &audio, &mut at, heard + 0.5);
            stretches.open(vec![word("more", heard, heard + 0.5)]);
        }
        assert!(!stretches.waiting());
        feed(&mut stretches, &audio, &mut at, 8.0);
        stretches.open(vec![word("still", 7.0, 8.0)]);
        feed(&mut stretches, &audio, &mut at, 9.8);
        assert!(!stretches.waiting());
        stretches.commit(vec![word("Enough.", 9.0, 9.5)]);
        stretches.open(vec![]);
        feed(&mut stretches, &audio, &mut at, 10.2);
        settle(&mut stretches);
        let lengths = lengths(&seen);
        assert!(lengths.len() == 1 && lengths[0] > SHORTEST && lengths[0] < sample(10.1), "{lengths:?}");
    }

    #[test]
    fn a_speaker_who_stops_is_not_kept_waiting() {
        let (writer, seen) = pretend(IDLE);
        let mut stretches = Stretches::new(&writer, ALWAYS);
        let audio = recording(10.0, &[(1.0, 10.0)]);
        let mut at = 0;
        feed(&mut stretches, &audio, &mut at, 1.5);
        stretches.commit(vec![word("Okay.", 0.2, 1.0)]);
        feed(&mut stretches, &audio, &mut at, 5.9);
        assert!(!stretches.waiting());
        feed(&mut stretches, &audio, &mut at, 6.1);
        settle(&mut stretches);
        let lengths = lengths(&seen);
        assert!(lengths.len() == 1 && lengths[0] < sample(2.0), "{lengths:?}");
    }

    #[test]
    fn words_after_a_sentence_put_off_the_end_of_the_wait() {
        let (writer, _) = pretend(IDLE);
        let mut stretches = Stretches::new(&writer, ALWAYS);
        let audio = recording(10.0, &[(1.0, 2.0), (3.0, 10.0)]);
        let mut at = 0;
        feed(&mut stretches, &audio, &mut at, 1.5);
        stretches.commit(vec![word("Okay.", 0.2, 1.0)]);
        feed(&mut stretches, &audio, &mut at, 3.0);
        stretches.open(vec![word("then", 2.0, 3.0)]);
        feed(&mut stretches, &audio, &mut at, 7.9);
        assert!(!stretches.waiting());
        feed(&mut stretches, &audio, &mut at, 8.1);
        settle(&mut stretches);
        assert_eq!(live::join(&stretches.update().committed), "Big1.");
    }

    #[test]
    fn a_long_run_without_a_sentence_is_cut_at_the_quietest_point() {
        let (writer, seen) = pretend(IDLE);
        let mut stretches = Stretches::new(&writer, ALWAYS);
        let audio = recording(70.0, &[(22.0, 22.5), (47.0, 47.5)]);
        for chunk in audio.chunks(1600) {
            stretches.hear(chunk);
            stretches.advance();
        }
        stretches.end();
        settle(&mut stretches);
        assert_eq!(all_of(&seen), audio);
        let lengths: Vec<usize> = seen.stretches.lock().unwrap().iter().map(Vec::len).collect();
        assert!(lengths.iter().all(|&n| n <= LONGEST), "{lengths:?}");
        assert!(lengths[0].abs_diff(sample(22.25)) <= 2 * FRAME, "{lengths:?}");
        // and all at once, as for a retry
        seen.stretches.lock().unwrap().clear();
        let mut whole = Stretches::new(&writer, ALWAYS);
        whole.hear(&audio);
        whole.end();
        settle(&mut whole);
        assert_eq!(all_of(&seen), audio);
        assert!(seen.stretches.lock().unwrap().iter().all(|s| s.len() <= LONGEST));
    }

    #[test]
    fn silence_is_not_given_to_the_model() {
        let (writer, seen) = pretend(IDLE);
        let loud: &dyn Fn(&[f32]) -> bool = &|audio| audio.iter().any(|&s| s > 0.1);
        let mut stretches = Stretches::new(&writer, loud);
        stretches.hear(&[0.0; 32_000]);
        stretches.end();
        settle(&mut stretches);
        assert!(seen.stretches.lock().unwrap().is_empty());
        assert!(stretches.update().committed.is_empty() && !stretches.failed());
        // but what tinyasr heard words in goes, however quiet
        let mut stretches = Stretches::new(&writer, loud);
        stretches.hear(&[0.0; 32_000]);
        stretches.open(vec![word("quietly", 0.5, 1.0)]);
        stretches.end();
        settle(&mut stretches);
        assert_eq!(seen.stretches.lock().unwrap().len(), 1);
    }

    #[test]
    fn only_the_big_models_words_are_typed_and_tinyasrs_are_shown_until_then() {
        let (writer, _) = pretend(IDLE);
        let mut stretches = short(&writer);
        let audio = recording(6.0, &[(2.0, 2.6)]);
        stretches.hear(&audio);
        stretches.open(vec![word("tiny", 0.5, 1.0), word("words", 1.0, 1.9)]);
        let update = stretches.update();
        assert!(update.committed.is_empty() && update.open.is_empty());
        assert_eq!(live::join(&update.shown), "tiny words");
        stretches.commit(vec![word("Tiny", 0.5, 1.0), word("words.", 1.0, 2.0)]);
        stretches.open(vec![word("more", 2.6, 3.0)]);
        stretches.advance();
        settle(&mut stretches);
        let update = stretches.update();
        assert_eq!(live::join(&update.committed), "Big1.");
        assert!(update.open.is_empty());
        assert_eq!(live::join(&update.shown), "more");
        // told once, and again only when something changes
        assert!(stretches.news().is_some() && stretches.news().is_none());
        stretches.open(vec![word("most", 2.6, 3.0)]);
        assert!(stretches.news().is_some());
    }

    #[test]
    fn when_the_model_fails_tinyasrs_words_carry_on_where_it_stopped() {
        for broken in [9.0, 8.0] {
            let (writer, _) = pretend(IDLE);
            let mut stretches = short(&writer);
            let mut audio = recording(8.0, &[(2.0, 2.6), (5.0, 5.6)]);
            // in the second stretch
            audio[sample(4.0)] = broken;
            stretches.hear(&audio[..sample(3.0)]);
            stretches.commit(vec![word("one.", 0.5, 2.0)]);
            stretches.advance();
            settle(&mut stretches);
            stretches.hear(&audio[sample(3.0)..]);
            stretches.commit(vec![word("two.", 3.0, 5.0)]);
            stretches.open(vec![word("three", 6.0, 6.5)]);
            stretches.advance();
            settle(&mut stretches);
            assert!(stretches.failed(), "{broken}");
            let update = stretches.update();
            assert_eq!(live::join(&update.committed), "Big1. two.", "{broken}");
            assert_eq!(live::join(&update.open), "three");
            assert!(update.shown.is_empty());
            // the thread is still there, with a model made anew after a panic
            let mut next = Stretches::new(&writer, ALWAYS);
            next.hear(&recording(2.0, &[]));
            next.end();
            settle(&mut next);
            assert!(!next.failed());
        }
    }

    #[test]
    fn a_model_that_cannot_be_loaded_is_noticed_before_any_sentence() {
        let writer = Writer::new(|| Err("not there".into()), IDLE);
        let mut stretches = Stretches::new(&writer, ALWAYS);
        stretches.open(vec![word("hello", 0.0, 0.4)]);
        let end = Instant::now() + Duration::from_secs(5);
        while !stretches.failed() && Instant::now() < end {
            stretches.advance();
        }
        assert_eq!(live::join(&stretches.update().open), "hello");
    }

    #[test]
    fn cancelling_stops_the_models_work() {
        let (writer, _) = pretend(IDLE);
        let mut stretches = Stretches::new(&writer, ALWAYS);
        stretches.hear(&[7.0; 32_000]);
        stretches.end();
        let started = Instant::now();
        drop(stretches);
        writer.unload().recv_timeout(Duration::from_secs(4)).expect("the work stopped");
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn the_model_is_given_back_after_a_while_and_when_asked() {
        let (writer, seen) = pretend(Duration::from_millis(30));
        writer.load().recv().unwrap().unwrap();
        writer.load().recv().unwrap().unwrap();
        assert_eq!(seen.loads.load(Ordering::SeqCst), 1);
        std::thread::sleep(Duration::from_millis(200));
        writer.load().recv().unwrap().unwrap();
        assert_eq!(seen.loads.load(Ordering::SeqCst), 2);
        writer.unload().recv().unwrap();
        writer.load().recv().unwrap().unwrap();
        assert_eq!(seen.loads.load(Ordering::SeqCst), 3);
    }

    /// Words with where they are, in seconds: "one 0.0 0.5".
    fn heard(words: &[(&str, f32, f32)]) -> Vec<Heard> {
        words
            .iter()
            .map(|&(text, start, end)| Heard { text: text.into(), start: sample(start), end: sample(end) })
            .collect()
    }

    /// The words of `text`, half a second each.
    fn said(text: &str) -> Vec<Heard> {
        let words = text.split_whitespace().enumerate();
        words.map(|(i, w)| heard(&[(w, i as f32 * 0.5, i as f32 * 0.5 + 0.4)]).remove(0)).collect()
    }

    /// Typing while speaking, with this script for the model.
    fn typing<'a>(writer: &'a Writer, seen: &Seen, script: Vec<Vec<Heard>>) -> Stretches<'a> {
        *seen.script.lock().unwrap() = script.into();
        let mut stretches = Stretches::new(writer, ALWAYS);
        stretches.typing = true;
        stretches
    }

    /// Feeds speech until the model has been given `passes` stretches in all, and their words have been taken in. Waits
    /// while a pass is running: on a busy computer the audio would otherwise run far ahead of it.
    fn pass(stretches: &mut Stretches, seen: &Seen, audio: &[f32], from: &mut usize, passes: usize) {
        let end = Instant::now() + Duration::from_secs(20);
        while (seen.stretches.lock().unwrap().len() < passes || stretches.running.is_some()) && Instant::now() < end {
            if stretches.running.is_some() {
                std::thread::sleep(Duration::from_millis(1));
                stretches.collect();
                continue;
            }
            let to = (*from + 1600).min(audio.len());
            stretches.hear(&audio[*from..to]);
            *from = to;
            stretches.advance();
        }
        assert_eq!(seen.stretches.lock().unwrap().len(), passes);
    }

    fn given(stretches: &Stretches) -> (String, String) {
        let update = stretches.update();
        (live::join(&update.committed), live::join(&update.shown))
    }

    #[test]
    fn words_are_given_out_when_two_passes_in_a_row_agree_but_never_the_last() {
        let (writer, seen) = pretend(IDLE);
        let script = ["can we lean?", "can we paint it", "can we paint it today", "can we paint it today"];
        let mut stretches = typing(&writer, &seen, script.map(said).to_vec());
        let audio = recording(8.0, &[]);
        let mut at = 0;
        for (n, typed, shown) in [
            (1, "", "can we lean?"),
            // the full stop of "lean?" was false, and one pass is not enough
            (2, "can we", "paint it"),
            (3, "can we paint it", "today"),
            (4, "can we paint it", "today"),
        ] {
            pass(&mut stretches, &seen, &audio, &mut at, n);
            assert_eq!(given(&stretches), (typed.into(), shown.into()), "pass {n}");
        }
        // each pass went over all of the stretch, at least 0.7 s further than the one before
        let lengths = lengths(&seen);
        assert!(lengths[0] >= FIRST && lengths.windows(2).all(|w| w[1] >= w[0] + EVERY), "{lengths:?}");
    }

    #[test]
    fn a_word_whose_punctuation_is_not_settled_waits() {
        let (writer, seen) = pretend(IDLE);
        let script = ["So yes we can", "So, yes we can", "So, yes we can go"];
        let mut stretches = typing(&writer, &seen, script.map(said).to_vec());
        let audio = recording(8.0, &[]);
        let mut at = 0;
        pass(&mut stretches, &seen, &audio, &mut at, 2);
        assert_eq!(given(&stretches).0, "");
        pass(&mut stretches, &seen, &audio, &mut at, 3);
        assert_eq!(given(&stretches).0, "So, yes we can");
    }

    #[test]
    fn a_word_changed_after_it_was_typed_stays_typed_and_the_text_carries_on() {
        let (writer, seen) = pretend(IDLE);
        let script = [
            "We met at noon and",
            "We met at noon and then",
            "We met at nine and then left",
            "We met at nine and then left",
        ];
        let mut stretches = typing(&writer, &seen, script.map(said).to_vec());
        let options = crate::text::Options { cleanup: true, smart_format: true, press_enter: false };
        let mut live = live::Live::new("en", options, vec![], vec![]);
        let audio = recording(9.0, &[]);
        let (mut at, mut typed) = (0, String::new());
        for n in 1..=4 {
            pass(&mut stretches, &seen, &audio, &mut at, n);
            typed += &live.update(&stretches.update());
        }
        assert_eq!(typed, "We met at noon and then");
        *seen.script.lock().unwrap() = vec![said("We met at nine and then left early.")].into();
        stretches.end();
        settle(&mut stretches);
        let all = live::join(&stretches.update().committed);
        assert_eq!(all, "We met at nine and then left early.");
        typed += &live.finish(&all);
        assert_eq!(typed, "We met at noon and then left early.");
    }

    #[test]
    fn a_long_stretch_is_cut_where_the_passes_agree_on_a_sentence_and_nothing_is_lost() {
        let (writer, seen) = pretend(IDLE);
        let words = heard(&[
            ("One", 0.5, 1.0),
            ("two", 1.0, 1.5),
            ("three.", 1.5, 2.0),
            ("Four", 2.6, 3.0),
            ("five", 3.0, 3.5),
            ("six", 3.5, 4.0),
        ]);
        // short of 9 s nothing is cut, however well they agree
        let mut stretches = typing(&writer, &seen, vec![words.clone(); 40]);
        let audio = recording(12.0, &[(2.0, 2.6)]);
        let mut at = 0;
        pass(&mut stretches, &seen, &audio, &mut at, 2);
        assert_eq!((stretches.sent, given(&stretches).0.as_str()), (0, "One two three. Four five"));
        while stretches.sent == 0 {
            let n = seen.stretches.lock().unwrap().len();
            pass(&mut stretches, &seen, &audio, &mut at, n + 1);
        }
        let cut = stretches.sent;
        assert!(cut.abs_diff(sample(2.3)) <= 2 * FRAME, "{cut}");
        assert!(lengths(&seen).last().is_some_and(|&n| n >= SHORTEST));
        // final as the pass wrote them: no pass over the part cut off, and nothing given out is taken back
        assert!(!stretches.waiting());
        assert_eq!(live::join(&stretches.written), "One two three.");
        assert_eq!(given(&stretches), ("One two three. Four five".into(), "six".into()));
        // the next pass is over what follows the cut, and the final one gets all of that once
        let n = seen.stretches.lock().unwrap().len();
        pass(&mut stretches, &seen, &audio, &mut at, n + 1);
        let next = seen.stretches.lock().unwrap()[n].clone();
        assert_eq!(next, audio[cut..cut + next.len()]);
        stretches.hear(&audio[at..]);
        stretches.end();
        settle(&mut stretches);
        assert_eq!(seen.stretches.lock().unwrap().last().unwrap()[..], audio[cut..]);
    }

    #[test]
    fn a_final_pass_does_not_wait_for_one_over_the_growing_stretch() {
        let (writer, seen) = pretend(IDLE);
        let mut stretches = typing(&writer, &seen, vec![]);
        // 7.0 keeps the pretend model busy until it is told to give up
        stretches.hear(&[7.0; 20_000]);
        stretches.advance();
        assert!(stretches.running.is_some());
        // no second one is asked for meanwhile
        for _ in 0..5 {
            stretches.hear(&recording(1.0, &[]));
            stretches.advance();
        }
        let end = Instant::now() + Duration::from_secs(5);
        while seen.stretches.lock().unwrap().is_empty() && Instant::now() < end {}
        assert_eq!(seen.stretches.lock().unwrap().len(), 1);
        stretches.audio[..20_000].fill(0.5);
        let started = Instant::now();
        stretches.end();
        settle(&mut stretches);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(given(&stretches).0, "Big2.");
        assert!(!stretches.failed());
    }

    #[test]
    fn there_is_no_pass_over_silence_or_when_nothing_is_typed_while_speaking() {
        let (writer, seen) = pretend(IDLE);
        let loud: &dyn Fn(&[f32]) -> bool = &|audio| audio.iter().any(|&s| s > 0.1);
        let mut silent = Stretches::new(&writer, loud);
        silent.typing = true;
        let mut quiet = Stretches::new(&writer, ALWAYS);
        for (stretches, audio) in [(&mut silent, vec![0.0; sample(20.0)]), (&mut quiet, recording(20.0, &[]))] {
            for chunk in audio.chunks(1600) {
                stretches.hear(chunk);
                stretches.advance();
            }
        }
        assert!(silent.running.is_none() && quiet.running.is_none());
        assert!(seen.stretches.lock().unwrap().is_empty());
    }

    #[test]
    fn a_pass_without_new_speech_is_not_made() {
        let (writer, seen) = pretend(IDLE);
        let loud: &dyn Fn(&[f32]) -> bool = &|audio| audio.iter().any(|&s| s > 0.1);
        let mut stretches = Stretches::new(&writer, loud);
        stretches.typing = true;
        let audio = recording(8.0, &[(1.5, 8.0)]);
        for chunk in audio.chunks(1600) {
            stretches.hear(chunk);
            stretches.advance();
            while stretches.running.is_some() {
                stretches.collect();
            }
        }
        // one or two over the speech, none over the six seconds after it
        assert!((1..=2).contains(&seen.stretches.lock().unwrap().len()), "{:?}", lengths(&seen));
    }

    #[test]
    fn passes_are_further_apart_on_a_slow_computer() {
        let mut pace = Pace::default();
        let second = Duration::from_secs(1);
        // 1 s for 9 s of audio is ordinary, however often
        for _ in 0..10 {
            pace.took(second, sample(9.0));
        }
        assert_eq!(pace.gap, EVERY);
        pace.took(second * 3, sample(9.0));
        pace.took(second * 3, sample(9.0));
        assert_eq!(pace.gap, EVERY);
        pace.took(second * 3, sample(9.0));
        assert_eq!(pace.gap, sample(9.0));
        pace.took(second * 5, sample(12.0));
        assert_eq!(pace.gap, LONGEST / 3);
        pace.took(second, sample(12.0));
        assert_eq!(pace.gap, EVERY);
    }

    #[test]
    fn a_failure_keeps_what_was_typed_and_tinyasr_carries_on_after_it() {
        let (writer, seen) = pretend(IDLE);
        let words = said("alpha beta gamma");
        let mut stretches = typing(&writer, &seen, vec![words.clone(), words]);
        let mut audio = recording(6.0, &[]);
        audio[sample(4.0)] = 9.0;
        let mut at = 0;
        pass(&mut stretches, &seen, &audio, &mut at, 2);
        assert_eq!(given(&stretches).0, "alpha beta");
        stretches.open(vec![word("alpha", 0.0, 0.4), word("beta", 0.5, 0.9), word("delta", 1.0, 1.4)]);
        stretches.hear(&audio[at..]);
        stretches.end();
        settle(&mut stretches);
        assert!(stretches.failed());
        let update = stretches.update();
        assert_eq!(
            (live::join(&update.committed).as_str(), live::join(&update.open).as_str()),
            ("alpha beta", "delta")
        );
    }

    #[test]
    fn a_word_tinyasr_heard_too_is_given_out_after_one_pass_but_never_the_last_two() {
        let (writer, seen) = pretend(IDLE);
        let mut stretches = typing(&writer, &seen, vec![said("We met at noon today.")]);
        // case and punctuation don't matter, and every word is heard
        let tiny = ["we,", "met", "at", "noon", "today"];
        stretches.open(tiny.iter().enumerate().map(|(i, w)| word(w, i as f32 * 0.5, i as f32 * 0.5 + 0.4)).collect());
        let audio = recording(8.0, &[]);
        // all of what tinyasr heard is in the pass
        stretches.hear(&audio[..sample(3.0)]);
        let mut at = sample(3.0);
        pass(&mut stretches, &seen, &audio, &mut at, 1);
        assert_eq!(given(&stretches), ("We met at".into(), "noon today.".into()));
    }

    #[test]
    fn a_word_tinyasr_heard_differently_or_at_another_time_waits_for_a_second_pass() {
        for (second, typed) in [
            (word("meant", 0.5, 0.9), "We"),
            // the same word, half a second away
            (word("met", 1.0, 1.4), "We"),
            (word("Met!", 0.8, 1.2), "We met at"),
        ] {
            let (writer, seen) = pretend(IDLE);
            let mut stretches = typing(&writer, &seen, vec![said("We met at noon today.")]);
            stretches.commit(vec![word("We", 0.0, 0.4)]);
            stretches.open(vec![second, word("at", 1.0, 1.4), word("noon", 1.5, 1.9), word("today.", 2.0, 2.4)]);
            let audio = recording(8.0, &[]);
            let mut at = 0;
            pass(&mut stretches, &seen, &audio, &mut at, 1);
            assert_eq!(given(&stretches).0, typed);
        }
    }

    #[test]
    fn a_command_tinyasr_heard_is_taken_over_what_the_big_model_wrote_there() {
        let tiny = [word("bullet", 0.0, 0.4), word("point", 0.5, 0.9), word("milk", 1.0, 1.4)];
        let tiny: Vec<&Timed> = tiny.iter().collect();
        let texts = |words: &[Heard]| words.iter().map(|w| w.text.clone()).collect::<Vec<_>>().join(" ");
        let mut words = said("Gillette pawn. milk");
        take_commands(&mut words, 0, &tiny);
        assert_eq!(texts(&words), "Bullet point. milk");
        // at another time, or not a command
        let mut words = said("Gillette pawn. milk");
        take_commands(&mut words, sample(3.0), &tiny);
        take_commands(&mut words, 0, &tiny[1..]);
        assert_eq!(texts(&words), "Gillette pawn. milk");
        // the words before it are near enough in time too, and stay
        let close = [word("bullet", 0.45, 0.7), word("point", 0.7, 0.95)];
        for (heard, right) in [("a bullet point", "a bullet point"), ("a Gillette pawn.", "a Bullet point.")] {
            let times = [(0.3, 0.4), (0.4, 0.7), (0.7, 1.0)];
            let mut words: Vec<Heard> = heard
                .split(' ')
                .zip(times)
                .map(|(text, (start, end))| Heard { text: text.into(), start: sample(start), end: sample(end) })
                .collect();
            take_commands(&mut words, 0, &close.iter().collect::<Vec<_>>());
            assert_eq!(texts(&words), right);
        }
        // and in the final pass over a stretch
        let (writer, seen) = pretend(IDLE);
        *seen.script.lock().unwrap() = vec![said("Millet point.")].into();
        let mut stretches = Stretches::new(&writer, ALWAYS);
        stretches.hear(&recording(2.0, &[]));
        stretches.commit(vec![word("bullet", 0.0, 0.4), word("point", 0.5, 0.9)]);
        stretches.end();
        settle(&mut stretches);
        assert_eq!(given(&stretches).0, "Bullet point.");
    }

    #[test]
    fn words_without_times_are_not_lost() {
        let texts = |words: &[Heard]| words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        let timed = heard(&[("Research", 0.0, 0.5), ("development", 1.0, 1.5)]);
        let all = every_word("Research & development + more", timed.clone(), sample(3.0));
        assert_eq!(texts(&all), "Research & development + more");
        assert_eq!((all[1].start, all[1].end, all[2].start), (sample(0.5), sample(1.0), sample(1.0)));
        assert_eq!((all[4].start, all[4].end), (sample(1.5), sample(3.0)));
        // no times at all: they are spread over the stretch
        let all = every_word("One two three", vec![], 300);
        assert_eq!((texts(&all).as_str(), all[1].start, all[2].end), ("One two three", 100, 300));
        assert_eq!(every_word("", timed.clone(), sample(3.0)), timed);
    }

    #[test]
    fn a_phrase_said_over_and_over_is_said_once() {
        let words = without_loops(said("so we go to the, to the to the end end"));
        let texts: Vec<&str> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts.join(" "), "so we go to the, end end");
    }

    /// Two stretches, the first of which ends with `broken` in it, and what tinyasr heard in both.
    fn two_stretches<'a>(writer: &'a Writer, broken: f32) -> Stretches<'a> {
        let mut stretches = short(writer);
        stretches.patience = Duration::from_millis(100);
        let mut audio = recording(8.0, &[(2.0, 2.6)]);
        audio[sample(1.0)] = broken;
        stretches.hear(&audio[..sample(3.0)]);
        stretches.commit(vec![word("one", 0.5, 1.0), word("two.", 1.5, 2.0)]);
        stretches.advance();
        stretches.hear(&audio[sample(3.0)..]);
        stretches
    }

    #[test]
    fn a_stretch_that_is_cut_short_does_not_cost_the_rest_of_the_dictation() {
        for (partial, first) in [
            // nothing of use, or only its beginning
            (vec![], "one two."),
            (said("won"), "one two."),
            // all of it, going round at the end
            (said("won too too too too"), "won too"),
        ] {
            let (writer, seen) = pretend(IDLE);
            *seen.script.lock().unwrap() = vec![partial].into();
            let mut stretches = two_stretches(&writer, 8.5);
            stretches.end();
            settle(&mut stretches);
            assert!(!stretches.failed());
            assert_eq!(live::join(&stretches.update().committed), format!("{first} Big2."));
        }
        // a retry has no other words: the model then counts as failed
        let (writer, _) = pretend(IDLE);
        let mut retry = Stretches::new(&writer, ALWAYS);
        retry.hear(&[8.5; 32_000]);
        retry.end();
        settle(&mut retry);
        assert!(retry.failed());
    }

    #[test]
    fn a_final_pass_that_never_ends_is_given_up() {
        assert_eq!([2, 9, 30].map(|s| limit(PATIENCE, s * RATE).as_secs_f32().round()), [30.0, 36.0, 120.0]);
        let (writer, _) = pretend(IDLE);
        let mut stretches = two_stretches(&writer, 7.0);
        stretches.commit(vec![word("three", 4.0, 5.0)]);
        stretches.end();
        let started = Instant::now();
        settle(&mut stretches);
        assert!(started.elapsed() < Duration::from_secs(3) && !stretches.failed());
        assert_eq!(live::join(&stretches.update().committed), "one two. three");
        // and the model is told to stop
        writer.unload().recv_timeout(Duration::from_secs(2)).expect("the work stopped");
    }

    #[test]
    fn english_plus_is_written_as_english() {
        assert_eq!(written(CODE), "en");
        assert_eq!(written("en"), "en");
        assert_eq!(written("uz-Latn"), "uz-Latn");
    }

    #[test]
    fn a_processor_lacking_any_of_the_instructions_is_not_offered_the_model() {
        assert!(enough([true; 4]));
        for missing in 0..4 {
            let mut features = [true; 4];
            features[missing] = false;
            assert!(!enough(features));
        }
    }
}
