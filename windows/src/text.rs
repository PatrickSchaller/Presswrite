//! Fitting a dictation into the text around your cursor, and trimming the
//! live preview to what fits on screen. Plain string rules, so the tests run
//! on any OS; reading the text around the cursor is in `win/caret.rs`.

/// Text on either side of the cursor (or selection) in the app you're
/// dictating into, as much as was read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Context {
    pub before: String,
    pub after: String,
}

/// Fits a dictation to the text around the cursor, the way you'd type it:
///
/// - a space before it when it would run into the previous word,
/// - a lowercase first word when it continues a sentence ("and then…"),
/// - no period, and a space, when more of the sentence follows the cursor,
/// - no doubled punctuation when punctuation follows the cursor.
///
/// Without context, which some apps don't offer, it only adds the trailing
/// space when `trailing_space` is on, as before.
pub fn fit(text: &str, context: Option<&Context>, trailing_space: bool) -> String {
    let Some(context) = context else {
        return with_trailing_space(text, trailing_space);
    };
    let mut out = String::new();
    if needs_space_before(&context.before) && !text.starts_with('\n') {
        out.push(' ');
    }
    if continues_sentence(&context.before) {
        out.push_str(&lowercase_first_word(text));
    } else {
        out.push_str(text);
    }
    match context.after.chars().next() {
        None => return with_trailing_space(&out, trailing_space),
        Some(next) if next.is_whitespace() => {}
        Some(next) if next.is_alphanumeric() => {
            if next.is_lowercase() && out.ends_with('.') && !out.ends_with("..") {
                out.pop();
            }
            out.push(' ');
        }
        Some(next) if ".,;:!?".contains(next) => {
            while out.ends_with(['.', ',', ';', ':', '!', '?']) {
                out.pop();
            }
        }
        Some(_) => {}
    }
    out
}

fn with_trailing_space(text: &str, trailing_space: bool) -> String {
    // A dictation that ends with a line break is where the next one starts.
    if trailing_space && !text.ends_with('\n') {
        format!("{text} ")
    } else {
        text.to_string()
    }
}

/// The text before the cursor without characters you can't see at its end,
/// like a zero-width space an editor keeps in an empty message.
// ponytail: unconfirmed that new Outlook's stray space comes from one of
// these; if it still adds one, log the last char of `before` to find out.
fn visible(before: &str) -> &str {
    before.trim_end_matches(['\u{200B}', '\u{200C}', '\u{200D}', '\u{2060}', '\u{FEFF}', '\u{FFFC}'])
}

/// The text before the cursor ends in something a new word shouldn't touch.
fn needs_space_before(before: &str) -> bool {
    let mut reversed = visible(before).chars().rev();
    let Some(last) = reversed.next() else {
        return false; // Start of the field.
    };
    if last.is_whitespace() || "([{“‘/".contains(last) {
        return false;
    }
    // A straight quote opens a quotation after a space, and closes one after a word.
    if last == '"' || last == '\'' {
        return reversed.next().is_some_and(|c| !c.is_whitespace());
    }
    true
}

/// The text before the cursor is partway through a sentence.
fn continues_sentence(before: &str) -> bool {
    visible(before)
        .trim_end_matches([' ', '\t'])
        .chars()
        .last()
        .is_some_and(|c| c.is_alphanumeric() || ",;(–—-".contains(c))
}

/// Words that start a sentence with a capital only because they start it.
/// Names, "I" and anything else keep their capital, since there's no telling
/// a name from a capitalized first word.
// ponytail: a fixed list; a part-of-speech check would catch more, at a cost.
const COMMON: &[&str] = &[
    "a", "about", "after", "again", "also", "although", "an", "and", "any", "are", "as", "at",
    "be", "because", "been", "before", "both", "but", "by", "can", "could", "did", "do", "does",
    "each", "either", "even", "every", "for", "from", "had", "has", "have", "he", "her", "here",
    "his", "how", "if", "in", "instead", "into", "is", "it", "it's", "its", "just", "let's",
    "like", "maybe", "more", "most", "my", "no", "not", "now", "of", "on", "once", "one", "only",
    "or", "our", "plus", "please", "really", "she", "should", "since", "so", "some", "still",
    "than", "that", "the", "their", "them", "then", "there", "these", "they", "they're", "this",
    "those", "though", "to", "too", "until", "us", "very", "was", "we", "we'll", "we're", "were",
    "what", "when", "where", "whether", "which", "while", "who", "why", "will", "with", "would",
    "yes", "yet", "you", "you're", "your",
];

fn lowercase_first_word(text: &str) -> String {
    let end = text
        .find(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .unwrap_or(text.len());
    let word = &text[..end];
    let normalized = word.replace('’', "'").to_lowercase();
    if word.is_empty() || !COMMON.contains(&normalized.as_str()) {
        return text.to_string();
    }
    let mut chars = word.chars();
    let first = chars.next().map(|c| c.to_lowercase().to_string());
    format!("{}{}{}", first.unwrap_or_default(), chars.as_str(), &text[end..])
}

/// The end of `text`, at most about `limit` characters, starting at a word
/// and marked with "…" when cut. The preview shows your latest words.
pub fn tail(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_string();
    }
    let cut: String = text.chars().skip(count - limit).collect();
    let words = cut.split_once(' ').map_or(cut.as_str(), |(_, rest)| rest);
    format!("…{words}")
}

