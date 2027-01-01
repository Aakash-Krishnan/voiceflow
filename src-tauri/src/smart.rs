//! Smart formatting, for English: spoken lists, line breaks and self-corrections become written text. Pure.
//!
//! The rules are careful: a case they miss costs little, a sentence changed by mistake costs a lot.
//!
//! [`format`] reads a whole text. [`start`] reads the beginning of one, for typing while the user speaks, and gives
//! only what no later word can change. The one exception: it may leave off the full stop or comma at the end of a
//! list item, which can still be added to a word already typed.

/// The second item of a list begins at most this many words after the first one's text does.
const REACH: usize = 15;

const WEEKDAYS: &str = "monday tuesday wednesday thursday friday saturday sunday";
const MONTHS: &str = "january february march april may june july august september october november december";
const NUMBERS: &str = "one two three four five six seven eight nine ten eleven twelve twenty thirty forty fifty";
const ORDINALS: [&str; 10] =
    ["first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth"];
/// Capitalised words that are not names.
const NOT_NAMES: &str = "i a an the this that these those it we they he she you so and but or yes no ok okay thanks \
    thank hi hello hey dear please sorry actually well then there here what who when where why how if not also maybe";
/// What may follow a replacement that no punctuation follows. Anything else could make it part of a new sentence.
const AFTER: &str = "at in on for before after tomorrow today tonight please instead morning afternoon evening";
/// The same, for a correction that follows a full stop.
const AFTER_STOP: &str = "at in on for before after";
/// Words that may be said again with the replacement: "on Monday, no, on Tuesday".
const REPEATED: &str = "on at in by to for";
const DETERMINERS: &str = "a an the this that these those my your his her its our their another each every any some \
    no one brand whole entire entirely completely first second third next last other same main single key new final \
    only of";
/// Words before an unpunctuated "bullet point" that begins a list, which show that it is used as a verb or talked
/// about.
const VERB_BEFORE_BULLET: &str = "you to please i i'll we we'll can could will would should let's lets gonna and see \
    in on at from with under per";
/// Words before which "bullet point" is never a cue: "bullet point these".
const NEVER_AFTER_BULLET: &str = "this these that those it them";
/// Words after "bullet point" that make it part of a sentence.
const AFTER_BULLET: &str = "is are was were will would should can could has have had does do of list lists about \
    in on that which and or format style form support summary presentation";
/// What the recognizers write for "bullet point" when they mishear it. It counts only where the two words stand alone,
/// between punctuation. Left out, as each may well be a sentence or a name of its own: "brief points", "brief pond",
/// "unit points", "unit pond", "billet pond", "gillette pond", "millet pond" and "pullet pond".
const MISHEARD: [&str; 21] = [
    "brief point",
    "brief pawn",
    "bullet pawn",
    "bullet pond",
    "bullets point",
    "bullets pawn",
    "bullets pond",
    "billet point",
    "billet points",
    "billet pawn",
    "gillette point",
    "gillette points",
    "gillette pawn",
    "millet point",
    "millet points",
    "millet pawn",
    "pullet point",
    "pullet points",
    "pullet pawn",
    "unit point",
    "unit pawn",
];
/// Hesitations, as cleanup knows them.
const FILLERS: &str = "um umm uh uhh erm uhm hmm";

/// Corrections that may follow a comma, longest first.
const SOFT: [&str; 22] = [
    "no actually make that",
    "no wait make that",
    "no wait i meant",
    "no actually i meant",
    "actually make that",
    "actually i meant",
    "sorry i meant",
    "sorry i mean",
    "no make that",
    "no i meant",
    "no i mean",
    "no actually",
    "make that",
    "no wait",
    "no weight", // how the recognizer may hear "no wait"
    "no sorry",
    "i meant",
    "i mean",
    "actually",
    "sorry",
    "or actually",
    "no",
];
/// Weaker ones that may follow a full stop when the replacement is all that is left of the sentence: "No, Friday."
const ALONE: [&str; 5] = ["no actually", "no sorry", "no", "sorry", "actually"];
/// The ones clear enough to follow a full stop.
const STRONG: [&str; 12] = [
    "sorry i meant",
    "no actually make that",
    "no wait make that",
    "no wait i meant",
    "no actually i meant",
    "actually make that",
    "actually i meant",
    "no make that",
    "no i meant",
    "make that",
    "no wait",
    "i meant",
];

/// A word as written, with the space before it.
#[derive(Clone)]
struct Word {
    sep: String,
    text: String,
}

impl Word {
    /// Without the punctuation after it.
    fn body(&self) -> &str {
        self.text.trim_end_matches(['.', ',', '!', '?', ';', ':', '…'])
    }
    fn punct(&self) -> &str {
        &self.text[self.body().len()..]
    }
    /// In lower case, without punctuation around it.
    fn core(&self) -> String {
        self.body().trim_matches(['"', '“', '”', '\'', '(', ')']).to_lowercase()
    }
    fn is(&self, list: &str) -> bool {
        let core = self.core();
        list.split_whitespace().any(|w| w == core)
    }
    fn capital(&self) -> bool {
        self.text.chars().next().is_some_and(char::is_uppercase)
    }
    /// Such as a name: a capital and then small letters.
    fn title(&self) -> bool {
        let mut chars = self.body().chars();
        chars.next().is_some_and(char::is_uppercase) && chars.clone().next().is_some() && chars.all(char::is_lowercase)
    }
    fn ends_sentence(&self) -> bool {
        // "p.m." has a full stop of its own.
        self.punct().contains(['.', '!', '?', '…']) && !self.body().contains('.')
    }
    fn capitalize(&mut self) {
        let mut chars = self.text.chars();
        if let Some(first) = chars.next() {
            self.text = first.to_uppercase().chain(chars).collect();
        }
    }
}

