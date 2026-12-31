//! What may be inserted while the user is still speaking. Pure: it sees the recognizer's updates and gives out text.
//!
//! Text that has been given out is never taken back, because the user may have moved the cursor. So a word is given
//! out only once it has settled, and if the recognizer changes its mind later, this carries on after the matching
//! point.
use crate::text::{self, Snippet, Word};

/// Open words this close to the end are still likely to change.
const UNSURE: usize = 3;
/// How many of the last words given out are compared to find where to carry on. Without a limit, one word revised
/// early in a long dictation would have all of it compared with itself, several times a second.
const WINDOW: usize = 100;

/// A recognized word. `join`: written without a space before it, as in Chinese.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub join: bool,
}

/// What the recognizer has heard so far.
#[derive(Clone, Debug, Default)]
pub struct Update {
    /// Final words.
    pub committed: Vec<Piece>,
    /// Words after them that may still change.
    pub open: Vec<Piece>,
}

pub fn join<'a>(pieces: impl IntoIterator<Item = &'a Piece>) -> String {
    let mut text = String::new();
    for piece in pieces {
        if !piece.join && !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&piece.text);
    }
    text
}

/// A word as written, with the space or line breaks before it.
#[derive(Clone, Debug)]
struct Token {
    sep: String,
    text: String,
}

/// Chinese and Japanese characters, which are written without spaces.
fn wide(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}')
}

fn tokens(text: &str) -> Vec<Token> {
    let mut all: Vec<Token> = Vec::new();
    let mut sep = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            sep.push(c);
            continue;
        }
        // Each such character is a word of its own; its punctuation stays with it.
        let starts = match all.last() {
            None => true,
            Some(last) => {
                !sep.is_empty() || (c.is_alphanumeric() && (wide(c) || last.text.chars().next_back().is_some_and(wide)))
            }
        };
        if starts {
            all.push(Token { sep: std::mem::take(&mut sep), text: c.into() });
        } else if let Some(last) = all.last_mut() {
            last.text.push(c);
        }
    }
    all
}

/// A word without its case and punctuation.
fn key(word: &str) -> String {
    word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Where to carry on in `target` when `typed` has been written: after the beginning of `target` that differs least
/// from it.
fn align(typed: &[Token], target: &[Token]) -> usize {
    let common = typed.iter().zip(target).take_while(|(a, b)| key(&a.text) == key(&b.text)).count();
    let skip = (typed.len() - common).saturating_sub(WINDOW);
    let a: Vec<String> = typed[common + skip..].iter().map(|t| key(&t.text)).collect();
    if a.is_empty() {
        return common;
    }
    // With words skipped, the comparison starts somewhere around them in `target`.
    let from = if skip == 0 { common } else { (common + skip).saturating_sub(WINDOW).max(common).min(target.len()) };
    let to = target.len().min(common + skip + a.len() + WINDOW).max(from);
    let b: Vec<String> = target[from..to].iter().map(|t| key(&t.text)).collect();
    // Edit distance, by words, between `a` and every beginning of `b`; with words skipped, every stretch of `b`.
    let mut row: Vec<usize> = (0..=b.len()).map(|j| if skip == 0 { j } else { 0 }).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let best = (diagonal + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
            diagonal = row[j + 1];
            row[j + 1] = best;
        }
    }
    let expected = common + skip + a.len();
    let best = (0..=b.len()).min_by_key(|&j| (row[j], (from + j).abs_diff(expected), usize::MAX - j)).unwrap_or(0);
    from + best
}

/// Lower case with single spaces, to compare with a phrase.
fn plain(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Cuts off an end of `text` that could be the beginning of one of `phrases`. With `whole`, also a phrase that has
/// been said in full but has nothing after it yet.
fn hold<'a>(text: &str, phrases: impl Iterator<Item = &'a str>, whole: bool) -> &str {
    let phrases: Vec<String> = phrases.map(plain).filter(|p| !p.is_empty()).collect();
    // An end much longer than the longest phrase can't be the beginning of one.
    let Some(reach) = phrases.iter().map(|p| 2 * p.len() + 8).max() else { return text };
    let mut before = None;
    for (at, c) in text.char_indices() {
        let start = !c.is_whitespace() && before.is_none_or(|b: char| b.is_whitespace() || wide(b) || wide(c));
        before = Some(c);
        if !start || text.len() - at > reach {
            continue;
        }
        let end = plain(&text[at..]);
        let held = phrases.iter().any(|p| {
            let begun = p.strip_prefix(&end).and_then(|rest| rest.chars().next());
            let partly = begun.is_some_and(|next| next == ' ' || wide(next) || end.ends_with(wide));
            partly || (whole && end.trim_end_matches(['.', '!', '?', ',']) == p)
        });
        if held {
            return text[..at].trim_end();
        }
    }
    text
}

