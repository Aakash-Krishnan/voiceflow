//! What the user's corrections in History suggest for the dictionary. Pure functions.
//!
//! A dictionary replacement applies to every later dictation, so this says nothing when in doubt.
use crate::text::Word;
use serde::Serialize;
use std::{collections::HashSet, sync::LazyLock};

/// "Always write `word` instead of `heard`."
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Offer {
    pub heard: String,
    pub word: String,
}

const MOST_OFFERS: usize = 3;
/// The most words a phrase may have, on either side.
const PHRASE: usize = 3;
/// Longer than this is not a name or a term.
const LONGEST: usize = 40;
/// How different two spellings may be, as a percentage of the longer one. A phrase has to be closer than a word.
const WORD_APART: usize = 40;
const PHRASE_APART: usize = 30;
/// Texts that differ over more than this many pairs of words are not compared: the table takes two bytes for each,
/// and the comparison has to be over before the user notices. It also keeps a length within `u16`.
const BIGGEST: usize = 10_000_000;
/// More corrections than this in one edit are not looked through.
const MOST_FOUND: usize = 100;
/// Prefixes that make another word of a word: "encrypt" and "decrypt", "sync" and "async".
const PREFIXES: [&str; 18] = [
    "", "a", "an", "re", "un", "de", "dis", "in", "im", "en", "pre", "post", "mis", "non", "over", "under", "up",
    "down",
];
/// How ordinary words end. At the start of a sentence, a word ending so is not taken for a name.
const ENDINGS: [&str; 22] = [
    "tion", "sion", "ment", "ness", "ance", "ence", "ancy", "ency", "ity", "ive", "ous", "ful", "able", "ible", "ize",
    "ise", "ify", "ing", "ed", "ly", "al", "ic",
];
/// Written without spaces between words, so there are no words to compare.
const UNSPACED: [&str; 7] = ["zh", "yue", "ja", "th", "lo", "km", "my"];

struct Token {
    /// The word without the punctuation around it.
    core: String,
    lower: String,
    /// It begins a sentence or a line, where a capital says nothing about the word.
    starts: bool,
    /// Punctuation follows: a phrase can't run on past it.
    stops: bool,
}

fn punctuation(c: char) -> bool {
    ".,;:!?…\"“”„‘’'()[]{}<>«»¿¡-–—*_/\\|。、，！？।؟،".contains(c)
}

/// What can stand around a word without being part of it: punctuation, signs and emoji. Not the marks that vowels and
/// accents are written with, which are no letters either.
fn symbol(c: char) -> bool {
    punctuation(c)
        || "@#$%^&=+~`•·©®™°".contains(c)
        || matches!(u32::from(c), 0x200D | 0x20E3 | 0x2190..=0x2BFF | 0xFE00..=0xFE0F | 0x1F000..=0x1FAFF | 0xE0000..=0xE007F)
}

fn ends_sentence(word: &str) -> bool {
    let word = word.trim_end_matches(['"', '”', '’', '\'', ')', ']', '»']);
    word.ends_with(['.', '!', '?', '…', '。', '！', '？', '।', '؟'])
}

fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    for line in text.lines() {
        let mut starts = true;
        for raw in line.split_whitespace() {
            let head = raw.trim_start_matches(|c| c != '.' && symbol(c));
            // The dot of ".NET" is part of the name.
            let dotted = head.strip_prefix('.').is_some_and(|rest| rest.starts_with(char::is_alphanumeric));
            let head = if dotted { head } else { head.trim_start_matches(symbol) };
            // So are the signs of "C++" and "C#".
            let core = head.trim_end_matches(|c| c != '+' && c != '#' && symbol(c));
            if core.is_empty() {
                if let Some(last) = out.last_mut() {
                    last.stops = true;
                }
            } else {
                if !raw.starts_with(core)
                    && let Some(last) = out.last_mut()
                {
                    last.stops = true;
                }
                let stops = !raw.ends_with(core);
                let core = core.replace('’', "'");
                out.push(Token { lower: core.to_lowercase(), core, starts, stops });
                starts = false;
            }
            starts |= ends_sentence(raw);
        }
    }
    out
}

/// A step through both texts.
enum Step {
    /// The same word, though perhaps with other capitals.
    Same(usize, usize),
    /// Words that were replaced, added or removed.
    Changed(std::ops::Range<usize>, std::ops::Range<usize>),
}

/// The longest common run of words, ignoring capitals, and what lies between.
fn align(old: &[Token], new: &[Token]) -> Option<Vec<Step>> {
    let same = |i: usize, j: usize| old[i].lower == new[j].lower;
    let shorter = old.len().min(new.len());
    let mut before = 0;
    while before < shorter && same(before, before) {
        before += 1;
    }
    let mut after = 0;
    while after < shorter - before && same(old.len() - 1 - after, new.len() - 1 - after) {
        after += 1;
    }
    let (rows, columns) = (old.len() - before - after, new.len() - before - after);
    if rows.saturating_mul(columns) > BIGGEST {
        return None;
    }
    // length[i][j]: of the longest common run of what follows the i-th and j-th word.
    let width = columns + 1;
    let mut length = vec![0u16; (rows + 1) * width];
    for i in (0..rows).rev() {
        for j in (0..columns).rev() {
            length[i * width + j] = if same(before + i, before + j) {
                length[(i + 1) * width + j + 1] + 1
            } else {
                length[(i + 1) * width + j].max(length[i * width + j + 1])
            };
        }
    }
    let mut steps: Vec<Step> = (0..before).map(|i| Step::Same(i, i)).collect();
    let (mut i, mut j, mut from_i, mut from_j) = (0, 0, 0, 0);
    while i < rows || j < columns {
        if i < rows && j < columns && same(before + i, before + j) {
            if i > from_i || j > from_j {
                steps.push(Step::Changed(before + from_i..before + i, before + from_j..before + j));
            }
            steps.push(Step::Same(before + i, before + j));
            (i, j) = (i + 1, j + 1);
            (from_i, from_j) = (i, j);
        } else if j >= columns || (i < rows && length[(i + 1) * width + j] >= length[i * width + j + 1]) {
            i += 1;
        } else {
            j += 1;
        }
    }
    if rows > from_i || columns > from_j {
        steps.push(Step::Changed(before + from_i..before + rows, before + from_j..before + columns));
    }
    steps.extend((0..after).map(|k| Step::Same(old.len() - after + k, new.len() - after + k)));
    Some(steps)
}

/// The letters and digits, however they are spaced, hyphenated or capitalized.
fn letters(words: &[Token]) -> Vec<char> {
    words.iter().flat_map(|t| t.lower.chars()).filter(|c| !c.is_whitespace() && !"-'._".contains(*c)).collect()
}

/// Letters to add, remove, change or swap with a neighbour. Only for what `alike` has found short enough.
fn distance(a: &[char], b: &[char]) -> usize {
    // The last three rows of the table: a swap looks two back.
    let mut two_back = vec![0; b.len() + 1];
    let mut back: Vec<usize> = (0..=b.len()).collect();
    let mut row = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        row[0] = i;
        for j in 1..=b.len() {
            let changed = back[j - 1] + usize::from(a[i - 1] != b[j - 1]);
            row[j] = changed.min(back[j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                row[j] = row[j].min(two_back[j - 2] + 1);
            }
        }
        (two_back, back, row) = (back, row, two_back);
    }
    back[b.len()]
}

/// The distance as a percentage of the longer one.
fn apart(a: &[char], b: &[char]) -> usize {
    distance(a, b) * 100 / a.len().max(b.len()).max(1)
}

/// Short enough to be a name or a term. Looked at before anything is made of the letters.
fn short_enough(words: &[Token]) -> bool {
    words.len() <= PHRASE
        && words.iter().map(|t| t.lower.chars().take(PHRASE * LONGEST + 1).count()).sum::<usize>() <= PHRASE * LONGEST
}

/// They sound or look alike, going by their spelling.
fn alike(heard: &[Token], new: &[Token]) -> bool {
    if !short_enough(heard) || !short_enough(new) {
        return false;
    }
    let (a, b) = (letters(heard), letters(new));
    if a == b {
        return !a.is_empty();
    }
    let longer = a.len().max(b.len());
    let most = if heard.len() > 1 || new.len() > 1 { PHRASE_APART } else { WORD_APART };
    longer >= 3 && apart(&a, &b) <= most && (longer > 4 || distance(&a, &b) <= 1)
}

