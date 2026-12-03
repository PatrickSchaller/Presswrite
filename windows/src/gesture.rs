//! Hold, tap and double-tap handling. Ported from `mac/Sources/DictationGesture.swift`.
//!
//! - Hold the shortcut, speak, release: `Start` then `Finish`.
//! - A lone quick tap: `Start` then `Discard`.
//! - Double-tap: the second quick tap returns `KeepListening` (hands-free);
//!   the next press stops with `Finish`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Keyboard,
    Mouse,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    None,
    Start,
    Discard,
    KeepListening,
    Finish,
}

#[derive(Clone, Copy, Debug)]
enum State {
    Idle,
    Held(Source, f64),
    Waiting(Source, f64),
    SecondPress(Source, f64),
    Latched(f64),
}

const TAP_DURATION: f64 = 0.25;
const DOUBLE_TAP_GAP: f64 = 0.32;

#[derive(Debug)]
pub struct Gesture {
    state: State,
}

impl Default for Gesture {
    fn default() -> Self {
        Self { state: State::Idle }
    }
}

impl Gesture {
    /// `time` is in seconds from any monotonic clock.
    pub fn press(&mut self, source: Source, time: f64) -> Action {
        match self.state {
            State::Waiting(previous, deadline) if previous == source && time < deadline => {
                self.state = State::SecondPress(source, time);
                Action::Start
            }
            State::Idle | State::Waiting(..) => {
                self.state = State::Held(source, time);
                Action::Start
            }
            State::Latched(since) => {
                self.state = State::Idle;
                if time - since < DOUBLE_TAP_GAP {
                    Action::Discard
                } else {
                    Action::Finish
                }
            }
            State::Held(..) | State::SecondPress(..) => Action::None,
        }
    }

    pub fn release(&mut self, source: Source, time: f64) -> Action {
        match self.state {
            State::Held(owner, start) if owner == source => {
                if time - start < TAP_DURATION {
                    self.state = State::Waiting(source, time + DOUBLE_TAP_GAP);
                    Action::Discard
                } else {
                    self.state = State::Idle;
                    Action::Finish
                }
            }
            State::SecondPress(owner, start) if owner == source => {
                if time - start < TAP_DURATION {
                    self.state = State::Latched(time);
                    Action::KeepListening
                } else {
                    self.state = State::Idle;
                    Action::Finish
                }
            }
            _ => Action::None,
        }
    }

    pub fn interrupt_hold(&mut self, source: Source) -> bool {
        match self.state {
            State::Held(owner, _) | State::SecondPress(owner, _) if owner == source => {
                self.state = State::Idle;
                true
            }
            _ => false,
        }
    }

    pub fn reset(&mut self) {
        self.state = State::Idle;
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, Gesture, Source::*};

    // Same sequence as mac/Tests/DictationGestureChecks.swift.
    #[test]
    fn matches_mac_behavior() {
        let mut g = Gesture::default();
        assert_eq!(g.press(Keyboard, 10.0), Start);
        assert_eq!(g.press(Keyboard, 10.1), None);
        assert_eq!(g.release(Keyboard, 10.8), Finish);
        assert_eq!(g.release(Keyboard, 10.9), None);

        assert_eq!(g.press(Keyboard, 20.0), Start);
        assert_eq!(g.release(Keyboard, 20.08), Discard);
        assert_eq!(g.press(Keyboard, 20.2), Start);
        assert_eq!(g.release(Keyboard, 20.29), KeepListening);
        assert_eq!(g.press(Keyboard, 40.0), Finish);
        assert_eq!(g.release(Keyboard, 40.1), None);

        for t in [50.0, 50.6, 51.2, 51.8] {
            assert_eq!(g.press(Keyboard, t), Start);
            assert_eq!(g.release(Keyboard, t + 0.06), Discard);
        }

        assert_eq!(g.press(Keyboard, 60.0), Start);
        assert_eq!(g.release(Keyboard, 60.08), Discard);
        assert_eq!(g.press(Keyboard, 60.16), Start);
        assert_eq!(g.release(Keyboard, 60.23), KeepListening);
        assert_eq!(g.press(Keyboard, 60.35), Discard);
        assert_eq!(g.release(Keyboard, 60.43), None);

        assert_eq!(g.press(Keyboard, 70.0), Start);
        assert_eq!(g.release(Keyboard, 70.09), Discard);
        assert_eq!(g.press(Keyboard, 70.2), Start);
        assert_eq!(g.release(Keyboard, 71.0), Finish);

        assert_eq!(g.press(Keyboard, 80.0), Start);
        assert_eq!(g.release(Keyboard, 80.1), Discard);
        g.reset();
        assert_eq!(g.press(Keyboard, 80.2), Start);
        assert_eq!(g.release(Keyboard, 81.0), Finish);
        assert_eq!(g.press(Keyboard, 90.0), Start);
        assert_eq!(g.press(Mouse, 90.15), None);
        assert_eq!(g.release(Mouse, 90.6), None);
        assert_eq!(g.release(Keyboard, 90.7), Finish);

        assert_eq!(g.press(Keyboard, 100.0), Start);
        assert_eq!(g.release(Keyboard, 100.05), Discard);
        assert_eq!(g.press(Mouse, 100.1), Start);
        assert_eq!(g.release(Mouse, 100.15), Discard);
        assert_eq!(g.press(Mouse, 100.2), Start);
        assert_eq!(g.release(Mouse, 100.25), KeepListening);
        assert_eq!(g.press(Keyboard, 101.0), Finish);

        assert_eq!(g.press(Mouse, 102.0), Start);
        assert!(!g.interrupt_hold(Keyboard));
        assert_eq!(g.release(Mouse, 103.0), Finish);
        assert_eq!(g.press(Keyboard, 104.0), Start);
        assert!(g.interrupt_hold(Keyboard));
        assert_eq!(g.release(Keyboard, 105.0), None);
    }
}
