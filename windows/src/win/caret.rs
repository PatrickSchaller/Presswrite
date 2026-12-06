//! Reads the text on either side of the cursor in the app you're dictating
//! into, through UI Automation, the interface screen readers use. Notepad,
//! Word, browsers and most Electron apps share it; where an app doesn't, the
//! dictation goes in as before. Also tells a password box from other fields,
//! including ones in web pages that the window class can't reveal.
//!
//! The same interface reads the names and terms on screen while you talk, for
//! `spelling::respell`, and watches the text after it goes in, so a name you
//! fix by hand is learned (`spelling::learned`). What's read stays in memory;
//! only a learned "heard -> correct" pair is saved.
//!
//! Read on background threads when you press the shortcut, while you talk,
//! so it never holds up the text.

use super::{AppEvent, post};
use presswrite::spelling;
use presswrite::text::Context;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
    IUIAutomationTextPattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
    TextUnit_Character, TreeScope_Descendants, UIA_NamePropertyId, UIA_TextPatternId,
};
use windows::core::Interface;
use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// Characters read on each side of the cursor. A few are enough to fit the
/// dictation in; more would only cost time in long documents.
const CHARACTERS: i32 = 40;

#[derive(Clone, Debug, Default)]
pub struct Field {
    /// The text around the cursor, when the app shares it.
    pub context: Option<Context>,
    pub password: bool,
}

pub type Reading = Arc<OnceLock<Field>>;

/// Starts reading the focused field, if `enabled`.
pub fn start(enabled: bool) -> Reading {
    let reading: Reading = Arc::default();
    if enabled {
        let slot = reading.clone();
        std::thread::spawn(move || {
            let _ = slot.set(read().unwrap_or_default());
        });
    } else {
        let _ = reading.set(Field::default());
    }
    reading
}

/// What was read, waiting up to `limit` for it. Nothing, if it's slower.
pub fn wait(reading: &Reading, limit: Duration) -> Field {
    let deadline = Instant::now() + limit;
    while reading.get().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    reading.get().cloned().unwrap_or_default()
}

/// UI Automation for this thread, giving up on an app after `timeout_ms`.
fn connect(timeout_ms: u32) -> windows::core::Result<IUIAutomation> {
    unsafe {
        // This thread is ours alone, so the result doesn't matter.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        // An app that's stuck shouldn't keep us waiting the default 20 seconds.
        if let Ok(automation) = automation.cast::<IUIAutomation2>() {
            let _ = automation.SetConnectionTimeout(timeout_ms);
            let _ = automation.SetTransactionTimeout(timeout_ms);
        }
        Ok(automation)
    }
}

fn read() -> windows::core::Result<Field> {
    unsafe {
        let element = connect(500)?.GetFocusedElement()?;
        Ok(Field {
            password: element.CurrentIsPassword().is_ok_and(|b| b.as_bool()),
            context: around(&element, CHARACTERS).ok(),
        })
    }
}

/// The distinctive words on screen, read while you talk.
pub type Terms = Arc<OnceLock<Vec<String>>>;

/// Text read from one screen at most; enough for a long email or chat.
const SCREEN_CHARACTERS: usize = 200_000;

/// Starts reading the window you're dictating into, if `enabled`.
pub fn screen(enabled: bool) -> Terms {
    let terms: Terms = Arc::default();
    if enabled {
        let slot = terms.clone();
        std::thread::spawn(move || {
            let text = read_screen().unwrap_or_default();
            let _ = slot.set(spelling::terms(&text));
        });
    } else {
        let _ = terms.set(Vec::new());
    }
    terms
}

/// The document you're writing in, then every name and label in the window
/// in front: messages, people, file and tab names.
fn read_screen() -> windows::core::Result<String> {
    unsafe {
        let automation = connect(2000)?;
        let focused = automation.GetFocusedElement()?;
        if focused.CurrentIsPassword().is_ok_and(|b| b.as_bool()) {
            return Ok(String::new());
        }
        let mut text = String::new();
        if let Ok(pattern) = focused
            .GetCurrentPattern(UIA_TextPatternId)
            .and_then(|p| p.cast::<IUIAutomationTextPattern>())
            && let Ok(document) = pattern
                .DocumentRange()
                .and_then(|range| range.GetText(SCREEN_CHARACTERS as i32 / 2))
        {
            text.push_str(&document.to_string());
            text.push('\n');
        }
        let window = automation.ElementFromHandle(HWND(GetForegroundWindow()))?;
        let names = automation.CreateCacheRequest()?;
        names.AddProperty(UIA_NamePropertyId)?;
        let all = window.FindAllBuildCache(
            TreeScope_Descendants,
            &automation.CreateTrueCondition()?,
            &names,
        )?;
        for i in 0..all.Length()? {
            if text.len() > SCREEN_CHARACTERS {
                break;
            }
            if let Ok(name) = all.GetElement(i).and_then(|e| e.CachedName()) {
                text.push_str(&name.to_string());
                text.push('\n');
            }
        }
        Ok(text)
    }
}

