//! Turns a raw transcript into the text that gets pasted: cleanup, smart formatting, dictionary, then snippets.
use crate::lock::Locked;
use crate::smart;
use regex::{Captures, NoExpand, Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Word {
    pub id: i64,
    /// The spelling the user wants.
    pub word: String,
    /// What gets transcribed instead, if the user wants it replaced.
    pub heard: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Snippet {
    pub id: i64,
    pub trigger: String,
    pub body: String,
}

/// Which of the changes to the recognized words the user wants.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub cleanup: bool,
    /// Spoken lists, line breaks and corrections.
    pub smart_format: bool,
    /// "Press enter" at the end is a command, not words.
    pub press_enter: bool,
}

impl Options {
    /// Smart formatting only has rules for English.
    pub fn formats(&self, lang: &str) -> bool {
        self.smart_format && lang == "en"
    }

    /// The command is in English.
    pub fn enters(&self, lang: &str) -> bool {
        self.press_enter && lang == "en"
    }
}

/// Matches `phrase` as whole words, in any case and with any spacing between its words.
fn phrase(phrase: &str) -> Option<Regex> {
    let words: Vec<String> = phrase.split_whitespace().map(regex::escape).collect();
    if words.is_empty() {
        return None;
    }
    let trimmed = phrase.trim();
    let edge = |c: Option<char>| if c.is_some_and(|c| c.is_alphanumeric()) { r"\b" } else { "" };
    let pattern = format!("{}{}{}", edge(trimmed.chars().next()), words.join(r"\s+"), edge(trimmed.chars().last()));
    RegexBuilder::new(&pattern).case_insensitive(true).build().ok()
}

/// A fixed pattern, compiled once: cleanup runs several times a second while the user speaks.
fn re(pattern: &'static str) -> Regex {
    static BUILT: LazyLock<Mutex<HashMap<&'static str, Regex>>> = LazyLock::new(Mutex::default);
    let mut built = BUILT.locked();
    built.entry(pattern).or_insert_with(|| Regex::new(pattern).expect("fixed pattern")).clone()
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// Stands where a filler that began a sentence was.
const CAPITAL: &str = "\u{1}";

/// Capitalizes the word after each [`CAPITAL`], unless it has a capital of its own, as "iPhone" does.
fn hand_on_capitals(text: &str) -> String {
    let mut parts = text.split(CAPITAL);
    let mut out = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let rest = part.trim_start();
        let word = rest.split_whitespace().next().unwrap_or_default();
        if word.chars().any(char::is_alphanumeric) {
            out.push_str(&part[..part.len() - rest.len()]);
            let keep = word.chars().any(char::is_uppercase);
            out.push_str(&if keep { rest.to_string() } else { capitalize(rest) });
        } else {
            out.push_str(part);
        }
    }
    out
}

/// Cleanup as it is without smart formatting.
#[cfg(test)]
pub fn clean(text: &str, lang: &str) -> String {
    cleaned(text, lang, false)
}

/// Removes hesitations. Only English has word rules; a word like "um" is a real word in other languages.
/// `formatting`: a comma that smart formatting goes by stays when the filler after it goes.
///
/// A filler that began a sentence hands its capital to the next word, and the full stop of one that ended a sentence
/// stays.
pub fn cleaned(text: &str, lang: &str, formatting: bool) -> String {
    let mut out = text.trim().to_string();
    // The recognizer writes "..." when a recording stops mid-thought.
    if let Some(cut) = out.strip_suffix("...").or_else(|| out.strip_suffix('…')) {
        out = cut.trim_end().to_string();
        if out.chars().last().is_some_and(char::is_alphanumeric) {
            out.push('.');
        }
    }
    if lang == "en" {
        let starts_upper = out.chars().next().is_some_and(char::is_uppercase);
        // "so, um, we" -> "so we"; "um, so" -> "so"
        out = re(r"(?i)(?:,\s*)?\b(?:um+|uh+|erm+|uhm+|hmm+)\b[,.…]*")
            .replace_all(&out, |found: &Captures| {
                let all = found.get_match();
                let (before, after) = (&out[..all.start()], &out[all.end()..]);
                let word = all.as_str().trim_start_matches(|c: char| c == ',' || c.is_whitespace());
                let ended = before.trim_end().is_empty() || before.trim_end().ends_with(SENTENCE_END);
                let full_stop = word.trim_start_matches(char::is_alphabetic) == ".";
                let next = after.trim_start().chars().next();
                if !ended && full_stop && next.is_none_or(char::is_uppercase) {
                    "."
                } else if formatting && all.as_str().starts_with(',') && smart::comma_matters(before, after) {
                    ","
                } else if ended && word.starts_with(char::is_uppercase) {
                    CAPITAL
                } else {
                    ""
                }
            })
            .into_owned();
        // "you know" is a filler only when the speaker set it apart
        out = re(r"(?i),\s*you know,").replace_all(&out, ",").into_owned();
        out = hand_on_capitals(&out);
        out = re(r"\s+").replace_all(&out, " ").into_owned();
        out = re(r"\s+([,.!?;:])").replace_all(&out, "$1").into_owned();
        out = out.trim().trim_start_matches([',', '.', ' ']).to_string();
        if starts_upper {
            out = capitalize(&out);
        }
    }
    out
}

pub fn apply_dictionary(text: &str, words: &[Word]) -> String {
    let mut out = text.to_string();
    for w in words {
        let heard = w.heard.as_deref().filter(|h| !h.trim().is_empty()).unwrap_or(&w.word);
        if let Some(re) = phrase(heard) {
            out = re.replace_all(&out, NoExpand(w.word.trim())).into_owned();
        }
    }
    out
}

/// Expands snippets in one pass, so a snippet's body is never searched for other triggers.
pub fn apply_snippets(text: &str, snippets: &[Snippet]) -> String {
    let mut rules: Vec<(Regex, &str)> =
        snippets.iter().filter_map(|s| Some((phrase(&s.trigger)?, s.body.as_str()))).collect();
    // The longest trigger wins where two start at the same place.
    rules.sort_by_key(|(re, _)| std::cmp::Reverse(re.as_str().len()));

    // Saying only the trigger gives exactly the body, without the full stop the recognizer added.
    let bare = text.trim().trim_end_matches(['.', '!', '?', ',']);
    for (re, body) in &rules {
        if re.find(bare).is_some_and(|m| m.start() == 0 && m.end() == bare.len()) {
            return body.to_string();
        }
    }
    let mut out = String::new();
    let mut at = 0;
    while let Some((m, body)) =
        rules.iter().filter_map(|(re, body)| Some((re.find_at(text, at)?, *body))).min_by_key(|(m, _)| m.start())
    {
        out.push_str(&text[at..m.start()]);
        out.push_str(body);
        at = m.end();
    }
    out + &text[at..]
}

/// The words that ask for Enter, at the end of a dictation.
const ENTER: [&str; 2] = ["press", "enter"];

/// A word without its case and punctuation.
fn bare(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Where the last words of `text` begin, if they are `wanted`, in any case and with any punctuation.
fn ending<S: AsRef<str>>(text: &str, wanted: &[S]) -> Option<usize> {
    let mut end = text.len();
    for want in wanted.iter().rev() {
        let head = text[..end].trim_end();
        let space = head.char_indices().rev().find(|(_, c)| c.is_whitespace());
        end = space.map_or(0, |(i, c)| i + c.len_utf8());
        if bare(&head[end..]) != want.as_ref() {
            return None;
        }
    }
    Some(end)
}

/// What leads on to the words that follow, and goes when they do.
const LEADING_ON: [char; 6] = [',', ';', ':', '-', '\u{2013}', '\u{2014}'];
const SENTENCE_END: [char; 4] = ['.', '!', '?', '\u{2026}'];
/// With one of these before them, in the same sentence, "press enter" is talked about rather than asked for.
const TALKED_ABOUT: [&str; 5] = ["dont", "not", "never", "should", "can"];
/// And with one of these, if no comma or dash sets the two apart.
const RUNS_INTO: [&str; 4] = ["to", "i", "you", "we"];
/// Before "you", these end a thought, as in "thank you press enter".
const BEFORE_YOU: [&str; 7] = ["thank", "see", "love", "miss", "to", "for", "with"];

/// `text` without the "press enter" it ends with, and without a comma or dash that led to it. None if it doesn't end
/// so, if it is a question, a negation or two sentences ("in the press. Enter."), or if those words are part of a phrase
/// of the user's own, such as a snippet, which wins.
fn without_enter<'a>(text: &'a str, words: &[Word], snippets: &[Snippet]) -> Option<&'a str> {
    let at = ending(text, &ENTER)?;
    let between = &text[at..ending(text, &ENTER[1..])?];
    let lead = text[..at].trim_end();
    let before = lead.trim_end_matches(|c: char| c.is_whitespace() || LEADING_ON.contains(&c));
    let mut last = before.split_whitespace().rev().map(bare);
    let (word, earlier) = (last.next().unwrap_or_default(), last.next().unwrap_or_default());
    let runs_into = before == lead
        && RUNS_INTO.contains(&word.as_str())
        && !(word == "you" && BEFORE_YOU.contains(&earlier.as_str()));
    let talked_about = !before.ends_with(SENTENCE_END) && (TALKED_ABOUT.contains(&word.as_str()) || runs_into);
    if talked_about || between.trim_end().ends_with(SENTENCE_END) || text[at..].contains('?') {
        return None;
    }
    let heard = words.iter().map(|w| w.heard.as_deref().filter(|h| !h.trim().is_empty()).unwrap_or(&w.word));
    let taken = heard.chain(snippets.iter().map(|s| s.trigger.as_str())).any(|phrase| {
        let phrase: Vec<String> = phrase.split_whitespace().map(bare).collect();
        phrase.len() >= ENTER.len() && phrase[phrase.len() - ENTER.len()..] == ENTER && ending(text, &phrase).is_some()
    });
    (!taken).then_some(before)
}

