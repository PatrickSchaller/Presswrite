//! Spelling from what's on your screen, and from the fixes you make. Plain
//! string rules, so the tests run on any OS; reading the screen and watching
//! your fixes is in `win/caret.rs`.
//!
//! Both only ever produce distinctive words: names, and words with inner
//! capitals or digits like TraceGains or NavAPI. Ordinary words are left to
//! the recognizer.

use std::collections::HashSet;

/// At most this many terms are kept from one screen.
const MOST_TERMS: usize = 5000;

/// Distinctive words in text on screen: words with inner capitals or digits,
/// like TraceGains, NavAPI or SCS2, and names in the middle of a sentence,
/// like "ask Priya". A capitalized word that also appears in lowercase, like
/// Will and will, isn't a name.
pub fn terms(screen: &str) -> Vec<String> {
    let mut lowercase = HashSet::new();
    let mut found: Vec<&str> = Vec::new();
    let mut names = HashSet::new();
    // The word before started with a lowercase letter, with no break since.
    let mut after_lowercase = false;
    for (gap, word) in spans(screen)
        .into_iter()
        .scan(0, |end, (start, stop)| {
            let gap = &screen[*end..start];
            *end = stop;
            Some((gap, &screen[start..stop]))
        })
    {
        if gap.contains(['.', '!', '?', ':', ';', '\n', '\r', '\t', '•', '|']) {
            after_lowercase = false;
        }
        let first = word.chars().next().unwrap_or_default();
        let long = word.chars().count() >= 3;
        if first.is_lowercase() {
            lowercase.insert(word.to_lowercase());
        } else if long && (inner_capital(word) || mixes_digits(word)) {
            found.push(word);
        } else if long && first.is_uppercase() && after_lowercase {
            found.push(word);
            names.insert(word);
        }
        after_lowercase = first.is_lowercase();
    }
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter(|word| !(names.contains(word) && lowercase.contains(&word.to_lowercase())))
        .filter(|word| seen.insert(*word))
        .take(MOST_TERMS)
        .map(String::from)
        .collect()
}

