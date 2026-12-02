import Carbon

final class HotKey {
    private var handler: EventHandlerRef?
    private var talk: (reference: EventHotKeyRef, id: UInt32)?
    private var capsLock: CapsLockMonitor?
    private var mouse: MouseShortcutMonitor?
    private var talkDown = false
    // IDs 1 through 16 are reserved for Escape with each subset of the four modifiers.
    private var nextTalkID: UInt32 = 17
    private var cancelKeys: [UInt32: EventHotKeyRef] = [:]
    private let signature: OSType = 0x50725772 // PrWr
    private(set) var active: DictationShortcut?
    var pressed: ((Double) -> Void)?
    var released: ((Double) -> Void)?
    var cancelled: (() -> Void)?

    func register(_ shortcut: DictationShortcut) -> Bool {
        guard handler != nil || installHandler() else { return false }
        if active?.trigger == shortcut.trigger { active = shortcut; return true }
        if case .mouse(let button) = shortcut.trigger {
            guard let monitor = MouseShortcutMonitor(button: button, changed: { [weak self] down, time in
                self?.talkChanged(down, at: time)
            }) else { return false }
            clearShortcut()
            mouse = monitor
            active = shortcut
            return true
        }
        if shortcut.isCapsLock {
            guard let monitor = CapsLockMonitor(changed: { [weak self] down, time in self?.talkChanged(down, at: time) }) else { return false }
            clearShortcut()
            capsLock = monitor
            active = shortcut
            return true
        }
        guard case .key(let keyCode, let modifiers) = shortcut.trigger else { return false }
        let id = nextTalkID
        // Reserve the new shortcut before giving up the existing one.
        guard let reference = register(keyCode: keyCode, modifiers: modifiers, id: id,
                                       options: UInt32(kEventHotKeyExclusive)) else { return false }
        clearShortcut()
        talk = (reference, id)
        active = shortcut
        nextTalkID += 1
        return true
    }

    private func clearShortcut() {
        if let talk { UnregisterEventHotKey(talk.reference) }
        talk = nil
        capsLock = nil
        mouse = nil
        talkDown = false
    }

    private func installHandler() -> Bool {
        var events = [UInt32(kEventHotKeyPressed), UInt32(kEventHotKeyReleased)].map {
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: $0)
        }
        let status = InstallEventHandler(GetEventDispatcherTarget(), { _, event, owner in
            guard let event, let owner else { return OSStatus(eventNotHandledErr) }
            var id = EventHotKeyID()
            guard GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                    nil, MemoryLayout.size(ofValue: id), nil, &id) == noErr else { return OSStatus(eventNotHandledErr) }
            let key = Unmanaged<HotKey>.fromOpaque(owner).takeUnretainedValue()
            guard id.signature == key.signature else { return OSStatus(eventNotHandledErr) }
            let down = GetEventKind(event) == UInt32(kEventHotKeyPressed)
            if id.id == key.talk?.id {
                key.talkChanged(down, at: GetEventTime(event))
            } else if down, key.cancelKeys[id.id] != nil {
                key.cancelled?()
            }
            return noErr
        }, events.count, &events, Unmanaged.passUnretained(self).toOpaque(), &handler)
        return status == noErr
    }

    private func talkChanged(_ down: Bool, at time: Double) {
        guard talkDown != down else { return }
        talkDown = down
        if down { pressed?(time) } else { released?(time) }
    }

    private func register(keyCode: UInt32, modifiers: UInt32, id: UInt32, options: UInt32 = 0) -> EventHotKeyRef? {
        var reference: EventHotKeyRef?
        let key = EventHotKeyID(signature: signature, id: id)
        let status = RegisterEventHotKey(keyCode, modifiers, key, GetEventDispatcherTarget(), options, &reference)
        return status == noErr ? reference : nil
    }

    func listenForCancel(_ listen: Bool) {
        for key in cancelKeys.values { UnregisterEventHotKey(key) }
        cancelKeys.removeAll()
        guard listen, let modifiers = active?.modifiers else { return }
        // Escape can cancel while any subset of the dictation modifiers is still held.
        var flags: UInt32 = 0
        var id: UInt32 = 1
        repeat {
            if let key = register(keyCode: UInt32(kVK_Escape), modifiers: flags, id: id) {
                cancelKeys[id] = key
            }
            id += 1
            flags = (flags &- modifiers) & modifiers
        } while flags != 0
    }

    deinit {
        listenForCancel(false)
        clearShortcut()
        if let handler { RemoveEventHandler(handler) }
    }
}