/// The dictation whose fixes are being watched. A new one ends the watch.
static WATCHING: AtomicU64 = AtomicU64::new(0);

/// How long after a dictation goes in a fix to it is learned.
const WATCH: Duration = Duration::from_secs(30);

/// Characters on each side that find the dictation again after you edit it.
const ANCHOR: usize = 30;

pub fn stop_watching() {
    WATCHING.store(0, Ordering::Relaxed);
}

/// Watches `inserted`, as it went into the focused field, for a fix that
/// `spelling::learned` would learn, and reports it with `AppEvent::Learned`.
pub fn watch(id: u64, inserted: String) {
    WATCHING.store(id, Ordering::Relaxed);
    std::thread::spawn(move || {
        if let Ok(Some((heard, correct))) = watch_fixes(id, inserted.trim()) {
            post(AppEvent::Learned { heard, correct });
        }
    });
}

fn watch_fixes(id: u64, inserted: &str) -> windows::core::Result<Option<(String, String)>> {
    if inserted.is_empty() {
        return Ok(None);
    }
    let reach = (inserted.chars().count() + 2 * ANCHOR + 100) as i32;
    let element = unsafe { connect(500)?.GetFocusedElement()? };
    // The paste lands a moment after Ctrl+V. Find the text around it, which
    // finds the dictation again however it's edited.
    let mut anchors = None;
    for _ in 0..10 {
        std::thread::sleep(Duration::from_millis(200));
        if let Ok(context) = around(&element, reach)
            && let Some(at) = context.before.rfind(inserted)
        {
            let after = format!("{}{}", &context.before[at + inserted.len()..], context.after);
            anchors = Some((
                last_chars(context.before[..at].trim_end(), ANCHOR).to_string(),
                first_chars(after.trim_start(), ANCHOR).to_string(),
            ));
            break;
        }
    }
    let Some((before, after)) = anchors else {
        return Ok(None);
    };
    // Learn from the text once it has stayed the same for a moment, not
    // halfway through typing a word.
    let mut seen = inserted.to_string();
    let mut steady = 0;
    let mut settled = None;
    let until = Instant::now() + WATCH;
    while Instant::now() < until && WATCHING.load(Ordering::Relaxed) == id {
        std::thread::sleep(Duration::from_millis(500));
        let Ok(context) = around(&element, reach) else {
            continue;
        };
        let whole = context.before + &context.after;
        let Some(edited) = between(&whole, &before, &after) else {
            continue;
        };
        if edited == seen {
            steady += 1;
            if steady >= 3 {
                settled = Some(seen.clone());
            }
        } else {
            seen = edited.to_string();
            steady = 0;
        }
    }
    Ok(settled.and_then(|edited| spelling::learned(inserted, &edited)))
}

/// The text between `before` and `after` in `whole`. Empty anchors are the
/// start and end of the field.
fn between<'a>(whole: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let rest = &whole[whole.find(before)? + before.len()..];
    let end = if after.is_empty() {
        rest.len()
    } else {
        rest.find(after)?
    };
    Some(rest[..end].trim())
}

fn last_chars(text: &str, count: usize) -> &str {
    let start = text
        .char_indices()
        .rev()
        .nth(count.saturating_sub(1))
        .map_or(0, |(i, _)| i);
    &text[start..]
}

fn first_chars(text: &str, count: usize) -> &str {
    let end = text.char_indices().nth(count).map_or(text.len(), |(i, _)| i);
    &text[..end]
}

/// Up to `characters` of the text before the start of the selection (or the
/// cursor), and after its end.
fn around(element: &IUIAutomationElement, characters: i32) -> windows::core::Result<Context> {
    unsafe {
        let pattern: IUIAutomationTextPattern =
            element.GetCurrentPattern(UIA_TextPatternId)?.cast()?;
        let selection = pattern.GetSelection()?;
        if selection.Length()? < 1 {
            return Err(windows::core::Error::empty());
        }
        let range = selection.GetElement(0)?;
        let before = range.Clone()?;
        before.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            &range,
            TextPatternRangeEndpoint_Start,
        )?;
        before.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -characters)?;
        let after = range.Clone()?;
        after.MoveEndpointByRange(
            TextPatternRangeEndpoint_Start,
            &range,
            TextPatternRangeEndpoint_End,
        )?;
        after.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, characters)?;
        Ok(Context {
            before: before.GetText(-1)?.to_string(),
            after: after.GetText(-1)?.to_string(),
        })
    }
}
