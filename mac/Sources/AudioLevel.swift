import Foundation

final class AudioLevel: @unchecked Sendable {
    private let lock = NSLock()
    private var value = 0.0
    var current: Double { lock.withLock { value } }

    func update(_ samples: [Float]) {
        guard !samples.isEmpty else { return }
        let power = samples.reduce(Float(0)) { $0 + $1 * $1 } / Float(samples.count)
        // Map a practical microphone range of -54 to -13 dBFS onto the meter.
        let decibels = 10 * log10(max(Double(power), 1e-10))
        let normalized = min(1, max(0, (decibels + 54) / 41))
        lock.withLock { value = normalized }
    }
}
