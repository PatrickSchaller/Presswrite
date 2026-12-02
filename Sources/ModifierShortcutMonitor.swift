import Carbon
import CoreGraphics
import Foundation
import IOKit.hidsystem

final class ModifierShortcutMonitor {
    private static let masks: [UInt32: UInt64] = [
        UInt32(kVK_Function): CGEventFlags.maskSecondaryFn.rawValue,
        UInt32(kVK_Command): UInt64(NX_DEVICELCMDKEYMASK), UInt32(kVK_RightCommand): UInt64(NX_DEVICERCMDKEYMASK),
        UInt32(kVK_Shift): UInt64(NX_DEVICELSHIFTKEYMASK), UInt32(kVK_RightShift): UInt64(NX_DEVICERSHIFTKEYMASK),
        UInt32(kVK_Option): UInt64(NX_DEVICELALTKEYMASK), UInt32(kVK_RightOption): UInt64(NX_DEVICERALTKEYMASK),
        UInt32(kVK_Control): UInt64(NX_DEVICELCTLKEYMASK), UInt32(kVK_RightControl): UInt64(NX_DEVICERCTLKEYMASK)
    ]
    private let code: UInt32
    private let changed: (Bool, Double) -> Void
    private let interrupted: () -> Void
    private var tap: ShortcutEventTap?
    private var down = false

    static func isDown(_ code: UInt32, flags: UInt64) -> Bool {
        flags & (masks[code] ?? 0) != 0
    }

    init?(code: UInt32, changed: @escaping (Bool, Double) -> Void, interrupted: @escaping () -> Void) {
        guard CGPreflightListenEventAccess(), Self.masks[code] != nil else { return nil }
        self.code = code
        self.changed = changed
        self.interrupted = interrupted
        guard let tap = ShortcutEventTap(types: [.flagsChanged, .keyDown], options: .listenOnly, handle: { [weak self] type, event in
            self?.handle(type, event: event)
            return event
        }) else { return nil }
        self.tap = tap
    }

    private func handle(_ type: CGEventType, event: CGEvent) {
        switch type {
        case .flagsChanged where event.getIntegerValueField(.keyboardEventKeycode) == code:
            report(Self.isDown(code, flags: event.flags.rawValue), at: Double(event.timestamp) / 1_000_000_000)
        case .keyDown where down:
            // A modifier used in a typing chord must not deliver a dictation.
            DispatchQueue.main.async { [weak self] in self?.interrupted() }
        case .tapDisabledByTimeout, .tapDisabledByUserInput:
            if down {
                DispatchQueue.main.async { [weak self] in self?.interrupted() }
                report(false, at: ProcessInfo.processInfo.systemUptime)
            }
        default: break
        }
    }

    private func report(_ pressed: Bool, at time: Double) {
        guard down != pressed else { return }
        down = pressed
        DispatchQueue.main.async { [weak self] in self?.changed(pressed, time) }
    }
}
