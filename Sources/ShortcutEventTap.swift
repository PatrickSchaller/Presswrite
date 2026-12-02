import CoreFoundation
import CoreGraphics

final class ShortcutEventTap {
    private let handle: (CGEventType, CGEvent) -> CGEvent?
    private var tap: CFMachPort?
    private var source: CFRunLoopSource?

    init?(types: [CGEventType], options: CGEventTapOptions, handle: @escaping (CGEventType, CGEvent) -> CGEvent?) {
        self.handle = handle
        let mask = types.reduce(CGEventMask(0)) { $0 | (1 << $1.rawValue) }
        guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .headInsertEventTap,
                                          options: options, eventsOfInterest: mask, callback: { _, type, event, context in
            guard let context else { return Unmanaged.passUnretained(event) }
            let monitor = Unmanaged<ShortcutEventTap>.fromOpaque(context).takeUnretainedValue()
            if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput, let tap = monitor.tap {
                CGEvent.tapEnable(tap: tap, enable: true)
            }
            return monitor.handle(type, event).map(Unmanaged.passUnretained)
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

    deinit {
        if let source { CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes) }
        if let tap { CFMachPortInvalidate(tap) }
    }
}
