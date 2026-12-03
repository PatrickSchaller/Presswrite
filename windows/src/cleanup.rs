//! Light, deterministic cleanup. Ported from `Cleanup.light` in `mac/Sources/Cleanup.swift`.
//!
//! Removes hesitation sounds, collapses an adjacent repeated "and"/"the", and
//! applies explicit weekday corrections such as "Tuesday. Actually, make that
//! Thursday." The Mac app's optional local LLM pass is not ported yet.

use crate::vocabulary::{H, HC};
use fancy_regex::Regex;
use std::sync::LazyLock;

static WEEKDAY_CORRECTION: LazyLock<Regex> = LazyLock::new(|| {
    let day = "(?:Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday)";
    let pause = format!(r"[,{HC}—–\-]+");
    let boundary = format!(r"[.,{HC}—–\-]+");
    let cue = format!(r"(?:no[,{HC}]+)?(?:actually|scratch that|I mean)");
    // Across a sentence break, require "make that" so that "Tuesday.
    // Actually, Thursday is a holiday" keeps both independent statements.
    let explicit = format!(r"{boundary}(?:{cue}{pause})?make{H}+that{pause}");
    let inline = format!("{pause}{cue}{pause}");
    // A stated correction can span Whisper's sentence boundary. Require a
    // complete weekday replacement so "I meant Thursday was busy" stays intact.
    let day_end = format!(r"[.!?…](?:{H}|$)|{H}*$");
    let meant = format!(r"{boundary}I{H}+meant{pause}(?={day}(?={day_end}))");
    // An explicit restart also allows a scheduling phrase after the new day.
    let continued_day = format!(r"(?={day}(?={day_end}|{H}+(?:at|by|to)\b))");
    let restart = format!(r"{boundary}no[,{HC}]+I{H}+mean(?:t)?{pause}{continued_day}");
    let correction = format!("(?:{explicit}|{inline}|{meant}|{restart})");
    Regex::new(&format!(r"(?i)\b{day}(?:{correction}({day})\b)+")).expect("weekday pattern")
});

static LEADING_FILLERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:(?:umm*|uhh*|erm)\b[.,!?… ]+)+").unwrap());
static FILLERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?<![\w'-])(?:umm*|uhh*|erm)(?![\w'-])[, ]*").unwrap());
static REPEATED_CONNECTOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)\b(and|the)\b(?:[,{HC}]+\1\b)+")).unwrap());
/// Parakeet sometimes writes a short word and the acronym after it as one
/// word: "theQA department". Names like TraceGains or iPhone don't match.
static GLUED_ACRONYM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(the|a|an|our|your|my|their|this|that|to|of|in|on|for|and|or|with|by|at|from)([A-Z]{2,}s?)\b").unwrap()
});
static SPACE_BEFORE_PUNCTUATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+([,.!?])").unwrap());

pub fn light(input: &str) -> String {
    let text = GLUED_ACRONYM.replace_all(input, "$1 $2");
    let mut text = WEEKDAY_CORRECTION.replace_all(&text, "${1}").into_owned();
    text = LEADING_FILLERS.replace_all(&text, "").into_owned();
    text = FILLERS.replace_all(&text, "").into_owned();
    // Collapse an adjacent repeated connector, but leave quoted text alone.
    if !text.contains('"') && !text.contains('“') {
        text = REPEATED_CONNECTOR.replace_all(&text, "${1}").into_owned();
    }
    text = SPACE_BEFORE_PUNCTUATION
        .replace_all(&text, "${1}")
        .trim()
        .to_string();
    if !text.chars().any(char::is_alphanumeric) {
        return String::new();
    }
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::light;

    #[test]
    fn separates_a_glued_acronym() {
        assert_eq!(
            light("A current example would be theQA department's tool."),
            "A current example would be the QA department's tool."
        );
        assert_eq!(
            light("Call anAPI from ourPCs."),
            "Call an API from our PCs."
        );
        // Names and words that only end in capitals stay as they are.
        for kept in [
            "See TraceGains on my iPhone.",
            "The dataQA set.",
            "Use theme colors.",
        ] {
            assert_eq!(light(kept), kept);
        }
    }

    // Same cases as mac/Tests/CleanupChecks.swift.
    #[test]
    fn matches_mac_behavior() {
        let trace = "Okay, well, I'm gonna say some more things. Hopefully this time you can see TraceGains as its own thing. And also I need to remind me on ";
        let reminder = format!("{trace}Thursday. No, I mean Wednesday to... Check my task.");
        let revised = format!("{trace}Wednesday to... Check my task.");
        let cases: Vec<(&str, &str)> = vec![
            ("Um, please do not ship it.", "Please do not ship it."),
            ("Uh. please check the draft.", "Please check the draft."),
            (
                "I actually enjoyed the review.",
                "I actually enjoyed the review.",
            ),
            (
                "Meet Tuesday, actually, Thursday at noon.",
                "Meet Thursday at noon.",
            ),
            (
                "Liam will review the pull request on Tuesday. Actually, make that Thursday.",
                "Liam will review the pull request on Thursday.",
            ),
            ("Tuesday, actually, make that Thursday", "Thursday"),
            (
                "Liam will review the pull request on Tuesday, I meant Thursday.",
                "Liam will review the pull request on Thursday.",
            ),
            (
                "Meet Tuesday. I meant Thursday. Bring the draft.",
                "Meet Thursday. Bring the draft.",
            ),
            (&reminder, &revised),
            (
                "Put it on Thursday. No, I mean Wednesday.",
                "Put it on Wednesday.",
            ),
            (
                "The QA review is Thursday. No, I meant Wednesday at noon.",
                "The QA review is Wednesday at noon.",
            ),
            (
                "We met Thursday. No, I mean Wednesday was already full.",
                "We met Thursday. No, I mean Wednesday was already full.",
            ),
            (
                "We met on Tuesday. I meant Thursday was already full.",
                "We met on Tuesday. I meant Thursday was already full.",
            ),
            (
                "Monday—actually make that Friday at noon.",
                "Friday at noon.",
            ),
            (
                "Meet Sunday, make that Monday, actually, make that Friday.",
                "Meet Friday.",
            ),
            (
                "Tuesday. Actually, Thursday is a holiday.",
                "Tuesday. Actually, Thursday is a holiday.",
            ),
            (
                "Plan for Monday. Actually, make that decision Thursday.",
                "Plan for Monday. Actually, make that decision Thursday.",
            ),
            (
                "Tuesday. Actually, make that…",
                "Tuesday. Actually, make that…",
            ),
            ("Meet Tuesday and Thursday.", "Meet Tuesday and Thursday."),
            (
                "Review the, the pull request and and send it.",
                "Review the pull request and send it.",
            ),
            (
                r#"Type "and and" in the editor."#,
                r#"Type "and and" in the editor."#,
            ),
            ("Um, uh.", ""),
            (
                "Uh-oh, the umami sample spilled.",
                "Uh-oh, the umami sample spilled.",
            ),
            ("   ", ""),
        ];
        for (raw, expected) in cases {
            assert_eq!(light(raw), expected, "for {raw:?}");
        }
    }

    #[test]
    fn repeated_connector_ignores_case() {
        assert_eq!(light("The the draft is ready."), "The draft is ready.");
    }
}
