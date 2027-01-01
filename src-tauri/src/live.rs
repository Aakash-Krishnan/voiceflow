//! What may be inserted while the user is still speaking. Pure: it sees the recognizer's updates and gives out text.
//!
//! Text that has been given out is never taken back, because the user may have moved the cursor. So a word is given
//! out only once it has settled, and if the recognizer changes its mind later, this carries on after the matching
//! point.
use crate::{
    smart,
    text::{self, Options, Snippet, Word},
};

/// An open word has settled once this many updates in a row have had it, and all before it, at the same place.
const AGREE: usize = 3;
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
    /// Words after those that are only shown, never typed: a better recognizer has yet to write them.
    pub shown: Vec<Piece>,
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
pub(crate) fn wide(c: char) -> bool {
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

fn listed(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// How many of the first words of `a` and `b` are the same.
fn same_start(a: &[Token], b: &[Token]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| key(&a.text) == key(&b.text)).count()
}

/// The recognized words behind `tokens`.
fn spoken(tokens: &[Token]) -> Vec<Piece> {
    tokens.iter().enumerate().map(|(i, t)| Piece { text: t.text.clone(), join: i > 0 && t.sep.is_empty() }).collect()
}

/// A "-" or "2." that begins a line of a list.
fn list_marker(token: &Token) -> bool {
    let number = token.text.strip_suffix('.').is_some_and(|n| n.parse::<u8>().is_ok());
    // The first word of a text has nothing before it.
    token.text == "-" || (number && (token.sep.is_empty() || token.sep.contains('\n')))
}

/// Without a list marker at its end, whose item is held back.
fn without_marker(text: &str) -> &str {
    let last = tokens(text).pop();
    match last {
        Some(t) if list_marker(&t) => text.strip_suffix(&t.text).unwrap_or(text).trim_end(),
        _ => text,
    }
}

/// How far back [`Live::behind`] looks: more than is ever held back.
const HELD: usize = 40;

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
    options: Options,
    words: Vec<Word>,
    snippets: Vec<Snippet>,
    /// All words of the updates before, the latest first.
    before: [Vec<String>; AGREE - 1],
    /// What has been given out.
    typed: Vec<Token>,
    /// With formatting, the recognized words that the text given out was made from. Where to carry on is found by
    /// comparing recognized words, which formatting cannot confuse.
    seen: Vec<Token>,
}

impl Live {
    pub fn new(lang: &str, options: Options, words: Vec<Word>, snippets: Vec<Snippet>) -> Self {
        Self {
            lang: lang.into(),
            options,
            words,
            snippets,
            before: Default::default(),
            typed: Vec::new(),
            seen: Vec::new(),
        }
    }

    /// The language turned out to be `lang`. Before the first words.
    pub fn set_language(&mut self, lang: &str) {
        self.lang = lang.into();
    }

    /// The text that has settled since the last call, with the space before it.
    pub fn update(&mut self, update: &Update) -> String {
        let had = |i: usize, text: &String| self.before.iter().all(|words| words.get(i) == Some(text));
        let same = update.open.iter().enumerate().take_while(|(i, p)| had(update.committed.len() + i, &p.text)).count();
        let mut settled: Vec<&Piece> = update.committed.iter().chain(&update.open[..same]).collect();
        // A spoken line break or list item waits until its punctuation is final: typed as words, it can't be undone.
        if self.options.formats(&self.lang) {
            let all = update.committed.iter().chain(&update.open).chain(&update.shown);
            let words: Vec<&str> = all.map(|p| p.text.as_str()).collect();
            if let Some(at) = smart::unsettled_cue(&words, update.committed.len()) {
                settled.truncate(at);
            }
        }
        self.before.rotate_right(1);
        self.before[0] = update.committed.iter().chain(&update.open).map(|p| p.text.clone()).collect();
        let target = tokens(&self.processed_start(&settled));
        let raw = join(settled.iter().copied());
        let typed = self.typed.len();
        let out = self.give(&raw, &target);
        // Not for a full stop alone: an update may settle fewer words than have been typed.
        if self.typed.len() > typed && self.options.formats(&self.lang) {
            self.seen = self.behind(&raw, &target);
        }
        out
    }

    /// What to show for an update: the text given out, and the words after it that may still change.
    pub fn preview(&self, update: &Update) -> (String, String) {
        let raw = join(update.committed.iter().chain(&update.open).chain(&update.shown));
        let target = tokens(&text::process(&raw, &self.lang, self.options, &self.words, &self.snippets));
        let rest = &target[self.place(&raw, &target)..];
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
        let all = text::process(raw, &self.lang, self.options, &self.words, &self.snippets);
        // The space after a list marker that ends the text, or a line break asked for at the end: no word carries it.
        self.give(raw, &tokens(&all)) + &all[all.trim_end().len()..]
    }

