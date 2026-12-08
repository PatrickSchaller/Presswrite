//! Lays a dictation out the way you'd type it: a greeting on its own line, a
//! sign-off under the message, a list you said after a colon as bullets, and a
//! line or paragraph break where you say "new line" or "new paragraph".
//!
//! Plain rules that take microseconds, so the text never waits for them. A
//! small model was tried for this (the natural cleanup model, on the whole
//! dictation): it got the greeting, missed the list, and added 2 to 5 seconds
//! on a laptop CPU. Lists come out as Markdown-style "- " lines; `html` turns
//! them into a real list for apps that paste rich text.

use fancy_regex::Regex;
use std::sync::LazyLock;

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("format pattern")
}

/// "New line" or "new paragraph" said on its own: after the start or a
/// punctuation mark, and followed by one or the end. "A new line of
/// products" stays as it is.
static SPOKEN_BREAK: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"(?i)(^|[.!?,;:])[ \t]*new[ \t]+(line|paragraph)(?:[.,!?;:][ \t]*|[ \t]*$)")
});
static GREETING: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?s)^((?i:hey|hi|hello|dear|good morning|good afternoon|good evening)),?[ \t]+([A-Z][\w'’-]*(?:[ \t]+[A-Z][\w'’-]*){0,2}|(?i:team|all|everyone|everybody|folks|guys|y'all|there))[.,!:][ \t]+(.+)$",
    )
});
static SIGN_OFF: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?s)^(.*[.!?])[ \t]+((?i:thanks again|many thanks|thanks|thank you|cheers|best regards|kind regards|best|regards|sincerely|talk soon|take care))(?:[,.!]?[ \t]+([A-Z][\w'’-]*))?([.!]?)$",
    )
});
/// More than one sentence: a greeting before a single line, like "Hey Caden,
/// can you send it?" in a chat, stays on that line.
static SENTENCE_BREAK: LazyLock<Regex> = LazyLock::new(|| regex(r#"[.!?]["”’)]?\s+\S"#));

pub fn apply(text: &str) -> String {
    lists(&letter(&spoken_breaks(text)))
}

fn spoken_breaks(text: &str) -> String {
    let mut replaced = String::with_capacity(text.len());
    let mut last = 0;
    for caps in SPOKEN_BREAK.captures_iter(text).filter_map(Result::ok) {
        let Some(whole) = caps.get(0) else { continue };
        replaced.push_str(&text[last..whole.start()]);
        replaced.push_str(&caps[1]);
        replaced.push_str(if caps[2].eq_ignore_ascii_case("line") {
            "\n"
        } else {
            "\n\n"
        });
        last = whole.end();
    }
    if last == 0 {
        return text.to_string();
    }
    replaced.push_str(&text[last..]);
    // A sentence after a break starts with a capital.
    let mut out = String::with_capacity(replaced.len());
    let mut capital = false;
    for c in replaced.chars() {
        if c == '\n' {
            capital = out.is_empty() || out.ends_with(['.', '!', '?', '\n']);
            out.push(c);
        } else if capital && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            capital = false;
        } else {
            capital &= !c.is_alphanumeric();
            out.push(c);
        }
    }
    out
}

/// "Hey, Caden. Chris mentioned… This meeting…" as a message: the greeting
/// on its own line, and a sign-off like "Thanks, Patrick." under the rest.
fn letter(text: &str) -> String {
    let Ok(Some(caps)) = GREETING.captures(text) else {
        return text.to_string();
    };
    let body = caps[3].trim();
    // One sentence is usually a quick note, unless it holds a list.
    if !SENTENCE_BREAK.is_match(body).unwrap_or(false) && lists(body) == body {
        return text.to_string();
    }
    let body = match SIGN_OFF.captures(body) {
        Ok(Some(end)) => match end.get(3) {
            Some(name) => format!("{}\n\n{},\n{}", &end[1], &end[2], name.as_str()),
            None => format!("{}\n\n{}{}", &end[1], &end[2], &end[4]),
        },
        _ => body.to_string(),
    };
    format!("{} {},\n\n{}", &caps[1], &caps[2], capitalized(&body))
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Words that start a clause, not a list item: "Note: we tried, it failed,
/// we rolled back" is a sentence, not three bullets.
const SUBJECTS: &[&str] = &[
    "i", "we", "you", "he", "she", "it", "they", "there", "this", "that",
];
/// The longest item, in words, that reads as a list item said in passing.
const ITEM_WORDS: usize = 4;

fn lists(text: &str) -> String {
    text.split('\n').map(list_line).collect::<Vec<_>>().join("\n")
}

/// "The following things" or "as follows" where the colon would be: speech
/// models rarely write one there. A thing named after "the following" is part
/// of the lead-in only if it's a word like "things", so in "the following
/// sessions, GitHub, Jira" sessions is the first item.
static LIST_CUE: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?i)\b(the following(?:[ \t]+(?:things|items|topics|points|steps|people|tools|areas|questions|options|systems|apps|features|tasks))?|as follows)(?=[ \t]+\w)",
    )
});

