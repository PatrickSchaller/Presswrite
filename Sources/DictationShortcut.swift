import AppKit
import Carbon

struct DictationShortcut: Equatable {
    enum Trigger: Equatable {
        case key(code: UInt32, modifiers: UInt32)
        case mouse(button: Int)
    }

    static let standard = Self(keyCode: UInt32(kVK_Space), modifiers: UInt32(controlKey | shiftKey), name: "Space")!
    static let capsLock = Self(keyCode: UInt32(kVK_CapsLock), modifiers: 0, name: "Caps Lock")!
    private static let defaultsKey = "dictationShortcut"
    private static let modifierKeys: Set<UInt32> = [UInt32(kVK_Command), UInt32(kVK_RightCommand),
        UInt32(kVK_Shift), UInt32(kVK_RightShift), UInt32(kVK_Option), UInt32(kVK_RightOption),
        UInt32(kVK_Control), UInt32(kVK_RightControl), UInt32(kVK_Function)]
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
    var usesMouse: Bool {
        if case .mouse = trigger { return true }
        return false
    }
    var modifiers: UInt32 {
        if case .key(_, let modifiers) = trigger { return modifiers }
        return 0
    }

    var label: String {
        let modifiers = Self.modifierNames.compactMap { self.modifiers & $0.1 == 0 ? nil : $0.2 }
        return (modifiers + [name]).joined(separator: "–")
    }

    private init?(keyCode: UInt32, modifiers: UInt32, name: String) {
        let supported = UInt32(controlKey | optionKey | shiftKey | cmdKey)
        guard keyCode <= UInt16.max, keyCode != kVK_Escape, !Self.modifierKeys.contains(keyCode),
              modifiers & ~supported == 0, keyCode != kVK_CapsLock || modifiers == 0, !name.isEmpty else { return nil }
        self.trigger = .key(code: keyCode, modifiers: modifiers)
        self.name = name
    }

    init?(mouseButton: Int) {
        guard (2...31).contains(mouseButton) else { return nil }
        trigger = .mouse(button: mouseButton)
        name = mouseButton == 2 ? "Middle Mouse Button" : "Mouse Button \(mouseButton + 1)"
    }

    init?(event: NSEvent) {
        if event.keyCode == kVK_CapsLock, event.type == .flagsChanged || event.type == .keyDown {
            self = .capsLock
            return
        }
        guard event.type == .keyDown else { return nil }
        let modifiers = Self.modifierNames.reduce(UInt32(0)) { flags, modifier in
            event.modifierFlags.contains(modifier.0) ? flags | modifier.1 : flags
        }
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

    static func load(from defaults: UserDefaults = .standard) -> Self {
        guard let saved = defaults.dictionary(forKey: defaultsKey) else { return .standard }
        if let button = saved["mouseButton"] as? Int { return Self(mouseButton: button) ?? .standard }
        guard let keyCode = saved["keyCode"] as? UInt32,
              let modifiers = saved["modifiers"] as? UInt32, let name = saved["name"] as? String,
              let shortcut = Self(keyCode: keyCode, modifiers: modifiers, name: name) else { return .standard }
        return shortcut
    }

    func save(to defaults: UserDefaults = .standard) {
        switch trigger {
        case .key(let code, let modifiers):
            defaults.set(["keyCode": code, "modifiers": modifiers, "name": name], forKey: Self.defaultsKey)
        case .mouse(let button):
            defaults.set(["mouseButton": button], forKey: Self.defaultsKey)
        }
    }
}
