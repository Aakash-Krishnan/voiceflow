//! Turns a raw transcript into the text that gets pasted: cleanup, smart formatting, dictionary, then snippets.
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
}

impl Options {
    /// Smart formatting only has rules for English.
    pub fn formats(&self, lang: &str) -> bool {
        self.smart_format && lang == "en"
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
    let mut built = BUILT.lock().unwrap();
    built.entry(pattern).or_insert_with(|| Regex::new(pattern).expect("fixed pattern")).clone()
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// Cleanup as it is without smart formatting.
#[cfg(test)]
pub fn clean(text: &str, lang: &str) -> String {
    cleaned(text, lang, false)
}

/// Removes hesitations. Only English has word rules; a word like "um" is a real word in other languages.
/// `formatting`: a comma that smart formatting goes by stays when the filler after it goes.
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
                let comma = formatting
                    && all.as_str().starts_with(',')
                    && smart::comma_matters(&out[..all.start()], &out[all.end()..]);
                if comma { "," } else { "" }
            })
            .into_owned();
        // "you know" is a filler only when the speaker set it apart
        out = re(r"(?i),\s*you know,").replace_all(&out, ",").into_owned();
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

pub fn process(raw: &str, lang: &str, options: Options, words: &[Word], snippets: &[Snippet]) -> String {
    let mut text = if options.cleanup { cleaned(raw, lang, options.formats(lang)) } else { raw.trim().to_string() };
    if options.formats(lang) {
        text = smart::format(&text);
    }
    apply_snippets(&apply_dictionary(&text, words), snippets)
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
        let run = |lang, smart_format| process(said, lang, Options { cleanup: true, smart_format }, &[], &[]);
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
        let options = Options { cleanup: true, smart_format: true };
        let snippets = [snippet("my sign off", "Thanks,\nSam")];
        let text = process("See you, um, soon. New line. My sign off", "en", options, &[], &snippets);
        assert_eq!(text, "See you soon.\nThanks,\nSam");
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