pub struct Live {
    lang: String,
    cleanup: bool,
    words: Vec<Word>,
    snippets: Vec<Snippet>,
    /// All words of the update before.
    before: Vec<String>,
    /// What has been given out.
    typed: Vec<Token>,
}

impl Live {
    pub fn new(lang: &str, cleanup: bool, words: Vec<Word>, snippets: Vec<Snippet>) -> Self {
        Self { lang: lang.into(), cleanup, words, snippets, before: Vec::new(), typed: Vec::new() }
    }

    /// The language turned out to be `lang`. Before the first words.
    pub fn set_language(&mut self, lang: &str) {
        self.lang = lang.into();
    }

    /// The text that has settled since the last call, with the space before it.
    pub fn update(&mut self, update: &Update) -> String {
        let open = &update.open[..update.open.len().saturating_sub(UNSURE)];
        let same = open
            .iter()
            .enumerate()
            .take_while(|(i, p)| self.before.get(update.committed.len() + i) == Some(&p.text))
            .count();
        let settled: Vec<&Piece> = update.committed.iter().chain(&open[..same]).collect();
        self.before = update.committed.iter().chain(&update.open).map(|p| p.text.clone()).collect();
        let target = tokens(&self.processed_start(&settled));
        self.give(&target)
    }

    /// What to show for an update: the text given out, and the words after it that may still change.
    pub fn preview(&self, update: &Update) -> (String, String) {
        let raw = join(update.committed.iter().chain(&update.open));
        let target = tokens(&text::process(&raw, &self.lang, self.cleanup, &self.words, &self.snippets));
        let rest = &target[align(&self.typed, &target)..];
        let written = |t: &[Token]| {
            let joined: String = t.iter().flat_map(|t| [t.sep.as_str(), t.text.as_str()]).collect();
            joined.trim_start().to_string()
        };
        let mut changing = written(rest);
        // Between the two parts goes what was between the words: a space, or line breaks.
        if let (false, Some(first)) = (self.typed.is_empty(), rest.first()) {
            changing.insert_str(0, &first.sep);
        }
        (written(&self.typed), changing)
    }

    /// What is still missing, now that `raw` is the whole recognized text.
    pub fn finish(&mut self, raw: &str) -> String {
        let target = tokens(&text::process(raw, &self.lang, self.cleanup, &self.words, &self.snippets));
        self.give(&target)
    }

    /// [`text::process`] for the beginning of a text: ends whose outcome depends on what follows are left off.
    fn processed_start(&self, pieces: &[&Piece]) -> String {
        let english = self.cleanup && self.lang == "en";
        let mut n = pieces.len();
        while self.cleanup && n > 0 {
            let word = |back: usize| n.checked_sub(back).map(|i| pieces[i].text.as_str());
            let is = |back: usize, what: &str| word(back).is_some_and(|w| w.eq_ignore_ascii_case(what));
            let comma = |back: usize| word(back).is_some_and(|w| w.ends_with(','));
            // A filler may follow a comma and take it away; "..." only goes when it ends the text.
            if comma(1) || word(1).is_some_and(|w| w.ends_with("...") || w.ends_with('…')) {
                n -= 1;
            // ", you know," is a filler
            } else if english && is(1, "you") && comma(2) {
                n -= 1;
            } else if english && is(1, "know") && is(2, "you") && comma(3) {
                n -= 2;
            } else {
                break;
            }
        }
        let raw = join(pieces[..n].iter().copied());
        let cleaned = if self.cleanup { text::clean(&raw, &self.lang) } else { raw.trim().to_string() };
        let heard = self.words.iter().map(|w| w.heard.as_deref().filter(|h| !h.trim().is_empty()).unwrap_or(&w.word));
        let spelled = text::apply_dictionary(hold(&cleaned, heard, false), &self.words);
        let triggers = self.snippets.iter().map(|s| s.trigger.as_str());
        text::apply_snippets(hold(&spelled, triggers, true), &self.snippets)
    }

    /// Gives out what `target` has beyond the text already given.
    fn give(&mut self, target: &[Token]) -> String {
        let at = align(&self.typed, target);
        let mut out = String::new();
        // A word already written may gain a full stop or comma: that only adds to it.
        if at == self.typed.len()
            && let (Some(last), Some(now)) = (self.typed.last_mut(), at.checked_sub(1).map(|i| &target[i]))
            && let Some(more) = now.text.strip_prefix(&last.text)
            && !more.is_empty()
            && !more.chars().any(char::is_alphanumeric)
        {
            out.push_str(more);
            last.text.clone_from(&now.text);
        }
        for token in &target[at..] {
            let mut token = token.clone();
            match self.typed.last() {
                None => token.sep.clear(),
                Some(last) => {
                    let joined = last.text.chars().next_back().is_some_and(wide) || token.text.starts_with(wide);
                    if token.sep.is_empty() && !joined {
                        token.sep.push(' ');
                    }
                }
            }
            out.push_str(&token.sep);
            out.push_str(&token.text);
            self.typed.push(token);
        }
        out
    }
}

