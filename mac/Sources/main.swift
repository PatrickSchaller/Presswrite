import AppKit
import AVFoundation
import ApplicationServices

private func stderr(_ text: String) {
    FileHandle.standardError.write(Data((text + "\n").utf8))
}

private func readSamples(_ path: String) throws -> [Float] {
    let file = try AVAudioFile(forReading: URL(fileURLWithPath: path), commonFormat: .pcmFormatFloat32, interleaved: false)
    guard file.processingFormat.sampleRate == Double(PauseSegmenter.sampleRate),
          file.processingFormat.channelCount == 1 else {
        throw DictationError.message("Expected a mono, 16 kHz recording.")
    }
    guard file.length > 0, file.length <= Int64(PauseSegmenter.sampleRate * TranscriptionSession.maxDuration),
          let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(file.length)) else {
        throw DictationError.message("Record a phrase up to three minutes long.")
    }
    try file.read(into: buffer)
    guard let samples = buffer.floatChannelData?[0] else { return [] }
    return Array(UnsafeBufferPointer(start: samples, count: Int(buffer.frameLength)))
}

// File replay uses the same incremental segmentation and inference queue as
// the microphone. Realtime replay delivers frames at microphone speed.
let mode = CommandLine.arguments.dropFirst().first
if let mode, ["--transcribe", "--transcribe-raw", "--transcribe-light", "--replay", "--replay-raw", "--replay-cold"].contains(mode) {
    do {
        let args = CommandLine.arguments
        guard (3...4).contains(args.count), let model = SpeechModel(rawValue: args.count == 4 ? args[3] : "base") else {
            throw DictationError.message("Usage: Presswrite \(mode) <16 kHz mono WAV> [base|small]")
        }
        let audio = try readSamples(args[2])
        let url = try bundledModel(model)
        let job = InferenceJob()
        let queue = DispatchQueue(label: "local.presswrite.replay", qos: .userInitiated)
        let transcriber = Transcriber()
        let take = TranscriptionSession(transcriber: transcriber, queue: queue, model: url,
                                        vocabulary: WorkVocabulary.current, job: job)
        let worker = CleanupWorker()
        let realtime = mode.hasPrefix("--replay")
        if realtime {
            queue.async { try? transcriber.prepare(url) }
            if mode == "--replay" { worker.warm() }
            let start = ProcessInfo.processInfo.systemUptime
            for offset in stride(from: 0, to: audio.count, by: 1600) {
                let end = min(offset + 1600, audio.count)
                let wait = start + Double(end) / Double(PauseSegmenter.sampleRate) - ProcessInfo.processInfo.systemUptime
                if wait > 0 { Thread.sleep(forTimeInterval: wait) }
                take.append(Array(audio[offset..<end]))
            }
        } else {
            take.append(audio)
        }
        let release = ProcessInfo.processInfo.systemUptime
        take.finish(onRelease: release) { result in
            do {
                let transcript = try result.get()
                let recognized = ProcessInfo.processInfo.systemUptime
                let raw = transcript.text
                let light = Cleanup.light(transcript.corrected)
                if mode == "--transcribe-raw" || mode == "--replay-raw" {
                    print(raw)
                } else if (mode == "--transcribe" || mode == "--replay" || mode == "--replay-cold") && NaturalCleanup.needsModel(light) {
                    print(NaturalCleanup.polish(light, job: job, worker: worker))
                } else {
                    print(light)
                }
                if realtime {
                    let done = ProcessInfo.processInfo.systemUptime
                    stderr(String(format: "%d/%d sections ready on release · %.2f s recognition wait · %.2f s to final text",
                                  transcript.readyOnRelease, transcript.sections, recognized - release, done - release))
                }
                worker.shutdown()
                exit(0)
            } catch {
                worker.shutdown()
                stderr(error.localizedDescription)
                exit(1)
            }
        }
        dispatchMain()
    } catch {
        stderr(error.localizedDescription)
        exit(1)
    }
} else if Array(CommandLine.arguments.dropFirst()) == ["--check-insertion-access"] {
    // Launch via "open -n" to test the GUI app's identity without requesting access.
    print("Accessibility: " + (AXIsProcessTrusted() ? "enabled" : "disabled"))
    print("Paste events: " + (CGPreflightPostEventAccess() ? "allowed" : "unavailable"))
} else {
    MainActor.assumeIsolated {
        let app = NSApplication.shared
        let delegate = PresswriteApp()
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }
}