    /// For a beginning of the recognized words, whose end is not the end of the dictation.
    fn inside(&self) -> Options {
        Options { press_enter: false, ..self.options }
    }

    /// The formatted text of some of the recognized words, which more follow.
    fn part(&self, raw: &str) -> String {
        text::process_part(raw, &self.lang, self.inside(), &self.words, &self.snippets)
    }

    /// [`text::process`] for the beginning of a text: ends whose outcome depends on what follows are left off.
    fn processed_start(&self, pieces: &[&Piece]) -> String {
        let cleanup = self.options.cleanup;
        let english = cleanup && self.lang == "en";
        let mut n = pieces.len();
        while cleanup && n > 0 {
            let word = |back: usize| n.checked_sub(back).map(|i| pieces[i].text.as_str());
            let is = |back: usize, what: &str| word(back).is_some_and(|w| w.eq_ignore_ascii_case(what));
            let comma = |back: usize| word(back).is_some_and(|w| w.ends_with(','));
            // A filler may follow a comma and take it away; "..." only goes when it ends the text.
            // Whether it leaves a full stop behind depends on what follows.
            let filler = english && word(1).is_some_and(|w| listed("um umm uh uhh erm uhm hmm", &key(w)));
            if filler || comma(1) || word(1).is_some_and(|w| w.ends_with("...") || w.ends_with('…')) {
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
        let formats = self.options.formats(&self.lang);
        let mut cleaned = if cleanup { text::cleaned(&raw, &self.lang, formats) } else { raw.trim().to_string() };
        if self.options.enters(&self.lang) {
            cleaned = text::hold_enter(&cleaned).to_string();
        }
        if formats {
            cleaned = smart::start(&cleaned);
        }
        let heard = self.words.iter().map(|w| w.heard.as_deref().filter(|h| !h.trim().is_empty()).unwrap_or(&w.word));
        let spelled = text::apply_dictionary(hold(&cleaned, heard, false), &self.words);
        let triggers = self.snippets.iter().map(|s| s.trigger.as_str());
        let held = hold(&spelled, triggers, true);
        text::apply_snippets(if formats { without_marker(held) } else { held }, &self.snippets)
    }

    /// Where to carry on in `target`, which was made from the recognized words `raw`.
    fn place(&self, raw: &str, target: &[Token]) -> usize {
        if !self.options.formats(&self.lang) {
            return align(&self.typed, target);
        }
        let said = tokens(raw);
        // The words dealt with, formatted as if nothing followed them. They are made from the same recognized words as
        // `target`, so a revision cannot make the two differ; only formatting can.
        let mut place = align(&self.seen, &said);
        // One word became two, as "Newline" into "New line", or a word came in before the last one: that last one is
        // the next, and has been typed.
        if let Some(last) = self.seen.last().map(|t| key(&t.text))
            && place.checked_sub(1).is_some_and(|i| key(&said[i].text) != last)
            && said.get(place).is_some_and(|t| key(&t.text) == last)
        {
            place += 1;
        }
        let dealt = join(&spoken(&said[..place]));
        let whole = tokens(&self.part(&dealt));
        // A word to come may have ruled out what was done to the end, such as a correction. Then `whole` is not how
        // `target` begins, or `target` does not go on with the next recognized word.
        let goes_on = match (target.get(whole.len()), said.get(place)) {
            (Some(written), Some(next)) => key(&written.text) == key(&next.text),
            _ => true,
        };
        if (same_start(&whole, target) < whole.len() || !goes_on)
            && let Some(at) = (1..=3).find_map(|more| self.with_context(&said, place, more, target))
        {
            return at;
        }
        let end = align(&whole, target);
        let mut at = same_start(&whole, target).min(end);
        // Carry on over words that are among them, however formatted. One that is not, such as the replacement in a
        // correction or a word that was held back, ends this.
        let mut rest = &whole[at..];
        for (i, token) in target.iter().enumerate().take(end).skip(at) {
            let word = key(&token.text);
            // Not looked for: "1." would be found in an amount such as "$1".
            if list_marker(token) {
                continue;
            }
            let Some(found) = rest.iter().position(|t| key(&t.text) == word) else { break };
            (rest, at) = (&rest[found + 1..], i + 1);
        }
        at
    }

    /// [`Live::place`] with the `more` words that follow the first `place` as context: they are formatted along, and
    /// what they become is taken off again. A snippet or the dictionary may make that other words than those said.
    /// Nothing if the rest still does not begin `target`.
    fn with_context(&self, said: &[Token], place: usize, more: usize, target: &[Token]) -> Option<usize> {
        let made = |words: &[Token]| tokens(&self.part(&join(&spoken(words))));
        let context = made(said.get(place..place + more)?);
        let whole = made(&said[..place + more]);
        let (rest, end) = whole.split_at(whole.len().checked_sub(context.len())?);
        let found =
            same_start(end, &context) == context.len() && !rest.is_empty() && same_start(rest, target) == rest.len();
        found.then_some(rest.len())
    }

    /// The beginning of `raw` that `target` was made from: without the words that are held back. It is the longest one
    /// whose formatting ends in the same words, without having any of them more often: "no, no, no," may end in a held
    /// one. The words before may be formatted differently: a list is only seen to be one once its second item is there.
    /// If there is no such one, the longest that ends in the last word of `target`, or all of them.
    fn behind(&self, raw: &str, target: &[Token]) -> Vec<Token> {
        let mut said = tokens(raw);
        // A word of symbols only, such as a snippet's "[↵]", counts as written: without it, the words that are held
        // back to make it would pass for typed. A list marker does not.
        let name = |t: &Token| Some(key(&t.text)).filter(|k| !k.is_empty()).unwrap_or_else(|| t.text.clone());
        let ending = |tokens: &[Token]| {
            let words = tokens.iter().rev().filter(|t| !list_marker(t)).map(name);
            words.take(3).collect::<Vec<_>>()
        };
        let wanted = ending(target);
        let count = |tokens: &[Token], word: &str| tokens.iter().filter(|t| name(t) == word).count();
        let ends_alike =
            |made: &[Token]| ending(made) == wanted && wanted.iter().all(|w| count(made, w) <= count(target, w));
        // Nothing held back, as most of the time: no need to format anything.
        if ends_alike(&said) {
            return said;
        }
        let least = said.len().saturating_sub(HELD);
        let found = (least + 1..=said.len()).rev().find(|&n| {
            let text = join(&spoken(&said[..n]));
            ends_alike(&tokens(&self.part(&text)))
        });
        let last = || said.iter().rposition(|t| Some(&name(t)) == wanted.first()).map(|i| i + 1);
        let n = found.or_else(last).unwrap_or(said.len());
        said.truncate(n);
        said
    }

    /// Gives out what `target` has beyond the text already given.
    fn give(&mut self, raw: &str, target: &[Token]) -> String {
        let at = self.place(raw, target);
        // With formatting, `at` counts words of `target`, of which there may be more or fewer than were typed.
        // The words before must be the same too, or this is another place where the last word occurs.
        let before = self.typed.len().min(3);
        let same =
            at >= before && same_start(&self.typed[self.typed.len() - before..], &target[at - before..at]) == before;
        let added = at == self.typed.len() || (self.options.formats(&self.lang) && same);
        let mut out = String::new();
        // A word already written may gain a full stop or comma: that only adds to it.
        if added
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
        Update { committed: pieces(committed), open: pieces(open), ..Default::default() }
    }

    fn word(word: &str, heard: Option<&str>) -> Word {
        Word { id: 0, word: word.into(), heard: heard.map(Into::into) }
    }

    fn snippet(trigger: &str, body: &str) -> Snippet {
        Snippet { id: 0, trigger: trigger.into(), body: body.into() }
    }

    const OPTIONS: Options = Options { cleanup: true, smart_format: true, press_enter: false };

    fn live() -> Live {
        let words = vec![word("Priyanka Raghunathan", Some("Priyankara Gunathan")), word("GitHub", None)];
        let snippets = vec![
            snippet("my calendar link", "https://cal.example/me"),
            snippet("my sign off", "Thanks,\nSam"),
            snippet("my email", "me@example.com"),
            snippet("my email address", "Me <me@example.com>"),
        ];
        Live::new("en", OPTIONS, words, snippets)
    }

    /// Feeds `raw` one word at a time, each state as often as it takes to settle, committing sentences once two more
    /// words follow.
    fn replay(live: &mut Live, raw: &str, commit: bool) -> Vec<String> {
        let all = pieces(raw);
        let mut given = Vec::new();
        for n in 1..=all.len() {
            let done = (0..n.saturating_sub(2)).rev().find(|&i| commit && all[i].text.ends_with(['.', '?', '!', '。']));
            let done = done.map_or(0, |i| i + 1);
            let state = Update { committed: all[..done].to_vec(), open: all[done..n].to_vec(), ..Default::default() };
            for _ in 0..AGREE {
                given.push(live.update(&state));
            }
        }
        given.push(live.finish(&join(&all)));
        given.retain(|g| !g.is_empty());
        given
    }

    #[test]
    fn typing_adds_up_where_a_filler_leaves_a_capital_or_a_full_stop() {
        for raw in [
            "This is working. Uh, can you make it?",
            "It is really fine, hmm. We can go now and then some.",
            "We can go now um. Then we left the office.",
            "I need um. the report before lunch today please.",
            "It is really fine, hmm.",
            "That is all. Um",
            "Come on Thursday. Um, no, Friday. Thanks a lot.",
        ] {
            for commit in [true, false] {
                for smart_format in [true, false] {
                    let mut live = live();
                    live.options = Options { smart_format, ..OPTIONS };
                    let given = replay(&mut live, raw, commit);
                    let whole = text::process(raw, "en", live.options, &live.words, &live.snippets);
                    assert_eq!(given.concat(), whole, "{raw} {commit} {smart_format}");
                }
            }
        }
    }

    #[test]
    fn words_only_to_be_shown_are_previewed_and_never_typed() {
        let mut live = live();
        let update = Update { committed: pieces("We met today."), shown: pieces("then we left"), ..Default::default() };
        let mut typed = live.update(&update);
        typed += &live.update(&update);
        assert_eq!(typed, "We met today.");
        assert_eq!(live.preview(&update), ("We met today.".into(), " then we left".into()));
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
            "Um, we met on Thursday, um, no, Friday. Then, you know, we left.",
            "Book it for Monday. Um, actually, make that Tuesday.",
            "Things to buy, bullet point milk, bullet point eggs. Thanks. New line. My sign off",
            "Bullet point my calendar link. Bullet point my email.",
            "Send it to my email on Monday, no, my sign off",
        ]
        .into_iter()
        .chain(smart::tests::CHANGED.map(|(said, _)| said))
        .chain(smart::tests::UNCHANGED)
        {
            for commit in [true, false] {
                for cleanup in [true, false] {
                    let options = Options { cleanup, ..OPTIONS };
                    let mut live = live();
                    live.options = options;
                    // The spoken formatting cases use no dictionary or snippets, which are slow to build in a test.
                    if smart::tests::UNCHANGED.contains(&raw) || smart::tests::CHANGED.iter().any(|c| c.0 == raw) {
                        live.words.clear();
                        live.snippets.clear();
                    }
                    let given = replay(&mut live, raw, commit);
                    let whole = text::process(&join(&pieces(raw)), "en", options, &live.words, &live.snippets);
                    assert_eq!(given.concat(), whole, "{raw} {commit} {cleanup}");
                }
            }
        }
    }

    #[test]
    fn with_press_enter_the_pieces_add_up_to_the_text_without_the_command() {
        for raw in [
            "Sounds good. Press enter.",
            "Sounds good, press enter",
            "See you there press enter",
            "Press enter.",
            "Press enter to continue and then wait for the page.",
            "Press the green button. I will press on. Then press, enter the code.",
            "Please press",
            "My sign off. Press enter.",
            "Bullet point milk. Bullet point eggs. Press enter.",
            "Things to buy, bullet point milk, bullet point press enter buttons. Thanks.",
            "First, open it. Second, press enter. Third, close it. Press enter.",
            "Thanks. New line. Press enter.",
            "We met on Thursday, no, Friday, press enter.",
            "Send it to my email, um, press enter.",
            "Press um enter",
            "Press enter press enter.",
        ] {
            for commit in [true, false] {
                for (cleanup, smart_format) in [(true, true), (true, false), (false, true), (false, false)] {
                    let options = Options { cleanup, smart_format, press_enter: true };
                    let mut live = live();
                    live.options = options;
                    let given = replay(&mut live, raw, commit);
                    let whole = text::process(raw, "en", options, &live.words, &live.snippets);
                    assert_eq!(given.concat(), whole, "{raw} {commit} {cleanup} {smart_format}");
                }
            }
        }
    }

    #[test]
    fn a_snippet_called_press_enter_is_typed_as_its_text() {
        let raw = "Then press enter.";
        for trigger in ["press enter", "then press enter"] {
            let mut live = live();
            live.options.press_enter = true;
            live.snippets = vec![snippet(trigger, "(done)")];
            let given = replay(&mut live, raw, false);
            let whole = text::process(raw, "en", live.options, &live.words, &live.snippets);
            assert_eq!(given.concat(), whole, "{trigger}");
            assert!(whole.contains("(done)"), "{whole}");
        }
    }

    #[test]
    fn a_snippet_of_symbols_is_not_taken_for_typed_while_its_trigger_is_held() {
        for body in ["[\u{21b5}]", "\u{2192}", ":)"] {
            for raw in [
                "Go on my arrow.",
                "Go on. My arrow.",
                "Go my arrow",
                "Go on my arrow and my arrow",
                "Please send it to the team today my arrow",
                "We met on Thursday, no, Friday my arrow",
            ] {
                let all = pieces(raw);
                for split in 0..=all.len() {
                    let mut live = live();
                    live.snippets = vec![snippet("my arrow", body)];
                    let mut given = live.update(&Update {
                        committed: all[..split].to_vec(),
                        open: Vec::new(),
                        ..Default::default()
                    });
                    given += &live.update(&Update { committed: all.clone(), open: Vec::new(), ..Default::default() });
                    given += &live.finish(raw);
                    let whole = text::process(raw, "en", live.options, &live.words, &live.snippets);
                    assert_eq!(given, whole, "{split}");
                }
            }
        }
    }

    #[test]
    fn a_dash_or_a_press_enter_that_is_only_words_still_adds_up() {
        for raw in [
            "Sounds good - press enter",
            "Sounds good, - press enter.",
            "Sounds good - and then we left.",
            "Sounds good -",
            "Should I press enter?",
            "Don't press enter.",
            "I forgot to press enter.",
            "She works in the press. Enter.",
            "Sounds good to you. Press enter.",
            "Then press enter.",
            "Thank you, press enter.",
            "see you press enter",
            "When you press enter.",
        ] {
            for commit in [true, false] {
                for (cleanup, smart_format) in [(true, true), (true, false), (false, true), (false, false)] {
                    let mut live = live();
                    live.options = Options { cleanup, smart_format, press_enter: true };
                    let given = replay(&mut live, raw, commit);
                    let whole = text::process(raw, "en", live.options, &live.words, &live.snippets);
                    assert_eq!(given.concat(), whole, "{raw} {commit} {cleanup} {smart_format}");
                }
            }
        }
    }

    #[test]
    fn a_one_word_snippet_or_entry_after_a_correction_repeats_nothing() {
        let corrections = [
            "We met on Thursday, no, Friday",
            "We met on Thursday. No, Friday",
            "Come on March 3, no, March 4",
            "The call is at 3 PM, sorry, 4 PM",
            "It costs $5, actually $6",
            "We need 9 chairs, make that 10 chairs",
            "Ask John, I mean James",
        ];
        for correction in corrections {
            for after in ["arrow", "arrow.", "arrow and then some more words"] {
                let raw = format!("{correction} {after}");
                let all = pieces(&raw);
                // a snippet with these bodies, and last a dictionary entry
                for body in [Some("done"), Some("Thanks,\nSam"), Some("\u{2192}"), None] {
                    let fresh = || {
                        let mut live = live();
                        live.snippets = body.map(|body| snippet("arrow", body)).into_iter().collect();
                        live.words = match body {
                            Some(_) => Vec::new(),
                            None => vec![word("done", Some("arrow"))],
                        };
                        live
                    };
                    let mut live = fresh();
                    let whole = text::process(&raw, "en", live.options, &live.words, &live.snippets);
                    for split in 0..=all.len() {
                        live = fresh();
                        let mut given = live.update(&Update {
                            committed: all[..split].to_vec(),
                            open: Vec::new(),
                            ..Default::default()
                        });
                        given +=
                            &live.update(&Update { committed: all.clone(), open: Vec::new(), ..Default::default() });
                        given += &live.finish(&raw);
                        assert_eq!(given, whole, "{raw} at once, {split}, {body:?}");
                    }
                    for commit in [true, false] {
                        let given = replay(&mut fresh(), &raw, commit);
                        assert_eq!(given.concat(), whole, "{raw} by agreement, {commit}, {body:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_command_is_never_typed() {
        let mut live = live();
        live.options.press_enter = true;
        assert_eq!(live.update(&update("Sounds good.", "Press")), "Sounds good.");
        assert_eq!(live.update(&update("Sounds good. Press enter.", "")), "");
        assert_eq!(live.finish("Sounds good. Press enter."), "");
    }

    #[test]
    fn press_enter_in_the_middle_is_typed_once_more_words_follow() {
        let mut live = live();
        live.options.press_enter = true;
        assert_eq!(live.update(&update("Now press enter", "")), "Now");
        assert_eq!(live.update(&update("Now press enter to go on.", "")), " press enter to go on.");
    }

    #[test]
    fn ordinary_sentences_are_not_delayed_by_smart_formatting() {
        for raw in [
            "Yesterday I spent most of the day on the dashboard. The charts load much faster now.",
            "Can you send me the report before lunch? I would like to read it on the train.",
            "We launched a new line of products and I wrote a new paragraph about them.",
            "It is fine, you know it works, and every bullet point should be short.",
        ] {
            for commit in [true, false] {
                let (mut on, mut off) = (live(), live());
                off.options.smart_format = false;
                assert_eq!(replay(&mut on, raw, commit), replay(&mut off, raw, commit), "{raw}");
            }
        }
    }

    /// One state, as often as it takes to settle: what that gives.
    fn settled(live: &mut Live, state: &Update) -> String {
        (0..AGREE).map(|_| live.update(state)).collect()
    }

    /// Interim states, each until it has settled, then the final text.
    fn revised(interim: &[&str], last: &str) -> String {
        let mut live = live();
        let mut typed = String::new();
        for open in interim {
            typed += &settled(&mut live, &update("", open));
        }
        typed + &live.finish(last)
    }

    #[test]
    fn a_line_break_recognized_late_loses_no_words() {
        let interim = ["Hi, Sam David.", "Hi Sam, new line thanks for the"];
        let last = "Hi, Sam, New Line, thanks for the update. New paragraph. See you on Monday.";
        let typed = revised(&interim, last);
        assert!(typed.contains("thanks for the update.\n\nSee you on Monday."), "{typed:?}");
        assert!(!typed.to_lowercase().contains("new line"), "{typed:?}");
    }

    #[test]
    fn a_list_item_recognized_late_loses_no_words() {
        let typed = revised(
            &["Things to buy. Bullet points milk and then"],
            "Things to buy. Bullet point milk and then eggs today.",
        );
        assert_eq!(typed, "Things to buy.\n- Milk and then eggs today");
    }

    #[test]
    fn words_typed_before_they_turn_out_to_be_a_cue_lose_nothing() {
        // as if already typed: the final punctuation of committed words can still change
        for (first, last, rest) in [
            ("Hi Sam new line thanks", "Hi Sam, new line, thanks for the update.", "for the update."),
            ("We met on Thursday no", "We met on Thursday, no, Friday at the office.", "Friday at the office."),
            ("I said first open", "I said. First, open it. Second, close it.", "Close it."),
        ] {
            let mut live = live();
            live.update(&update(first, ""));
            let typed = live.finish(last);
            assert!(typed.ends_with(rest), "{first:?}: {typed:?}");
        }
    }

    #[test]
    fn a_revision_does_not_repeat_what_was_typed() {
        for (first, last) in [
            ("Send a report to Bob today. We are done.", "Send the report to Bob today. We are actually done."),
            ("We are done.", "We are done, and gone."),
            ("See you on Monday", "See you on Monday."),
            ("Call my email address now", "Call my email address, now."),
            ("First. Alpha know Second um", "First, alpha no Second um, bullet. point"),
            ("Some words. First we go. Second we stay", "Some words. First, we go. Second, we stay here."),
        ] {
            let typed = |smart_format| {
                let mut live = live();
                live.options.smart_format = smart_format;
                let early = live.update(&update(first, ""));
                early + &live.finish(last)
            };
            let words = |text: &str| text.split_whitespace().map(key).filter(|w| w.parse::<u8>().is_err()).count();
            assert!(words(&typed(true)) <= words(&typed(false)), "{first:?} then {last:?}: {:?}", typed(true));
        }
    }

    #[test]
    fn a_held_word_that_repeats_the_ones_before_is_still_typed() {
        let mut live = live();
        let typed = live.update(&update("kilo. kilo, kilo kilo,", ""));
        assert_eq!(typed + &live.finish("kilo. kilo kilo kilo. golf"), "kilo. kilo, kilo kilo. golf");
    }

    #[test]
    fn a_full_stop_on_fewer_words_is_not_added_elsewhere() {
        let mut live = live();
        let mut typed = live.update(&update("mike hotel, mike", ""));
        typed += &live.update(&update("mike.", ""));
        typed += &live.finish("mike hotel, mike alpha.");
        assert_eq!(typed, "mike hotel, mike alpha.");
    }

    #[test]
    fn a_word_pushed_along_by_a_revision_is_not_typed_again() {
        for (first, last, typed) in [
            ("We are done.", "We are actually done.", "We are done."),
            (
                "Hi, Sam, Newline, thanks",
                "Hi, Sam, New Line, thanks for the update.",
                "Hi, Sam,\nthanks for the update.",
            ),
        ] {
            let mut live = live();
            let early = live.update(&update(first, ""));
            assert_eq!(early + &live.finish(last), typed, "{first:?} then {last:?}");
        }
    }

    #[test]
    fn a_word_that_rules_out_a_correction_and_is_held_repeats_nothing() {
        let check = |raw: &str| {
            for commit in [true, false] {
                let snippets = vec![snippet("my email", "me@example.com")];
                let words = vec![word("Visual Studio", Some("visual studio"))];
                let mut live = Live::new("en", OPTIONS, words.clone(), snippets.clone());
                let given = replay(&mut live, raw, commit);
                let whole = text::process(&join(&pieces(raw)), "en", OPTIONS, &words, &snippets);
                assert_eq!(given.concat(), whole, "{raw} {commit}");
            }
        };
        check("I said Monday, actually, Friday bullet point was the plan.");
        check("Friday, actually, Friday 3");
        check("Friday. no, Friday 5 that,");
        for before in ["", "We could ship ", "All is well. We could ship "] {
            for correction in ["Monday, actually, Friday", "2 PM, sorry, 3 PM", "John, I mean Sarah"] {
                for after in
                    ["my", "my team says.", "my email", "visual effects are done.", "visual studio", "3", "new"]
                {
                    check(&format!("{before}{correction} {after}"));
                }
            }
        }
    }

    #[test]
    fn a_list_of_snippets_is_not_typed_again() {
        let snippets = vec![snippet("naïve plan", "C++ & (naïve) $1"), snippet("my sign off", "Thanks,\nSam")];
        for commit in [true, false] {
            let mut live = Live::new("en", OPTIONS, Vec::new(), snippets.clone());
            let raw = "First, naïve plan. Second, My Sign Off.";
            let given = replay(&mut live, raw, commit);
            assert_eq!(given.concat(), text::process(raw, "en", OPTIONS, &[], &snippets), "{commit}");
        }
    }

    #[test]
    fn a_number_revised_before_its_correction_is_not_lost() {
        for (first, last, typed) in [
            (
                "We planned for forty",
                "We planned for 40 people, actually 55 people, so order more food.",
                "We planned for forty 55 people, so order more food.",
            ),
            (
                "The total is thirty",
                "The total is 30 dollars, sorry, 50 dollars for both.",
                "The total is thirty 50 dollars for both.",
            ),
        ] {
            let mut live = live();
            let early = live.update(&update(first, ""));
            assert_eq!(early + &live.finish(last), typed);
        }
    }

    /// The words that formatting never touches.
    const PLAIN: &str = "alpha bravo delta echo golf hotel kilo lima";

    /// Words that smart formatting may take out, or put something else for.
    const CUES: &str = "new line paragraph newline bullet point points first second third fourth fifth sixth seventh \
        eighth ninth tenth firstly secondly finally number no wait weight sorry actually i mean meant make that or";

    /// The words of a text that formatting never takes out or puts in, leaving aside how a cue word was misheard.
    fn content(text: &str) -> Vec<String> {
        let words = text.split_whitespace().map(key);
        words.filter(|w| !w.is_empty() && !listed(CUES, w) && !listed("um uh one two 1 2 3 know lying", w)).collect()
    }

    #[test]
    fn revised_punctuation_case_and_cue_words_lose_and_repeat_no_words() {
        const PARTS: [&str; 22] = [
            "alpha",
            "bravo",
            "delta",
            "echo",
            "golf",
            "hotel",
            "kilo",
            "lima",
            "Thursday",
            "Friday",
            "20 chairs",
            "new line",
            "new paragraph",
            "bullet point",
            "First",
            "Second",
            "Number one",
            "no",
            "no wait",
            "I mean",
            "um",
            "make that",
        ];
        let mut seed = 0x2545_f491_u64;
        let mut roll = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for case in 0..200 {
            let said: Vec<&str> = (0..2 + roll(9)).flat_map(|_| PARTS[roll(PARTS.len())].split(' ')).collect();
            // one way the recognizer may write what was said
            let mut heard = || {
                let words = said.iter().map(|&word| {
                    let word = match (word, roll(6)) {
                        ("point", 0) => "points",
                        ("line", 0) => "lying",
                        ("no", 0) => "know",
                        _ => word,
                    };
                    let word = if roll(5) == 0 { word.to_lowercase() } else { word.to_string() };
                    word + ["", "", "", ",", "."][roll(5)]
                });
                words.collect::<Vec<_>>().join(" ")
            };
            let states: Vec<String> =
                (1..=said.len()).map(|n| heard().split(' ').take(n).collect::<Vec<_>>().join(" ")).collect();
            let last = heard();
            let mut live = Live::new("en", OPTIONS, Vec::new(), Vec::new());
            let mut typed = String::new();
            for state in &states {
                typed += &settled(&mut live, &update("", state));
            }
            typed += &live.finish(&last);
            let (have, wanted) = (content(&typed), content(&text::process(&last, "en", OPTIONS, &[], &[])));
            let mut rest = have.iter();
            let story = format!("case {case}: {states:?} then {last:?} typed {typed:?}");
            for word in &wanted {
                assert!(rest.any(|w| w == word), "{word:?} lost, {story}");
            }
            // Revisions of punctuation and case never make plain text repeat, with or without formatting.
            let count = |words: &[String], word: &str| words.iter().filter(|w| *w == word).count();
            for word in PLAIN.split_whitespace() {
                assert!(count(&have, word) <= count(&wanted, word), "{word:?} repeated, {story}");
            }
        }
    }

    #[test]
    fn a_command_at_the_end_is_typed_when_the_dictation_ends() {
        for (raw, typed) in [
            ("Bullet point.", "- "),
            ("New line.", "\n"),
            ("New paragraph.", "\n\n"),
            ("Things to buy. Bullet point.", "Things to buy.\n- "),
            ("Thanks. New line.", "Thanks.\n"),
        ] {
            for commit in [true, false] {
                assert_eq!(replay(&mut live(), raw, commit).concat(), typed, "{raw} {commit}");
            }
        }
    }

    #[test]
    fn a_correction_is_typed_only_in_its_final_form() {
        let mut live = live();
        let given = replay(&mut live, "The call is at 3 PM, sorry, 4 PM tomorrow.", false);
        assert_eq!(given.concat(), "The call is at 4 PM tomorrow.");
        assert!(given.iter().all(|g| !g.contains('3') && !g.contains("sorry")), "{given:?}");
    }

    #[test]
    fn a_word_is_typed_once_three_updates_in_a_row_have_it() {
        let mut live = live();
        assert_eq!(live.update(&update("", "Can you send me the report")), "");
        assert_eq!(live.update(&update("", "Can you send me the report before")), "");
        assert_eq!(live.update(&update("", "Can you send me the report before lunch")), "Can you send me the report");
        // two of the last three differ
        assert_eq!(live.update(&update("", "Can you send me the report before launch")), " before");
        assert_eq!(live.update(&update("", "Can you send me the report before lunch today")), "");
        // committed words go at once
        assert_eq!(live.update(&update("Can you send me the report before lunch.", "")), " lunch.");
    }

    /// As English Plus gives words out: any number of them, with the next ones only shown.
    #[test]
    fn words_given_out_up_to_any_word_add_up_to_the_final_text() {
        for raw in [
            "Yesterday I spent most of the day on the dashboard. The charts load much faster now.",
            "Ask Priyankara Gunathan to push to github today and tell the team about it.",
            "Here is my calendar link for next week. My sign off",
            "Send it to my email address please and then to my email.",
            "Um, we met on Thursday, um, no, Friday. Then, you know, we left.",
            "Things to buy, bullet point milk, bullet point eggs. Thanks. New line. My sign off",
            "Hi Sam. New line. Thanks for the update. New paragraph. See you on Monday.",
            "It is really fine, hmm. We can go now and then some.",
            "Sounds good, press enter",
        ]
        .into_iter()
        .chain(smart::tests::CHANGED.map(|(said, _)| said))
        .chain(smart::tests::UNCHANGED)
        {
            let all = pieces(raw);
            for press_enter in [false, true] {
                // every word, and every second and third, so that a prefix grows by more than one too
                for step in 1..=3 {
                    let mut live = live();
                    live.options = Options { press_enter, ..OPTIONS };
                    if smart::tests::UNCHANGED.contains(&raw) || smart::tests::CHANGED.iter().any(|c| c.0 == raw) {
                        live.words.clear();
                        live.snippets.clear();
                    }
                    let mut given = String::new();
                    for n in (1..all.len()).step_by(step) {
                        // the last word of a pass is never given out, so there is always one to show
                        let state = Update {
                            committed: all[..n].to_vec(),
                            shown: all[n..(n + 1 + step % 2).min(all.len())].to_vec(),
                            ..Default::default()
                        };
                        given += &live.update(&state);
                    }
                    given += &live.finish(raw);
                    let whole = text::process(raw, "en", live.options, &live.words, &live.snippets);
                    assert_eq!(given, whole, "{raw} {step} {press_enter}");
                }
            }
        }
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
        let first = settled(&mut live, &update("", "Open the component and react. Now"));
        assert_eq!(first, "Open the component and react. Now");
        // "react. Now" was "rename the" after all
        let next = settled(&mut live, &update("", "Open the component and rename the state"));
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
        let mut live = Live::new("en", OPTIONS, Vec::new(), snippets);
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