/// One is the other with a prefix added or swapped, which makes it mean something else.
fn another_prefix(a: &str, b: &str) -> bool {
    PREFIXES.iter().any(|p| {
        a.strip_prefix(p)
            .filter(|stem| stem.chars().count() >= 3)
            .is_some_and(|stem| PREFIXES.iter().any(|q| p != q && b.strip_prefix(q) == Some(stem)))
    })
}

/// Reads as an ordinary word rather than a name or a term: all small letters, or a capital that only the start of a
/// sentence gave to a word with an ordinary ending.
fn looks_ordinary(t: &Token) -> bool {
    let mut chars = t.core.chars();
    let capital = chars.next().is_some_and(char::is_uppercase);
    if chars.any(char::is_uppercase) || t.core.chars().any(|c| c.is_ascii_digit()) {
        return false;
    }
    !capital || t.starts && ENDINGS.iter().any(|end| t.lower.ends_with(end))
}

/// The letters without what spellings of one word differ in: vowels, doubled letters, "s" for "z".
fn skeleton(letters: &[char]) -> Vec<char> {
    let mut out: Vec<char> =
        letters.iter().filter(|c| !"aeiouy".contains(**c)).map(|&c| if c == 'z' { 's' } else { c }).collect();
    out.dedup();
    out
}

/// Between ordinary words, only a slip of a letter or two that is neither another spelling nor another ending, or the
/// same letters split differently.
fn tiny_slip(heard: &[Token], new: &[Token]) -> bool {
    let (a, b) = (letters(heard), letters(new));
    let same_start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    a == b || distance(&a, &b) <= 2 && skeleton(&a) != skeleton(&b) && same_start + 2 < a.len().min(b.len())
}

/// One of the longer side's outer words has nothing to do with the change: it was added or removed beside it.
fn has_an_extra_word(heard: &[Token], new: &[Token]) -> bool {
    let (long, short) = if heard.len() > new.len() { (heard, new) } else { (new, heard) };
    if long.len() == short.len() {
        return false;
    }
    let short = letters(short);
    let whole = apart(&letters(long), &short);
    [&long[1..], &long[..long.len() - 1]].into_iter().any(|part| apart(&letters(part), &short) <= whole)
}

static COMMON: LazyLock<HashSet<&str>> = LazyLock::new(|| COMMON_WORDS.split_whitespace().collect());

/// An ordinary English word, or an ordinary ending of one.
fn common(word: &str) -> bool {
    let word = word.to_lowercase();
    let known = |w: &str| COMMON.contains(w);
    if known(&word) {
        return true;
    }
    let ends: [(&str, &[&str]); 9] = [
        ("'s", &[""]),
        ("ies", &["y"]),
        ("ied", &["y"]),
        ("es", &[""]),
        ("s", &[""]),
        ("ed", &["", "e"]),
        ("ing", &["", "e"]),
        ("er", &["", "e"]),
        ("ly", &[""]),
    ];
    ends.iter().any(|(end, put_back)| {
        word.strip_suffix(end).is_some_and(|stem| {
            // "stopped" and "running" double the last letter of "stop" and "run".
            let mut back = stem.chars().rev();
            let doubled = matches!(*end, "ed" | "ing" | "er") && back.next().is_some_and(|c| back.next() == Some(c));
            put_back.iter().any(|p| known(&format!("{stem}{p}")))
                || (doubled && known(&stem[..stem.len() - stem.chars().next_back().map_or(0, char::len_utf8)]))
        })
    })
}

/// One is the other with a grammatical ending, which is a matter of the sentence, not of hearing.
fn inflected(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() < b.len() { (a, b) } else { (b, a) };
    long.strip_prefix(short).is_some_and(|end| match end {
        // What ends in "s" takes "es": "Postgress" is a misspelling of "Postgres", not its plural.
        "s" => !short.ends_with('s'),
        "es" | "'s" | "ed" | "ing" => true,
        // Only an ordinary word takes these: "Figmar" is not more "Figma".
        "r" | "d" | "er" | "ly" => common(short),
        _ => false,
    })
}

