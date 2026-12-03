import Foundation
import AVFoundation

@main
struct PauseSegmenterChecks {
    static let rate = PauseSegmenter.sampleRate

    static func main() {
        let speech = [Float](repeating: 0.08, count: 7 * rate)
        let quiet = [Float](repeating: 0, count: rate)
        let otherSpeech = [Float](repeating: -0.1, count: 6 * rate)

        var short = PauseSegmenter()
        precondition(short.append(speech).isEmpty)
        precondition(short.finish() == speech)

        // The pause crosses the ten-second minimum. Feed it in small pieces
        // like the microphone, and make sure the first section is available.
        let leading = speech + Array(speech.prefix(5 * rate / 2))
        let recording = leading + quiet + otherSpeech
        var segmenter = PauseSegmenter()
        var sections: [[Float]] = []
        for start in stride(from: 0, to: recording.count, by: 1600) {
            sections += segmenter.append(Array(recording[start..<min(start + 1600, recording.count)]))
        }
        precondition(sections.count == 1)
        precondition(sections[0].count >= leading.count)
        precondition(sections[0].count < leading.count + quiet.count)
        precondition(sections.flatMap { $0 } + segmenter.finish() == recording)

        var continuous = PauseSegmenter()
        let long = [Float](repeating: 0.05, count: 38 * rate + 7)
        let chunks = continuous.append(long)
        precondition(chunks.count == 2)
        precondition(chunks.allSatisfy { (16 * rate...18 * rate).contains($0.count) })
        precondition(chunks.flatMap { $0 } + continuous.finish() == long)

        var deadlines = PauseSegmenter()
        let previousPause = speech + quiet + speech + otherSpeech
        let early = deadlines.append(previousPause)
        precondition(early.count == 1 && early[0].count < 8 * rate)
        precondition(early[0] + deadlines.finish() == previousPause)
        for (sourceRate, channels) in [(44_100, 2), (48_000, 1), (16_000, 1)] {
            checkInputConversion(sampleRate: sourceRate, channels: channels)
        }
        print("Passed pause segmentation, sample continuity, and microphone conversion checks")
    }

    static func checkInputConversion(sampleRate: Int, channels: Int) {
        let format = AVAudioFormat(standardFormatWithSampleRate: Double(sampleRate),
                                   channels: AVAudioChannelCount(channels))!
        let collected = SampleCollector()
        let input = MicrophoneInput(source: format, samples: { collected.append($0) },
                                    onFailure: { preconditionFailure("Audio conversion failed") })!
        var remaining = sampleRate
        while remaining > 0 {
            let frames = min(remaining, 2048)
            let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames))!
            buffer.frameLength = AVAudioFrameCount(frames)
            for channel in 0..<channels {
                let samples = buffer.floatChannelData![channel]
                samples.initialize(repeating: 0.12, count: frames)
            }
            input.receive(buffer)
            remaining -= frames
        }
        input.close()
        let samples = collected.samples
        precondition(abs(samples.count - rate) < 40, "Converted \(samples.count) samples, expected about \(rate)")
        precondition(samples[rate / 2] > 0.05)
    }

    private final class SampleCollector: @unchecked Sendable {
        private let lock = NSLock()
        private var storage: [Float] = []
        var samples: [Float] { lock.withLock { storage } }
        func append(_ samples: [Float]) { lock.withLock { storage.append(contentsOf: samples) } }
    }

}
