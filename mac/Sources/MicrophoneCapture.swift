import AVFoundation
import Foundation

// Main-thread lifecycle, with format conversion performed on the input tap.
final class MicrophoneCapture {
    let level = AudioLevel()
    private let engine = AVAudioEngine()
    private var input: MicrophoneInput?
    private var configurationObserver: NSObjectProtocol?

    func start(samples: @escaping @Sendable ([Float]) -> Void,
               onFailure: @escaping @Sendable () -> Void) throws {
        let node = engine.inputNode
        let source = node.outputFormat(forBus: 0)
        guard source.sampleRate > 0, source.channelCount > 0,
              let input = MicrophoneInput(source: source, samples: { [level] buffer in
                  level.update(buffer)
                  samples(buffer)
              }, onFailure: onFailure) else {
            throw DictationError.message("No usable microphone input.")
        }
        self.input = input
        configurationObserver = NotificationCenter.default.addObserver(
            forName: .AVAudioEngineConfigurationChange, object: engine, queue: nil
        ) { _ in onFailure() }
        node.installTap(onBus: 0, bufferSize: 2048, format: source) { buffer, _ in
            input.receive(buffer)
        }
        do {
            try engine.start()
        } catch {
            stop()
            throw error
        }
    }

    func stop() {
        guard let input else { return }
        if let configurationObserver { NotificationCenter.default.removeObserver(configurationObserver) }
        configurationObserver = nil
        input.close()
        engine.inputNode.removeTap(onBus: 0)
        engine.stop()
        self.input = nil
    }
}

final class MicrophoneInput: @unchecked Sendable {
    private let converter: AVAudioConverter
    private let converterInput = ConverterInput()
    private let lock = NSLock()
    private let samples: @Sendable ([Float]) -> Void
    private let onFailure: @Sendable () -> Void
    private var closed = false

    init?(source: AVAudioFormat, samples: @escaping @Sendable ([Float]) -> Void,
          onFailure: @escaping @Sendable () -> Void) {
        guard let format = AVAudioFormat(standardFormatWithSampleRate: Double(PauseSegmenter.sampleRate), channels: 1),
              let converter = AVAudioConverter(from: source, to: format) else { return nil }
        converter.primeMethod = .none
        self.converter = converter
        self.samples = samples
        self.onFailure = onFailure
    }

    func receive(_ buffer: AVAudioPCMBuffer) {
        lock.withLock {
            guard !closed, buffer.frameLength > 0 else { return }
            let ratio = converter.outputFormat.sampleRate / converter.inputFormat.sampleRate
            let capacity = AVAudioFrameCount(ceil(Double(buffer.frameLength) * ratio)) + 32
            // Each tap buffer is a complete conversion input. Reset between
            // buffers so a previous input-ran-dry result cannot consume the next one.
            converter.reset()
            converterInput.buffer = buffer
            let converted = convert(capacity: capacity)
            converterInput.buffer = nil
            if !converted { closed = true; onFailure() }
        }
    }

    func close() {
        lock.withLock { closed = true }
    }

    private func convert(capacity: AVAudioFrameCount) -> Bool {
        guard let output = AVAudioPCMBuffer(pcmFormat: converter.outputFormat, frameCapacity: capacity) else { return false }
        var error: NSError?
        let status = converter.convert(to: output, error: &error) { [converterInput] _, status in
            converterInput.next(status)
        }
        guard status != .error else { return false }
        if let channel = output.floatChannelData?[0], output.frameLength > 0 {
            samples(Array(UnsafeBufferPointer(start: channel, count: Int(output.frameLength))))
        }
        return true
    }
}

// AVAudioConverter may request the input more than once during a synchronous
// conversion. The converter input block is marked Sendable by the SDK.
private final class ConverterInput: @unchecked Sendable {
    var buffer: AVAudioPCMBuffer?

    func next(_ status: UnsafeMutablePointer<AVAudioConverterInputStatus>) -> AVAudioBuffer? {
        guard let buffer else {
            status.pointee = .endOfStream
            return nil
        }
        self.buffer = nil
        status.pointee = .haveData
        return buffer
    }
}
