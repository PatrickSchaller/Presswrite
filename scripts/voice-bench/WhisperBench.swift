import AVFoundation
import Darwin
import Foundation

@main
struct WhisperBench {
    static func main() throws {
        let args = CommandLine.arguments
        guard args.count == 3 else { throw DictationError.message("Expected paths to Base and Small models.") }
        let models = zip(["base", "small"], args.dropFirst()).map { ($0, URL(fileURLWithPath: $1), Transcriber()) }
        for (_, model, engine) in models { try engine.prepare(model) }
        print("ready")
        fflush(stdout)

        while let path = readLine() {
            do {
                let samples = try audio(at: path)
                for (name, model, engine) in models {
                    let start = ProcessInfo.processInfo.systemUptime
                    let text = try engine.transcribe(samples, model: model, vocabulary: "", job: InferenceJob())
                    let ms = (ProcessInfo.processInfo.systemUptime - start) * 1000
                    try emit(["model": name, "text": text, "ms": ms])
                }
                try emit(["done": true])
            } catch {
                try emit(["error": error.localizedDescription])
            }
        }
    }

    private static func audio(at path: String) throws -> [Float] {
        let file = try AVAudioFile(forReading: URL(fileURLWithPath: path), commonFormat: .pcmFormatFloat32, interleaved: false)
        guard file.processingFormat.sampleRate == 16000, file.processingFormat.channelCount == 1,
              (1...640000).contains(file.length),
              let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: UInt32(file.length)) else {
            throw DictationError.message("Expected a 16 kHz mono WAV of at most 40 seconds.")
        }
        try file.read(into: buffer)
        return Array(UnsafeBufferPointer(start: buffer.floatChannelData?[0], count: Int(buffer.frameLength)))
    }

    private static func emit(_ result: [String: Any]) throws {
        let data = try JSONSerialization.data(withJSONObject: result)
        print(String(decoding: data, as: UTF8.self))
        fflush(stdout)
    }
}