/// "Check all the things: sessions, GitHub, Jira, email and Teams." as the
/// sentence and a bullet per item. At least three short items.
fn list_line(line: &str) -> String {
    // A colon that was said wins over one the cue would add.
    let listed = colon_list(line);
    if listed != line {
        return listed;
    }
    // The colon a cue implies counts only if a list follows it.
    let with_colon = LIST_CUE.replace(line, "$1:");
    if with_colon != line {
        let listed = colon_list(&with_colon);
        if listed != with_colon {
            return listed;
        }
    }
    line.to_string()
}

fn colon_list(line: &str) -> String {
    let mut from = 0;
    while let Some(found) = line[from..].find(": ") {
        let colon = from + found;
        let rest = &line[colon + 1..];
        let end = rest.find(['.', '!', '?']).unwrap_or(rest.len());
        if let Some(items) = items(&rest[..end]) {
            let bullets: Vec<String> = items.iter().map(|item| format!("- {item}")).collect();
            let mut out = format!("{}\n{}", &line[..=colon], bullets.join("\n"));
            let after = rest.get(end + 1..).unwrap_or("").trim();
            if !after.is_empty() {
                out.push_str("\n\n");
                out.push_str(&list_line(after));
            }
            return out;
        }
        from = colon + 1;
    }
    line.to_string()
}

fn items(text: &str) -> Option<Vec<String>> {
    let mut items: Vec<String> = text.split(',').map(|item| item.trim().to_string()).collect();
    // "email and Teams" without the Oxford comma is two items.
    if items.len() >= 2 {
        let last = items.pop()?;
        match [" and ", " or "].iter().find_map(|joint| last.rsplit_once(joint)) {
            Some((before, after)) => items.extend([before.to_string(), after.to_string()]),
            None => items.push(last),
        }
    }
    // "…, and Teams" with it.
    if let Some(last) = items.last_mut()
        && let Some(item) = ["and ", "or "]
            .iter()
            .find_map(|joint| last.strip_prefix(joint).map(str::to_string))
    {
        *last = item;
    }
    // "…, emails, etcetera" ends the list the way it's written.
    if let Some(last) = items.last_mut()
        && ["etcetera", "et cetera", "etc"].contains(&last.to_lowercase().as_str())
    {
        *last = "etc.".into();
    }
    let fits = items.len() >= 3
        && items.iter().all(|item| {
            let words: Vec<&str> = item.split_whitespace().collect();
            !words.is_empty()
                && words.len() <= ITEM_WORDS
                && !SUBJECTS.contains(&words[0].to_lowercase().as_str())
        });
    fits.then_some(items)
}

