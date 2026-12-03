import Darwin
import Foundation

// The helper and its model stay on this Mac. Anonymous pipes carry a single
// request at a time, with no listener, port or transcript file.
final class CleanupWorker: @unchecked Sendable {
    private let queue = DispatchQueue(label: "local.presswrite.cleanup", qos: .userInitiated)
    private var running: Connection?
    private var idle: DispatchWorkItem?
    private static let messageLimit = 4096

    func warm() {
        queue.async {
            _ = self.connection()
            self.deferShutdown()
        }
    }

    func shutdown() {
        queue.sync {
            idle?.cancel()
            idle = nil
            closeConnection()
        }
    }

    func complete(_ prompt: String, job: InferenceJob, deadline: TimeInterval) -> String? {
        queue.sync {
            guard !job.isCancelled, ProcessInfo.processInfo.systemUptime < deadline else { return nil }
            let data = Data(prompt.utf8)
            guard !data.isEmpty, data.count <= Self.messageLimit, let connection = connection() else { return nil }
            defer { deferShutdown() }
            if !connection.ready {
                guard read(1, from: connection.output, job: job, deadline: deadline) == Data([82]) else {
                    closeConnection()
                    return nil
                }
                connection.ready = true
            }

            // The length prefix and the small prompt fit in the pipe without
            // waiting for inference. The helper returns one length-prefixed edit.
            var length = UInt32(data.count).littleEndian
            var request = withUnsafeBytes(of: &length) { Data($0) }
            request.append(data)
            do {
                try connection.input.write(contentsOf: request)
            } catch {
                closeConnection()
                return nil
            }
            guard let prefix = read(4, from: connection.output, job: job, deadline: deadline) else {
                closeConnection()
                return nil
            }
            let size = prefix.enumerated().reduce(0) { $0 | Int($1.element) << ($1.offset * 8) }
            if size == 0 { return nil }
            guard size <= Self.messageLimit,
                  let bytes = read(size, from: connection.output, job: job, deadline: deadline) else {
                closeConnection()
                return nil
            }
            return String(data: bytes, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines)
        }
    }

    private func connection() -> Connection? {
        if let running, running.process.isRunning { return running }
        closeConnection()
        #if arch(x86_64)
        let architecture = "x86_64"
        #else
        let architecture = "arm64"
        #endif
        guard let model = Bundle.main.url(forResource: "cleanup", withExtension: "gguf"),
              let resources = Bundle.main.resourceURL else { return nil }
        let runtime = resources.appendingPathComponent("llama-\(architecture)", isDirectory: true)
        let process = Process()
        process.executableURL = runtime.appendingPathComponent("presswrite-cleanup")
        process.currentDirectoryURL = runtime
        let threads = min(6, max(1, ProcessInfo.processInfo.activeProcessorCount - 1))
        process.arguments = [model.path, String(threads)]
        let input = Pipe()
        let output = Pipe()
        let writer = input.fileHandleForWriting
        guard fcntl(writer.fileDescriptor, F_SETNOSIGPIPE, 1) != -1 else { return nil }
        process.standardInput = input
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch { return nil }
        let opened = Connection(process: process, input: writer, output: output.fileHandleForReading)
        running = opened
        return opened
    }

    private func deferShutdown() {
        idle?.cancel()
        let expiration = DispatchWorkItem { [weak self] in self?.closeConnection() }
        idle = expiration
        queue.asyncAfter(deadline: .now() + 90, execute: expiration)
    }

    private func closeConnection() {
        guard let running else { return }
        self.running = nil
        if running.process.isRunning { running.process.terminate() }
        try? running.input.close()
        try? running.output.close()
    }

    private func read(_ length: Int, from handle: FileHandle, job: InferenceJob, deadline: TimeInterval) -> Data? {
        var bytes = Data()
        while bytes.count < length {
            guard !job.isCancelled else { return nil }
            let remaining = deadline - ProcessInfo.processInfo.systemUptime
            guard remaining > 0 else { return nil }
            var fd = pollfd(fd: handle.fileDescriptor, events: Int16(POLLIN), revents: 0)
            let status = poll(&fd, 1, Int32(min(50, ceil(remaining * 1000))))
            if status == 0 || (status < 0 && errno == EINTR) { continue }
            guard status > 0, fd.revents & Int16(POLLIN) != 0 else { return nil }
            do {
                guard let part = try handle.read(upToCount: length - bytes.count), !part.isEmpty else { return nil }
                bytes.append(part)
            } catch { return nil }
        }
        return bytes
    }

    private final class Connection {
        let process: Process
        let input: FileHandle
        let output: FileHandle
        var ready = false

        init(process: Process, input: FileHandle, output: FileHandle) {
            self.process = process
            self.input = input
            self.output = output
        }
    }
}
