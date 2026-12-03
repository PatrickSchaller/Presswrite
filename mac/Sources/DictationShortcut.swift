import AppKit
import Carbon

struct DictationShortcut: Equatable {
    enum Trigger: Equatable {
        case key(code: UInt32, modifiers: UInt32)
        case mouse(button: Int, modifiers: UInt32)
    }

    static let standard = Self(keyCode: UInt32(kVK_Space), modifiers: UInt32(controlKey | shiftKey), name: "Space")!
    static let capsLock = Self(keyCode: UInt32(kVK_CapsLock), modifiers: 0, name: "Caps Lock")!
    static let fn = Self(keyCode: UInt32(kVK_Function), modifiers: 0, name: "Fn / Globe")!
    private static let modifierKeys: [UInt32: String] = [
        UInt32(kVK_Command): "Left Command", UInt32(kVK_RightCommand): "Right Command",
        UInt32(kVK_Shift): "Left Shift", UInt32(kVK_RightShift): "Right Shift",
        UInt32(kVK_Option): "Left Option", UInt32(kVK_RightOption): "Right Option",
        UInt32(kVK_Control): "Left Control", UInt32(kVK_RightControl): "Right Control",
        UInt32(kVK_Function): "Fn / Globe"
    ]
    private static let supportedModifiers = UInt32(controlKey | optionKey | shiftKey | cmdKey)
    private static let modifierNames: [(NSEvent.ModifierFlags, UInt32, String)] = [
        (.control, UInt32(controlKey), "Control"), (.option, UInt32(optionKey), "Option"),
        (.shift, UInt32(shiftKey), "Shift"), (.command, UInt32(cmdKey), "Command")
    ]
    private static let namedKeys: [Int: String] = [
        kVK_Space: "Space", kVK_Return: "Return", kVK_Tab: "Tab", kVK_Delete: "Delete",
        kVK_ForwardDelete: "Forward Delete", kVK_ANSI_KeypadEnter: "Keypad Enter", kVK_ANSI_KeypadClear: "Clear",
        kVK_LeftArrow: "Left Arrow", kVK_RightArrow: "Right Arrow", kVK_UpArrow: "Up Arrow", kVK_DownArrow: "Down Arrow",
        kVK_Home: "Home", kVK_End: "End", kVK_PageUp: "Page Up", kVK_PageDown: "Page Down", kVK_Help: "Help"
    ]
    private static let functionKeys = [kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6, kVK_F7, kVK_F8,
        kVK_F9, kVK_F10, kVK_F11, kVK_F12, kVK_F13, kVK_F14, kVK_F15, kVK_F16, kVK_F17, kVK_F18, kVK_F19, kVK_F20]

    let trigger: Trigger
    private let name: String
    var isCapsLock: Bool { trigger == Self.capsLock.trigger }
    var standaloneModifier: UInt32? {
        guard case .key(let code, 0) = trigger, Self.modifierKeys[code] != nil else { return nil }
        return code
    }
    var needsKeyMonitoring: Bool { isCapsLock || standaloneModifier != nil }
    var usesMouse: Bool {
        if case .mouse = trigger { return true }
        return false
    }
    var modifiers: UInt32 {
        switch trigger {
        case .key(_, let modifiers), .mouse(_, let modifiers): return modifiers
        }
    }

    var label: String {
        let modifiers = Self.modifierNames.compactMap { self.modifiers & $0.1 == 0 ? nil : $0.2 }
        return (modifiers + [name]).joined(separator: "–")
    }

    private init?(keyCode: UInt32, modifiers: UInt32, name: String) {
        guard keyCode <= UInt16.max, keyCode != kVK_Escape, modifiers & ~Self.supportedModifiers == 0,
              (Self.modifierKeys[keyCode] == nil && keyCode != kVK_CapsLock) || modifiers == 0, !name.isEmpty else { return nil }
        self.trigger = .key(code: keyCode, modifiers: modifiers)
        self.name = name
    }