fn words(text: &str) -> Vec<Word> {
    let mut all: Vec<Word> = Vec::new();
    let mut sep = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            sep.push(c);
        } else if let Some(last) = all.last_mut().filter(|_| sep.is_empty()) {
            last.text.push(c);
        } else {
            all.push(Word { sep: std::mem::take(&mut sep), text: c.into() });
        }
    }
    all
}

/// A number in figures: whether it is an ordinal such as "9th", and the sign before it. Numbers in words are not
/// counted: "one" is too common to hold back.
fn number(word: &Word) -> Option<(bool, Option<char>)> {
    let core = word.core();
    let sign = core.chars().next().filter(|c| matches!(c, '$' | '£' | '€' | '₹'));
    let rest = &core[sign.map_or(0, char::len_utf8)..];
    let (figures, ordinal) = ["st", "nd", "rd", "th"]
        .iter()
        .find_map(|end| rest.strip_suffix(end))
        .map_or((rest.strip_suffix('%').unwrap_or(rest), false), |figures| (figures, true));
    let valid = figures.starts_with(|c: char| c.is_ascii_digit())
        && figures.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ':'));
    valid.then_some((ordinal, sign))
}

/// "PM" and "p.m.", "chair" and "chairs" are the same unit.
fn unit(word: &Word) -> String {
    let unit = word.core().replace('.', "");
    unit.strip_suffix('s').unwrap_or(&unit).to_string()
}

/// What a correction may replace.
enum Kind {
    Day,
    /// A month and a day of it.
    Date,
    Number {
        class: (bool, Option<char>),
        unit: Option<String>,
    },
    /// The name, in lower case.
    Name(String),
}

/// The replaceable words at the end of `text`, and how many they are.
fn last_unit(text: &[Word]) -> Option<(Kind, usize)> {
    let (last, before) = text.split_last()?;
    let previous = before.last();
    let month = |w: &&Word| w.capital() && w.punct().is_empty() && w.is(MONTHS);
    if last.capital() && last.is(WEEKDAYS) {
        return Some((Kind::Day, 1));
    }
    if let Some(class) = number(last) {
        return Some(match previous.filter(month) {
            Some(_) => (Kind::Date, 2),
            None => (Kind::Number { class, unit: None }, 1),
        });
    }
    if let Some(class) = previous.filter(|w| w.punct().is_empty()).and_then(number) {
        return Some((Kind::Number { class, unit: Some(unit(last)) }, 2));
    }
    // One capitalised word in the middle of a sentence, and not the end of a longer name such as "New York".
    let name = last.title()
        && !last.is(NOT_NAMES)
        && !last.is(MONTHS)
        && previous.is_some_and(|w| !w.ends_sentence() && !w.capital());
    name.then(|| (Kind::Name(last.core()), 1))
}

#[derive(PartialEq)]
enum Fit {
    Yes,
    No,
    /// Words still to come decide it.
    More,
}

/// Whether `after` begins with something of the same kind, to be put in its place. `stopped`: the correction follows a
/// full stop. `alone`: it must be the whole rest of its sentence.
fn fits(kind: &Kind, after: &[Word], stopped: bool, alone: bool, complete: bool) -> Fit {
    let open = if complete { Fit::No } else { Fit::More };
    let Some(first) = after.first() else { return open };
    // What comes after the replacement says whether it is one. `bare`: it may also be followed by other words.
    let follows = |length: usize, bare: bool| {
        let punct = after[length - 1].punct();
        // A comma after a name may begin a list or a new clause.
        let strict = stopped || matches!(kind, Kind::Name(_));
        if punct.contains(['.', '!', '?', '…']) || (!punct.is_empty() && !strict && !alone) {
            return Fit::Yes;
        }
        match after.get(length) {
            Some(next) if bare && !alone && next.is(if stopped { AFTER_STOP } else { AFTER }) => Fit::Yes,
            Some(_) => Fit::No,
            None if complete => Fit::Yes,
            None => Fit::More,
        }
    };
    match kind {
        Kind::Day if first.capital() && first.is(WEEKDAYS) => follows(1, true),
        Kind::Date if first.capital() && first.punct().is_empty() && first.is(MONTHS) => match after.get(1) {
            Some(day) if number(day).is_some() => follows(2, true),
            Some(_) => Fit::No,
            None => open,
        },
        Kind::Number { class, unit: wanted } if number(first) == Some(*class) => match wanted {
            // Without a unit or a sign such as "$", the number must end the clause: "9, actually 10 on weekends".
            None => follows(1, class.1.is_some()),
            Some(_) if !first.punct().is_empty() => Fit::No,
            Some(wanted) => match after.get(1) {
                Some(second) if unit(second) == *wanted => follows(2, true),
                Some(_) => Fit::No,
                None => open,
            },
        },
        Kind::Name(name)
            if first.title()
                && first.core() != *name
                && !first.is(NOT_NAMES)
                && !first.is(MONTHS)
                && !first.is(WEEKDAYS) =>
        {
            follows(1, true)
        }
        _ => Fit::No,
    }
}

/// The words of the last sentence of `text`, last first.
fn sentence(text: &[Word]) -> impl Iterator<Item = &Word> {
    text.iter().rev().take_while(|w| !w.ends_sentence())
}