/// The text as an HTML fragment, if it has a list: Outlook, Teams and
/// browsers paste that as a real bulleted list. Other text needs nothing but
/// its line breaks, which plain text already carries.
pub fn html(text: &str) -> Option<String> {
    if !text.lines().any(|line| line.starts_with("- ")) {
        return None;
    }
    let mut out = String::new();
    let mut in_list = false;
    for line in text.trim().lines() {
        let item = line.strip_prefix("- ");
        if item.is_some() != in_list {
            out.push_str(if in_list { "</ul>" } else { "<ul>" });
            in_list = !in_list;
        }
        match item {
            Some(item) => out.push_str(&format!("<li>{}</li>", escape(item))),
            None if line.trim().is_empty() => out.push_str("<div><br></div>"),
            None => out.push_str(&format!("<div>{}</div>", escape(line))),
        }
    }
    if in_list {
        out.push_str("</ul>");
    }
    Some(out)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// An HTML fragment in the clipboard's "HTML Format": a header giving the
/// byte offsets of the document and the fragment, then the document, UTF-8.
pub fn clipboard_html(fragment: &str) -> String {
    let header = |numbers: [usize; 4]| {
        format!(
            "Version:0.9\r\nStartHTML:{:010}\r\nEndHTML:{:010}\r\nStartFragment:{:010}\r\nEndFragment:{:010}\r\n",
            numbers[0], numbers[1], numbers[2], numbers[3]
        )
    };
    const BEFORE: &str = "<html><body>\r\n<!--StartFragment-->";
    const AFTER: &str = "<!--EndFragment-->\r\n</body></html>";
    let start_html = header([0; 4]).len();
    let start_fragment = start_html + BEFORE.len();
    let end_fragment = start_fragment + fragment.len();
    let end_html = end_fragment + AFTER.len();
    format!(
        "{}{BEFORE}{fragment}{AFTER}",
        header([start_html, end_html, start_fragment, end_fragment])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_a_greeting_on_its_own_line() {
        assert_eq!(
            apply(
                "Hey, Caden. Chris mentioned that you're looking to accomplish more with AI for you and your team. This meeting is just to get me up to speed."
            ),
            "Hey Caden,\n\nChris mentioned that you're looking to accomplish more with AI for you and your team. This meeting is just to get me up to speed."
        );
        assert_eq!(
            apply("Hi team, the build is green. We ship Thursday."),
            "Hi team,\n\nThe build is green. We ship Thursday."
        );
        assert_eq!(
            apply("Good morning, Chris Bernsdorf. The draft is in. Take a look."),
            "Good morning Chris Bernsdorf,\n\nThe draft is in. Take a look."
        );
    }

    #[test]
    fn leaves_a_one_line_greeting_and_ordinary_openings() {
        for kept in [
            "Hey Caden, can you send me the file?",
            "Hi. The build is green. We ship Thursday.",
            "Hello world is the first program. It prints a line.",
            "Hey, what time is it? I lost track.",
        ] {
            assert_eq!(apply(kept), kept);
        }
    }

    #[test]
    fn puts_a_sign_off_under_the_message() {
        assert_eq!(
            apply("Hey Caden. Can you send the report? I need it by noon. Thanks, Patrick."),
            "Hey Caden,\n\nCan you send the report? I need it by noon.\n\nThanks,\nPatrick"
        );
        assert_eq!(
            apply("Hi all. The build is green. Best regards, Patrick."),
            "Hi all,\n\nThe build is green.\n\nBest regards,\nPatrick"
        );
        assert_eq!(
            apply("Hi all. The build is green. We ship Thursday. Thank you!"),
            "Hi all,\n\nThe build is green. We ship Thursday.\n\nThank you!"
        );
        // Without a greeting it isn't a letter, so nothing moves.
        let note = "The build is green. Thanks, Patrick.";
        assert_eq!(apply(note), note);
    }

    #[test]
    fn makes_a_list_said_after_a_colon() {
        assert_eq!(
            apply(
                "I need to know where I'm at on that. Check all the things: sessions, GitHub, Jira, email, Teams. Get me ready for this meeting."
            ),
            "I need to know where I'm at on that. Check all the things:\n- sessions\n- GitHub\n- Jira\n- email\n- Teams\n\nGet me ready for this meeting."
        );
        assert_eq!(
            apply("Bring three things: eggs, flour and a whisk."),
            "Bring three things:\n- eggs\n- flour\n- a whisk"
        );
        assert_eq!(
            apply("Options: red, green, or blue?"),
            "Options:\n- red\n- green\n- blue"
        );
    }

    #[test]
    fn makes_a_list_after_the_following_without_a_colon() {
        assert_eq!(
            apply(
                "Hey Caden. Chris mentioned that you were looking to accomplish more with AI for you and your team. So let's get together and talk about the following things sessions, GitHub, Jira, emails, etcetera."
            ),
            "Hey Caden,\n\nChris mentioned that you were looking to accomplish more with AI for you and your team. So let's get together and talk about the following things:\n- sessions\n- GitHub\n- Jira\n- emails\n- etc."
        );
        assert_eq!(
            apply("Hey Caden. I want to cover the following things: GitHub, Jira, emails, bananas."),
            "Hey Caden,\n\nI want to cover the following things:\n- GitHub\n- Jira\n- emails\n- bananas"
        );
        assert_eq!(
            apply("We need the following sessions, GitHub, and Jira."),
            "We need the following:\n- sessions\n- GitHub\n- Jira"
        );
        for kept in [
            "I'll send the following items tomorrow.",
            "The following week we shipped it, tested it, and closed it out for the quarter.",
        ] {
            assert_eq!(apply(kept), kept);
        }
    }

    #[test]
    fn leaves_colons_that_are_not_lists() {
        for kept in [
            "Note: we tried, it failed, we rolled back.",
            "Two things: eggs and flour.",
            "Meet at 10:30, then lunch, then the review.",
            "The plan: finish the migration for the warehouse team, test it with the floor, ship it.",
        ] {
            assert_eq!(apply(kept), kept);
        }
    }

    #[test]
    fn breaks_where_you_say_so() {
        assert_eq!(
            apply("First point is done. New paragraph. Second point is next."),
            "First point is done.\n\nSecond point is next."
        );
        assert_eq!(
            apply("Thanks, new line, Patrick"),
            "Thanks,\nPatrick"
        );
        assert_eq!(apply("New paragraph. so here we go."), "\n\nSo here we go.");
        for kept in [
            "We need a new line of products.",
            "The new paragraph reads better.",
        ] {
            assert_eq!(apply(kept), kept);
        }
    }

    #[test]
    fn html_only_for_lists() {
        assert_eq!(html("Hey Caden,\n\nThe draft is in."), None);
        assert_eq!(
            html("Check these:\n- a & b\n- <c>\n\nDone.").as_deref(),
            Some(
                "<div>Check these:</div><ul><li>a &amp; b</li><li>&lt;c&gt;</li></ul><div><br></div><div>Done.</div>"
            )
        );
    }

    #[test]
    fn clipboard_offsets_point_at_the_fragment() {
        let fragment = "<ul><li>café</li></ul>";
        let data = clipboard_html(fragment);
        let offset = |name: &str| -> usize {
            let at = data.find(name).unwrap() + name.len();
            data[at..at + 10].parse().unwrap()
        };
        assert_eq!(&data[offset("StartFragment:")..offset("EndFragment:")], fragment);
        assert!(data[offset("StartHTML:")..].starts_with("<html>"));
        assert_eq!(offset("EndHTML:"), data.len());
    }
}