fn joined(words: &[Token]) -> String {
    words.iter().map(|t| t.core.as_str()).collect::<Vec<_>>().join(" ")
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

fn capital_inside(word: &str) -> bool {
    word.chars().skip(1).any(char::is_uppercase)
}

/// The offer for replacing `heard` by `new`, if it is likely to be right every time.
fn offer(heard: &[Token], new: &[Token], english: bool) -> Option<Offer> {
    if heard.len() > PHRASE || new.len() > PHRASE {
        return None;
    }
    // The dictionary wouldn't find a phrase with punctuation inside it.
    if [heard, new].iter().any(|side| side[..side.len() - 1].iter().any(|t| t.stops)) {
        return None;
    }
    let (mut from, mut to) = (joined(heard), joined(new));
    if from.ends_with("'s") && to.ends_with("'s") {
        from.truncate(from.len() - 2);
        to.truncate(to.len() - 2);
    }
    let unusable = |s: &str| !s.chars().any(char::is_alphabetic) || s.chars().count() > LONGEST;
    if from == to || unusable(&from) || unusable(&to) {
        return None;
    }
    let (numbers_from, numbers_to) = (digits(&from), digits(&to));
    if !numbers_from.is_empty() && !numbers_to.is_empty() && numbers_from != numbers_to {
        return None;
    }
    let (lower_from, lower_to) = (from.to_lowercase(), to.to_lowercase());
    // A short word, or ordinary words only ("read me"), turn up too often to be replaced everywhere.
    let letters_heard = from.chars().filter(|c| c.is_alphanumeric()).count();
    if heard.len() == 1 && letters_heard <= 3 || heard.iter().all(|t| common(&t.lower)) {
        return None;
    }
    if inflected(&lower_from, &lower_to) || another_prefix(&lower_from, &lower_to) {
        return None;
    }
    // Without a list of their common words, short words of other languages are left alone.
    let short = |t: &Token| t.core.chars().filter(|c| c.is_alphabetic()).count() < 4;
    if !english && heard.iter().chain(new).any(short) {
        return None;
    }
    let term = new.iter().any(|t| capital_inside(&t.core)) || !numbers_to.is_empty();
    let name = new.iter().any(|t| !t.starts && t.core.starts_with(char::is_uppercase));
    let likely = if lower_from == lower_to {
        // Other capitals alone: only a capital inside a word says that it is always written so.
        new.iter().any(|t| capital_inside(&t.core))
    } else {
        let unknown = english && !new.iter().all(|t| common(&t.lower));
        alike(heard, new)
            && !has_an_extra_word(heard, new)
            && (term || name || unknown)
            && (!new.iter().all(looks_ordinary) || tiny_slip(heard, new))
    };
    likely.then_some(Offer { heard: from, word: to })
}

/// What to suggest after the user changed `old`, a dictation in `language`, into `new`.
pub fn offers(old: &str, new: &str, language: &str, words: &[Word]) -> Vec<Offer> {
    let language = language.split(['-', '_']).next().unwrap_or_default();
    if UNSPACED.contains(&language) {
        return Vec::new();
    }
    let english = language == "en";
    let (old, new) = (tokens(old), tokens(new));
    let Some(steps) = align(&old, &new) else { return Vec::new() };

    // Counted first: a rewrite isn't looked into.
    let changed: usize = steps
        .iter()
        .map(|step| match step {
            Step::Same(i, j) => {
                // A sentence's first capital, added or removed, is not a change to the word.
                let (before, after) = (&old[*i].core, &new[*j].core);
                let first_only = new[*j].starts && before.chars().skip(1).eq(after.chars().skip(1));
                usize::from(before != after && !first_only)
            }
            Step::Changed(a, b) => a.len().max(b.len()),
        })
        .sum();
    // More than about a third rewritten: the user changed what they meant, not what was heard wrong.
    if changed > PHRASE && changed * 3 > old.len().max(new.len()) {
        return Vec::new();
    }

    let mut found = Vec::new();
    for step in steps {
        match step {
            Step::Same(i, j) if old[i].core != new[j].core => {
                found.extend(offer(&old[i..=i], &new[j..=j], english));
            }
            Step::Same(..) => {}
            Step::Changed(a, b) => {
                let (a, b) = (&old[a], &new[b]);
                if a.is_empty() || b.is_empty() {
                    continue;
                }
                let pairs = || a.iter().zip(b).map(|(x, y)| (std::slice::from_ref(x), std::slice::from_ref(y)));
                // Unequal numbers of words, or words that are alike only taken together, make one phrase.
                if a.len() != b.len() || !pairs().all(|(x, y)| alike(x, y)) && alike(a, b) {
                    found.extend(offer(a, b, english));
                } else {
                    // Words next to each other that were each corrected.
                    found.extend(pairs().filter_map(|(x, y)| offer(x, y, english)));
                }
            }
        }
        if found.len() > MOST_FOUND {
            return Vec::new();
        }
    }

    let known: HashSet<String> = words
        .iter()
        .flat_map(|w| [Some(w.word.as_str()), w.heard.as_deref()])
        .flatten()
        .map(|w| w.trim().to_lowercase())
        .collect();
    let mut out: Vec<Offer> = Vec::new();
    for o in &found {
        let heard = o.heard.to_lowercase();
        let parts: Vec<&str> = heard.split(' ').collect();
        // Left as it was somewhere else, or made into something that isn't offered: it isn't always wrong.
        let times = old.windows(parts.len()).filter(|w| w.iter().map(|t| t.lower.as_str()).eq(parts.iter().copied()));
        let same = found.iter().filter(|other| other.heard.to_lowercase() == heard && other.word == o.word);
        let not_always = heard != o.word.to_lowercase() && same.count() < times.count();
        // Changed into two different things.
        let unsure = found.iter().any(|other| other.heard.to_lowercase() == heard && other.word != o.word);
        let repeated = out.iter().any(|other| other.heard.to_lowercase() == heard);
        if !known.contains(&heard) && !not_always && !unsure && !repeated {
            out.push(o.clone());
        }
    }
    out.truncate(MOST_OFFERS);
    out
}

/// Ordinary English words: replacing one of these everywhere would do harm. Words that sound like others are all
/// here, common or not.
const COMMON_WORDS: &str = "
a able about above accept access across act action active actually add address admit advice advise affect afford
afraid after again against age agency agent ago agree ahead aid aim air aisle alarm album alive all allow allowed
almost alone along aloud already also altar alter although always am among amount an analysis and angle angry animal
announce annual another answer ant any anybody anymore anyone anything anyway anywhere apart apartment app appear
apple apply appointment approach approve april are area aren't argue arm army around arrange arrive art article
artist as ascent ask asleep assent assume at ate attach attack attend attention audio august aunt author auto
available average avoid awake award aware away awful
baby back bad bag bake balance bald ball ban band bank bar bare base basic basis basket bat bath be beach bean bear
beat beautiful became because become bed bee been beer before began begin behalf behind being believe bell belong
below belt bench bend benefit berry berth beside best bet better between beyond bid big bike bill bin bind bird
birth bit bite bitter black blade blame blank blanket blew blind block blood blow blue board boat body boil bold
bone bonus book boost boot border bore born borrow boss both bother bottle bottom bought bound bow bowl box boy
brain brake branch brand brave bread break breakfast breath breathe brick bride bridge brief bright bring broad
broke broken brother brought brown brush budget bug build built bulk bullet bunch burn burst bury bus bush business
busy but butter button buy by bye
cab cabin cable cake calculate calendar call calm came camera camp campaign can can't cancel candidate cannot cap
capable capacity capital captain car carbon card care career careful carpet carry cart case cash cast cat catch
category cause cease ceiling cell cellar cent center central centre century cereal certain chain chair chalk
challenge champion chance change channel chapter character charge charity chart chase chat cheap check cheek cheer
cheese chef chemical chest chicken chief child children chip chocolate choice choose chord chose chosen church
circle cite citizen city civil claim class classic clause claws clean clear clerk clever click client cliff climate
climb clinic clip clock close closed cloth clothes cloud club clue coach coal coarse coast coat code coffee coin
cold collapse collar colleague collect college colon color colour column combine come comfort comfortable command
comment commercial commit committee common communicate community company compare compete competition complain
complaint complement complete complex compliment component computer concept concern concert conclude concrete
condition conduct conference confidence confirm conflict confuse connect conscience conscious consider consist
constant construct consult consume contact contain content contest context continue contract contrast contribute
control convenient conversation convert convince cook cookie cool cope copy cord core corn corner correct cost
cottage cotton couch cough could couldn't council counsel count counter country county couple courage course court
cousin cover cow crack craft crash crazy cream create credit creek crew crime crisis criteria critic crop cross
crowd crown crucial cruel cruise crush cry culture cup cupboard curb cure curious currant current curtain curve
cushion custom customer cut cute cycle
dad daily damage damp dance danger dare dark data database date daughter dawn day days dead deaf deal dear death
debate debt decade december decent decide decision deck declare decline decrease deep deer default defeat defence
defend define definite degree delay delete deliberate delicate delight deliver demand democratic demonstrate deny
depart department depend deposit depth deputy derive describe desert deserve design desire desk desperate despite
dessert destroy detail detect determine develop device devise devote diagram dial diamond diary did didn't die diet
differ difference different difficult dig digital dinner direct direction director dirt dirty disabled disagree
disappear disappoint disaster disc discipline discount discover discreet discrete discuss disease dish dismiss
disorder display dispute distance distant distinct distribute district disturb dive diverse divide division divorce
do doctor document does doesn't dog doing dollar domain domestic dominate don't done door dose dot double doubt
down downtown dozen draft drag drain drama dramatic draw drawer drawn dread dream dress drew dried drift drill
drink drive driver drop drove drug drum drunk dry dual duck due duel dug dull dump during dust duty dye dying
each eager ear early earn earth ease easily east easy eat economic economy edge edit edition editor educate
education effect effective efficient effort egg eight either elaborate elastic elbow elder elect election electric
electronic elegant element elephant elevator eleven elicit eligible eliminate else elsewhere email embarrass
emerge emergency emotion emphasis empire employ employee employer empty enable enclose encounter encourage end
enemy energy enforce engage engine engineer enhance enjoy enormous enough ensure enter enterprise entertain
enthusiasm entire entitle entrance entry envelope environment envy equal equip equipment equivalent era error
escape especially essay essential establish estate estimate etc evaluate even evening event eventually ever every
everybody everyone everything everywhere evidence evil exact exactly exam examine example exceed excellent except
exception excess exchange excite exclude excuse execute exercise exhaust exhibit exist exit expand expect expense
expensive experience experiment expert explain explicit explode explore export expose express extend extension
extent external extra extract extreme eye
face facility fact factor factory fade fail failure faint fair fairly faith fake fall false fame familiar family
famous fan fancy far fare farm farmer fashion fast fasten fat fate father fault favor favorite favour favourite
fax fear feat feature february fed federal fee feed feedback feel feet fell fellow felt female fence festival fetch
fever few fewer fibre fiction field fierce fifteen fifth fifty fig fight figure file fill film filter final
finally finance find fine finger finish fir fire firm first fiscal fish fist fit fitness five fix flag flame flash
flat flavor flaw flea fled flee fleet flesh flew flexible flight flip float flock flood floor flour flow flower
flown flu fluid fly focus fog fold folder folk follow fond font food fool foot football for forbid force forecast
forehead foreign forest forever forget forgive forgot forgotten fork form formal format former formula fort forth
fortnight fortune forty forum forward fossil foster foul fought found foundation founder four fourth fraction
fragile fragment frame framework frank fraud free freedom freeze freight frequency frequent fresh friday fridge
friend friendly frighten frog from front frontier frost frown froze frozen fruit fry fuel fulfil full fully fun
function fund fundamental funeral funny fur furious furnish furniture further fuse fuss future
gain gait galaxy gale gallery gallon game gang gap garage garbage garden garlic gas gate gather gauge gave gay
gaze gear gender gene general generate generation generous genius gentle gentleman genuine gesture get getting
ghost giant gift gig ginger girl give given glad glance glare glass gleam glimpse global gloom glory glove glow
glue go goal goat god goes going gold golden golf gone good goodbye goods got gotten govern government gown grab
grace grade gradual graduate grain gram grammar grand grandfather grandmother grant grape graph graphic grasp
grass grate grateful grave gravity gray grease great greed green greet grew grey grief grill grim grin grind grip
groan grocery groom gross ground group grow grown growth guarantee guard guess guest guessed guidance guide guilt
guilty guitar gulf gum gun gut guy gym
habit had hadn't hail hair hale half hall halt ham hammer hand handle handsome handy hang happen happy harbor
harbour hard hardly hardware harm harmony harsh harvest has hasn't haste hasty hat hatch hate haul have haven't
having hawk hay hazard he he'd he'll he's head headache heading heal health healthy heap hear heard heart heat
heaven heavy hedge heel height heir heist held helicopter hell hello helmet help hence her herb herd here here's
heritage hero heroes heroin heroine herself hesitate hey hi hid hidden hide high highlight highway hike hill him
himself hinder hinge hint hip hire his historic historical history hit hive hoard hobby hoe hoarse hockey hold
holder hole holiday hollow holy home homework honest honey honor honour hood hoof hook hope horde horizon horn
horrible horror horse hose hospital host hostile hot hotel hour house household housing hover how however howl hug
huge hull hum human humble humor humour hundred hung hunger hungry hunt hurry hurt husband hut hymn
i i'd i'll i'm i've ice icon idea ideal identify identity idle idol if ignore ill illegal illicit illness
illustrate image imagine immediate immense immigrant immune impact implement imply import importance important
impose impossible impress improve impulse in inch incident include income incorporate increase incredible indeed
independent index indicate individual indoor industry inevitable infant infect infer inferior inflation influence
inform information ingredient inhabit inherit initial initiate inject injure injury ink inn inner innocent input
inquiry insect insert inside insight insist inspect inspire install instance instant instead institute instruct
instrument insult insure insurance intact intake integral intellectual intelligence intend intense intent
interact interest interesting interface interfere interim interior internal international internet interpret
interrupt interval intervene interview intimate into introduce invade invalid invent inventory invest
investigate invite invoice involve inward iron irony is island isn't isolate issue it it'll it's item its itself
jacket jade jail jam january jar jaw jazz jealous jeans jelly jerk jersey jet jewel job jog join joint joke
journal journey joy judge judgment jug juice july jump junction june jungle junior junk jury just justice justify
keen keep keeper kept kernel kettle key keyboard kick kid kidney kill kilo kin kind kindly king kingdom kiss kit
kitchen kite knead knee kneel knelt knew knife knight knit knob knock knot know knowledge known knows
lab label labor laboratory labour lace lack ladder lady lag laid lain lake lamb lame lamp land landlord landscape
lane language lap lapse large laser last latch late lately later latest latter laugh laughter launch laundry law
lawn lawsuit lawyer lax lay layer layout lazy lead leader leaf league leak lean leap learn lease least leather
leave lecture led left leg legacy legal legend legislation leisure lemon lend length lens lent leopard less lessen
lesson lest let let's letter level lever liability liable liar liberal liberty library licence license lick lid
lie lied lieu life lifestyle lift light lightning like likely likewise limb lime limit limp line linear linen
liner linger link lion lip liquid list listen lit literacy literal literary literature litre litter little live
lively liver living load loaf loan lobby local locate location lock lodge loft log logic lone lonely long look
loom loop loose loosen loot lord lorry lose loser loss lost lot loud lounge love lovely lover low lower loyal
loyalty luck lucky luggage lumber lump lunch lung lure lurk luxury lynx
ma'am machine mad made magazine magic magnet magnificent maid mail main mainland mainly mains maintain maize
majesty major majority make maker male mall malt mammal man manage management manager mane manner manor mansion
mantel mantle manual manufacture many map maple marathon marble march mare margin marine mark market marriage
married marry marsh marshal martial marvel mask mass massive mast master mat match mate material math maths
matter mattress mature maximum may maybe mayor maze me meadow meal mean meaning meant meantime meanwhile measure
meat mechanic mechanism medal meddle media medical medicine medium meet meeting melody melon melt member memo
memoir memorial memory men menace mend mental mention mentor menu merchant mercy mere merely merge merit merry
mesh mess message messy met metal meter method metre mettle mice microphone midday middle midnight midst might
mighty migrate mild mile milestone military milk mill million mimic mind mine miner mineral mingle minimal
minimum minister minor minority mint minus minute miracle mirror mischief miserable misery misfortune mislead
miss missed missile missing mission mist mistake mistaken mistress misty mix mixture moan moat mob mobile mock
mode model moderate modern modest modify module moist moisture mold mole moment momentum monarch monday monetary
money monitor monk monkey monopoly monster month monthly monument mood moon moor moose mop moral morale more
moreover morning mortal mortar mortgage mosque mosquito moss most mostly motel moth mother motion motivate motive
motor motto mould mound mount mountain mourn mouse mouth move movement movie mow mr mrs ms much mud muddle muffin
mug mule multiple multiply mumble municipal mural murder murmur muscle muse museum mushroom music musical
musician muslim mussel must mustard mustn't mute mutter mutton mutual muzzle my myself mysterious mystery myth
nail naive naked name namely nanny nap napkin narrative narrow nasty nation national native natural naturally
nature naughty nausea naval nave navigate navy nay near nearby nearly neat necessary neck necklace need needle
needn't negative neglect negotiate neigh neighbor neighbour neither nephew nerve nervous nest net network neutral
never nevertheless new newly news newspaper next nibble nice niche nickel nickname niece night nine ninety ninth
no noble nobody nod node noise noisy nominate none nonetheless nonsense noodle noon nor norm normal normally
north northern nose nostril not notable notably notch note notebook nothing notice notify notion notorious
nought noun nourish novel novelty november novice now nowadays nowhere nozzle nuclear nucleus nude nudge nuisance
null numb number numerous nun nurse nursery nurture nut nutrition
oak oar oasis oath obedient obey object objective oblige obscure observe obsess obstacle obstruct obtain obvious
occasion occupy occur ocean october odd odds odour of off offence offend offense offer office officer official
offset often oh oil ok okay old omen omit on once one ongoing onion online only onset onto onward open opening
opera operate operation operator opinion opponent opportunity oppose opposite opposition oppress opt optical
optimism option optional or oral orange orbit orchard orchestra order orderly ordinary ore organ organic organise
organisation organization organize orient origin original ornament orphan other otherwise otter ought ounce our
ours ourselves oust out outbreak outcome outdoor outer outfit outlet outline outlook output outrage outright
outset outside outstanding oval oven over overall overcome overdue overhead overlap overlook overnight overseas
oversee overtake overtime overturn overwhelm owe owing owl own owner ox oxygen oyster ozone
pace pack package packet pad paddle page paid pail pain paint pair pajamas pal palace pale palette pallet palm
pan pancake panel panic pant pantry paper parade paradise paragraph parallel paralyse parameter parcel pardon
parent parish park parking parliament parlour parole parrot part partial participate particle particular partly
partner party pass passage passed passenger passion passive passport password past paste pastry pasture pat patch
patent path pathetic patience patient patients patio patrol patron pattern pause pave pavement paw pawn pay
payment pea peace peaceful peach peacock peak peal peanut pear pearl peasant pebble peck peculiar pedal
pedestrian peel peer peg pen penalty pence pencil pending pendulum penetrate penny pension people pepper per
perceive percent perception perch perfect perform perfume perhaps peril perimeter period perish perk permanent
permission permit persecute persevere persist person personal personnel perspective persuade pessimist pest pet
petal petition petrol petty phantom phase phenomenon philosophy phone photo photograph phrase physical physician
physics piano pick pickle picnic picture pie piece pier pierce pig pigeon pile pill pillar pillow pilot pin pinch
pine pink pint pioneer pious pipe pirate pistol piston pit pitch pity pivot pizza place plague plaice plain
plaintiff plaintive plait plan plane planet plank plant plaster plastic plate plateau platform plausible play
player plea plead pleasant please pleasure pledge plentiful plenty pliers plight plot plough plow pluck plug plum
plumb plumber plume plump plunge plural plus plush ply pm pneumonia poach pocket pod poem poet poetry point
poison poke polar pole police policy polish polite political politician politics poll pollen pollute pond ponder
pony pool poor pop pope poppy popular population porch pore pork porridge port portable porter portfolio portion
portrait portray pose position positive possess possession possible possibly post postage postcard poster
postpone posture pot potato potent potential pothole pottery pouch poultry pounce pound pour poverty powder
power powerful practical practice practise prairie praise pram prank prawn pray prayer prays preach precede
precedent precious precise predator predecessor predict predominant preface prefer preference prefix pregnant
prejudice preliminary premature premier premise premises premium preoccupy prepare prescribe presence present
presents preserve preside president press pressure prestige presume pretend pretty prevail prevent preview
previous prey price pride priest primary prime primitive prince princess principal principle print prior priority
prise prism prison privacy private privilege prize pro probable probably probe problem procedure proceed process
proclaim procure prod produce product profess profession professional professor proficient profile profit
profound programme program progress prohibit project prolific prolong prominent promise promote prompt prone
pronoun pronounce proof prop propaganda propel proper properly property prophecy prophesy prophet proportion
proposal propose prosecute prospect prosper protect protein protest prototype proud prove proverb provide
province provision provoke prow prowess prowl proxy prudent prune pry psalm pseudo psychology pub public publish
pudding puddle puff pull pulp pulpit pulse pump pumpkin pun punch punctual punish pupil puppet puppy purchase
pure purely purge purify purity purple purpose purr purse pursue pursuit push put puzzle pyramid
quack quail quaint quake qualify quality quantity quarrel quarry quart quarter quartz quash quay queen queer
quell quench query quest question queue quick quid quiet quill quilt quit quite quiver quiz quota quote
rabbit race rack racket radar radiant radiate radiator radical radio radish radius raft rag rage ragged raid
rail railway rain raise raisin rake rally ram ramble ramp ran ranch rancid random rang range ranger rank ransom
rant rap rapid rapt rare rarely rascal rash raspberry rat rate rather ratify ratio ration rational rattle rave
raven raw ray raze razor reach react read reader readily reading ready real realise realistic reality realize
really realm reap rear reason reasonable reassure rebate rebel rebound rebuild rebuke recall recap recede
receipt receive recent recently reception recess recipe recipient reciprocal recite reckless reckon reclaim
recline recognise recognize recoil recollect recommend reconcile record recount recover recreation recruit
rectangle rectify recur recycle red redeem reduce redundant reed reef reek reel refer referee reference refine
reflect reform refrain refresh refuge refund refuse refute regain regal regard regime regiment region register
regret regular regulate rehearse reign rein reindeer reinforce reject rejoice relapse relate relation relative
relax relay release relent relevant reliable relic relief relieve religion relinquish relish reluctant rely
remain remainder remark remedy remember remind reminisce remit remnant remorse remote removal remove render
renew renounce renovate renown rent repair repay repeal repeat repel repent replace replay replica reply report
repose represent repress reprieve reprimand reproach reproduce reptile republic repulse reputation request
require rescue research resemble resent reserve reservoir reside residence resident residue resign resist
resolute resolve resort resource respect respond response responsible rest restaurant restore restrain restrict
result resume retail retain retaliate retard retina retire retort retract retreat retrieve return reunion reveal
revel revenge revenue revere reverse revert review revise revive revoke revolt revolution revolve reward
rheumatism rhyme rhythm rib ribbon rice rich rid ridden riddle ride ridge ridicule rife rifle rift rig right
rigid rigorous rim rind ring rinse riot rip ripe ripple rise risk rite ritual rival river rivet road roam roar
roast rob robe robin robot robust rock rocket rod rode rodent roe rogue role roll romance roof rook room roost
root rope rose rosy rot rota rotate rote rotten rouge rough round rouse rout route routine rove row royal rub
rubber rubbish rubble ruby rudder rude rue rug rugby rugged ruin rule ruler rum rumble rumour run rung runway
rural ruse rush rust rustic rustle rut ruthless rye
sack sacred sacrifice sad saddle safe safety sag saga sage said sail saint sake salad salary sale saliva salmon
salon saloon salt salute salvage salvation same sample sanction sanctuary sand sandal sandwich sane sang
sanitary sank sap sapling sapphire sarcasm sardine sash sat satchel satellite satin satire satisfy saturate
saturday sauce saucer sausage savage save savour saw say scab scaffold scald scale scalp scan scandal scanty
scapegoat scar scarce scare scarf scarlet scatter scavenge scene scenery scent sceptic schedule scheme scholar
school schooner science scissors scoff scold scoop scooter scope scorch score scorn scorpion scour scourge scout
scowl scramble scrap scrape scratch scrawl scream screech screen screw scribble script scroll scrub scruple
scrutiny scuffle sculpt scum scurry scuttle scythe sea seal seam search season seat secede seclude second secret
secretary sect section sector secular secure sedate sediment seduce see seed seek seem seen seep segment seize
seldom select self sell seller semester semi senate send senior sensation sense sensible sensitive sent
sentence sentiment sentry separate september sequel sequence serene sergeant serial series serious sermon serpent
servant serve server service session set setback settle seven seventh seventy sever several severe sew sewage
sewer sewn sex shabby shack shade shadow shady shaft shaggy shake shaky shall shallow sham shame shampoo shan't
shape share shark sharp shatter shave shawl she she'd she'll she's sheaf shear shears sheath shed sheen sheep
sheer sheet shelf shell shelter shelve shepherd sheriff sherry shield shift shilling shimmer shin shine shiny
ship shipment shirk shirt shiver shoal shock shod shoddy shoe shone shook shoot shop shore shorn short shortage
shorten shortly shot should shoulder shouldn't shout shove shovel show shower shown shrank shrapnel shred shrew
shrewd shriek shrill shrimp shrine shrink shrivel shroud shrub shrug shrunk shudder shuffle shun shunt shut
shutter shuttle shy sibling sick sickle side siege sieve sift sigh sight sign signal signature significance
significant signify silence silent silk sill silly silt silver similar simmer simple simplicity simplify simply
simulate simultaneous sin since sincere sinew sing singe single singular sinister sink sip siphon sir siren
sister sit site situate situation six sixth sixty size sizzle skate skeleton sketch skew skewer ski skid skill
skim skin skinny skip skipper skirmish skirt skull skunk sky slab slack slain slam slander slang slant slap slash
slate slaughter slave slavery slay sled sledge sleek sleep sleet sleeve sleigh slender slept slew slice slick
slid slide slight slightly slim slime sling slink slip slipper slit sliver slobber slog slogan slop slope sloppy
slot sloth slouch slough slovenly slow sludge slug sluggish sluice slum slumber slump slung slunk slur slush sly
smack small smart smash smear smell smelt smile smirk smite smith smock smog smoke smooth smother smoulder smudge
smug smuggle snack snag snail snake snap snare snarl snatch sneak sneer sneeze sniff snigger snip snipe snivel
snob snoop snooze snore snorkel snort snout snow snub snuff snug snuggle so soak soap soar sob sober soccer
social society sock socket soda sodden sofa soft soften software soggy soil sojourn solace solar sold solder
soldier sole solemn solicit solid solidarity solitary solitude solo soluble solution solve solvent sombre some
somebody someday somehow someone somersault something sometime sometimes somewhat somewhere son sonata song sonic
sonnet soon soot soothe sophisticated soprano sorcery sordid sore sorrow sorry sort sought soul sound soup sour
source south southern souvenir sovereign sow sown soy spa space spacious spade spaghetti span spaniel spank
spanner spare spark sparkle sparrow sparse spasm spat spate spatial spatter spawn speak spear special species
specific specify specimen speck speckle spectacle spectator spectre spectrum speculate speech speed spell spend
spent sphere spice spider spike spill spin spinach spindle spine spinster spiral spire spirit spit spite splash
spleen splendid splendour splice splint splinter split splutter spoil spoke spoken sponge sponsor spontaneous
spoof spook spool spoon sporadic spore sport spot spouse spout sprain sprang sprawl spray spread spree sprig
sprightly spring sprinkle sprint sprite sprout spruce sprung spun spur spurn spurt spy squabble squad squadron
squalid squall squalor squander square squash squat squawk squeak squeal squeamish squeeze squelch squid squint
squire squirm squirrel squirt stab stability stable stack stadium staff stag stage stagger stagnant staid stain
stair stake stale stalk stall stallion stalwart stamina stammer stamp stampede stance stand standard stanza
staple star starch stare stark starling start startle starve state stately statement statesman static station
stationary stationery statistic statue stature status statute staunch stave stay stead steadfast steady steak
steal stealth steam steed steel steep steeple steer stem stench stencil step stepping stereo sterile sterling
stern stethoscope stew steward stick sticky stiff stifle stigma stile still stilt stimulate sting stingy stink
stint stipend stipulate stir stirrup stitch stoat stock stocky stodgy stoic stoke stole stolen stolid stomach
stone stony stood stool stoop stop stoppage storage store storey stork storm story stout stove stow straddle
straggle straight straightforward strain strait strand strange stranger strangle strap strategy stratum straw
strawberry stray streak stream streamline street strength strenuous stress stretch strew stricken strict stride
strife strike string stringent strip stripe strive strode stroke stroll strong stronghold strove struck
structure struggle strum strung strut stub stubble stubborn stuck stud student studio study stuff stuffy stumble
stump stun stung stunk stunt stupefy stupendous stupid stupor sturdy stutter sty style stylus suave subdue
subject subjective sublime submarine submerge submission submit subordinate subscribe subsequent subside
subsidiary subsidy subsist substance substantial substitute subterfuge subtle subtract suburb subversive subway
succeed success successor succinct succulent succumb such suck sudden suds sue suede suet suffer suffice
sufficient suffix suffocate suffrage sugar suggest suicide suit suitable suite suitor sulk sullen sulphur sultan
sultry sum summarise summarize summary summer summit summon sumptuous sun sunday sunk sunny sunrise sunset
sunshine super superb superficial superfluous superintendent superior superlative supermarket supernatural
supersede superstition supervise supper supplant supple supplement supply support suppose suppress supreme
surcharge sure surely surety surf surface surfeit surge surgeon surgery surly surmise surmount surname surpass
surplice surplus surprise surrender surreptitious surrogate surround surveillance survey survive susceptible
suspect suspend suspense suspension suspicion sustain swab swagger swallow swam swamp swan swap swarm swarthy
swat swathe sway swear sweat sweater sweep sweet sweetheart swell swelter swept swerve swift swig swill swim
swindle swine swing swipe swirl swish switch swivel swollen swoon swoop sword swore sworn swum swung sycamore
syllable syllabus symbol symmetry sympathy symphony symptom synagogue synchronise syndicate syndrome synonym
synopsis syntax synthesis synthetic syringe syrup system
tab table tablet taboo tacit taciturn tack tackle tact tactic tadpole tag tail tailor taint take taken tale
talent talisman talk talkative tall tally talon tambourine tame tamper tan tandem tang tangent tangerine
tangible tangle tank tankard tanker tantalise tantamount tantrum tap tape taper tapestry tar tardy target tariff
tarmac tarnish tarpaulin tart tartan task tassel taste tasty tatter tattoo taught taunt taut tavern tawdry tawny
tax taxi tea teach teacher teak team tear tease teat technical technician technique technology tedious tedium
tee teem teenage teeter teeth teethe teetotal telegram telephone telescope television tell teller temper
temperament temperance temperate temperature tempest temple tempo temporal temporary tempt ten tenacious tenancy
tenant tend tendency tender tendon tendril tenement tenet tennis tenor tense tension tent tentacle tentative
tenth tenuous tenure tepid term terminal terminate terminology terminus termite terrace terrain terrestrial
terrible terrier terrific terrify territory terror terse test testament testify testimony testy tether text
textbook textile texture than thank that that's thatch thaw the theatre theater theft their theirs them theme
themselves then thence theology theorem theory therapy there there's thereafter thereby therefore therein
thermal thermometer thermostat thesaurus these thesis they they'd they'll they're they've thick thicken thicket
thief thieves thigh thimble thin thing think third thirst thirsty thirteen thirty this thistle thither thong
thorn thorough thoroughfare those though thought thoughtful thousand thrash thread threat threaten three thresh
threshold threw thrice thrift thrill thrive throat throb throes throne throng throttle through throughout throve
throw thrown thrush thrust thud thug thumb thump thunder thursday thus thwart thyme tiara tick ticket tickle
tidal tide tidings tidy tie tier tiff tiger tight tighten tile till tiller tilt timber time timely timid timorous
tin tincture tinder tinge tingle tinker tinkle tinsel tint tiny tip tipple tipsy tiptoe tirade tire tired
tiresome tissue tit titanic titbit tithe title titter titular to toad toast tobacco toboggan today toddle
toddler toe toffee together toil toilet token told tolerable tolerance tolerant tolerate toll tomato tomb
tombola tomboy tome tomfoolery tomorrow ton tone tongs tongue tonic tonight tonnage tonne tonsil too took tool
tooth top topaz topic topical topmost topography topple torch tore torment torn tornado torpedo torpid torque
torrent torrid torsion torso tort tortoise tortuous torture toss tot total totalitarian totem totter touch touchy
tough toupee tour tourism tourist tournament tourniquet tousle tout tow toward towards towel tower town towpath
toxic toxin toy trace track tract tractable traction tractor trade tradition traduce traffic tragedy tragic
trail trailer train trainee trait traitor trajectory tram trammel tramp trample trampoline trance tranquil
transact transatlantic transcend transcribe transcript transfer transfigure transfix transform transfuse
transgress transient transistor transit transition transitive transitory translate translucent transmission
transmit transmute transom transparent transpire transplant transport transpose transverse trap trapeze trash
trauma travail travel traverse travesty trawl tray treacherous treacle tread treadle treason treasure treasury
treat treatise treatment treaty treble tree trefoil trek trellis tremble tremendous tremor tremulous trench
trenchant trend trepidation trespass tress trestle trial triangle tribe tribulation tribunal tributary tribute
trick trickle tricky tricycle trident tried trifle trigger trill trillion trilogy trim trinity trinket trio
trip tripartite tripe triple triplet triplicate tripod trite triumph trivet trivial trod trodden troll trolley
trombone troop trooper trophy tropic trot troth troubadour trouble troublesome trough trounce troupe trousers
trousseau trout trove trowel truant truce truck truculent trudge true truffle truism truly trump trumpery
trumpet truncate truncheon trundle trunk truss trust trustee truth try tryst tub tuba tubby tube tuber tuck
tuesday tuft tug tuition tulip tumble tumbler tummy tumour tumult tuna tundra tune tunic tunnel turban turbid
turbine turbot turbulent tureen turf turgid turkey turmoil turn turncoat turner turning turnip turnover
turnpike turnstile turntable turpentine turpitude turquoise turret turtle tusk tussle tutor tutorial tv twain
twang tweak tweed tweet tweezers twelfth twelve twentieth twenty twice twiddle twig twilight twill twin twine
twinge twinkle twirl twist twitch twitter two type typical typist tyranny tyrant tyre
ugly ulcer ulterior ultimate ultimatum umbrage umbrella umpire unable unanimous unaware unbearable uncanny
uncertain uncle uncomfortable unconscious uncouth under undergo undergraduate underground undergrowth underhand
underline underling undermine underneath underpin underrate understand understate understudy undertake
undertone underwear underwent underworld underwrite undid undo undoubtedly undress undue undulate unduly
unearth unearthly uneasy unemployed unequal unerring uneven unexpected unfair unfaithful unfamiliar unfasten
unfit unfold unforeseen unfortunate unfounded unfurl ungainly ungodly ungrateful unguarded unhappy unhealthy
unheard unicorn uniform unify unilateral unimportant uninterested union unique unison unit unite unity
universal universe university unjust unkempt unkind unknown unlawful unleash unless unlike unlikely unload
unlock unlucky unmask unmistakable unmitigated unnatural unnecessary unnerve unpack unpalatable unparalleled
unpleasant unpopular unprecedented unravel unreal unreasonable unrelenting unremitting unrest unruly unsavoury
unscathed unscrew unscrupulous unseat unseemly unseen unsettle unsightly unskilled unsound unspeakable unstable
unsteady unsuitable untenable unthinkable untidy untie until untimely unto untold untoward untrue unused
unusual unveil unwell unwieldy unwilling unwind unwise unwitting unwonted unworthy unwrap up upbraid upbringing
update upgrade upheaval upheld uphill uphold upholster upkeep upland uplift upon upper uppermost upright
uprising uproar uproot upset upshot upside upstairs upstart upstream uptake uptight upturn upward uranium urban
urbane urchin urge urgent urine urn us usable usage use used useful useless user usher usual usually usurp usury
utensil utility utilise utilize utmost utter utterance
vacant vacate vacation vaccinate vacillate vacuum vagabond vagary vagrant vague vain vale valentine valet
valiant valid validate valley valour valuable value valve van vandal vane vanguard vanilla vanish vanity
vanquish vantage vapid vaporise vapour variable variance variant variation varied variegated variety various
varnish vary vase vassal vast vat vault vaunt veal veer vegetable vegetarian vegetate vegetation vehement
vehicle veil vein vellum velocity velvet venal vend vendetta vendor veneer venerable venerate venereal
vengeance vengeful venial venison venom venomous vent ventilate ventricle ventriloquist venture venue veracious
veracity veranda verb verbal verbatim verbose verdant verdict verdure verge verger verify verily verisimilitude
veritable verity vermilion vermin vernacular vernal versatile verse versed version versus vertebra vertical
vertigo verve very vesper vessel vest vestibule vestige vestment vestry veteran veterinary veto vex via viable
viaduct vial viand vibrant vibrate vicar vicarious vice vicinity vicious vicissitude victim victimise victor
victory victual video vie view viewer vigil vigilance vigilant vigorous vigour vile vilify villa village
villain vindicate vindictive vine vinegar vineyard vintage vintner viola violate violence violent violet violin
viper virago virgin virile virtual virtue virtuoso virtuous virulent virus visa visage viscount viscous visible
vision visionary visit visitor visor vista visual visualise vital vitality vitamin vitiate vitreous vitriol
vivacious vivid vixen vocabulary vocal vocation vociferous vodka vogue voice void volatile volcano vole
volition volley volt voltage voluble volume voluminous voluntary volunteer voluptuous vomit voracious vortex
vote voter votive vouch voucher vouchsafe vow vowel voyage vulgar vulnerable vulture
wad waddle wade wafer waffle waft wag wage wager waggle wagon waif wail wain waist waistcoat wait waiter waive
wake waken walk walker wall wallet wallow walnut walrus waltz wan wand wander wane wangle want wanton war warble
ward warden warder wardrobe ware warehouse wares warfare warily warlike warm warmth warn warning warp warrant
warranty warren warrior wart wary was wash washer wasn't wasp wastage waste wasteful watch watchman water
waterfall watertight watery watt wattle wave waver wavy wax way wayfarer waylay wayside wayward we we'd we'll
we're we've weak weaken weakling weakness weal wealth wealthy wean weapon wear weary weasel weather weave weaver
web wed wedding wedge wedlock wednesday wee weed week weekday weekend weekly weep weevil weft weigh weight
weighty weir weird welcome weld welfare well wellington welter wench wend went wept were weren't werewolf west
westerly western westward wet wether whack whale wharf what what's whatever wheat wheedle wheel wheelbarrow
wheeze whelk whelp when whence whenever where where's whereabouts whereas whereby wherein whereupon wherever
whet whether whey which whichever whiff while whilst whim whimper whimsical whine whinny whip whir whirl
whirlpool whirlwind whisk whisker whiskey whisky whisper whist whistle whit white whiten whither whiting whitish
whittle whiz who who'd who'll who's who've whoever whole wholehearted wholesale wholesome wholly whom whoop
whopper whore whorl whose why wick wicked wicker wicket wide widen widespread widow widower width wield wife
wig wiggle wigwam wild wilderness wildfire wile wilful will willing willow willy wilt wily wimple win wince
winch wind windfall windmill window windpipe windscreen windward windy wine wing wink winkle winner winning
winnow winsome winter wintry wipe wire wireless wiry wisdom wise wisecrack wish wishful wisp wistaria wistful
wit witch witchcraft with withal withdraw withdrawn wither withheld withhold within without withstand witless
witness witticism witty wives wizard wizened woad wobble woe woebegone woeful woke woken wold wolf woman womanly
womb wombat women won won't wonder wonderful wondrous wont woo wood woodcut wooded wooden woodland woodpecker
woodwind woodwork woody woof wool woollen woolly word wording wordy wore work worker workman workmanship
workshop world worldly worm worn worry worse worsen worship worst worsted worth worthless worthwhile worthy
would wouldn't wound wove woven wow wraith wrangle wrap wrapper wrath wreak wreath wreathe wreck wreckage wren
wrench wrest wrestle wretch wretched wriggle wring wrinkle wrist wristwatch writ write writer writhe writing
written wrong wrongful wrote wrought wrung wry
yacht yak yam yank yap yard yardstick yarn yawn yea yeah year yearling yearly yearn yeast yell yellow yelp yen
yeoman yes yesterday yet yew yield yoga yoghurt yoke yokel yolk yonder yore you you'd you'll you're you've young
youngster your yours yourself yourselves youth youthful yowl
zany zeal zealot zealous zebra zenith zephyr zero zest zigzag zinc zip zither zodiac zombie zone zoo zoology zoom
ascend assistance assistants attendance attendants bases bazaar bizarre beet bight byte boarder bough boy buoy
bread bred bridal bridle broach brooch cache canvas canvass capitol carat carrot caret cede censer censor censure
sensor cession chews chute coo coup council cue dessert die discreet faze gamble gambol gild guild gorilla
guerrilla grate grisly grizzly halve heroin horde jam jamb led liken lichen loch mews muse none nun pallet peak
peek pique pedal peddle plum plumb pole poll pore pour rain reign rein rap wrap rest wrest ring wring road rode
rowed roe row role roll root route rose rows rye wry sealing ceiling serf surf shear sheer sic sick slay sleigh
soar sore sole soul some sum stair stare stake steak step steppe tacks tax tare tear taught taut tea tee team
teem tern turn throne thrown tic tick tide tied tire tyre toad toed towed toe tow vain vane vein wade weighed
wail whale waist waste wait weight waive wave ware wear where warn worn way weigh whey weak week weather whether
we'd weed wheel weal while wile whine wine whirled world whit wit yew ewe you yoke yolk
monday tuesday wednesday thursday friday saturday sunday january february march april may june july august
september october november december one two three four five six seven eight nine ten eleven twelve thirteen
fourteen fifteen sixteen seventeen eighteen nineteen twenty thirty forty fifty sixty seventy eighty ninety
hundred thousand million billion first second third fourth fifth sixth seventh eighth ninth tenth
gonna wanna gotta kinda sorta dunno lemme gimme y'all ain't isn't aren't ok yep nope hmm
";

#[cfg(test)]
mod tests {
    use super::*;

    fn found(old: &str, new: &str, language: &str) -> Vec<(String, String)> {
        offers(old, new, language, &[]).into_iter().map(|o| (o.heard, o.word)).collect()
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn corrections_of_what_was_heard_are_offered() {
        for (old, new, heard, word) in [
            ("Ask Gunathan today.", "Ask Raghunathan today.", "Gunathan", "Raghunathan"),
            ("Gunathan", "Raghunathan", "Gunathan", "Raghunathan"),
            ("Ask gunathan", "Ask Raghunathan", "gunathan", "Raghunathan"),
            ("Gunathan is here", "Raghunathan is here", "Gunathan", "Raghunathan"),
            ("Push it to get hub tonight", "Push it to GitHub tonight", "get hub", "GitHub"),
            ("Push it to git hub tonight", "Push it to GitHub tonight", "git hub", "GitHub"),
            ("Push it to github tonight", "Push it to GitHub tonight", "github", "GitHub"),
            ("I bought an iphone", "I bought an iPhone", "iphone", "iPhone"),
            ("Tell John about it", "Tell Joan about it", "John", "Joan"),
            ("I met priyanca yesterday", "I met Priyanka yesterday", "priyanca", "Priyanka"),
            ("Deploy it on cuber netes now", "Deploy it on Kubernetes now", "cuber netes", "Kubernetes"),
            ("Run kube ctl first", "Run kubectl first", "kube ctl", "kubectl"),
            ("Call it over gprc now", "Call it over grpc now", "gprc", "grpc"),
            ("Ask @Gunathan🎉 today", "Ask Raghunathan today", "Gunathan", "Raghunathan"),
            ("@Gunathan🎉", "Raghunathan", "Gunathan", "Raghunathan"),
            ("Ping #Aakesh 🚀 now", "Ping #Aakash 🚀 now", "Aakesh", "Aakash"),
            ("We use Postgress for this", "We use Postgres for this", "Postgress", "Postgres"),
            ("Ask Gunathan's team", "Ask Raghunathan's team", "Gunathan", "Raghunathan"),
            ("Open the Figmar file", "Open the Figma file", "Figmar", "Figma"),
            ("Send it to Aakesh, please.", "Send it to Aakash, please.", "Aakesh", "Aakash"),
            ("It works with Orth two tokens", "It works with OAuth two tokens", "Orth", "OAuth"),
            ("We moved to Versal last week", "We moved to Vercel last week", "Versal", "Vercel"),
        ] {
            assert_eq!(found(old, new, "en"), pairs(&[(heard, word)]), "{old} -> {new}");
        }
    }

    #[test]
    fn changes_that_would_do_harm_elsewhere_are_not_offered() {
        for (old, new) in [
            // ordinary words
            ("Put it over there bags", "Put it over their bags"),
            ("I want to of them", "I want two of them"),
            ("Your welcome here", "You're welcome here"),
            ("It has no affect on us", "It has no effect on us"),
            ("The principle said so", "The principal said so"),
            ("We meet on Monday", "We meet on Sunday"),
            ("Send the report", "Send the reports"),
            ("She walk home", "She walked home"),
            ("Then we left", "Than we left"),
            ("Call me in the morning", "Call me in the evening"),
            ("The cat sat", "The car sat"),
            ("We can do it", "We can't do it"),
            ("Turn it on", "Turn IT on"),
            ("Ask us", "Ask US"),
            ("I like the mark down", "I like the Markdown"),
            ("Ask sales force about it", "Ask Salesforce about it"),
            ("See you to morrow", "See you tomorrow"),
            // not what was heard: a different word
            ("Ask Gunathan today", "Ask Priyanka today"),
            ("We fly to Paris", "We fly to Berlin"),
            // an added or removed word
            ("Ask Gunathan today", "Ask Mr Raghunathan today"),
            ("Ask Gunathan today", "Ask Gunathan again today"),
            ("Ask Gunathan today", "Ask today"),
            // punctuation and layout
            ("hello there gunathan", "Hello there, gunathan."),
            ("Yes. we can", "Yes. We can"),
            ("gunathan came", "Gunathan came"),
            ("It is done.\nnext item", "It is done.\nNext item"),
            ("Wait Gunathan", "Wait, Gunathan!"),
            ("A well known fact", "A well-known fact"),
            // capitals that say nothing
            ("I love the apple pie", "I love the Apple pie"),
            ("this is Important to me", "this is important to me"),
            // numbers
            ("Room 12 is free", "Room 13 is free"),
            ("Meet at 3pm sharp", "Meet at 4pm sharp"),
            ("It costs 1,000 dollars", "It costs 1000 dollars"),
            ("I have five apples", "I have 5 apples"),
            // endings on a name
            ("Our API is down", "Our APIs is down"),
            ("Ask Raghunathan team", "Ask Raghunathan's team"),
            // ordinary words only, however they are joined
            ("Add it to the read me", "Add it to the README"),
            ("Save it to one drive", "Save it to OneDrive"),
            ("Call me on face time", "Call me on FaceTime"),
            ("Open the key note", "Open the KeyNote"),
            ("Turn on two factor", "Turn on TwoFactor"),
            ("We use type script here", "We use TypeScript here"),
            // capitals without one inside the word
            ("Open the settings page", "Open the Settings page"),
            ("Open the dashboard now", "Open the Dashboard now"),
            ("I flew to york.", "I flew to York."),
            ("Red vs blue", "Red VS blue"),
            // three letters or fewer
            ("We call the api here", "We call the API here"),
            ("Tell Jon about it", "Tell John about it"),
            // another word: a prefix, an ending, or simply not the same
            ("We need authentication here", "We need authorization here"),
            ("Authentication is broken", "Authorization is broken"),
            ("We encrypt the file", "We decrypt the file"),
            ("Encrypt the file", "Decrypt the file"),
            ("Plan the migration today", "Plan the mitigation today"),
            ("Migration is planned", "Mitigation is planned"),
            ("Add the dependency now", "Add the dependence now"),
            ("Dependency was added", "Dependence was added"),
            ("Make it sync today", "Make it async today"),
            ("It is nullable here", "It is unnullable here"),
            ("The kubelet restarted", "The kublet restarted"),
            ("Run kube cuttle first", "Run kubectl first"),
            // nothing changed
            ("Same text.", "Same text."),
            ("", "Raghunathan"),
            ("Raghunathan", ""),
        ] {
            assert_eq!(found(old, new, "en"), pairs(&[]), "{old} -> {new}");
        }
    }

    #[test]
    fn several_corrections_are_each_offered_up_to_three() {
        let old = "Gunathan and Priyanca met Aakesh and Versal in the office on a day";
        let new = "Raghunathan and Priyanka met Aakash and Vercel in the office on a day";
        assert_eq!(
            found(old, new, "en"),
            pairs(&[("Gunathan", "Raghunathan"), ("Priyanca", "Priyanka"), ("Aakesh", "Aakash")])
        );
        // next to each other
        assert_eq!(
            found("Ask Jahn Smyth about the plan", "Ask John Smith about the plan", "en"),
            pairs(&[("Jahn", "John"), ("Smyth", "Smith")])
        );
        // beside a word that isn't a correction
        assert_eq!(
            found("Ask the Gunathan about the plan", "Ask Dr Raghunathan about the plan", "en"),
            pairs(&[("Gunathan", "Raghunathan")])
        );
    }

    #[test]
    fn a_rewrite_is_not_a_correction() {
        let old = "Gunathan can you send me the file before lunch today";
        let new = "Raghunathan would it be possible to share that document later this week";
        assert_eq!(found(old, new, "en"), pairs(&[]));
        let old = "ping gunathan about the old build and the new one";
        let new = "Ask Raghunathan whether our latest release passed its checks";
        assert_eq!(found(old, new, "en"), pairs(&[]));
    }

    #[test]
    fn a_word_left_elsewhere_or_changed_two_ways_is_not_offered() {
        assert_eq!(found("John met John at the door", "John met Joan at the door", "en"), pairs(&[]));
        assert_eq!(found("Jahn saw the other Jahn there", "John saw the other Joan there", "en"), pairs(&[]));
        // the same correction twice is one offer
        assert_eq!(
            found("Jahn saw the other Jahn there", "John saw the other John there", "en"),
            pairs(&[("Jahn", "John")])
        );
    }

    #[test]
    fn what_the_dictionary_already_has_is_not_offered() {
        let word = |word: &str, heard: Option<&str>| Word { id: 1, word: word.into(), heard: heard.map(Into::into) };
        let ask = |words: &[Word]| offers("Ask gunathan now", "Ask Raghunathan now", "en", words);
        assert!(ask(&[word("Raghunathan", Some("Gunathan"))]).is_empty());
        assert!(ask(&[word("Someone", Some("gunathan"))]).is_empty());
        // changing what the dictionary wrote back again would go round in circles
        assert!(ask(&[word("Gunathan", None)]).is_empty());
        // the right word is known, but not this way of hearing it
        assert_eq!(ask(&[word("Raghunathan", None)]).len(), 1);
    }

    #[test]
    fn other_languages_are_stricter() {
        // a name, four letters or more
        assert_eq!(
            found("Спроси Гунатхан сегодня", "Спроси Рагхунатхан сегодня", "ru"),
            pairs(&[("Гунатхан", "Рагхунатхан")])
        );
        assert_eq!(found("Wir nutzen github heute", "Wir nutzen GitHub heute", "de"), pairs(&[("github", "GitHub")]));
        for (old, new, language) in [
            // short words
            ("Frag Jon heute", "Frag Jan heute", "de"),
            // ordinary words, which there is no list for
            ("Il est dans la maison", "Il est sans la maison", "fr"),
            ("Они пошли домой", "Они пошла домой", "ru"),
            // capitals alone don't say it is a name
            ("Das ist mein haus hier", "Das ist mein Haus hier", "de"),
            // no spaces between words
            ("私はGunathanです", "私はRaghunathanです", "ja"),
            ("Gunathan", "Raghunathan", "zh"),
        ] {
            assert_eq!(found(old, new, language), pairs(&[]), "{old} -> {new}");
        }
    }

    #[test]
    fn long_texts_are_compared_without_trouble() {
        let filler = "and then we went on ".repeat(600);
        let old = format!("Gunathan {filler} Priyanca");
        let new = format!("Raghunathan {filler} Priyanka");
        assert_eq!(found(&old, &new, "en"), pairs(&[("Gunathan", "Raghunathan"), ("Priyanca", "Priyanka")]));
    }

    #[test]
    fn a_very_large_change_gives_no_offers_and_does_not_run_out_of_memory() {
        // Each of these once asked for gigabytes.
        let one = "a".repeat(100_000);
        assert_eq!(found(&one, &format!("{}b", &one[1..]), "en"), pairs(&[]));
        assert_eq!(found(&format!("x y {one}"), &format!("{one}b"), "en"), pairs(&[]));
        let words = |start: &str| (0..5000).map(|i| format!("{start}{i}")).collect::<Vec<_>>().join(" ");
        let began = std::time::Instant::now();
        assert_eq!(found(&words("Alpha"), &words("Omega"), "en"), pairs(&[]));
        // the same under the limit of what is compared
        let fewer = |start: &str| (0..3000).map(|i| format!("{start}{i}")).collect::<Vec<_>>().join(" ");
        assert_eq!(found(&fewer("Alpha"), &fewer("Omega"), "en"), pairs(&[]));
        assert!(began.elapsed() < std::time::Duration::from_secs(10), "{:?}", began.elapsed());
    }

    #[test]
    fn an_offer_does_what_it_says_in_the_dictionary() {
        let old = "Push to get hub, then ask (gunathan).";
        let new = "Push to GitHub, then ask (Raghunathan).";
        let words: Vec<Word> = offers(old, new, "en", &[])
            .into_iter()
            .map(|o| Word { id: 0, word: o.word, heard: Some(o.heard) })
            .collect();
        assert_eq!(crate::text::apply_dictionary(old, &words), new);
    }
}