/// Whether the number at the end of `text` closes a range: "between 1 and 10", "from 2 to 5".
fn ends_range(text: &[Word], length: usize) -> bool {
    let earlier = &text[..text.len() - length];
    let Some(joint) = earlier.last() else { return false };
    let opening = match joint.core().as_str() {
        "and" => "between",
        "to" => "from",
        _ => return false,
    };
    sentence(earlier).any(|w| w.is(opening))
}

/// Whether the sentence `text` ends with says that something is not so, where its last `length` words are.
fn negated(text: &[Word], length: usize) -> bool {
    let negation = |w: &Word| {
        let core = w.core();
        matches!(core.as_str(), "not" | "never" | "no" | "nor" | "cannot")
            || core.ends_with("n't")
            || core.ends_with("n’t")
    };
    let earlier = &text[..text.len() - length];
    sentence(earlier).chain(&text[earlier.len()..]).any(negation)
}

enum Change {
    Keep,
    /// The last `length` words of the text may yet be replaced.
    Wait(usize),
    /// Drop the last `length` words and the `marker` words that follow them.
    Replace {
        length: usize,
        marker: usize,
    },
}

/// Whether the words in `rest` correct the end of `text`.
fn correction(text: &[Word], rest: &[Word], complete: bool) -> Change {
    let Some(last) = text.last() else { return Change::Keep };
    let punct = last.punct();
    if punct.is_empty() {
        // A number may still get its unit, and a month its day.
        let month = |w: &Word| w.capital() && w.punct().is_empty() && w.is(MONTHS);
        if complete || !rest.is_empty() {
            return Change::Keep;
        }
        let dated = number(last).is_some() && text.len() > 1 && month(&text[text.len() - 2]);
        return match (dated, number(last).is_some() || month(last)) {
            (true, _) => Change::Wait(2),
            (_, true) => Change::Wait(1),
            _ => Change::Keep,
        };
    }
    let phrases: &[&str] = match punct {
        // ".," is the end of "p.m.,"
        "," | ".," => &SOFT,
        "." => &STRONG,
        _ => return Change::Keep,
    };
    let Some((kind, length)) = last_unit(text) else { return Change::Keep };
    if negated(text, length) || (matches!(kind, Kind::Number { .. }) && ends_range(text, length)) {
        return Change::Keep;
    }
    let before = text.len().checked_sub(length + 1).map(|i| &text[i]);
    let mut undecided = rest.is_empty();
    let alone: &[&str] = if punct == "." { &ALONE } else { &[] };
    let weak = alone.iter().map(|p| (p, true));
    for (phrase, alone) in phrases.iter().map(|p| (p, false)).chain(weak) {
        let count = phrase.split(' ').count();
        let said = phrase.split(' ').zip(rest).all(|(want, w)| w.core() == want && matches!(w.punct(), "" | ","));
        if !said {
            continue;
        }
        if rest.len() < count {
            undecided = true;
            continue;
        }
        // "no Friday flights" is not a correction: the recognizer sets one apart with a comma.
        if (alone || phrase.ends_with("no") || phrase.ends_with("sorry")) && rest[count - 1].punct() != "," {
            continue;
        }
        // Only "I mean" says that one name was meant for another, and "I mean, Honestly" says something else.
        if matches!(kind, Kind::Name(_)) && !(phrase.contains("i mean") && rest[count - 1].punct().is_empty()) {
            continue;
        }
        let mut marker = count;
        if rest
            .get(count)
            .is_some_and(|w| w.punct().is_empty() && w.is(REPEATED) && before.is_some_and(|b| b.core() == w.core()))
        {
            marker += 1;
        }
        match fits(&kind, &rest[marker..], punct == ".", alone, complete) {
            Fit::Yes => return Change::Replace { length, marker },
            Fit::More => undecided = true,
            Fit::No => {}
        }
    }
    if undecided && !complete { Change::Wait(length) } else { Change::Keep }
}

/// Applies self-corrections. Also says whether an end was left off because it isn't decided yet.
fn correct(input: Vec<Word>, complete: bool) -> (Vec<Word>, bool) {
    let mut text: Vec<Word> = Vec::new();
    let mut i = 0;
    let mut input = input;
    while i < input.len() {
        text.push(input[i].clone());
        i += 1;
        match correction(&text, &input[i..], complete) {
            Change::Keep => {}
            Change::Wait(length) => {
                // Only the end of the text can be open, so nothing decided comes after these words.
                text.truncate(text.len() - length);
                return (text, true);
            }
            Change::Replace { length, marker } => {
                let start = text.len() - length;
                let sep = text[start].sep.clone();
                text.truncate(start);
                i += marker;
                if let Some(first) = input.get_mut(i) {
                    first.sep = sep;
                }
            }
        }
    }
    (text, false)
}

fn sentence_start(text: &[Word], i: usize) -> bool {
    i == 0 || text[i - 1].ends_sentence()
}

/// "First," or "Number one," at the start of a sentence: its style, number and length in words.
fn item_marker(text: &[Word], i: usize) -> Option<(bool, usize, usize)> {
    if !sentence_start(text, i) {
        return None;
    }
    let word = &text[i];
    // "Finally," is number 0: the last item of a list that is under way.
    if word.core() == "finally" {
        return (word.capital() && matches!(word.punct(), "," | ":")).then_some((false, 0, 1));
    }
    if let Some(n) = ORDINALS.iter().position(|o| *o == word.core()) {
        return (word.capital() && matches!(word.punct(), "," | ":")).then_some((false, n + 1, 1));
    }
    let value = text.get(i + 1).filter(|w| matches!(w.punct(), "," | "." | ":"))?;
    if word.core() != "number" || !word.punct().is_empty() {
        return None;
    }
    let core = value.core();
    let n = NUMBERS.split_whitespace().take(10).position(|w| w == core).map(|at| at + 1);
    let n = n.or_else(|| core.parse().ok().filter(|n| (1..=10).contains(n)))?;
    Some((true, n, 2))
}