    init?(mouseButton: Int, modifiers: UInt32 = 0) {
        guard (0...31).contains(mouseButton), modifiers & ~Self.supportedModifiers == 0,
              mouseButton > 1 || modifiers != 0 else { return nil }
        trigger = .mouse(button: mouseButton, modifiers: modifiers)
        switch mouseButton {
        case 0: name = "Left Mouse Button"
        case 1: name = "Right Mouse Button"
        case 2: name = "Middle Mouse Button"
        default: name = "Mouse Button \(mouseButton + 1)"
        }
    }

    static func carbonModifiers(_ flags: NSEvent.ModifierFlags) -> UInt32 {
        modifierNames.reduce(UInt32(0)) { result, modifier in
            flags.contains(modifier.0) ? result | modifier.1 : result
        }
    }

    init?(event: NSEvent) {
        if event.keyCode == kVK_CapsLock, event.type == .flagsChanged || event.type == .keyDown {
            self = .capsLock
            return
        }
        let code = UInt32(event.keyCode)
        if event.type == .flagsChanged, let name = Self.modifierKeys[code] {
            self.init(keyCode: code, modifiers: 0, name: name)
            return
        }
        guard event.type == .keyDown, Self.modifierKeys[code] == nil else { return nil }
        let modifiers = Self.carbonModifiers(event.modifierFlags)
        let key = Int(event.keyCode)
        let name: String
        if let named = Self.namedKeys[key] {
            name = named
        } else if let index = Self.functionKeys.firstIndex(of: key) {
            name = "F\(index + 1)"
        } else {
            let stripped = event.characters(byApplyingModifiers: []) ?? ""
            let characters = stripped.isEmpty ? event.charactersIgnoringModifiers ?? "" : stripped
            let printable = characters.trimmingCharacters(in: .controlCharacters.union(.whitespacesAndNewlines))
            name = printable.isEmpty ? "Key \(key)" : printable.uppercased()
        }
        self.init(keyCode: UInt32(event.keyCode), modifiers: modifiers, name: name)
    }

    fileprivate init?(saved: [String: Any]) {
        if let button = saved["mouseButton"] as? Int {
            self.init(mouseButton: button, modifiers: saved["modifiers"] as? UInt32 ?? 0)
            return
        }
        guard let keyCode = saved["keyCode"] as? UInt32,
              let modifiers = saved["modifiers"] as? UInt32, let name = saved["name"] as? String else { return nil }
        self.init(keyCode: keyCode, modifiers: modifiers, name: name)
    }

    fileprivate var saved: [String: Any] {
        switch trigger {
        case .key(let code, let modifiers):
            return ["keyCode": code, "modifiers": modifiers, "name": name]
        case .mouse(let button, let modifiers):
            return ["mouseButton": button, "modifiers": modifiers]
        }
    }
}

struct DictationBindings: Equatable {
    private static let defaultsKey = "dictationBindings"
    var keyboard: DictationShortcut = .standard
    var mouse: DictationShortcut?

    static func load(from defaults: UserDefaults = .standard) -> Self {
        if let values = defaults.dictionary(forKey: defaultsKey) {
            let keyboard = (values["keyboard"] as? [String: Any]).flatMap(DictationShortcut.init(saved:))
            let mouse = (values["mouse"] as? [String: Any]).flatMap(DictationShortcut.init(saved:))
            return Self(keyboard: (keyboard?.usesMouse == false ? keyboard : nil) ?? .standard,
                        mouse: mouse?.usesMouse == true ? mouse : nil)
        }
        guard let value = defaults.dictionary(forKey: "dictationShortcut"), let legacy = DictationShortcut(saved: value) else {
            return Self()
        }
        return legacy.usesMouse ? Self(mouse: legacy) : Self(keyboard: legacy)
    }

    func save(to defaults: UserDefaults = .standard) {
        var values = ["keyboard": keyboard.saved]
        if let mouse { values["mouse"] = mouse.saved }
        defaults.set(values, forKey: Self.defaultsKey)
    }
}
