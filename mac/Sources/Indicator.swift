import AppKit

@MainActor
final class Indicator {
    private let label = NSTextField(labelWithString: "")
    private let waveform = ListeningWaveform()
    private lazy var panel: NSPanel = {
        let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel],
                            backing: .buffered, defer: false)
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = true
        panel.level = .floating
        panel.hidesOnDeactivate = false
        panel.ignoresMouseEvents = true
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .transient]
        let surface = NSVisualEffectView()
        surface.appearance = NSAppearance(named: .darkAqua)
        surface.material = .hudWindow
        surface.state = .active
        surface.wantsLayer = true
        surface.layer?.cornerRadius = 13
        surface.layer?.masksToBounds = true
        label.font = .systemFont(ofSize: 14, weight: .medium)
        label.textColor = NSColor(srgbRed: 0.90, green: 0.95, blue: 1, alpha: 1)
        surface.addSubview(label)
        waveform.frame = NSRect(x: 14, y: 5, width: 60, height: 38)
        surface.addSubview(waveform)
        panel.contentView = surface
        return panel
    }()
    private var dismissal: DispatchWorkItem?

    func show(_ message: String, meter: AudioLevel? = nil, temporary: Bool = false) {
        dismissal?.cancel()
        let window = panel
        label.stringValue = message
        label.sizeToFit()
        let labelX: CGFloat = 84
        let width = label.frame.width + labelX + 20
        let height: CGFloat = 48
        waveform.follow(meter)
        label.setFrameOrigin(NSPoint(x: labelX, y: (height - label.frame.height) / 2))
        if let screen = NSScreen.screens.first(where: { $0.frame.contains(NSEvent.mouseLocation) }) ?? NSScreen.main {
            window.setFrame(NSRect(x: screen.visibleFrame.midX - width / 2, y: screen.visibleFrame.minY + 36,
                                   width: width, height: height), display: true)
        }
        window.orderFrontRegardless()
        if temporary {
            let work = DispatchWorkItem { [weak self] in self?.hide() }
            dismissal = work
            DispatchQueue.main.asyncAfter(deadline: .now() + 3, execute: work)
        }
    }

    func hide() {
        dismissal?.cancel()
        dismissal = nil
        waveform.follow(nil)
        panel.orderOut(nil)
    }
}
