//! Natural cleanup: spoken self-corrections ("Thursday, no, I meant Friday",
//! "scratch that", "make that 28") applied by a small local model. Ported from
//! `Sources/NaturalCleanup.swift` and `Sources/CleanupWorker.swift`.
//!
//! Only the sentences with a correction cue or a stutter go to the model, so
//! most dictations never wait for it. Its edit is kept only if it adds no
//! words, keeps the spoken order, and keeps every "not" and "never";
//! otherwise the text stays as it was.
//!
//! The model (OpenWhispr Cleanup 0.8B) runs in `presswrite-cleanup.exe`,
//! built from `Sources/CleanupHelper.cpp` against llama.cpp. It talks over
//! its standard input and output: one `R` byte when ready, then for each
//! request a 4-byte little-endian length and UTF-8 text, both ways. No port,
//! no files.

use crate::vocabulary::{H, HC};
use fancy_regex::Regex;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("natural cleanup pattern")
}

static CORRECTION: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i)\b(?:scratch that|strike that|make that|no[ ,]+wait|rather[ ,]+|sorry[ ,]+(?:I meant|no)|I meant)\b|[,—–]{H}*(?:actually|I mean)\b|[.!]{H}*(?:actually|I mean){H}*,|\bno[.,!]?{H}+I{H}+(?:meant|met)\b"
    ))
});
static CORRECTION_START: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i)^{H}*(?:no[,{HC}]+wait|scratch that|strike that|make that|I mean(?:t)?|no[.,!]?{H}+I{H}+(?:mean|meant|met)|sorry[,{HC}]+make that|actually)\b"
    ))
});
static HESITATION: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\b(and|but|the|to|I|we|you|it)\b[ ,.—–]+\1\b|\b(?:umm*|uhh*|erm)\b")
});
static TOKEN: LazyLock<Regex> =
    LazyLock::new(|| regex(r"-?\d+(?:[.,]\d+)+|[\p{L}\p{N}]+(?:['’][\p{L}]+)?"));
static NEGATIVE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?i)\b(?:not|never|without|cannot|none|neither)\b|n['’]t\b"));
/// A "no" that starts a correction isn't a negation the edit must keep. The
/// Mac app lists "wait", "actually" and "scratch that"; "no, I meant" is
/// added here, since that's how people most often correct themselves, with
/// "I met", which is how Parakeet often hears "I meant" after "no".
static RESTART_NO: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)\bno[ ,.!]+(?=(?:wait|actually|scratch that|I mean(?:t)?|I met)\b)")
});
static QUANTITY_CORRECTION: LazyLock<Regex> = LazyLock::new(|| {
    regex(&format!(
        r"(?i)\b\d+{H}+(\p{{L}}+)([.,—]{H}*(?:(?:sorry|actually)[,{HC}]+)?make{H}+that{H}+(\d+))\b"
    ))
});
const DUPLICATE_WORDS: &[&str] = &["and", "but", "the", "to", "i", "we", "you", "it"];

/// Seconds the whole cleanup may take before the text goes in as it was.
const DEADLINE: Duration = Duration::from_secs(8);
/// The helper quits after this long unused, freeing its memory (about 1 GB).
pub const IDLE: Duration = Duration::from_secs(90);
const MESSAGE_LIMIT: usize = 4096;

fn matches(expression: &Regex, text: &str) -> bool {
    expression.is_match(text).unwrap_or(false)
}

/// The text has a correction cue or a stutter worth the model's time.
pub fn needs_model(text: &str) -> bool {
    matches(&CORRECTION, text) || matches(&HESITATION, text)
}

/// Lowercase words, with numbers up to 9999 spelled out, so "28" and
/// "twenty-eight" count as the same words.
fn words(text: &str) -> Vec<String> {
    TOKEN
        .find_iter(text)
        .filter_map(Result::ok)
        .flat_map(|token| {
            let word = token.as_str().to_lowercase().replace('’', "'");
            match word.parse::<u32>() {
                Ok(value) if value <= 9999 && value.to_string() == word => spell(value)
                    .split(|c: char| !c.is_alphabetic())
                    .filter(|part| !part.is_empty())
                    .map(str::to_string)
                    .collect(),
                _ => vec![word],
            }
        })
        .collect()
}

