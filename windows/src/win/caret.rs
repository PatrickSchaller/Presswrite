//! Reads the text on either side of the cursor in the app you're dictating
//! into, through UI Automation, the interface screen readers use. Notepad,
//! Word, browsers and most Electron apps share it; where an app doesn't, the
//! dictation goes in as before. Also tells a password box from other fields,
//! including ones in web pages that the window class can't reveal.
//!
//! Read on a background thread when you press the shortcut, while you talk,
//! so it never holds up the text.

use presswrite::text::Context;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
    IUIAutomationTextPattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
    TextUnit_Character, UIA_TextPatternId,
};
use windows::core::Interface;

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

fn read() -> windows::core::Result<Field> {
    unsafe {
        // This thread is ours alone, so the result doesn't matter.
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
        // An app that's stuck shouldn't keep us waiting the default 20 seconds.
        if let Ok(automation) = automation.cast::<IUIAutomation2>() {
            let _ = automation.SetConnectionTimeout(500);
            let _ = automation.SetTransactionTimeout(500);
        }
        let element = automation.GetFocusedElement()?;
        Ok(Field {
            password: element.CurrentIsPassword().is_ok_and(|b| b.as_bool()),
            context: around(&element).ok(),
        })
    }
}

/// The text before the start of the selection (or the cursor) and after its end.
fn around(element: &IUIAutomationElement) -> windows::core::Result<Context> {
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
        before.MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -CHARACTERS)?;
        let after = range.Clone()?;
        after.MoveEndpointByRange(
            TextPatternRangeEndpoint_Start,
            &range,
            TextPatternRangeEndpoint_End,
        )?;
        after.MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, CHARACTERS)?;
        Ok(Context {
            before: before.GetText(-1)?.to_string(),
            after: after.GetText(-1)?.to_string(),
        })
    }
}
