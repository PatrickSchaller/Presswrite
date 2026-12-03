import Foundation

// Keep short utterances in one piece. Once a take grows longer, cut in the
// middle of a sustained pause and retain the audio on both sides.
struct PauseSegmenter {
    static let sampleRate = 16_000
    private static let frameSize = 320 // 20 ms
    private static let minimumSection = sampleRate * 10
    private static let maximumSection = sampleRate * 18
    private static let pauseFrames = 35
    private static let quieterSearchFrames = 100
    private static let quietAverageFrames = 5

    private var pending: [Float] = []
    private var powers: [Float] = []
    private var quietFrames = 0
    private var earlierPause: Int?
    private var peakPower: Float = 0

    mutating func append(_ samples: [Float]) -> [[Float]] {
        pending.append(contentsOf: samples)
        var sections: [[Float]] = []
        let frame = Self.frameSize
        while (powers.count + 1) * frame <= pending.count {
            let start = powers.count * frame
            let power = pending[start..<(start + frame)].reduce(Float.zero) { $0 + $1 * $1 } / Float(frame)
            powers.append(power)
            peakPower = max(power, peakPower)
            let quietPower = min(Float(0.000064), max(Float(0.000006), peakPower * 0.0025))
            quietFrames = power < quietPower ? quietFrames + 1 : 0

            if quietFrames >= Self.pauseFrames {
                let cut = (powers.count - Self.pauseFrames / 2) * frame
                if cut >= Self.minimumSection {
                    sections.append(take(through: cut))
                    continue
                }
                if cut >= Self.minimumSection / 2 { earlierPause = cut }
            }

            if powers.count * frame >= Self.maximumSection {
                // Even without a full pause, avoid making Whisper decode a full
                // 30-second window. Prefer a real earlier pause or a quiet dip.
                sections.append(take(through: earlierPause ?? quietestRecentPoint()))
            }
        }
        return sections
    }

    mutating func finish() -> [Float] {
        take(through: pending.count)
    }

    private func quietestRecentPoint() -> Int {
        let width = Self.quietAverageFrames
        let first = powers.count - Self.quieterSearchFrames
        var best = powers.count - width
        var bestPower = Float.infinity
        for index in first...(powers.count - width) {
            let power = powers[index..<(index + width)].reduce(0, +)
            if power <= bestPower {
                bestPower = power
                best = index
            }
        }
        return (best + width / 2) * Self.frameSize
    }

    private mutating func take(through count: Int) -> [Float] {
        let section = Array(pending.prefix(count))
        pending.removeFirst(count)
        powers.removeAll(keepingCapacity: true)
        quietFrames = 0
        earlierPause = nil
        peakPower = 0
        return section
    }
}