/// Whether text must be pasted rather than typed: a typed line break is Enter, which sends a chat message, and a tab
/// moves to the next field.
pub fn needs_paste(text: &str) -> bool {
    text.chars().any(char::is_control)
}

/// Text waiting until it may be inserted.
#[derive(Default)]
pub struct Outbox {
    waiting: String,
    /// Whether any text has reached the app.
    pub inserted: bool,
}

impl Outbox {
    pub fn add(&mut self, text: &str) {
        self.waiting.push_str(text);
    }

    /// Inserts what waits, if that is allowed now. It stays if `insert` fails.
    pub fn send(&mut self, allowed: bool, insert: impl FnOnce(&str) -> bool) {
        if allowed && !self.waiting.is_empty() && insert(&self.waiting) {
            self.waiting.clear();
            self.inserted = true;
        }
    }

    /// What never got inserted.
    pub fn rest(&self) -> &str {
        &self.waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Words like this", and "|" between words written without a space.
    fn pieces(text: &str) -> Vec<Piece> {
        text.split_whitespace()
            .flat_map(|w| w.split('|').enumerate().map(|(i, t)| Piece { text: t.into(), join: i > 0 }))
            .collect()
    }

    fn update(committed: &str, open: &str) -> Update {
        Update { committed: pieces(committed), open: pieces(open) }
    }

    fn word(word: &str, heard: Option<&str>) -> Word {
        Word { id: 0, word: word.into(), heard: heard.map(Into::into) }
    }

    fn snippet(trigger: &str, body: &str) -> Snippet {
        Snippet { id: 0, trigger: trigger.into(), body: body.into() }
    }

    fn live() -> Live {
        let words = vec![word("Priyanka Raghunathan", Some("Priyankara Gunathan")), word("GitHub", None)];
        let snippets = vec![
            snippet("my calendar link", "https://cal.example/me"),
            snippet("my sign off", "Thanks,\nSam"),
            snippet("my email", "me@example.com"),
            snippet("my email address", "Me <me@example.com>"),
        ];
        Live::new("en", true, words, snippets)
    }

    /// Feeds `raw` one word at a time, each state twice, committing sentences once two more words follow.
    fn replay(live: &mut Live, raw: &str, commit: bool) -> Vec<String> {
        let all = pieces(raw);
        let mut given = Vec::new();
        for n in 1..=all.len() {
            let done = (0..n.saturating_sub(2)).rev().find(|&i| commit && all[i].text.ends_with(['.', '?', '!', '。']));
            let done = done.map_or(0, |i| i + 1);
            let state = Update { committed: all[..done].to_vec(), open: all[done..n].to_vec() };
            given.push(live.update(&state));
            given.push(live.update(&state));
        }
        given.push(live.finish(&join(&all)));
        given.retain(|g| !g.is_empty());
        given
    }

    #[test]
    fn without_revisions_the_pieces_add_up_to_the_final_text() {
        for raw in [
            "Yesterday I spent most of the day on the dashboard. The charts load much faster now.",
            "Um, so I think, uh, we should, you know, move the meeting to Friday, you know...",
            "It is fine, you know it works, and you, um, know that.",
            "Ask Priyankara Gunathan to push to github today and tell the team about it.",
            "Here is my calendar link for next week. My sign off",
            "Send it to my email address please and then to my email.",
            "Send it to my email. Then wait for my calendar to sync with the server.",
            "Wait... what did you say... I have no idea at all...",
            "My email.",
            "我|们|今|天|去|北|京。 天|气|很|好|我|们|走|吧",
        ] {
            for commit in [true, false] {
                let mut live = live();
                let given = replay(&mut live, raw, commit);
                let whole = text::process(&join(&pieces(raw)), "en", true, &live.words, &live.snippets);
                assert_eq!(given.concat(), whole, "{raw} {commit}");
            }
        }
    }

    #[test]
    fn text_arrives_while_speaking_without_the_last_words() {
        let mut live = live();
        assert_eq!(live.update(&update("", "Can you send me the report")), "");
        assert_eq!(live.update(&update("", "Can you send me the report before")), "Can you send me");
        assert_eq!(live.update(&update("", "Can you send me the report before lunch")), " the");
        // committed words go at once
        assert_eq!(live.update(&update("Can you send me the report before lunch.", "")), " report before lunch.");
    }

    #[test]
    fn a_phrase_or_trigger_is_never_half_written() {
        let mut live = live();
        let given = replay(&mut live, "Ask Priyankara Gunathan for my calendar link today, not my sign off", false);
        assert_eq!(given.concat(), "Ask Priyanka Raghunathan for https://cal.example/me today, not Thanks,\nSam");
        for piece in &given {
            assert!(!piece.contains("Priyankara") && !piece.contains("calendar") && !piece.contains("my"), "{piece}");
        }
        // the snippet's lines come as one piece, which is pasted rather than typed
        assert!(given.iter().any(|g| needs_paste(g) && g.contains("Thanks,\nSam")));
        assert!(!needs_paste("Thanks, Sam"));
        assert!(needs_paste("a\tb"));
    }

    #[test]
    fn a_revised_word_is_neither_repeated_nor_followed_by_a_gap() {
        let mut live = live();
        live.update(&update("", "Open the component and react. Now then"));
        let first = live.update(&update("", "Open the component and react. Now then please go"));
        assert_eq!(first, "Open the component and react. Now");
        // "react. Now" was "rename the" after all
        live.update(&update("", "Open the component and rename the state variable today"));
        let next = live.update(&update("", "Open the component and rename the state variable today please"));
        assert_eq!(next, " state");
        assert_eq!(
            live.finish("Open the component and rename the state variable today please."),
            " variable today please."
        );
    }

    #[test]
    fn a_changed_number_of_words_does_not_shift_the_rest() {
        let mut inserted = live();
        inserted.update(&update("Push it to get hub now.", ""));
        assert_eq!(inserted.finish("Push it to GitHub now. Then rest."), " Then rest.");
        let mut removed = live();
        removed.update(&update("We can not do that.", ""));
        assert_eq!(removed.finish("We really can not do that. Sorry."), " Sorry.");
        let mut shorter = live();
        shorter.update(&update("one two three four", ""));
        assert_eq!(shorter.update(&update("one two free", "")), "");
        assert_eq!(shorter.finish("one two free four five"), " five");
    }

    #[test]
    fn a_word_already_written_can_still_get_its_full_stop() {
        let mut live = live();
        assert_eq!(live.update(&update("We are done", "")), "We are done");
        assert_eq!(live.finish("We are done. Bye"), ". Bye");
    }

    #[test]
    fn words_without_spaces_stay_without_spaces() {
        let mut live = live();
        assert_eq!(live.update(&update("我|们|今|天", "")), "我们今天");
        assert_eq!(live.update(&update("我|们|今|天|很|好。", "")), "很好。");
        assert_eq!(live.finish("我们今天很好。走吧"), "走吧");
    }

    #[test]
    fn the_preview_shows_what_is_settled_and_what_may_change() {
        let mut live = live();
        let state = update("Can you send me", "the report before lunch");
        live.update(&state);
        assert_eq!(live.preview(&state), ("Can you send me".into(), " the report before lunch".into()));
    }

    #[test]
    fn the_preview_has_the_whole_dictation() {
        let mut live = live();
        let long = update(&"Some words to say. ".repeat(1000), "and more");
        live.update(&long);
        let (settled, changing) = live.preview(&long);
        assert_eq!(format!("{settled}{changing}"), join(long.committed.iter().chain(&long.open)));
        assert!(settled.len() > 18_000 && settled.starts_with("Some words"), "{}", settled.len());
    }

    #[test]
    fn the_preview_keeps_line_breaks_between_its_parts() {
        let mut live = live();
        live.update(&update("Bye.", ""));
        let state = update("Bye.", "my sign off");
        assert_eq!(live.preview(&state), ("Bye.".into(), " Thanks,\nSam".into()));
        let snippets = vec![snippet("new part", "\n\nNext part")];
        let mut live = Live::new("en", true, Vec::new(), snippets);
        live.update(&update("One.", ""));
        assert_eq!(live.preview(&update("One.", "new part")), ("One.".into(), " \n\nNext part".into()));
    }

    #[test]
    fn a_word_revised_early_in_a_long_dictation_does_not_lose_the_place() {
        let text = |from: usize, to: usize| (from..to).map(|i| format!("w{i}")).collect::<Vec<_>>().join(" ");
        let mut live = live();
        live.update(&update(&text(0, 500), ""));
        // one early word became two, and another was dropped
        let revised = text(0, 500).replace(" w7 ", " wu wv ").replace(" w300 ", " ");
        assert_eq!(live.finish(&format!("{revised} then more")), " then more");
    }

    #[test]
    fn text_waits_until_it_may_be_inserted() {
        let mut outbox = Outbox::default();
        let mut reached = String::new();
        outbox.add("Hello");
        outbox.send(false, |_| panic!("not now"));
        outbox.add(" there");
        outbox.send(true, |_| false); // it didn't work
        assert!(!outbox.inserted);
        assert_eq!(outbox.rest(), "Hello there");
        outbox.send(true, |t| {
            reached += t;
            true
        });
        assert!(outbox.inserted && outbox.rest().is_empty());
        assert_eq!(reached, "Hello there");
    }
}
