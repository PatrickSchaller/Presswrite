import ApplicationServices
import AppKit
import CoreGraphics
import Foundation

final class MouseShortcutMonitor {
    private let button: Int
    private let modifiers: UInt32
    private let changed: (Bool, Double) -> Void
    private var tap: ShortcutEventTap?
    private var down = false

    init?(button: Int, modifiers: UInt32, changed: @escaping (Bool, Double) -> Void) {
        guard AXIsProcessTrusted() else { return nil }
        self.button = button
        self.modifiers = modifiers
        self.changed = changed
        let types: [CGEventType]
        switch button {
        case 0: types = [.leftMouseDown, .leftMouseDragged, .leftMouseUp]
        case 1: types = [.rightMouseDown, .rightMouseDragged, .rightMouseUp]
        default: types = [.otherMouseDown, .otherMouseDragged, .otherMouseUp]
        }
        guard let tap = ShortcutEventTap(types: types, options: .defaultTap, handle: { [weak self] type, event in
            guard let self else { return event }
            return self.handle(type, event: event)
        }) else { return nil }
        self.tap = tap
    }

    private func handle(_ type: CGEventType, event: CGEvent) -> CGEvent? {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if down { report(down: false, at: ProcessInfo.processInfo.systemUptime) }
            return event
        }
        guard event.getIntegerValueField(.mouseEventButtonNumber) == button else { return event }
        switch type {
        case .leftMouseDown, .rightMouseDown, .otherMouseDown:
            let flags = NSEvent.ModifierFlags(rawValue: UInt(event.flags.rawValue))
            guard DictationShortcut.carbonModifiers(flags) == modifiers else { return event }
            report(down: true, at: Double(event.timestamp) / 1_000_000_000)
        case .leftMouseDragged, .rightMouseDragged, .otherMouseDragged:
            guard down else { return event }
            event.type = .mouseMoved
            return event
        case .leftMouseUp, .rightMouseUp, .otherMouseUp:
            guard down else { return event }
            report(down: false, at: Double(event.timestamp) / 1_000_000_000)
        default:
            return event
        }
        return nil
    }

    private func report(down: Bool, at time: Double) {
        guard self.down != down else { return }
        self.down = down
        // Opening the microphone can block. Return the event filter result before doing it.
        DispatchQueue.main.async { [weak self] in self?.changed(down, time) }
    }

}
