//! How VoiceFlow has been used, counted from the history. Pure functions: nothing here is saved or sent.
use crate::live::wide;
use serde::Serialize;

/// The chart shows this many days.
const CHART_DAYS: usize = 14;
/// What speaking is compared with.
const TYPING_WPM: f64 = 40.0;
/// Faster than this is not speech: a snippet that expanded, or a length that wasn't measured.
const FASTEST_WPM: f64 = 400.0;
/// Thai, Lao, Khmer and Burmese have no spaces between words either, and their characters are letters and vowel
/// signs, not words: about this many make a word.
const LETTERS_A_WORD: u64 = 4;

#[derive(Debug, PartialEq, Serialize)]
pub struct Stats {
    pub words: u64,
    pub dictations: u64,
    /// Words per minute of recording. None when nothing has a length to go by.
    pub speed: Option<u32>,
    /// Days in a row with a dictation, up to today, or up to yesterday while today has none.
    pub streak: u32,
    /// Typing the words at 40 a minute, less the time it took to say them. Never below 0.
    pub saved_seconds: f64,
    /// Words on each of the last 14 days, the oldest first and today last.
    pub daily: Vec<u64>,
}

/// One history entry, as far as it matters here.
pub struct Spoken {
    /// Unix time in milliseconds.
    pub created: i64,
    pub text: String,
    pub seconds: f64,
}

/// `days` are the starts of the local days, the oldest first and today's last. The page gives them: only it knows the
/// time zone, and a day is not always 24 hours long. They must be in order and not empty.
pub fn count(entries: &[Spoken], days: &[i64]) -> Stats {
    let mut daily = vec![0; days.len()];
    let mut dictated = vec![false; days.len()];
    let (mut total, mut timed_words, mut timed_seconds) = (0, 0, 0.0);
    for entry in entries {
        let words = words(&entry.text);
        total += words;
        // The last day that has begun. One from "tomorrow", after the clock was set back, is today's.
        if let Some(day) = days.partition_point(|start| *start <= entry.created).checked_sub(1) {
            daily[day] += words;
            dictated[day] = true;
        }
        if words > 0 && entry.seconds > 0.0 && words as f64 * 60.0 / entry.seconds <= FASTEST_WPM {
            timed_words += words;
            timed_seconds += entry.seconds;
        }
    }
    let ended = dictated.len() - usize::from(dictated.last() == Some(&false));
    let streak = dictated[..ended].iter().rev().take_while(|day| **day).count() as u32;
    let chart = CHART_DAYS.saturating_sub(daily.len());
    Stats {
        words: total,
        dictations: entries.len() as u64,
        speed: (timed_seconds > 0.0).then(|| (timed_words as f64 * 60.0 / timed_seconds).round() as u32),
        streak,
        saved_seconds: (timed_words as f64 * 60.0 / TYPING_WPM - timed_seconds).max(0.0),
        daily: std::iter::repeat_n(0, chart)
            .chain(daily.into_iter().skip(days.len().saturating_sub(CHART_DAYS)))
            .collect(),
    }
}

/// Words are what stands between spaces. In Chinese and Japanese each character is one. Marks alone, such as a dash,
/// are not words, and neither is the number of a list item.
fn words(text: &str) -> u64 {
    text.lines()
        .map(|line| {
            let mut tokens = line.split_whitespace().peekable();
            // "1." at the start of a line with more on it. Alone, it is something that was said.
            if let Some(first) = tokens.next_if(|t| list_number(t))
                && tokens.peek().is_none()
            {
                return token_words(first);
            }
            tokens.map(token_words).sum()
        })
        .sum()
}

