import AVFoundation
import Foundation
import whisper

enum DictationError: LocalizedError {
    case message(String)
    var errorDescription: String? {
        switch self { case .message(let message): return message }
    }
}

final class InferenceJob: @unchecked Sendable {
    private let lock = NSLock()
    private var cancelled = false
    var isCancelled: Bool { lock.withLock { cancelled } }
    func cancel() { lock.withLock { cancelled = true } }
}

// Used serially by the app. Keep the loaded weights across utterances.
final class Transcriber: @unchecked Sendable {
    private let inferenceLock = NSLock()
    private var context: OpaquePointer?
    private var loadedURL: URL?
    deinit { if let context { whisper_free(context) } }

    // The app schedules this on its serial transcription queue as recording starts.
    func prepare(_ model: URL) throws {
        inferenceLock.lock()
        defer { inferenceLock.unlock() }
        _ = try load(model)
    }

    private func load(_ model: URL) throws -> OpaquePointer {
        if loadedURL != model || context == nil {
            if let context { whisper_free(context) }
            var options = whisper_context_default_params()
            #if arch(x86_64)
            options.use_gpu = false
            #endif
            context = whisper_init_from_file_with_params(model.path, options)
            loadedURL = model
        }
        guard let context else { throw DictationError.message("Couldn’t load the Whisper model.") }
        return context
    }

    func transcribe(_ audio: [Float], model: URL, vocabulary: String, job: InferenceJob) throws -> String {
        inferenceLock.lock()
        defer { inferenceLock.unlock() }
        guard !job.isCancelled, audio.count >= 4000 else { return "" }
        let count = audio.count
        var audibleWindows = 0
        for start in stride(from: 0, to: count - 319, by: 320) {
            var power: Float = 0
            for i in start..<(start + 320) { power += audio[i] * audio[i] }
            if power / 320 > 0.000006 { audibleWindows += 1 }
        }
        guard audibleWindows >= 5 else { return "" }

        let context = try load(model)
        var options = whisper_full_default_params(WHISPER_SAMPLING_GREEDY)
        options.n_threads = Int32(min(8, max(1, ProcessInfo.processInfo.activeProcessorCount - 1)))
        // Encoder steps are 20 ms. Leave two seconds of padding after short
        // phrases, rounded up to a multiple of 32 steps for the backend.
        if count <= 16000 * 20 {
            let steps = (count + 319) / 320
            let paddedSteps = ((steps + 100 + 31) / 32) * 32
            options.audio_ctx = min(whisper_model_n_audio_ctx(context), Int32(paddedSteps))
        }
        options.no_context = true
        options.no_timestamps = true
        options.suppress_nst = true
        options.print_progress = false
        options.print_realtime = false
        options.print_timestamps = false
        options.print_special = false
        options.abort_callback = { pointer in
            guard let pointer else { return false }
            return Unmanaged<InferenceJob>.fromOpaque(pointer).takeUnretainedValue().isCancelled
        }
        options.abort_callback_user_data = Unmanaged.passUnretained(job).toOpaque()
        defer { withExtendedLifetime(job) {} }
        let status = "en".withCString { language in
            options.language = language
            return (vocabulary + ".").withCString { hint in
                options.initial_prompt = vocabulary.isEmpty ? nil : hint
                return audio.withUnsafeBufferPointer { samples in
                    whisper_full(context, options, samples.baseAddress, Int32(count))
                }
            }
        }
        guard !job.isCancelled else { return "" }
        guard status == 0 else { throw DictationError.message("Whisper couldn’t finish this recording.") }
        return (0..<whisper_full_n_segments(context)).compactMap { index in
            whisper_full_get_segment_text(context, index).map { String(cString: $0).trimmingCharacters(in: .whitespacesAndNewlines) }
        }.filter { !$0.isEmpty }.joined(separator: " ")
    }
}

enum SpeechModel: String {
    case base, small
}

func bundledModel(_ model: SpeechModel = .base) throws -> URL {
    if let url = Bundle.main.url(forResource: model.rawValue + ".en", withExtension: "bin") { return url }
    if model == .small {
        if let path = ProcessInfo.processInfo.environment["PRESSWRITE_SMALL_MODEL"], FileManager.default.fileExists(atPath: path) {
            return URL(fileURLWithPath: path)
        }
        throw DictationError.message("Use the voice comparison to run Small, or point PRESSWRITE_SMALL_MODEL at its local model file.")
    }
    throw DictationError.message("The bundled English model is missing. Rebuild Presswrite.")
}

// A take owns its model selection, language hints and ordered decoding state.
// Both the microphone and file replay feed this same serial queue.
final class TranscriptionSession: @unchecked Sendable {
    static let maxDuration = 180
    private let transcriber: Transcriber
    private let queue: DispatchQueue
    private let model: URL
    private let vocabulary: WorkVocabulary
    private let job: InferenceJob
    private var segmenter = PauseSegmenter()
    private var acceptedSamples = 0
    private var sections: [(text: String, finished: TimeInterval)] = []
    private var failure: Error?
    private var ended = false

    init(transcriber: Transcriber, queue: DispatchQueue, model: URL, vocabulary: String, job: InferenceJob) {
        self.transcriber = transcriber
        self.queue = queue
        self.model = model
        self.vocabulary = WorkVocabulary(vocabulary)
        self.job = job
    }

    func append(_ samples: [Float]) {
        queue.async {
            guard !self.ended, !self.job.isCancelled, self.failure == nil else { return }
            let remaining = Self.maxDuration * PauseSegmenter.sampleRate - self.acceptedSamples
            guard remaining > 0 else { return }
            let audio = samples.count <= remaining ? samples : Array(samples.prefix(remaining))
            self.acceptedSamples += audio.count
            let sections = self.segmenter.append(audio)
            for section in sections { self.decode(section) }
        }
    }

    func finish(onRelease release: TimeInterval = ProcessInfo.processInfo.systemUptime,
                completion: @escaping @Sendable (Result<Transcript, Error>) -> Void) {
        queue.async {
            guard !self.ended else { return }
            self.ended = true
            let tail = self.segmenter.finish()
            self.decode(tail)
            if let error = self.failure {
                completion(.failure(error))
            } else {
                let raw = self.sections.map(\.text).joined(separator: " ")
                completion(.success(Transcript(
                    text: raw, corrected: self.vocabulary.apply(to: raw),
                    sections: self.sections.count,
                    readyOnRelease: self.sections.filter { $0.finished <= release }.count)))
            }
        }
    }

    private func decode(_ samples: [Float]) {
        guard !job.isCancelled, failure == nil else { return }
        do {
            let text = try transcriber.transcribe(samples, model: model, vocabulary: vocabulary.prompt, job: job)
            if !text.isEmpty { sections.append((text, ProcessInfo.processInfo.systemUptime)) }
        } catch { failure = error }
    }
}

struct Transcript: Sendable {
    let text: String
    let corrected: String
    let sections: Int
    let readyOnRelease: Int
}