/// The beginning of a text of which more may follow, without an end that may turn out to be "press enter", or the
/// comma or dash that would go with it.
pub fn hold_enter(text: &str) -> &str {
    let at = ending(text, &ENTER).or_else(|| ending(text, &ENTER[..1])).unwrap_or(text.len());
    let mut kept = text[..at].trim_end();
    while kept.ends_with(LEADING_ON) {
        kept = kept[..kept.rfind(char::is_whitespace).unwrap_or(0)].trim_end();
    }
    kept
}

/// The text to write, and whether Enter is to follow it.
pub fn process_ending(raw: &str, lang: &str, options: Options, words: &[Word], snippets: &[Snippet]) -> (String, bool) {
    written(raw, lang, options, words, snippets, smart::format)
}

/// [`process`] for the words up to some point of a longer text: a spoken command they end with is left as words.
pub fn process_part(raw: &str, lang: &str, options: Options, words: &[Word], snippets: &[Snippet]) -> String {
    written(raw, lang, options, words, snippets, smart::format_part).0
}

fn written(
    raw: &str,
    lang: &str,
    options: Options,
    words: &[Word],
    snippets: &[Snippet],
    format: fn(&str) -> String,
) -> (String, bool) {
    let mut text = if options.cleanup { cleaned(raw, lang, options.formats(lang)) } else { raw.trim().to_string() };
    let mut enter = false;
    if options.enters(lang)
        && let Some(rest) = without_enter(&text, words, snippets)
    {
        (text, enter) = (rest.to_string(), true);
    }
    if options.formats(lang) {
        text = format(&text);
    }
    (apply_snippets(&apply_dictionary(&text, words), snippets), enter)
}

