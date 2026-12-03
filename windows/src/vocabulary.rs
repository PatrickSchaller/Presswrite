//! Work vocabulary. Ported from `mac/Sources/WorkVocabulary.swift`.
//!
//! The setting is a comma- or newline-separated list. A plain term such as
//! `TraceGains` is a spelling hint for Whisper and also fixes its casing in
//! the transcript. `heard -> correct` rewrites a recurring mistake; only the
//! correct spelling is sent to Whisper.

use fancy_regex::Regex;
use std::collections::HashMap;

pub const DEFAULTS: &str = "Wispr Flow, Claude Code, agentic coding, pull request, deployment, rollback, \
Trace Gains -> TraceGains, Trayskine's -> TraceGains";

/// ICU `\h` (horizontal whitespace) as a class, and its contents for use
/// inside a larger class. Rust regex has no `\h`.
pub(crate) const H: &str = r"[\t\p{Zs}]";
pub(crate) const HC: &str = r"\t\p{Zs}";

pub struct Vocabulary {
    pub prompt: String,
    repairs: HashMap<String, String>,
    pattern: Option<Regex>,
    wispr_billing: Option<Regex>,
}

fn key(text: &str) -> String {
    text.to_lowercase()
        .replace('’', "'")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn has_alphanumeric(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

impl Vocabulary {
    pub fn new(settings: &str) -> Self {
        let mut terms: Vec<String> = Vec::new();
        let mut repairs: HashMap<String, String> = HashMap::new();
        for item in settings.split([',', '\n', '\r']) {
            let parts: Vec<&str> = item.split("->").map(str::trim).collect();
            if !(1..=2).contains(&parts.len()) {
                continue;
            }
            let spelling = parts[parts.len() - 1];
            if !has_alphanumeric(spelling) {
                continue;
            }
            if !terms.iter().any(|t| t == spelling) {
                terms.push(spelling.to_string());
            }
            if parts.len() == 2 && has_alphanumeric(parts[0]) {
                repairs.insert(key(parts[0]), spelling.to_string());
            }
            // Keep each preferred spelling too, even if the entry was an alias.
            if spelling.chars().any(char::is_uppercase) {
                repairs
                    .entry(key(spelling))
                    .or_insert_with(|| spelling.to_string());
            }
        }

        // Prefer the longest phrase, and apply all matches against the original
        // transcript so one correction never chains into another.
        let mut keys: Vec<&String> = repairs.keys().collect();
        keys.sort_by(|a, b| (b.chars().count(), b.as_str()).cmp(&(a.chars().count(), a.as_str())));
        let options: Vec<String> = keys
            .iter()
            .map(|phrase| {
                phrase
                    .split(' ')
                    .map(|word| fancy_regex::escape(word).replace('\'', "['’]"))
                    .collect::<Vec<_>>()
                    .join(&format!("{H}+"))
            })
            .collect();
        let pattern = (!options.is_empty()).then(|| {
            Regex::new(&format!(
                r"(?i)(?<![\w-])(?:{})(?![\w-]|['’](?:t|re|ve|ll|d|m)\b)",
                options.join("|")
            ))
            .expect("vocabulary pattern")
        });
        let wispr_billing = terms.iter().any(|t| t == "Wispr Flow").then(|| {
            Regex::new(r"(?i)\bwhisper\s*flow(?=\s+(?:subscription|plan|account|app)\b)").unwrap()
        });

        Self {
            prompt: terms.join(", "),
            repairs,
            pattern,
            wispr_billing,
        }
    }

    pub fn apply(&self, transcript: &str) -> String {
        let mut result = String::with_capacity(transcript.len());
        let mut last = 0;
        if let Some(pattern) = &self.pattern {
            for found in pattern.find_iter(transcript).flatten() {
                if let Some(spelling) = self.repairs.get(&key(found.as_str())) {
                    result.push_str(&transcript[last..found.start()]);
                    result.push_str(spelling);
                    last = found.end();
                }
            }
        }
        result.push_str(&transcript[last..]);
        match &self.wispr_billing {
            // Billing context distinguishes the brand from ordinary words.
            Some(billing) => billing.replace_all(&result, "Wispr Flow").into_owned(),
            None => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Same cases as the vocabulary part of mac/Tests/InsertionChecks.swift.
    #[test]
    fn matches_mac_behavior() {
        let v = Vocabulary::new(DEFAULTS);
        assert_eq!(
            v.apply("a whisper flow subscription in WiSpr Flow"),
            "a Wispr Flow subscription in Wispr Flow"
        );
        assert_eq!(
            v.apply("Cloud Code and claude code"),
            "Cloud Code and Claude Code"
        );
        assert_eq!(
            Vocabulary::new("").apply("a whisper flow subscription"),
            "a whisper flow subscription"
        );
        assert!(v.prompt.contains("TraceGains") && !v.prompt.contains("Trayskine"));
        assert_eq!(
            v.apply("the Trayskine’s document compare tool"),
            "the TraceGains document compare tool"
        );
        assert_eq!(
            v.apply("Trace Gains and tracegains"),
            "TraceGains and TraceGains"
        );
        assert_eq!(
            v.apply("we traced the gains separately"),
            "we traced the gains separately"
        );
        let exact = Vocabulary::new("gains -> GAINS, Trace Gains -> TraceGains, Don -> Dawn");
        assert_eq!(
            exact.apply("Don’t change Don's trace gains or regains."),
            "Don’t change Dawn's TraceGains or regains."
        );
        let chain = Vocabulary::new("A -> B, B -> C");
        assert_eq!(chain.apply("A and B"), "B and C");
    }

    #[test]
    fn newline_separated_entries() {
        let v = Vocabulary::new("TraceGains\nPriya\r\npost gress -> PostgreSQL");
        assert_eq!(v.prompt, "TraceGains, Priya, PostgreSQL");
        assert_eq!(
            v.apply("ask priya about post  gress"),
            "ask Priya about PostgreSQL"
        );
    }
}
