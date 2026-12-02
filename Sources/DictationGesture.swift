struct DictationGesture {
    enum Action: Equatable {
        case none, start, discard, keepListening, finish
    }

    private enum State {
        case idle, held(since: Double), waiting(until: Double), secondPress(since: Double), latched(since: Double)
    }

    private var state: State = .idle
    private let tapDuration = 0.25
    private let doubleTapGap = 0.32

    mutating func press(at time: Double) -> Action {
        switch state {
        case .waiting(let deadline) where time < deadline:
            state = .secondPress(since: time)
            return .start
        case .idle, .waiting:
            state = .held(since: time)
            return .start
        case .latched(let since):
            state = .idle
            return time - since < doubleTapGap ? .discard : .finish
        case .held, .secondPress:
            return .none
        }
    }

    mutating func release(at time: Double) -> Action {
        switch state {
        case .held(let start) where time - start < tapDuration:
            state = .waiting(until: time + doubleTapGap)
            return .discard
        case .secondPress(let start) where time - start < tapDuration:
            state = .latched(since: time)
            return .keepListening
        case .held, .secondPress:
            state = .idle
            return .finish
        case .idle, .waiting, .latched:
            return .none
        }
    }

    mutating func reset() { state = .idle }
}