fn list_number(token: &str) -> bool {
    token.strip_suffix('.').is_some_and(|n| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Usually one. More when it holds characters of a language written without spaces.
fn token_words(token: &str) -> u64 {
    let (mut words, mut letters, mut in_word) = (0, 0, false);
    for c in token.chars() {
        if matches!(c, '\u{0e00}'..='\u{0eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}') {
            letters += u64::from(c.is_alphanumeric());
            in_word = false;
        } else if wide(c) {
            words += u64::from(c.is_alphanumeric());
            in_word = false;
        } else if c.is_alphanumeric() && !in_word {
            words += 1;
            in_word = true;
        }
    }
    words + letters.div_ceil(LETTERS_A_WORD)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600_000;

    fn said(created: i64, text: &str, seconds: f64) -> Spoken {
        Spoken { created, text: text.into(), seconds }
    }

    /// The starts of `n` days of 24 hours, the last at `n - 1` days.
    fn days(n: i64) -> Vec<i64> {
        (0..n).map(|d| d * 24 * HOUR).collect()
    }

    #[test]
    fn words_are_split_at_spaces_and_marks_are_not_words() {
        assert_eq!(words("  Hello,  world — it's 3.5 o'clock... "), 5);
        assert_eq!(words("and/or e-mail"), 2);
        assert_eq!(words(""), 0);
        assert_eq!(words("... !"), 0);
        assert_eq!(words("Привет, мир"), 2);
    }

    #[test]
    fn list_markers_are_not_words() {
        assert_eq!(words("Things to buy\n- Milk\n- Eggs"), 5);
        assert_eq!(words("1. Open the app\n2. Click Settings"), 5);
        assert_eq!(words("2."), 1);
        assert_eq!(words("It was 1990. Then 2."), 5);
    }

    #[test]
    fn characters_count_in_languages_without_spaces() {
        assert_eq!(words("你好，世界。"), 4);
        assert_eq!(words("こんにちは"), 5);
        assert_eq!(words("Open 设置 now"), 4);
        assert_eq!(words("abc漢字def"), 4);
        // Thai: about four letters and vowel signs make a word
        assert_eq!(words("สวัสดีครับ"), 3);
        assert_eq!(words("ดี"), 1);
    }

    #[test]
    fn an_empty_history_counts_nothing() {
        let stats = count(&[], &days(20));
        assert_eq!(
            stats,
            Stats { words: 0, dictations: 0, speed: None, streak: 0, saved_seconds: 0.0, daily: vec![0; 14] }
        );
    }

    #[test]
    fn a_day_begins_at_its_start() {
        // The last day but one is 23 hours long, as when the clocks go forward.
        let days = [0, 24 * HOUR, 47 * HOUR];
        let entries = [
            said(24 * HOUR - 1, "one", 1.0),
            said(24 * HOUR, "two words", 1.0),
            said(47 * HOUR - 1, "three more words", 1.0),
            said(47 * HOUR, "four words right here", 1.0),
            said(99 * HOUR, "later", 1.0),
            said(-1, "long ago", 1.0),
        ];
        let stats = count(&entries, &days);
        assert_eq!(stats.daily[11..], [1, 5, 5]);
        assert_eq!(stats.daily.len(), 14);
        assert_eq!((stats.words, stats.dictations), (13, 6));
    }

    #[test]
    fn the_chart_holds_the_last_14_days() {
        let entries = [said(5 * 24 * HOUR, "too old", 1.0), said(6 * 24 * HOUR, "first", 1.0)];
        assert_eq!(count(&entries, &days(20)).daily, [[1].as_slice(), &[0; 13]].concat());
    }

    #[test]
    fn a_streak_needs_every_day_but_not_yet_today() {
        let streak = |dictated: &[i64]| {
            let entries: Vec<_> = dictated.iter().map(|d| said(d * 24 * HOUR + HOUR, "hi", 1.0)).collect();
            count(&entries, &days(30)).streak
        };
        assert_eq!(streak(&[29]), 1);
        assert_eq!(streak(&[27, 28, 29, 29]), 3);
        assert_eq!(streak(&[27, 28]), 2);
        assert_eq!(streak(&[26, 27]), 0);
        assert_eq!(streak(&[25, 27, 28, 29]), 3);
        // longer than the chart
        assert_eq!(streak(&(0..30).collect::<Vec<_>>()), 30);
    }

    #[test]
    fn speed_and_time_saved_leave_out_what_cannot_be_speech() {
        let ten = "a b c d e f g h i j";
        let entries = [
            said(0, ten, 4.0),             // 150 a minute
            said(0, ten, 6.0),             // 100 a minute
            said(0, ten, 0.0),             // no length
            said(0, &ten.repeat(10), 2.0), // a snippet
        ];
        let stats = count(&entries, &days(1));
        assert_eq!(stats.speed, Some(120));
        // 20 words take 30 s to type and took 10 s to say
        assert_eq!(stats.saved_seconds, 20.0);
        assert_eq!(stats.dictations, 4);
        // 400 a minute still counts
        assert_eq!(count(&[said(0, ten, 1.5)], &days(1)).speed, Some(400));
    }

    #[test]
    fn time_saved_is_never_negative() {
        let stats = count(&[said(0, "um", 60.0)], &days(1));
        assert_eq!((stats.speed, stats.saved_seconds), (Some(1), 0.0));
    }
}
