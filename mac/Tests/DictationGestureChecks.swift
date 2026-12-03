@main
struct DictationGestureChecks {
    static func main() {
        var gesture = DictationGesture()

        precondition(gesture.press(at: 10) == .start)
        precondition(gesture.press(at: 10.1) == .none)
        precondition(gesture.release(at: 10.8) == .finish)
        precondition(gesture.release(at: 10.9) == .none)

        precondition(gesture.press(at: 20) == .start)
        precondition(gesture.release(at: 20.08) == .discard)
        precondition(gesture.press(at: 20.2) == .start)
        precondition(gesture.release(at: 20.29) == .keepListening)
        precondition(gesture.press(at: 40) == .finish)
        precondition(gesture.release(at: 40.1) == .none)

        for time in [50.0, 50.6, 51.2, 51.8] {
            precondition(gesture.press(at: time) == .start)
            precondition(gesture.release(at: time + 0.06) == .discard)
        }

        precondition(gesture.press(at: 60) == .start)
        precondition(gesture.release(at: 60.08) == .discard)
        precondition(gesture.press(at: 60.16) == .start)
        precondition(gesture.release(at: 60.23) == .keepListening)
        precondition(gesture.press(at: 60.35) == .discard)
        precondition(gesture.release(at: 60.43) == .none)

        precondition(gesture.press(at: 70) == .start)
        precondition(gesture.release(at: 70.09) == .discard)
        precondition(gesture.press(at: 70.2) == .start)
        precondition(gesture.release(at: 71) == .finish)

        precondition(gesture.press(at: 80) == .start)
        precondition(gesture.release(at: 80.1) == .discard)
        gesture.reset()
        precondition(gesture.press(at: 80.2) == .start)
        precondition(gesture.release(at: 81) == .finish)
        precondition(gesture.press(from: .keyboard, at: 90) == .start)
        precondition(gesture.press(from: .mouse, at: 90.15) == .none)
        precondition(gesture.release(from: .mouse, at: 90.6) == .none)
        precondition(gesture.release(from: .keyboard, at: 90.7) == .finish)

        precondition(gesture.press(from: .keyboard, at: 100) == .start)
        precondition(gesture.release(from: .keyboard, at: 100.05) == .discard)
        precondition(gesture.press(from: .mouse, at: 100.1) == .start)
        precondition(gesture.release(from: .mouse, at: 100.15) == .discard)
        precondition(gesture.press(from: .mouse, at: 100.2) == .start)
        precondition(gesture.release(from: .mouse, at: 100.25) == .keepListening)
        precondition(gesture.press(from: .keyboard, at: 101.0) == .finish)

        precondition(gesture.press(from: .mouse, at: 102) == .start)
        precondition(!gesture.interruptHold(from: .keyboard))
        precondition(gesture.release(from: .mouse, at: 103) == .finish)
        precondition(gesture.press(from: .keyboard, at: 104) == .start)
        precondition(gesture.interruptHold(from: .keyboard))
        precondition(gesture.release(from: .keyboard, at: 105) == .none)
        print("Passed hold, quick taps, independent keyboard and mouse gestures, stop, and cancellation checks")
    }
}