/// The items of the numbered lists, by where they begin: number and marker length. Also where the text stops being
/// decided, if it is not complete.
fn numbered(text: &[Word], complete: bool) -> (Vec<(usize, usize, usize)>, usize) {
    let mut items: Vec<(usize, usize, usize)> = Vec::new();
    let mut end = text.len();
    // Only with text after it is it an item.
    let item = |i: usize| item_marker(text, i).filter(|(.., length)| i + length < text.len());
    let mut i = 0;
    while i < text.len() {
        let Some((style, 1, length)) = item_marker(text, i) else {
            i += 1;
            continue;
        };
        let last = i + length + REACH;
        let second = (i + length + 1..=last.min(text.len().saturating_sub(1)))
            .find(|&j| item(j).is_some_and(|(s, n, _)| s == style && n == 2));
        let Some(mut at) = second else {
            if !complete && text.len() <= last + length {
                end = end.min(i);
            }
            i += 1;
            continue;
        };
        items.push((i, 1, length));
        let mut n = 2;
        while let Some((_, said, length)) = item(at) {
            items.push((at, n, length));
            if said == 0 {
                break;
            }
            n += 1;
            let next = (at + length + 1..text.len())
                .find(|&j| item_marker(text, j).is_some_and(|(s, m, _)| s == style && (m == n || m <= 1)));
            match next.filter(|&j| item(j).is_some_and(|(_, m, _)| m == n || m == 0)) {
                Some(j) => at = j,
                None => break,
            }
        }
        i = at + 1;
    }
    if !complete && let Some(last) = text.len().checked_sub(1) {
        // A marker with nothing after it yet, or one that is only half there.
        let half = sentence_start(text, last) && text[last].core() == "number" && text[last].punct().is_empty();
        if half || item_marker(text, last).is_some() {
            end = end.min(last);
        } else if last > 0 && item_marker(text, last - 1).is_some_and(|(.., length)| length == 2) {
            end = end.min(last - 1);
        }
    }
    (items, end)
}

/// The word before `i`, unless punctuation sets it apart.
fn leads_to(text: &[Word], i: usize, list: &str) -> bool {
    i.checked_sub(1).is_some_and(|p| text[p].punct().is_empty() && text[p].is(list))
}

enum Cue {
    No,
    Yes,
    /// Words still to come decide it.
    More,
}

/// How the cue for a list item was written.
#[derive(Clone, Copy, PartialEq)]
enum Said {
    /// "Bullet point".
    One,
    /// "Bullet points", which is also how one talks about them.
    Many,
    /// One of [`MISHEARD`].
    Misheard,
}

/// Whether punctuation, or the start of the text, sets the word at `i` apart from what comes before.
fn apart_before(text: &[Word], i: usize) -> bool {
    i == 0 || !text[i - 1].punct().is_empty()
}

fn misheard(first: &Word, second: &Word) -> bool {
    let (first, second) = (first.core(), second.core());
    MISHEARD.iter().any(|m| m.split_once(' ') == Some((first.as_str(), second.as_str())))
}

/// The cue that begins at the word at `i`, and how many words it is.
fn said_at(text: &[Word], i: usize) -> Option<(Said, usize)> {
    let word = &text[i];
    match word.core().as_str() {
        "bulletpoint" => return Some((Said::One, 1)),
        "bulletpoints" => return Some((Said::Many, 1)),
        _ => {}
    }
    let next = text.get(i + 1).filter(|_| word.punct().is_empty())?;
    match (word.core().as_str(), next.core().as_str()) {
        ("bullet", "point") => Some((Said::One, 2)),
        ("bullet", "points") => Some((Said::Many, 2)),
        _ => misheard(word, next).then_some((Said::Misheard, 2)),
    }
}

/// Whether the word at `i` is the last and could be the first of a cue.
fn begins_cue(text: &[Word], i: usize) -> bool {
    let word = &text[i];
    let core = word.core();
    let could = || MISHEARD.iter().any(|m| m.split_once(' ').is_some_and(|(first, _)| first == core));
    i + 1 == text.len() && word.punct().is_empty() && (core == "bullet" || (apart_before(text, i) && could()))
}

/// The words "bullet point", or what is taken for them, unless they are clearly part of a sentence.
fn bullet_words(text: &[Word], i: usize, complete: bool) -> Cue {
    if leads_to(text, i, DETERMINERS) {
        return Cue::No;
    }
    let open = if complete { Cue::No } else { Cue::More };
    let Some((said, length)) = said_at(text, i) else {
        return if begins_cue(text, i) { open } else { Cue::No };
    };
    let point = &text[i + length - 1];
    let stands = match said {
        Said::One => true,
        Said::Many => apart_before(text, i),
        Said::Misheard => apart_before(text, i) && !point.punct().is_empty(),
    };
    if !stands || !matches!(point.punct(), "" | "." | "," | ":") {
        return Cue::No;
    }
    let after = i + length;
    let Some(item) = text.get(after) else {
        // Nothing follows: the item is still to be spoken. "Bullet points" must be set apart on both sides.
        // Only punctuation or the start sets it apart from being the last words of a sentence: "about bullet point."
        let stays = !apart_before(text, i) || (said == Said::Many && point.punct().is_empty());
        return match (complete, stays) {
            (false, _) => Cue::More,
            (true, false) => Cue::Yes,
            (true, true) => Cue::No,
        };
    };
    if item.is(NEVER_AFTER_BULLET) || (point.punct().is_empty() && item.is(AFTER_BULLET)) {
        return Cue::No;
    }
    // "bullet point 3" is one that is referred to, "bullet point 3 eggs" is not.
    if number(item).is_some() || item.is(NUMBERS) {
        if !item.punct().is_empty() {
            return Cue::No;
        }
        let Some(next) = text.get(after + 1) else { return open };
        if next.is(AFTER_BULLET) {
            return Cue::No;
        }
    }
    Cue::Yes
}

