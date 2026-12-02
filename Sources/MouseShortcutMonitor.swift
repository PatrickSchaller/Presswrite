import ApplicationServices
import CoreFoundation
import CoreGraphics
import Foundation

final class MouseShortcutMonitor {
    private let button: Int
    private let changed: (Bool, Double) -> Void
    private var tap: CFMachPort?
    private var source: CFRunLoopSource?
    private var down = false

    init?(button: Int, changed: @escaping (Bool, Double) -> Void) {
        guard AXIsProcessTrusted() else { return nil }
        self.button = button
        self.changed = changed
        let types: [CGEventType] = [.otherMouseDown, .otherMouseDragged, .otherMouseUp]
        let mask = types.reduce(CGEventMask(0)) { $0 | (1 << $1.rawValue) }
        guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap,
                                          options: .defaultTap, eventsOfInterest: mask, callback: { _, type, event, context in
            guard let context else { return Unmanaged.passUnretained(event) }
            return Unmanaged<MouseShortcutMonitor>.fromOpaque(context).takeUnretainedValue().handle(type, event: event)
        }, userInfo: Unmanaged.passUnretained(self).toOpaque()) else { return nil }
        guard let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0) else {
            CFMachPortInvalidate(tap)
            return nil
        }
        self.tap = tap
        self.source = source
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
    }

    private func handle(_ type: CGEventType, event: CGEvent) -> Unmanaged<CGEvent>? {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
            if down { report(down: false, at: ProcessInfo.processInfo.systemUptime) }
            return Unmanaged.passUnretained(event)
        }
        guard event.getIntegerValueField(.mouseEventButtonNumber) == button else { return Unmanaged.passUnretained(event) }
        if type == .otherMouseDragged {
            event.type = .mouseMoved
            return Unmanaged.passUnretained(event)
        }
        // Reserve the selected button for dictation. Let every other mouse button through.
        report(down: type == .otherMouseDown, at: Double(event.timestamp) / 1_000_000_000)
        return nil
    }

    private func report(down: Bool, at time: Double) {
        guard self.down != down else { return }
        self.down = down
        // Opening the microphone can block. Return the event filter result before doing it.
        DispatchQueue.main.async { [weak self] in self?.changed(down, time) }
    }

    deinit {
        if let source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
        if let tap { CFMachPortInvalidate(tap) }
    }
}
