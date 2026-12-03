import AppKit

@MainActor
final class ListeningWaveform: NSView {
    private var meter: AudioLevel?
    private var timer: Timer?
    private var amplitude = 0.0
    private var phase = 0.0
    private let ink = NSColor(srgbRed: 0.42, green: 0.88, blue: 1, alpha: 1)

    func follow(_ meter: AudioLevel?) {
        self.meter = meter
        if meter == nil {
            timer?.invalidate()
            timer = nil
            // Status messages use the same mark at rest with the microphone off.
            amplitude = 0.4
            phase = 0
        } else if timer == nil {
            amplitude = 0
            let updates = Timer(timeInterval: 1.0 / 30, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated { self?.advance() }
            }
            RunLoop.main.add(updates, forMode: .common)
            timer = updates
        }
        needsDisplay = true
    }

    private func advance() {
        let target = meter?.current ?? 0
        amplitude += (target - amplitude) * (target > amplitude ? 0.56 : 0.24)
        if amplitude > 0.015 || target > 0 {
            if !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion { phase += 0.28 }
            needsDisplay = true
        } else if amplitude != 0 {
            amplitude = 0
            needsDisplay = true
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let context = NSGraphicsContext.current?.cgContext else { return }
        context.saveGState()
        defer { context.restoreGState() }
        context.setShadow(offset: .zero, blur: 7, color: ink.withAlphaComponent(0.5).cgColor)
        let count = 9
        for index in 0..<count {
            let offset = Double(index - count / 2)
            let envelope = 1 - abs(offset) / 6
            let ripple = 0.73 + 0.27 * cos(phase + offset * 0.9)
            let height = 3 + 24 * amplitude * envelope * ripple
            let bar = CGRect(x: bounds.midX + offset * 6 - 1.5, y: bounds.midY - height / 2, width: 3, height: height)
            context.setFillColor(ink.withAlphaComponent(0.55 + 0.45 * envelope).cgColor)
            context.addPath(CGPath(roundedRect: bar, cornerWidth: 1.5, cornerHeight: 1.5, transform: nil))
            context.fillPath()
        }
    }

    deinit { timer?.invalidate() }
}