/// "Bullet point" asking for a list item. `listed`: a list is under way.
fn bullet(text: &[Word], i: usize, listed: bool, complete: bool) -> Cue {
    let cue = bullet_words(text, i, complete);
    if matches!(cue, Cue::No) {
        return cue;
    }
    let Some((said, length)) = said_at(text, i) else { return cue };
    // Not after the end of a sentence, a colon or nothing: it may be one of several things being listed in a sentence,
    // as in "charts, bullet points, and photos".
    let in_sentence = i > 0 && !text[i - 1].ends_sentence() && !text[i - 1].punct().ends_with(':');
    // "Bullet points" with nothing setting it off from what follows.
    let runs_on = said == Said::Many && text[i + length - 1].punct().is_empty();
    // In a list that is under way, the singular needs no more than that.
    if (listed && (said == Said::One || !in_sentence)) || !(in_sentence || runs_on) {
        return cue;
    }
    // Then a list begins only if another item follows soon.
    if leads_to(text, i, VERB_BEFORE_BULLET) {
        return Cue::No;
    }
    if matches!(cue, Cue::More) {
        return cue;
    }
    let reach = i + 3 + REACH;
    let another =
        (i + 2..=reach).take_while(|&j| j < text.len()).any(|j| matches!(bullet_words(text, j, complete), Cue::Yes));
    if another {
        Cue::Yes
    } else if !complete && text.len() <= reach + 4 {
        Cue::More
    } else {
        Cue::No
    }
}

/// "New line" or "New paragraph" as a command: the number of line breaks and of words. It must be set apart by
/// punctuation on both sides, or "Samsung's new line." would lose its words. At the start of a text it counts only if
/// it is all there is.
fn line_break(text: &[Word], i: usize, complete: bool) -> (Cue, usize, usize) {
    let no = (Cue::No, 0, 0);
    let word = &text[i];
    if !apart_before(text, i) {
        return no;
    }
    let set_apart = |w: &Word| matches!(w.punct(), "." | "," | ";" | ":" | "!");
    // At the start, with words after it, the command stays words. Until more comes, that isn't known.
    let found = |breaks, length| match (i == 0, i + length == text.len(), complete) {
        (true, false, _) => (Cue::No, 0, 0),
        (true, true, false) => (Cue::More, 0, 0),
        _ => (Cue::Yes, breaks, length),
    };
    if word.core() == "newline" {
        return if set_apart(word) { found(1, 1) } else { no };
    }
    if word.core() != "new" || !word.punct().is_empty() {
        return no;
    }
    let Some(what) = text.get(i + 1) else { return (if complete { Cue::No } else { Cue::More }, 0, 0) };
    let breaks = match what.core().as_str() {
        "line" => 1,
        "paragraph" => 2,
        _ => return no,
    };
    if set_apart(what) { found(breaks, 2) } else { no }
}

/// Where in `words`, from the word at `open` on, a spoken line break or list item may still turn out differently once
/// the punctuation around it is final. `words` are as recognized.
pub fn unsettled_cue(words: &[&str], open: usize) -> Option<usize> {
    let all: Vec<Word> = words.iter().map(|w| Word { sep: String::new(), text: (*w).into() }).collect();
    (open.saturating_sub(1)..all.len()).find(|&i| {
        let next = all.get(i + 1);
        let apart = |w: &Word| i > 0 && !all[i - 1].punct().is_empty() && !w.punct().is_empty();
        if leads_to(&all, i, DETERMINERS) {
            return false;
        }
        match all[i].core().as_str() {
            "newline" => i >= open && !apart(&all[i]),
            "new" => next.is_some_and(|n| matches!(n.core().as_str(), "line" | "paragraph") && !apart(n)),
            "bulletpoints" => i >= open,
            "bulletpoint" => i >= open && all[i].punct().is_empty(),
            "bullet" if next.is_some_and(|n| matches!(n.core().as_str(), "point" | "points")) => {
                next.is_some_and(|n| n.core() == "points" || n.punct().is_empty())
            }
            // A mishearing counts once punctuation follows it, which may still come.
            _ => apart_before(&all, i) && next.is_some_and(|n| n.punct().is_empty() && misheard(&all[i], n)),
        }
    })
}

/// Whether the comma between `before` and `after`, which a filler such as "um" would take with it, is needed to see a
/// correction or a list.
pub fn comma_matters(before: &str, after: &str) -> bool {
    // Only the words nearby count, and a long dictation is cleaned several times a second.
    let after: Vec<&str> = after.split_whitespace().take(12).collect();
    let after: Vec<Word> = words(&after.join(" ")).into_iter().filter(|w| !w.is(FILLERS)).collect();
    if after.is_empty() {
        return false;
    }
    let mut near: Vec<&str> = before.split_whitespace().rev().take(8).collect();
    near.reverse();
    let before = words(&format!("{},", near.join(" ")));
    let Some(last) = before.len().checked_sub(1) else { return false };
    let marker = item_marker(&before, last).is_some()
        || (last > 0 && item_marker(&before, last - 1).is_some_and(|(.., length)| length == 2));
    let said = |phrase: &&str| phrase.split(' ').zip(&after).all(|(want, w)| w.core() == want);
    marker || (last_unit(&before).is_some() && SOFT.iter().any(said))
}