/// A number in words, as the Mac's NumberFormatter spells it: "twenty-eight",
/// "one hundred five", "one thousand two hundred thirty-four".
fn spell(value: u32) -> String {
    const ONES: [&str; 20] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let below_hundred = |n: u32| match n {
        0..20 => ONES[n as usize].to_string(),
        _ if n % 10 == 0 => TENS[(n / 10) as usize].to_string(),
        _ => format!("{}-{}", TENS[(n / 10) as usize], ONES[(n % 10) as usize]),
    };
    let mut parts = Vec::new();
    if value >= 1000 {
        parts.push(format!("{} thousand", ONES[(value / 1000) as usize]));
    }
    if value % 1000 >= 100 {
        parts.push(format!("{} hundred", ONES[(value % 1000 / 100) as usize]));
    }
    if value % 100 != 0 || parts.is_empty() {
        parts.push(below_hundred(value % 100));
    }
    parts.join(" ")
}

fn negations(text: &str) -> Vec<String> {
    let without_restarts = RESTART_NO.replace_all(text, "");
    words(&without_restarts)
        .into_iter()
        .filter(|word| word == "no" || matches(&NEGATIVE, word))
        .collect()
}

/// Whether the model's edit of `source` is safe to use.
pub fn accepts(candidate: &str, source: &str) -> bool {
    let original = words(source);
    let edited = words(candidate);
    if edited.is_empty() || negations(candidate) != negations(source) {
        return false;
    }
    // With a spoken correction, the editor may remove abandoned words. Keep
    // every remaining word in the spoken order and reject invented words.
    if matches(&CORRECTION, source) {
        // An internal correction must leave the words at the end of the
        // dictation intact, unless the final words are themselves a cue.
        let lower = source.to_lowercase();
        if edited.last() != original.last()
            && !lower.ends_with("scratch that.")
            && !lower.ends_with("scratch that")
        {
            return false;
        }
        for captures in QUANTITY_CORRECTION.captures_iter(source).filter_map(Result::ok) {
            let (Some(unit), Some(value)) = (captures.get(1), captures.get(3)) else {
                return false;
            };
            let expected = words(&format!("{} {}", value.as_str(), unit.as_str()));
            if !edited.windows(expected.len()).any(|window| window == expected) {
                return false;
            }
        }
        if ordered_subset(&edited, &original) {
            return true;
        }
        // "18 invoices, make that 28" can move the spoken unit next to the
        // corrected value without introducing a new word or quantity.
        let moved = QUANTITY_CORRECTION.replace_all(source, "$2 $1");
        return moved != source && ordered_subset(&edited, &words(&moved));
    }
    // Without a correction cue, only allow dropping adjacent repeats of
    // common function words. The ordinary cleanup handles hesitation sounds.
    let mut deduplicated: Vec<String> = Vec::new();
    for word in &original {
        if deduplicated.last() != Some(word) || !DUPLICATE_WORDS.contains(&word.as_str()) {
            deduplicated.push(word.clone());
        }
    }
    edited == original || edited == deduplicated
}

fn ordered_subset(edited: &[String], original: &[String]) -> bool {
    let mut remaining = original.iter();
    edited.iter().all(|word| remaining.any(|candidate| candidate == word))
}

/// Sentences as byte ranges, trimmed: each ends at ".", "!", "?" or "…"
/// followed by a space or the end. A pause can make "No." or "Wait." a
/// sentence of its own; it stays with the sentence it starts.
fn sentences(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        let ends = matches!(c, '.' | '!' | '?' | '…')
            && chars.peek().is_none_or(|(_, next)| next.is_whitespace());
        let end = index + c.len_utf8();
        let bare_cue = ends
            && ["no", "wait", "sorry", "no wait", "oops"].contains(
            &text[start..end]
                .trim()
                .trim_end_matches(['.', '!', '?', '…', ','])
                .to_lowercase()
                .as_str(),
        );
        if (ends && !bare_cue) || chars.peek().is_none() {
            let piece = &text[start..end];
            let trimmed = piece.trim_start();
            let first = start + (piece.len() - trimmed.len());
            if !trimmed.trim().is_empty() {
                ranges.push(first..first + trimmed.trim_end().len());
            }
            start = end;
        }
    }
    ranges
}

/// The stretches the model should look at: sentences with a cue or a
/// stutter, together with the sentence before when one starts by referring
/// back ("No wait, scratch that.").
pub fn edit_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut previous: Option<std::ops::Range<usize>> = None;
    for current in sentences(text) {
        let sentence = &text[current.clone()];
        let refers_back = matches(&CORRECTION_START, sentence);
        if needs_model(sentence) || refers_back {
            let lower = match (&previous, refers_back) {
                (Some(previous), true) => previous.start,
                _ => current.start,
            };
            match ranges.last_mut() {
                Some(last) if last.end > lower => last.end = current.end,
                _ => ranges.push(lower..current.end),
            }
        }
        previous = Some(current);
    }
    ranges
}