/// Breaks `text` into lines no wider than `width`, at spaces, as `measure`
/// counts width. A word wider than a line gets a line of its own.
pub fn wrap(text: &str, width: i32, measure: impl Fn(&str) -> i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{line} {word}")
        };
        if !line.is_empty() && measure(&candidate) > width {
            lines.push(std::mem::replace(&mut line, word.to_string()));
        } else {
            line = candidate;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around(before: &str, after: &str) -> Context {
        Context {
            before: before.into(),
            after: after.into(),
        }
    }

    #[test]
    fn without_context_only_the_trailing_space() {
        assert_eq!(fit("Hello there.", None, true), "Hello there. ");
        assert_eq!(fit("Hello there.", None, false), "Hello there.");
    }

    #[test]
    fn empty_field_is_unchanged() {
        assert_eq!(
            fit("Hello there.", Some(&around("", "")), true),
            "Hello there. "
        );
    }

    #[test]
    fn spaces_after_a_previous_sentence() {
        assert_eq!(
            fit("See you soon.", Some(&around("Thanks.", "")), true),
            " See you soon. "
        );
        // The last dictation's trailing space is already there.
        assert_eq!(
            fit("See you soon.", Some(&around("Thanks. ", "")), false),
            "See you soon."
        );
        assert_eq!(fit("Next.", Some(&around("Line one\n", "")), false), "Next.");
        // An empty message that holds only an invisible character is empty.
        assert_eq!(fit("Hey Caden,", Some(&around("\u{200B}", "")), false), "Hey Caden,");
        assert_eq!(fit("Hey Caden,", Some(&around("\u{FFFC}", "")), false), "Hey Caden,");
        // A dictation that starts or ends with a break needs no space there.
        assert_eq!(fit("\n\nNext.", Some(&around("Done.", "")), false), "\n\nNext.");
        assert_eq!(fit("Thanks,\n", Some(&around("", "")), true), "Thanks,\n");
    }

    #[test]
    fn continues_a_sentence_in_lowercase() {
        assert_eq!(
            fit("The warehouse numbers.", Some(&around("Let's move", "")), false),
            " the warehouse numbers."
        );
        assert_eq!(
            fit("And then we ship.", Some(&around("We test it, ", "")), false),
            "and then we ship."
        );
        // Names and "I" keep their capital.
        assert_eq!(
            fit("Becky agreed.", Some(&around("I asked", "")), false),
            " Becky agreed."
        );
        assert_eq!(
            fit("I think so.", Some(&around("and", "")), false),
            " I think so."
        );
        // A new sentence keeps its capital.
        assert_eq!(
            fit("The rest is done.", Some(&around("Done!", "")), false),
            " The rest is done."
        );
    }

    #[test]
    fn inserted_before_more_of_the_sentence() {
        assert_eq!(
            fit("Before Thursday.", Some(&around("We should ", "finish it")), true),
            "before Thursday "
        );
        assert_eq!(fit("Then.", Some(&around("Do it ", "and go")), true), "then ");
        // A capital after the cursor starts a sentence, so the period stays.
        assert_eq!(
            fit("That's all.", Some(&around("", "Thanks")), true),
            "That's all. "
        );
    }

    #[test]
    fn no_doubled_punctuation() {
        assert_eq!(
            fit("Thursday works.", Some(&around("I think ", ".")), true),
            "Thursday works"
        );
        assert_eq!(fit("Hello.", Some(&around("(", ")")), true), "Hello.");
        assert_eq!(
            fit("And more.", Some(&around("milk", ", eggs")), true),
            " and more"
        );
    }

    #[test]
    fn quotes_and_brackets() {
        assert_eq!(fit("Yes.", Some(&around("He said \"", "")), false), "Yes.");
        assert_eq!(fit("Then.", Some(&around("\"Hi\"", "")), false), " Then.");
        assert_eq!(
            fit("So we agree.", Some(&around("(", "")), false),
            "so we agree."
        );
    }

    #[test]
    fn wraps_at_spaces() {
        let width = |text: &str| text.chars().count() as i32;
        assert_eq!(
            wrap("one two three four five", 9, width),
            ["one two", "three", "four five"]
        );
        assert_eq!(wrap("  ", 9, width), Vec::<String>::new());
        assert_eq!(wrap("extraordinarily long", 5, width), ["extraordinarily", "long"]);
    }

    #[test]
    fn tail_keeps_the_latest_words() {
        assert_eq!(tail("short", 10), "short");
        assert_eq!(tail("one two three four five", 12), "…four five");
        assert_eq!(tail("ééé ééé", 3), "…ééé");
    }
}