/// Takes the full stop or comma off the end of a list item.
fn close_item(out: &mut [Word]) {
    if let Some(last) = out.last_mut()
        && matches!(last.punct(), "." | ",")
        && !last.body().is_empty()
        && !last.body().contains('.')
        && last.core() != "etc"
    {
        last.text.truncate(last.body().len());
    }
}

/// Lists and line breaks. `ending`: a command that the text ends with is carried out, so that a list item or a new line
/// can be asked for in one dictation and spoken in the next.
fn lay_out(text: &[Word], complete: bool, ending: bool) -> String {
    let (items, end) = numbered(text, complete);
    let mut items = items.into_iter().peekable();
    let mut out: Vec<Word> = Vec::new();
    // Line breaks and list marker that go before the next word.
    let (mut breaks, mut marker) = (0, None::<String>);
    // Whether the word after the line breaks begins a sentence.
    let mut capital = false;
    // In a bulleted item, and whether it is still a single sentence.
    let (mut bulleted, mut single) = (false, true);
    let mut i = 0;
    while i < end {
        if let Some(&(at, n, length)) = items.peek()
            && at == i
        {
            items.next();
            (breaks, marker, bulleted) = (breaks.max(1), Some(format!("{n}.")), false);
            i += length;
            continue;
        }
        match bullet(text, i, bulleted, complete) {
            Cue::Yes if ending || said_at(text, i).is_some_and(|(_, length)| i + length < text.len()) => {
                if bulleted && single {
                    close_item(&mut out);
                }
                (breaks, marker, bulleted, single) = (breaks.max(1), Some("-".into()), true, true);
                i += said_at(text, i).map_or(1, |(_, length)| length);
                continue;
            }
            Cue::More => break,
            _ => {}
        }
        match line_break(text, i, complete) {
            // With nothing before it but words after it, the command stays words.
            (Cue::Yes, lines, length)
                if i + length < text.len() && !out.is_empty() || i + length == text.len() && ending =>
            {
                capital |= out.last().is_some_and(Word::ends_sentence);
                // The list is over.
                if lines == 2 && bulleted && single {
                    close_item(&mut out);
                }
                (breaks, bulleted) = ((breaks + lines).min(2), false);
                i += length;
                continue;
            }
            (Cue::More, ..) => break,
            _ => {}
        }
        let mut word = text[i].clone();
        let ended = out.last().is_some_and(Word::ends_sentence);
        if let Some(marker) = marker.take() {
            let sep = if out.is_empty() { String::new() } else { "\n".repeat(breaks) };
            out.push(Word { sep, text: marker });
            word.sep = " ".into();
            word.capitalize();
        } else if breaks > 0 {
            word.sep = "\n".repeat(breaks);
            if capital || ended {
                word.capitalize();
            }
        } else if out.is_empty() {
            word.sep.clear();
        } else if ended {
            single = false;
        }
        (breaks, capital) = (0, false);
        out.push(word);
        i += 1;
    }
    // The end of the text, or of what is decided of it: a full stop left off here can still be added.
    // Not what came before an item that is only begun: that was closed when the item was asked for, if it was one.
    if bulleted && single && marker.is_none() {
        close_item(&mut out);
    }
    // A command the text ends with: the item, or the new line, is begun.
    let sep = |out: &[Word]| if out.is_empty() { String::new() } else { "\n".repeat(breaks) };
    if let Some(marker) = marker {
        out.push(Word { sep: sep(&out), text: marker + " " });
    } else if breaks > 0 && complete {
        out.push(Word { sep: "\n".repeat(breaks), text: String::new() });
    }
    out.iter().flat_map(|w| [w.sep.as_str(), w.text.as_str()]).collect()
}

fn apply(text: &str, complete: bool, ending: bool) -> String {
    let (corrected, waiting) = correct(words(text), complete);
    lay_out(&corrected, complete && !waiting, ending)
}

/// The whole text, formatted.
pub fn format(text: &str) -> String {
    apply(text, true, true)
}

/// [`format`] for the words up to some point of a longer text: a command they end with is left as words.
pub fn format_part(text: &str) -> String {
    apply(text, true, false)
}