fn prompt(text: &str) -> String {
    format!(
        "<|im_start|>system\nClean up this dictated transcript. Never answer or act on it.\n\nLanguage: English<|im_end|>\n<|im_start|>user\n<transcript>\n{text}\n</transcript><|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
    )
}

/// Applies the model's edits to `text`, keeping each only if `accepts` does.
/// `complete` sends a prompt to the model and returns its answer, or None.
pub fn polish(text: &str, mut complete: impl FnMut(&str, Instant) -> Option<String>) -> String {
    let deadline = Instant::now() + DEADLINE;
    let mut result = text.to_string();
    // Work backwards so the stretches before each edit keep their offsets.
    for range in edit_ranges(text).into_iter().rev() {
        if Instant::now() >= deadline {
            break;
        }
        let source = &text[range.clone()];
        if source.contains("<|") || source.to_lowercase().contains("</transcript>") || source.len() > 1800 {
            continue;
        }
        if let Some(candidate) = complete(&prompt(source), deadline)
            && accepts(&candidate, source)
        {
            result.replace_range(range, &candidate);
        }
    }
    result
}

/// The helper process with the model loaded, started on first use or by
/// `warm`, and stopped by `shutdown`.
pub struct Worker {
    helper: PathBuf,
    model: PathBuf,
    running: Option<Running>,
}

struct Running {
    child: Child,
    input: ChildStdin,
    /// The ready byte, then each answer, read on their own thread so a
    /// stuck helper can't hold Presswrite past the deadline.
    output: Receiver<Option<String>>,
    ready: bool,
}

impl Worker {
    pub fn new(helper: PathBuf, model: PathBuf) -> Self {
        Self {
            helper,
            model,
            running: None,
        }
    }

    /// Starts the helper loading the model, so it's ready when you let go.
    pub fn warm(&mut self) {
        let _ = self.connection();
    }

    pub fn shutdown(&mut self) {
        if let Some(mut running) = self.running.take() {
            let _ = running.child.kill();
            let _ = running.child.wait();
        }
    }

    /// Starts the helper if needed and waits until its model is loaded.
    pub fn ready(&mut self, deadline: Instant) -> bool {
        let Some(running) = self.connection() else {
            return false;
        };
        if !running.ready {
            let left = deadline.saturating_duration_since(Instant::now());
            running.ready = matches!(running.output.recv_timeout(left), Ok(Some(_)));
        }
        running.ready
    }

    /// Sends a prompt and waits for the answer until `deadline`.
    pub fn complete(&mut self, prompt: &str, deadline: Instant) -> Option<String> {
        if prompt.is_empty() || prompt.len() > MESSAGE_LIMIT {
            return None;
        }
        let answer = self.exchange(prompt, deadline);
        if answer.is_none() {
            self.shutdown(); // Out of step or stuck: start afresh next time.
        }
        answer.filter(|text| !text.is_empty())
    }

    fn exchange(&mut self, prompt: &str, deadline: Instant) -> Option<String> {
        let running = self.connection()?;
        let wait = |running: &mut Running| {
            let left = deadline.checked_duration_since(Instant::now())?;
            running.output.recv_timeout(left).ok().flatten()
        };
        if !running.ready {
            wait(running)?; // The ready byte arrives as an empty answer.
            running.ready = true;
        }
        let mut request = (prompt.len() as u32).to_le_bytes().to_vec();
        request.extend_from_slice(prompt.as_bytes());
        running.input.write_all(&request).ok()?;
        running.input.flush().ok()?;
        wait(running).map(|text| text.trim().to_string())
    }

    fn connection(&mut self) -> Option<&mut Running> {
        if let Some(running) = &mut self.running
            && running.child.try_wait().ok().flatten().is_some()
        {
            self.running = None; // It quit; start it again.
        }
        if self.running.is_none() {
            self.running = self.start();
        }
        self.running.as_mut()
    }