/// Respells words that sound like a term on screen, like "clawed" with
/// Claude on screen, or "Trace Gains" with TraceGains.
// ponytail: a whole-word Soundex key plus an edit-distance limit. A common
// word that sounds like a term on screen, like "cloud" with Claude showing,
// is still respelled; Double Metaphone or a word-frequency list would tell
// them apart.
pub fn respell(text: &str, terms: &[String]) -> String {
    if terms.is_empty() {
        return text.to_string();
    }
    let words = spans(text);
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    while i < words.len() {
        let (start, end) = words[i];
        // Two words heard for one, like "Trace Gains" for TraceGains.
        if let Some(&(next, next_end)) = words.get(i + 1)
            && text[end..next].chars().all(|c| c == ' ')
            && let Some(term) = best(&text[start..next_end].replace(' ', ""), terms, true)
        {
            out.push_str(&text[last..start]);
            out.push_str(term);
            last = next_end;
            i += 2;
            continue;
        }
        if let Some(term) = best(&text[start..end], terms, false) {
            out.push_str(&text[last..start]);
            out.push_str(term);
            last = end;
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

/// The term `heard` should be, if one sounds enough like it.
fn best<'a>(heard: &str, terms: &'a [String], joined: bool) -> Option<&'a str> {
    if heard.chars().count() < 4 || (!joined && terms.iter().any(|t| t == heard)) {
        return None;
    }
    let key = sound(heard);
    if key.chars().count() < 3 {
        return None;
    }
    let heard = heard.to_lowercase();
    terms
        .iter()
        .filter(|term| !joined || inner_capital(term))
        .filter_map(|term| {
            let lower = term.to_lowercase();
            if lower == heard {
                // Only a casing fix: GitHub for github, but not Will for will.
                return (joined || inner_capital(term)).then_some((0, term));
            }
            let distance = levenshtein(&heard, &lower);
            let longest = heard.chars().count().max(lower.chars().count());
            // Two words joined must be closer: "get up" isn't GitHub.
            let close = if joined {
                distance * 3 <= longest
            } else {
                distance * 2 <= longest
            };
            (close && sound(term) == key).then_some((distance, term))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, term)| term.as_str())
}

/// A "heard -> correct" pair from a fix you made to a dictation: one to
/// three words replaced by a name or term that sounds like them, like
/// "clawed" fixed to Claude. Rewording, and fixes to ordinary words, like
/// "their" to "they're", aren't learned.
pub fn learned(inserted: &str, edited: &str) -> Option<(String, String)> {
    let a: Vec<&str> = inserted.split_whitespace().collect();
    let b: Vec<&str> = edited.split_whitespace().collect();
    let same_start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let same_end = a[same_start..]
        .iter()
        .rev()
        .zip(b[same_start..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let old = &a[same_start..a.len() - same_end];
    let new = &b[same_start..b.len() - same_end];
    if !(1..=3).contains(&old.len()) || !(1..=3).contains(&new.len()) {
        return None;
    }
    let trim = |words: &[&str]| {
        words
            .join(" ")
            .trim_matches(|c: char| !c.is_alphanumeric())
            .to_string()
    };
    let (heard, correct) = (trim(old), trim(new));
    // The vocabulary is a list split at commas and "->".
    if heard.is_empty() || heard == correct || [&heard, &correct].iter().any(|t| t.contains(',') || t.contains("->")) {
        return None;
    }
    if !correct.chars().any(|c| c.is_uppercase() || c.is_numeric()) {
        return None;
    }
    let (h, c) = (squash(&heard), squash(&correct));
    if h == c {
        // A casing fix teaches GitHub, but not Will: "will" is a word too.
        return (inner_capital(&correct) || mixes_digits(&correct)).then_some((heard, correct));
    }
    let close = sound(&heard) == sound(&correct)
        || levenshtein(&h, &c) * 2 <= h.chars().count().max(c.chars().count());
    close.then_some((heard, correct))
}

/// Byte ranges of the runs of letters and digits in `text`.
fn spans(text: &str) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices() {
        match (c.is_alphanumeric(), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                spans.push((s, i));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        spans.push((s, text.len()));
    }
    spans
}

/// TraceGains, NavAPI, iPhone, UIA: a capital after the first letter.
fn inner_capital(word: &str) -> bool {
    word.chars().skip(1).any(char::is_uppercase)
}

fn mixes_digits(word: &str) -> bool {
    word.chars().any(|c| c.is_ascii_digit()) && word.chars().any(char::is_alphabetic)
}

fn squash(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// How a word sounds, roughly: its first letter, then Soundex's consonant
/// classes for the rest of the word (not cut to four), so "clawed" and
/// Claude are both c43.
fn sound(word: &str) -> String {
    fn class(c: char) -> Option<char> {
        match c {
            'b' | 'f' | 'p' | 'v' => Some('1'),
            'c' | 'g' | 'j' | 'k' | 'q' | 's' | 'x' | 'z' => Some('2'),
            'd' | 't' => Some('3'),
            'l' => Some('4'),
            'm' | 'n' => Some('5'),
            'r' => Some('6'),
            '0'..='9' => Some(c),
            _ => None,
        }
    }
    let squashed = squash(word);
    let mut letters = squashed.chars();
    let Some(first) = letters.next() else {
        return String::new();
    };
    let mut key = String::from(first);
    let mut last = class(first);
    for c in letters {
        let code = class(c);
        if let Some(code) = code
            && Some(code) != last
        {
            key.push(code);
        }
        // As in Soundex, h and w don't separate two of the same sound.
        if c != 'h' && c != 'w' {
            last = code;
        }
    }
    key
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (above + 1).min(row[j] + 1).min(diagonal + usize::from(x != *y));
            diagonal = above;
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn keeps_only_distinctive_words_from_the_screen() {
        let screen = "Inbox\nMeeting with Priya about TraceGains and the NavAPI rollout.\n\
                      Please ask Will if he will join. Call 555 or SCS2 today. Settings";
        let terms = terms(screen);
        for kept in ["Priya", "TraceGains", "NavAPI", "SCS2"] {
            assert!(terms.contains(&kept.to_string()), "{kept} in {terms:?}");
        }
        for dropped in ["Inbox", "Meeting", "Please", "Will", "Call", "555", "Settings"] {
            assert!(!terms.contains(&dropped.to_string()), "{dropped} in {terms:?}");
        }
    }

    #[test]
    fn sounds_alike() {
        assert_eq!(sound("clawed"), "c43");
        assert_eq!(sound("Claude"), "c43");
        assert_eq!(sound("Trace Gains"), sound("TraceGains"));
    }

    #[test]
    fn respells_what_sounds_like_a_term_on_screen() {
        let terms = strings(&["Claude", "TraceGains", "GitHub"]);
        assert_eq!(
            respell("I use clawed code daily.", &terms),
            "I use Claude code daily."
        );
        assert_eq!(
            respell("Open the Trace Gains portal, then get hub.", &terms),
            "Open the TraceGains portal, then GitHub."
        );
        assert_eq!(respell("Push it to github.", &terms), "Push it to GitHub.");
        // Ordinary words that don't sound close enough stay.
        let plain = "Get up and bring the draft on Thursday, it's cold.";
        assert_eq!(respell(plain, &terms), plain);
        // A plain name isn't forced onto a lowercase word.
        assert_eq!(respell("I will go.", &strings(&["Will"])), "I will go.");
    }

    #[test]
    fn learns_a_respelled_name_but_not_ordinary_fixes() {
        let pair = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(
            learned("I use clawed code daily. ", "I use Claude code daily."),
            pair("clawed", "Claude")
        );
        assert_eq!(
            learned("Open trace gains now.", "Open TraceGains now."),
            pair("trace gains", "TraceGains")
        );
        assert_eq!(learned("Push to github.", "Push to GitHub."), pair("github", "GitHub"));
        assert_eq!(learned("their going home", "they're going home"), None);
        assert_eq!(learned("Ask will about it.", "Ask Will about it."), None);
        assert_eq!(learned("Send it to Claude.", "Send it to Claude!"), None);
        assert_eq!(
            learned("Send the report today.", "Send the quarterly numbers to Becky by Friday."),
            None
        );
        assert_eq!(learned("Same text.", "Same text."), None);
    }
}