/// The formatted beginning of a text of which more may follow.
pub fn start(text: &str) -> String {
    apply(text, false, true)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::text::{Options, process};

    pub const CHANGED: [(&str, &str); 54] = [
        ("Bullet point.", "- "),
        ("bullet point", "- "),
        ("Bulletpoint", "- "),
        ("Bulletpoints.", "- "),
        ("Bullet points.", "- "),
        ("Brief point.", "- "),
        ("Bullet pawn.", "- "),
        ("Gillette pawn.", "- "),
        ("Millet point.", "- "),
        ("Unit point.", "- "),
        ("Things to buy. Bullet point.", "Things to buy.\n- "),
        ("Things to buy. Gillette pawn.", "Things to buy.\n- "),
        ("Things to buy. Bullet points, milk. Bullet points, eggs.", "Things to buy.\n- Milk\n- Eggs"),
        ("Bullet points milk. Bullet points eggs.", "- Milk\n- Eggs"),
        ("Gillette pawn, milk. Billet point, eggs.", "- Milk\n- Eggs"),
        ("Some tools. Unit point. Lamp, bullet point, rope.", "Some tools.\n- Lamp\n- Rope"),
        ("New line.", "\n"),
        ("New paragraph.", "\n\n"),
        ("Newline.", "\n"),
        ("Thanks for this. New line.", "Thanks for this.\n"),
        ("Bye. New line. New paragraph.", "Bye.\n\n"),
        ("Things to buy. Bulletpoint milk. Bulletpoint eggs.", "Things to buy.\n- Milk\n- Eggs"),
        ("Come on Thursday. No, Friday.", "Come on Friday."),
        ("Come on Thursday. Actually, Friday. See you.", "Come on Friday. See you."),
        ("Hello. New line. New line. Bye.", "Hello.\n\nBye."),
        ("Thanks. Newline. Sam.", "Thanks.\nSam."),
        (
            "Shopping list. Bullet point two eggs. Bullet point 2 liters of milk.",
            "Shopping list.\n- Two eggs\n- 2 liters of milk",
        ),
        ("Todo. Bullet point to call mom.", "Todo.\n- To call mom"),
        ("Things to add bullet point milk bullet point eggs.", "Things to add\n- Milk\n- Eggs"),
        ("Agenda. Bullet point budget. New paragraph. Thanks all.", "Agenda.\n- Budget\n\nThanks all."),
        ("I'll come on Monday, no, on Tuesday.", "I'll come on Tuesday."),
        ("Let's meet at 3, no, at 4.", "Let's meet at 4."),
        ("Come on Thursday. Sorry, I meant Friday.", "Come on Friday."),
        ("The budget is $5,000, no, $6,000 for this year.", "The budget is $6,000 for this year."),
        ("First, open it. Second, close it. Finally, delete it.", "1. Open it.\n2. Close it.\n3. Delete it."),
        ("Come on Thursday, um, no, Friday.", "Come on Friday."),
        ("Come on Thursday, uh, I mean Friday.", "Come on Friday."),
        ("First, um, open it. Second, um, close it.", "1. Open it.\n2. Close it."),
        ("We need 20 chairs, um, no wait, 30 chairs.", "We need 30 chairs."),
        ("Call me at 3 p.m., sorry, 4 p.m. tomorrow.", "Call me at 4 p.m. tomorrow."),
        ("Let's meet on Thursday. No, I meant Friday at the office.", "Let's meet on Friday at the office."),
        ("The call is at 3 PM, sorry, 4 PM tomorrow.", "The call is at 4 PM tomorrow."),
        ("Send the report to John, I mean Sarah, before lunch.", "Send the report to Sarah, before lunch."),
        ("We need 20 chairs, no wait, 30 chairs for the event.", "We need 30 chairs for the event."),
        ("We need 20 chairs, no weight, 30 chairs for the event.", "We need 30 chairs for the event."),
        ("The deadline is March 5, actually March 9th.", "The deadline is March 9th."),
        ("Book it for Monday. Actually, make that Tuesday.", "Book it for Tuesday."),
        ("We met on Thursday, no, Friday.", "We met on Friday."),
        (
            "Things to buy. Bullet point milk. Bullet point eggs. Bullet point bread.",
            "Things to buy.\n- Milk\n- Eggs\n- Bread",
        ),
        ("Things to buy bullet point milk bullet point bread.", "Things to buy\n- Milk\n- Bread"),
        (
            "Here are the steps. First, open the app. Second, click Settings. Third, choose a language.",
            "Here are the steps.\n1. Open the app.\n2. Click Settings.\n3. Choose a language.",
        ),
        (
            "Hi, Sam. New line. Thanks for the update. New paragraph. See you on Monday.",
            "Hi, Sam.\nThanks for the update.\n\nSee you on Monday.",
        ),
        ("Hi, Sam, New Line. Thanks for the update.", "Hi, Sam,\nThanks for the update."),
        ("Number one, speed. Number 2, cost.", "1. Speed.\n2. Cost."),
    ];

    pub const UNCHANGED: [&str; 79] = [
        "Our deck has charts, bullet points, and photos.",
        "Should I use tables, bullet points, or charts?",
        "Our deck has charts, bullet point, and photos.",
        "Should I use a table, bullet point, or chart?",
        "We tried tables, gillette pawn, and photos.",
        "Bullet points are fine, and so, bullet points, are tables.",
        "Things to buy bullet point milk bullet point.",
        "Bullet points are useful.",
        "Bullet points is what I need.",
        "Bullet points is when the soup gets warm, then we eat.",
        "Use bullet points.",
        "Add bullet points to the slide.",
        "Great bullet points.",
        "Brief point of order.",
        "A brief point.",
        "The unit point, as we call it, is small.",
        "Brief points.",
        "Unit points.",
        "Millet pond.",
        "We walked to Gillette pond.",
        "He sold me a millet pawn yesterday.",
        "I like that bullet point.",
        "Are you free on Thursday? No, Friday.",
        "Come on Thursday. No, Friday at noon works.",
        "Please bulletpoint these.",
        "Check out Samsung's new line.",
        "We're really excited about Acme's new line.",
        "She bought shoes from Nike's new line, and they're great.",
        "The queue was long so they opened up new line, and it helped.",
        "Can you bullet point the summary for me?",
        "Please bullet point these.",
        "I'll bullet point it and send it over.",
        "Great bullet point, thanks.",
        "Could you bullet point your main concerns before the call?",
        "We were expecting 100 guests, actually 150 guests showed up.",
        "I thought it would take 5 minutes, actually 20 minutes passed.",
        "The plan was to ship Monday, actually Friday got picked.",
        "I missed your call on Tuesday, sorry, Wednesday got really busy.",
        "If you can finish it by Friday, make that Friday count.",
        "We talked on Monday. I meant Friday to be the deadline.",
        "I'll be in the office on Monday, actually Tuesday and Wednesday too.",
        "Pick a number between 1 and 10, actually 7, I'll wait.",
        "I like Python, I mean, Ruby, Go, and Rust are fine as well.",
        "I'm worried about John, I mean Mary and Tom left him.",
        "I met Alice, I mean Bob from accounting was there too.",
        "I told her about Tom, I mean, Honestly, he was rude.",
        "We flew to Boston, I mean, Massachusetts, last week.",
        "Tell John, I mean Sarah and I will be late.",
        "I love Paris, I mean Paris in the spring.",
        "The store opens at 9, actually 10 on weekends.",
        "We like Python, I mean Ruby, Go and Rust.",
        "So I think, um, actually it is fine.",
        "Shall we go from 2 to 5, sorry, 6 works.",
        "He left on Friday, no Friday flights were available.",
        "The meeting is Monday, no Tuesday meetings from now on.",
        "We're closed Saturday, sorry Sunday as well.",
        "I met him on Monday, actually Tuesday too.",
        "We launched a new line of products and I wrote a new paragraph.",
        "Our number one priority is speed. Number one on the list is the new design.",
        "First, I want to thank everyone.",
        "Are you free on Thursday? No, Friday is better.",
        "I can't do Thursday. No, Friday is fine.",
        "The deadline isn't March 5, actually March 9.",
        "My first bullet point is about cost.",
        "Every bullet point should be short.",
        "I have two cats, no, dogs are not allowed.",
        "It costs 20 dollars, sorry, no refunds.",
        "John left. I mean, Sarah told me.",
        "I spoke to John, I mean Sarah told me to.",
        "We could do Monday, actually Tuesday is better.",
        "We flew to New York, I mean Boston.",
        "He asked question 5, actually 2 people did.",
        "Can you add bullet point support? See bullet point 3.",
        "We are hiring new line managers.",
        "Is that a new paragraph?",
        "First, open it. Then we talk about other things for a very long while so that the next part is far away from \
         the start of it all and more. Second, close it.",
        "Yes, I mean it. No, really.",
        "Come on Monday. Sorry, Tuesday I am out.",
        "Ünïcödé — “quotes” 🙂, sorry, ¿qué?",
    ];

    #[test]
    fn spoken_formatting_becomes_text() {
        let options = Options { cleanup: true, smart_format: true, press_enter: false };
        for (said, written) in CHANGED {
            assert_eq!(process(said, "en", options, &[], &[]), written, "{said}");
        }
        assert_eq!(format("Friday, no, Saturday, no, Sunday."), "Sunday.");
        assert_eq!(format("Bye. New paragraph. New line. Sam."), "Bye.\n\nSam.");
    }

    #[test]
    fn the_last_words_of_an_item_are_not_taken_for_a_command() {
        assert_eq!(
            format("Bullet point buy milk. Bullet point ask Sam about bullet point."),
            "- Buy milk\n- Ask Sam about bullet point"
        );
    }

    #[test]
    fn a_command_at_the_end_of_only_part_of_a_text_stays_words() {
        for text in ["Things to buy. Bullet point.", "Thanks. New line.", "Bullet point.", "New paragraph."] {
            assert_eq!(format_part(text), text);
        }
    }

    #[test]
    fn a_command_is_held_while_words_may_still_follow() {
        for (beginning, given) in [
            ("Bullet point.", ""),
            ("Brief", ""),
            ("Brief point", "Brief point"),
            ("Brief point,", ""),
            ("Brief point of order.", "Brief point of order."),
            ("New line.", ""),
            ("Thanks. Gillette", "Thanks."),
        ] {
            assert_eq!(start(beginning), given, "{beginning}");
        }
    }

    #[test]
    fn ordinary_sentences_stay_as_they_are() {
        for text in UNCHANGED {
            assert_eq!(format(text), text);
        }
    }

    #[test]
    fn what_is_given_for_a_beginning_stays() {
        let written = |t: &str| words(t).into_iter().map(|w| (w.sep, w.text)).collect::<Vec<_>>();
        for text in CHANGED.iter().map(|(said, _)| *said).chain(UNCHANGED) {
            let whole = written(&format(text));
            let all = words(text);
            for n in 1..=all.len() {
                let beginning: String = all[..n].iter().flat_map(|w| [w.sep.as_str(), &w.text]).collect();
                let given = written(&start(&beginning));
                assert!(given.len() <= whole.len(), "{beginning:?} of {text:?}: {given:?}");
                for (at, ((sep, word), (final_sep, final_word))) in given.iter().zip(&whole).enumerate() {
                    let kept = word == final_word
                        || (at + 1 == given.len() && [".", ","].iter().any(|p| format!("{word}{p}") == *final_word));
                    assert!(kept && sep == final_sep, "{beginning:?} of {text:?}: {word:?} {final_word:?}");
                }
            }
        }
    }

    #[test]
    fn only_undecided_ends_are_held_back() {
        assert_eq!(start("The call is at 3 PM."), "The call is at");
        assert_eq!(start("The call is at 3 PM. See"), "The call is at 3 PM. See");
        assert_eq!(start("Some words. First, open the app."), "Some words.");
        assert_eq!(start("Things to buy bullet"), "Things to buy");
        assert_eq!(start("Bullet point milk."), "- Milk");
        assert_eq!(start("I saw something. New"), "I saw something.");
        assert_eq!(start("I saw something new"), "I saw something new");
        assert_eq!(start("I bought a new"), "I bought a new");
        assert_eq!(start("We walked home and then"), "We walked home and then");
    }
}