pub fn process(raw: &str, lang: &str, options: Options, words: &[Word], snippets: &[Snippet]) -> String {
    process_ending(raw, lang, options, words, snippets).0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(word: &str, heard: Option<&str>) -> Word {
        Word { id: 0, word: word.into(), heard: heard.map(Into::into) }
    }
    fn snippet(trigger: &str, body: &str) -> Snippet {
        Snippet { id: 0, trigger: trigger.into(), body: body.into() }
    }

    #[test]
    fn removes_hesitations() {
        assert_eq!(clean("Um, so I think, uh, we should go.", "en"), "So I think we should go.");
        assert_eq!(clean("It is fine, you know, because it works.", "en"), "It is fine, because it works.");
        assert_eq!(clean("Do you know the answer?", "en"), "Do you know the answer?");
        assert_eq!(clean("The umbrella is in the drum.", "en"), "The umbrella is in the drum.");
        assert_eq!(clean("Um.", "en"), "");
    }

    #[test]
    fn a_filler_hands_on_its_capital_and_leaves_the_full_stop() {
        for (said, written) in [
            ("That was lovely. Uh, will they paint it?", "That was lovely. Will they paint it?"),
            ("Is it done? Um, uh, not yet.", "Is it done? Not yet."),
            ("Done. Uh, iPhone next.", "Done. iPhone next."),
            ("It is really fine, hmm.", "It is really fine."),
            ("It is really fine, um. We can go.", "It is really fine. We can go."),
            ("That is all. Um", "That is all."),
            ("That is all. Um.", "That is all."),
            ("That is all. Um...", "That is all."),
            ("Is it fine, hmm?", "Is it fine?"),
            // in the middle of a sentence nothing gets a capital or a full stop
            ("Meet at 3 p.m. um, tomorrow.", "Meet at 3 p.m. tomorrow."),
            ("I need, um. the report.", "I need the report."),
        ] {
            assert_eq!(clean(said, "en"), written, "{said}");
            assert_eq!(cleaned(said, "en", true), written, "{said}");
        }
    }

    #[test]
    fn closes_unfinished_sentences() {
        assert_eq!(clean("We should go...", "en"), "We should go.");
        assert_eq!(clean("Wait... what?", "en"), "Wait... what?");
    }

    #[test]
    fn leaves_other_languages_alone() {
        assert_eq!(clean("Um dia bonito.", "pt"), "Um dia bonito.");
    }

    #[test]
    fn dictionary_fixes_case_and_misspellings() {
        let words = [word("GitHub", None), word("Raghunathan", Some("Gunathan")), word("C++", Some("see plus plus"))];
        assert_eq!(
            apply_dictionary("Ask Gunathan to push github in See plus plus, not githubs.", &words),
            "Ask Raghunathan to push GitHub in C++, not githubs."
        );
        assert_eq!(apply_dictionary("costs", &[word("$1", Some("costs"))]), "$1");
    }

    #[test]
    fn smart_formatting_is_english_only_and_can_be_off() {
        let said = "We met on Thursday, no, Friday.";
        let run = |lang, smart_format| {
            process(said, lang, Options { cleanup: true, smart_format, press_enter: false }, &[], &[])
        };
        assert_eq!(run("en", true), "We met on Friday.");
        assert_eq!(run("en", false), said);
        assert_eq!(run("de", true), said);
    }

    #[test]
    fn a_filler_takes_a_comma_with_it_unless_formatting_goes_by_it() {
        assert_eq!(cleaned("So I think, uh, we should go.", "en", true), "So I think we should go.");
        assert_eq!(cleaned("Come on Thursday, um, no, Friday.", "en", true), "Come on Thursday, no, Friday.");
        assert_eq!(clean("Come on Thursday, um, no, Friday.", "en"), "Come on Thursday no, Friday.");
    }

    #[test]
    fn formatting_comes_before_the_dictionary_and_snippets() {
        let options = Options { cleanup: true, smart_format: true, press_enter: false };
        let snippets = [snippet("my sign off", "Thanks,\nSam")];
        let text = process("See you, um, soon. New line. My sign off", "en", options, &[], &snippets);
        assert_eq!(text, "See you soon.\nThanks,\nSam");
    }

    fn entering(raw: &str, snippets: &[Snippet]) -> (String, bool) {
        let options = Options { cleanup: true, smart_format: true, press_enter: true };
        process_ending(raw, "en", options, &[], snippets)
    }

    #[test]
    fn press_enter_at_the_end_is_a_command() {
        for (said, written) in [
            ("Sounds good. Press enter.", "Sounds good."),
            ("Sounds good, press Enter", "Sounds good"),
            ("see you PRESS ENTER!", "see you"),
            // ways a chat message ends
            ("Thank you, press enter.", "Thank you"),
            ("Thank you press enter", "Thank you"),
            ("Love you press enter", "Love you"),
            ("Miss you press enter", "Miss you"),
            ("Good to talk to you press enter", "Good to talk to you"),
            ("Good for you press enter", "Good for you"),
            ("I am with you press enter", "I am with you"),
            ("It is up to you, press enter.", "It is up to you"),
            ("Here is what I can do for we, press enter", "Here is what I can do for we"),
            ("So do I - press enter", "So do I"),
            ("On my way. Press, enter.", "On my way."),
            ("On my way. Press enter, um.", "On my way."),
            ("Press enter.", ""),
            // ordinary words too, which is why it is off unless asked for
            ("Type your name and then press enter.", "Type your name and then"),
            ("Bullet point milk. Bullet point eggs. Press enter.", "- Milk\n- Eggs"),
        ] {
            assert_eq!(entering(said, &[]), (written.to_string(), true), "{said}");
        }
        for said in ["Press enter to continue.", "I will compress enter.", "Press entertainment.", "Enter."] {
            assert_eq!(entering(said, &[]), (said.to_string(), false), "{said}");
        }
    }

    #[test]
    fn a_question_a_negation_or_two_sentences_are_not_the_command() {
        for said in [
            "Should I press enter?",
            "When you press enter.",
            "Press enter?",
            "Don't press enter.",
            "Don’t press enter.",
            "Do not press enter.",
            "Never press enter",
            "I forgot to press enter.",
            "Then I press enter.",
            "Did you press enter.",
            "You should press enter.",
            "You can press enter.",
            "And we press enter.",
            "She works in the press. Enter.",
            "Stop the press! Enter.",
            "Who runs the press? Enter.",
        ] {
            assert_eq!(entering(said, &[]), (said.to_string(), false), "{said}");
        }
        // the sentence before has ended
        assert_eq!(entering("Sounds good to you. Press enter.", &[]), ("Sounds good to you.".to_string(), true));
    }

    #[test]
    fn a_dash_before_press_enter_goes_with_it() {
        for said in ["Sounds good - press enter", "Sounds good – press enter.", "Sounds good, — press enter"] {
            assert_eq!(entering(said, &[]), ("Sounds good".to_string(), true), "{said}");
        }
    }

    #[test]
    fn press_enter_is_english_only_and_off_unless_asked_for() {
        let off = Options { cleanup: true, smart_format: true, press_enter: false };
        let said = "Sounds good. Press enter.";
        assert_eq!(process_ending(said, "en", off, &[], &[]), (said.to_string(), false));
        let on = Options { press_enter: true, ..off };
        assert_eq!(process_ending(said, "de", on, &[], &[]), (said.to_string(), false));
    }

    #[test]
    fn a_snippet_comes_before_press_enter_and_its_own_snippet_wins() {
        let sign = [snippet("my sign off", "Thanks,\nSam")];
        assert_eq!(entering("My sign off. Press enter.", &sign), ("Thanks,\nSam".to_string(), true));
        let own = [snippet("press enter", "[Enter]")];
        assert_eq!(entering("Press enter.", &own), ("[Enter]".to_string(), false));
        assert_eq!(entering("Now press enter", &own), ("Now [Enter]".to_string(), false));
        let longer = [snippet("then press enter", "(done)")];
        assert_eq!(entering("Then press enter.", &longer), ("(done)".to_string(), false));
        assert_eq!(entering("Press enter.", &longer), (String::new(), true));
    }

    #[test]
    fn snippets_expand_once() {
        let s = [snippet("my email", "me@example.com"), snippet("my email address", "my email: a@b.c")];
        assert_eq!(apply_snippets("Send it to my email, please.", &s), "Send it to me@example.com, please.");
        assert_eq!(apply_snippets("Use My email address now", &s), "Use my email: a@b.c now");
        assert_eq!(apply_snippets("My email.", &s), "me@example.com");
        assert_eq!(apply_snippets("nothing here", &s), "nothing here");
    }
}
