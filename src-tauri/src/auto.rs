//! Which of the user's languages is being spoken: what to ask the detector for, and when to believe it. Pure
//! functions; `engine.rs` runs the detector.
use crate::plus;

/// The detector looks once this much speech has been heard (seconds), and again if it wasn't sure.
const LOOKS: [f32; 3] = [1.5, 2.5, 4.0];
/// Its share among the user's languages that ends the looking early.
const SURE: f32 = 0.9;
/// The share it needs, when there is nothing more to wait for, to overrule the language used last.
const ENOUGH: f32 = 0.6;
/// Its probability against "none of the languages it knows" too: below this it is guessing.
const FLOOR: f32 = 0.2;
/// Without a decision by this much audio (seconds), mostly silence, what there is has to do.
pub const AUDIO_LIMIT: f32 = 10.0;

/// The part of a language code before "-" or "_": variants such as "ar-EG" and "ar" sound the same to the detector.
pub fn base(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

/// Whether the detector's `heard` stands for the user's language `code`, as tinylid itself matches them.
fn stands_for(heard: &str, code: &str) -> bool {
    code.eq_ignore_ascii_case(heard)
        || base(code).eq_ignore_ascii_case(heard)
        || (base(code) == code && code.eq_ignore_ascii_case(base(heard)))
}

/// The languages to choose between, the one used `last` first, then the one chosen by hand: those of the user's
/// `spoken` languages that are `ready`, one of each that sounds different.
pub fn candidates(spoken: &[String], last: &str, chosen: &str, ready: impl Fn(&str) -> bool) -> Vec<String> {
    // The detector knows only English: a user of English Plus who is heard to speak it gets that.
    let plus_here = ready(plus::CODE);
    let better = spoken.iter().any(|s| s == plus::CODE) && plus_here;
    // Without its model, English is still English, whether or not plain English is ticked.
    let used = |code| match code {
        "en" if better => plus::CODE,
        plus::CODE if !plus_here => "en",
        _ => code,
    };
    let preferred = [last, chosen].into_iter().filter(|c| spoken.iter().any(|s| s == c));
    let mut out: Vec<String> = Vec::new();
    for code in preferred.chain(spoken.iter().map(String::as_str)).map(used) {
        if ready(code) && !out.iter().any(|had| base(had) == base(code)) {
            out.push(code.to_string());
        }
    }
    out
}

/// The detector's best of the candidates.
#[derive(Debug, PartialEq)]
pub struct Guess {
    pub language: String,
    /// Its probability, where "none that I know" counts too.
    pub p: f32,
    /// Its part of what all the candidates got.
    pub share: f32,
}

/// `probabilities` are over the detector's `languages`, already limited to the candidates.
pub fn guess(languages: &[String], probabilities: &[f32], candidates: &[String]) -> Option<Guess> {
    let score = |code: &String| -> f32 {
        languages.iter().zip(probabilities).filter(|(heard, _)| stands_for(heard, code)).map(|(_, p)| p).sum()
    };
    let scores: Vec<f32> = candidates.iter().map(score).collect();
    let total: f32 = scores.iter().sum();
    // The first of equals: the language used last.
    let best = (0..scores.len()).rev().max_by(|&a, &b| scores[a].total_cmp(&scores[b]))?;
    (total > 0.0).then(|| Guess { language: candidates[best].clone(), p: scores[best], share: scores[best] / total })
}

/// Counts the looks: whether this much `speech` (seconds) calls for one.
#[derive(Default)]
pub struct Looks(usize);

impl Looks {
    pub fn due(&mut self, speech: f32) -> bool {
        let reached = LOOKS.iter().filter(|&&at| speech >= at).count();
        let due = reached > self.0;
        self.0 = self.0.max(reached);
        due
    }
}

/// The language to take after a look, or None to hear more. `ended`: no more is coming, or worth waiting for.
pub fn judge(guess: Option<&Guess>, speech: f32, ended: bool, last: &str) -> Option<String> {
    let sure = guess.filter(|g| g.share >= SURE && g.p >= FLOOR);
    if let Some(g) = sure {
        return Some(g.language.clone());
    }
    if !ended && speech < LOOKS[LOOKS.len() - 1] {
        return None;
    }
    // Short or unclear speech: the language used last is the better bet.
    let clear = guess.filter(|g| speech >= LOOKS[0] && g.share >= ENOUGH && g.p >= FLOOR);
    Some(clear.map_or(last, |g| &g.language).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| c.to_string()).collect()
    }

    #[test]
    fn candidates_are_the_languages_spoken_and_ready_the_last_used_first() {
        let spoken = codes(&["en", "hi", "fr"]);
        assert_eq!(candidates(&spoken, "fr", "hi", |_| true), ["fr", "hi", "en"]);
        // Russian and Ukrainian are bundled but nobody said they speak them; a model that is gone is left out
        assert_eq!(candidates(&spoken, "ru", "en", |c| c != "hi"), ["en", "fr"]);
        // variants that sound the same are one choice, the one used last
        assert_eq!(candidates(&codes(&["en", "ar", "ar-EG"]), "ar-EG", "en", |_| true), ["ar-EG", "en"]);
        assert_eq!(candidates(&codes(&["sr", "sr_latn"]), "sr_latn", "sr", |_| true), ["sr_latn"]);
    }

    #[test]
    fn english_plus_takes_the_place_of_english_when_it_is_ticked_and_here() {
        let spoken = codes(&["en", "hi", "en-plus"]);
        for (last, chosen) in [("en", "en"), ("hi", "en"), ("en-plus", "en")] {
            let found = candidates(&spoken, last, chosen, |_| true);
            assert!(found.contains(&"en-plus".to_string()) && !found.contains(&"en".to_string()), "{found:?}");
            assert_eq!(found.len(), 2);
        }
        // not downloaded, or damaged
        assert_eq!(candidates(&spoken, "en", "en", |c| c != "en-plus"), ["en", "hi"]);
        // not downloaded and plain English not ticked: still English
        assert_eq!(candidates(&codes(&["hi", "en-plus"]), "en-plus", "en-plus", |c| c != "en-plus"), ["en", "hi"]);
        // not ticked
        assert_eq!(candidates(&codes(&["en", "hi"]), "en-plus", "en", |_| true), ["en", "hi"]);
        // the two of them alone are one choice
        assert_eq!(candidates(&codes(&["en", "en-plus"]), "en", "en", |_| true), ["en-plus"]);
        let english = codes(&["en", "hi", "other"]);
        let g = guess(&english, &[0.9, 0.1, 0.0], &codes(&["en-plus", "hi"])).unwrap();
        assert_eq!(g.language, "en-plus");
    }

    #[test]
    fn model_codes_are_matched_to_what_the_detector_says() {
        let heard = codes(&["en", "ar", "zh", "yue", "no", "uz", "ku-Sorani", "ku-Kurmanji", "other"]);
        let p = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.1, 0.6, 0.3];
        for (code, at) in [("ar-EG", 1), ("zh-Hant", 2), ("yue", 3), ("no-Bokmål", 4), ("uz-Latin-Russian", 5)] {
            let mut only = [0.0; 9];
            only[at] = 0.8;
            let g = guess(&heard, &only, &codes(&["en", code])).unwrap();
            assert_eq!((g.language.as_str(), g.p, g.share), (code, 0.8, 1.0));
        }
        let g = guess(&heard, &p, &codes(&["ku-Sorani", "ku-Kurmanji"])).unwrap();
        assert_eq!(g.language, "ku-Kurmanji");
        assert!((g.share - 0.6 / 0.7).abs() < 1e-6 && g.p == 0.6);
        assert_eq!(guess(&heard, &[0.0; 9], &codes(&["en"])), None);
    }

    fn heard(language: &str, p: f32, share: f32) -> Guess {
        Guess { language: language.into(), p, share }
    }

    #[test]
    fn a_clear_answer_is_taken_early_and_an_unclear_one_looked_at_again() {
        assert_eq!(judge(Some(&heard("hi", 0.5, 0.95)), 1.5, false, "en"), Some("hi".into()));
        assert_eq!(judge(Some(&heard("hi", 0.5, 0.8)), 1.5, false, "en"), None);
        assert_eq!(judge(Some(&heard("hi", 0.05, 0.99)), 1.5, false, "en"), None); // sounds like none of them
        assert_eq!(judge(None, 2.5, false, "en"), None);
        // at the limit the best is taken, if it is clear enough to overrule
        assert_eq!(judge(Some(&heard("hi", 0.5, 0.8)), 4.0, false, "en"), Some("hi".into()));
        assert_eq!(judge(Some(&heard("hi", 0.5, 0.55)), 4.0, false, "en"), Some("en".into()));
    }

    #[test]
    fn short_or_unclear_speech_keeps_the_language_used_last() {
        assert_eq!(judge(Some(&heard("hi", 0.5, 0.8)), 0.7, true, "en"), Some("en".into()));
        assert_eq!(judge(Some(&heard("hi", 0.5, 0.97)), 0.7, true, "en"), Some("hi".into()));
        assert_eq!(judge(Some(&heard("hi", 0.5, 0.8)), 2.0, true, "en"), Some("hi".into()));
        assert_eq!(judge(Some(&heard("hi", 0.1, 0.99)), 2.0, true, "en"), Some("en".into()));
        assert_eq!(judge(None, 0.0, true, "en"), Some("en".into()));
    }

    #[test]
    fn the_detector_looks_again_only_with_more_speech() {
        let mut looks = Looks::default();
        assert!(!looks.due(1.0));
        assert!(looks.due(1.6));
        assert!(!looks.due(2.0));
        assert!(looks.due(4.2)); // two thresholds passed at once: one look
        assert!(!looks.due(9.0));
    }
}
