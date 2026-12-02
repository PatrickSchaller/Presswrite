import AppKit
import Carbon

@main
struct ShortcutChecks {
    @MainActor static func main() {
        let suiteName = "local.presswrite.shortcut-tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let flags: NSEvent.ModifierFlags = [.control, .option, .shift, .command]
        let custom = shortcut(kVK_F19, characters: String(UnicodeScalar(NSF19FunctionKey)!), flags: flags)!
        let single = shortcut(kVK_F18, characters: String(UnicodeScalar(NSF18FunctionKey)!))!
        precondition(custom.label == "Control–Option–Shift–Command–F19", custom.label)
        precondition(single.label == "F18" && single.modifiers == 0)
        precondition(shortcut(kVK_Escape, characters: "\u{1b}") == nil)
        precondition(shortcut(kVK_Function, characters: "") == nil)
        precondition(shortcut(kVK_CapsLock, characters: "") == .capsLock)
        precondition(DictationShortcut.fn.standaloneModifier == UInt32(kVK_Function))
        precondition(ModifierShortcutMonitor.isDown(UInt32(kVK_Function), flags: CGEventFlags.maskSecondaryFn.rawValue))
        precondition(!ModifierShortcutMonitor.isDown(UInt32(kVK_Function), flags: CGEventFlags.maskShift.rawValue))
        precondition(DictationBindings.load(from: defaults) == DictationBindings())
        let mouse = DictationShortcut(mouseButton: 3)!
        precondition(mouse.trigger == .mouse(button: 3, modifiers: 0) && mouse.label == "Mouse Button 4")
        precondition(DictationShortcut(mouseButton: 0) == nil && DictationShortcut(mouseButton: 1) == nil)
        let leftClick = DictationShortcut(mouseButton: 0, modifiers: UInt32(controlKey | shiftKey))!
        precondition(leftClick.label == "Control–Shift–Left Mouse Button")
        defaults.set(["keyCode": kVK_CapsLock, "modifiers": 0, "name": "Caps Lock"], forKey: "dictationShortcut")
        precondition(DictationBindings.load(from: defaults) == DictationBindings(keyboard: .capsLock))
        defaults.set(["mouseButton": 3], forKey: "dictationShortcut")
        precondition(DictationBindings.load(from: defaults) == DictationBindings(mouse: mouse))
        let both = DictationBindings(keyboard: .fn, mouse: leftClick)
        both.save(to: defaults)
        precondition(DictationBindings.load(from: defaults) == both)
        let keyboardOnly = DictationBindings(keyboard: custom)
        keyboardOnly.save(to: defaults)
        precondition(DictationBindings.load(from: defaults) == keyboardOnly)

        _ = NSApplication.shared
        let hotKey = HotKey()
        precondition(hotKey.register(custom))
        var actions: [String] = []
        hotKey.pressed = { source, _ in if source == .keyboard { actions.append("pressed") } }
        hotKey.released = { source, _ in if source == .keyboard { actions.append("released") } }
        hotKey.cancelled = { actions.append("cancelled") }
        sendHotKeyEvent(id: 17, kind: kEventHotKeyPressed)
        sendHotKeyEvent(id: 17, kind: kEventHotKeyPressed)
        sendHotKeyEvent(id: 17, kind: kEventHotKeyReleased)
        precondition(actions == ["pressed", "released"])
        hotKey.listenForCancel(true)
        sendHotKeyEvent(id: 1, kind: kEventHotKeyPressed)
        hotKey.listenForCancel(false)
        precondition(actions.last == "cancelled")
        var blocker: EventHotKeyRef?
        let id = EventHotKeyID(signature: 0x54657374, id: 1)
        let status = RegisterEventHotKey(UInt32(kVK_F18), single.modifiers, id, GetEventDispatcherTarget(),
                                         UInt32(kEventHotKeyExclusive), &blocker)
        precondition(status == noErr)
        precondition(!hotKey.register(single) && hotKey.keyboardBinding == custom)
        UnregisterEventHotKey(blocker!)
        precondition(hotKey.register(single) && hotKey.keyboardBinding == single)
        precondition(hotKey.register(single))
        hotKey.clearMouse()
        precondition(hotKey.active == [single])
        actions.removeAll()
        sendHotKeyEvent(id: 18, kind: kEventHotKeyPressed)
        sendHotKeyEvent(id: 17, kind: kEventHotKeyReleased)
        sendHotKeyEvent(id: 18, kind: kEventHotKeyReleased)
        precondition(actions == ["pressed", "released"])
        print("Passed shortcut capture, storage, registration, and press and release checks")
    }

    private static func shortcut(_ key: Int, characters: String, flags: NSEvent.ModifierFlags = []) -> DictationShortcut? {
        let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                                    windowNumber: 0, context: nil, characters: characters,
                                    charactersIgnoringModifiers: characters, isARepeat: false, keyCode: UInt16(key))!
        return DictationShortcut(event: event)
    }

    // Deliver only to this process, using the IDs allocated by HotKey above.
    private static func sendHotKeyEvent(id: UInt32, kind: Int) {
        var event: EventRef?
        let created = CreateEvent(nil, OSType(kEventClassKeyboard), UInt32(kind), GetCurrentEventTime(), 0, &event)
        precondition(created == noErr)
        defer { ReleaseEvent(event) }
        var key = EventHotKeyID(signature: 0x50725772, id: id)
        let parameter = SetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                                          MemoryLayout.size(ofValue: key), &key)
        precondition(parameter == noErr)
        precondition(SendEventToEventTarget(event, GetEventDispatcherTarget()) == noErr)
    }
}