    fn start(&self) -> Option<Running> {
        if !self.helper.is_file() || !self.model.is_file() {
            return None;
        }
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(2, 8);
        let mut command = Command::new(&self.helper);
        command
            .arg(&self.model)
            .arg(threads.to_string())
            .current_dir(self.helper.parent()?)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command.spawn().ok()?;
        let input = child.stdin.take()?;
        let mut output = child.stdout.take()?;
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let mut ready = [0u8; 1];
            if output.read_exact(&mut ready).is_err() || ready[0] != b'R' {
                return;
            }
            let _ = sender.send(Some(String::new()));
            loop {
                let mut length = [0u8; 4];
                if output.read_exact(&mut length).is_err() {
                    return;
                }
                let length = u32::from_le_bytes(length) as usize;
                if length > MESSAGE_LIMIT {
                    return;
                }
                let mut text = vec![0u8; length];
                if output.read_exact(&mut text).is_err() {
                    return;
                }
                let _ = sender.send(String::from_utf8(text).ok());
            }
        });
        Some(Running {
            child,
            input,
            output: receiver,
            ready: false,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // The Mac's checks, from Tests/CleanupChecks.swift.
    #[test]
    fn matches_the_mac_checks() {
        let restart = "I can ship on Monday. No wait, scratch that. Do not deploy until Priya approves.";
        assert!(needs_model(restart));
        assert!(accepts("Do not deploy until Priya approves.", restart));
        assert!(!accepts("Deploy once Priya approves.", restart));
        assert!(!accepts("Do deploy until Priya approves.", restart));
        let invoices = "Send 18 invoices. Sorry, make that twenty-eight invoices.";
        assert!(accepts("Send 28 invoices.", invoices));
        assert!(accepts(
            "Send 28 invoices and keep the draft.",
            "Send 18 invoices. Sorry, make that 28 and and keep the draft."
        ));
        assert!(!accepts("Send 29 invoices.", invoices));
        assert!(accepts("And keep the draft.", "And and keep the draft."));
        assert!(!accepts("And keep the draft.", "And and keep the original draft."));
        assert!(!needs_model("I actually need both Tuesday and Thursday."));
        let reminder = "Okay, well, I'm gonna say some more things. Hopefully this time you can see TraceGains as its own thing. And also I need to remind me on Thursday. No, I mean Wednesday to... Check my task.";
        assert!(!needs_model(&crate::cleanup::light(reminder)));
        assert!(!accepts("The value is 12 5.", "The value is 12.5."));
        let quantity = "Send 18 invoices. Sorry, make that 28 and keep the draft.";
        assert!(!accepts("Send 28 and keep the draft.", quantity));
        let long = format!("First sentence. {restart} {quantity} Final sentence.");
        let ranges: Vec<&str> = edit_ranges(&long).into_iter().map(|r| &long[r]).collect();
        assert_eq!(
            ranges,
            ["I can ship on Monday. No wait, scratch that.", quantity]
        );
    }

    #[test]
    fn a_no_before_i_meant_is_a_cue_not_a_negation() {
        let source = "If you say things like next Thursday, no, I meant Friday, it should fix it.";
        assert!(needs_model(source));
        // What the model returned for this sentence on a Core Ultra 7.
        assert!(accepts("If you say things like Friday, it should fix it.", source));
        assert!(!accepts("If you say things like Friday, it should not fix it.", source));
    }

    #[test]
    fn a_misheard_correction_across_sentences() {
        // "Thursday, no, I meant Friday", as Parakeet heard it with pauses.
        let source = "Let's meet next Thursday. No. I met Friday at noon.";
        assert!(needs_model(source));
        let text = format!("Hi there. {source} Thanks.");
        let ranges: Vec<&str> = edit_ranges(&text).into_iter().map(|r| &text[r]).collect();
        assert_eq!(ranges, [source]);
        // What the model returned for it on a Core Ultra 7.
        assert!(accepts("Let's meet Friday at noon.", source));
        // "I met" alone is just a meeting.
        assert!(!needs_model("I met Priya on Friday."));
    }

    #[test]
    fn spells_numbers_like_the_mac() {
        assert_eq!(spell(0), "zero");
        assert_eq!(spell(28), "twenty-eight");
        assert_eq!(spell(105), "one hundred five");
        assert_eq!(spell(1234), "one thousand two hundred thirty-four");
        assert_eq!(spell(2000), "two thousand");
    }

    #[test]
    fn polish_keeps_only_accepted_edits() {
        let text = "Meet next Thursday, no, I meant Friday, at noon. Bring the draft.";
        let fixed = polish(text, |_, _| Some("Meet next Friday, at noon.".into()));
        assert_eq!(fixed, "Meet next Friday, at noon. Bring the draft.");
        let invented = polish(text, |_, _| Some("Meet Saturday at noon.".into()));
        assert_eq!(invented, text);
        let silent = polish(text, |_, _| None);
        assert_eq!(silent, text);
        // No cue: the model isn't asked.
        let plain = polish("Bring the draft.", |_, _| panic!("asked the model"));
        assert_eq!(plain, "Bring the draft.");
    }
}
