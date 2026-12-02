import CoreFoundation
import CoreGraphics
import Darwin
import IOKit.hid

final class CapsLockMonitor {
    private static let page = UInt32(kHIDPage_KeyboardOrKeypad)
    private static let usage = UInt32(kHIDUsage_KeyboardCapsLock)
    private static let secondsPerTick: Double = {
        var info = mach_timebase_info_data_t()
        mach_timebase_info(&info)
        return Double(info.numer) / Double(info.denom) / 1_000_000_000
    }()
    private let manager = IOHIDManagerCreate(kCFAllocatorDefault, IOOptionBits(kIOHIDOptionsTypeNone))
    private let changed: (Bool, Double) -> Void
    private var held: Set<ObjectIdentifier> = []
    private var opened = false

    static var isAuthorized: Bool { CGPreflightListenEventAccess() }

    init?(changed: @escaping (Bool, Double) -> Void) {
        guard Self.isAuthorized else { return nil }
        self.changed = changed
        let keyboard = [kIOHIDDeviceUsagePageKey: kHIDPage_GenericDesktop, kIOHIDDeviceUsageKey: kHIDUsage_GD_Keyboard]
        IOHIDManagerSetDeviceMatching(manager, keyboard as CFDictionary)
        let capsLock = [kIOHIDElementUsagePageKey: Self.page, kIOHIDElementUsageKey: Self.usage]
        IOHIDManagerSetInputValueMatching(manager, capsLock as CFDictionary)
        let context = Unmanaged.passUnretained(self).toOpaque()
        IOHIDManagerRegisterInputValueCallback(manager, { context, result, _, value in
            guard result == kIOReturnSuccess, let context else { return }
            let element = IOHIDValueGetElement(value)
            guard IOHIDElementGetUsagePage(element) == CapsLockMonitor.page,
                  IOHIDElementGetUsage(element) == CapsLockMonitor.usage else { return }
            let monitor = Unmanaged<CapsLockMonitor>.fromOpaque(context).takeUnretainedValue()
            monitor.update(IOHIDElementGetDevice(element), down: IOHIDValueGetIntegerValue(value) != 0,
                           timestamp: IOHIDValueGetTimeStamp(value))
        }, context)
        IOHIDManagerRegisterDeviceRemovalCallback(manager, { context, _, _, device in
            guard let context else { return }
            Unmanaged<CapsLockMonitor>.fromOpaque(context).takeUnretainedValue().update(device, down: false,
                                                                                        timestamp: mach_absolute_time())
        }, context)
        // Open without seizing the keyboard. macOS still applies its own modifier settings.
        guard IOHIDManagerOpen(manager, IOOptionBits(kIOHIDOptionsTypeNone)) == kIOReturnSuccess else { return nil }
        opened = true
        IOHIDManagerScheduleWithRunLoop(manager, CFRunLoopGetMain(), CFRunLoopMode.commonModes.rawValue)
    }

    private func update(_ device: IOHIDDevice, down: Bool, timestamp: UInt64) {
        let wasDown = !held.isEmpty
        let key = ObjectIdentifier(device)
        if down { held.insert(key) } else { held.remove(key) }
        let isDown = !held.isEmpty
        if wasDown != isDown { changed(isDown, Double(timestamp) * Self.secondsPerTick) }
    }

    deinit {
        if opened {
            IOHIDManagerUnscheduleFromRunLoop(manager, CFRunLoopGetMain(), CFRunLoopMode.commonModes.rawValue)
            IOHIDManagerClose(manager, IOOptionBits(kIOHIDOptionsTypeNone))
        }
    }
}
