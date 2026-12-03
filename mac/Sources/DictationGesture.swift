struct DictationGesture {
    enum Source { case keyboard, mouse }
    enum Action: Equatable {
        case none, start, discard, keepListening, finish
    }

    private enum State {
        case idle, held(Source, since: Double), waiting(Source, until: Double), secondPress(Source, since: Double), latched(since: Double)
    }

    private var state: State = .idle
    private let tapDuration = 0.25
    private let doubleTapGap = 0.32

    mutating func press(from source: Source = .keyboard, at time: Double) -> Action {
        switch state {
        case .waiting(let previous, let deadline) where previous == source && time < deadline:
            state = .secondPress(source, since: time)
            return .start
        case .idle, .waiting:
            state = .held(source, since: time)
            return .start
        case .latched(let since):
            state = .idle
            return time - since < doubleTapGap ? .discard : .finish
        case .held, .secondPress:
            return .none
        }
    }

    mutating func release(from source: Source = .keyboard, at time: Double) -> Action {
        switch state {
        case .held(let owner, let start) where owner == source:
            if time - start < tapDuration {
                state = .waiting(source, until: time + doubleTapGap)
                return .discard
            }
            state = .idle
            return .finish
        case .secondPress(let owner, let start) where owner == source:
            if time - start < tapDuration {
                state = .latched(since: time)
                return .keepListening
            }
            state = .idle
            return .finish
        default:
            return .none
        }
    }

    mutating func interruptHold(from source: Source) -> Bool {
        switch state {
        case .held(let owner, _), .secondPress(let owner, _):
            guard owner == source else { return false }
            state = .idle
            return true
        default:
            return false
        }
    }

    mutating func reset() { state = .idle }
}
