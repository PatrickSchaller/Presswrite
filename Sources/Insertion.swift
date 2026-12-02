import Cocoa
import ApplicationServices
import Carbon

private func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
    var value: CFTypeRef?
    guard AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success else { return nil }
    return value
}

// Some terminal and web editors expose a focused window but no text element.
enum InsertionRoute: Equatable {
    case field, windowPaste, codexPaste, copy(String), secure
    static func resolve(trusted: Bool, sameApp: Bool, secure: Bool, sameWindow: Bool?,
                        sameField: Bool?, bothFieldsMissing: Bool, codex: Bool = false) -> Self {
        if secure { return .secure }
        guard trusted else { return .copy("Enable Accessibility") }
        guard sameApp, sameWindow != false else { return .copy("Destination changed") }
        if sameField == true { return codex ? .codexPaste : .field }
        if bothFieldsMissing && sameWindow == true { return codex ? .codexPaste : .windowPaste }
        return .copy("Couldn’t confirm the cursor")
    }
}

// Codex can recreate an editor's AX object when its web UI updates. Only
// match replacements with a real identifier, matching role and the same window.
struct EditorIdentity: Equatable {
    let role: String
    let identifier: String

    init?(field: AXUIElement) {
        guard let role = attribute(field, kAXRoleAttribute) as? String,
              [kAXTextAreaRole, kAXTextFieldRole, kAXComboBoxRole].contains(role) else { return nil }
        for key in ["AXDOMIdentifier", kAXIdentifierAttribute] {
            if let id = attribute(field, key) as? String, !id.isEmpty {
                self.role = role
                self.identifier = key + ":" + id
                return
            }
        }
        return nil
    }
}

struct Destination {
    let codex: Bool
    let pid: pid_t
    let window: AXUIElement?
    let field: AXUIElement?
    let secure: Bool
    let editor: EditorIdentity?

    static func prepareEditor(_ front: NSRunningApplication?) {
        guard let front, front.bundleIdentifier == "com.openai.codex", AXIsProcessTrusted() else { return }
        let app = AXUIElementCreateApplication(front.processIdentifier)
        AXUIElementSetMessagingTimeout(app, 0.25)
        _ = AXUIElementSetAttributeValue(app, "AXManualAccessibility" as CFString, kCFBooleanTrue)
    }

    static func current() -> Destination? {
        guard let front = NSWorkspace.shared.frontmostApplication, front.processIdentifier != ProcessInfo.processInfo.processIdentifier else { return nil }
        let pid = front.processIdentifier
        let codex = front.bundleIdentifier == "com.openai.codex"
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.25)
        func element(_ key: String) -> AXUIElement? {
            guard AXIsProcessTrusted(), let value = attribute(app, key), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
            return (value as! AXUIElement)
        }
        let field = element(kAXFocusedUIElementAttribute)
        let secure = IsSecureEventInputEnabled() || field.map { attribute($0, kAXSubroleAttribute) as? String == kAXSecureTextFieldSubrole } == true
        return Destination(codex: codex, pid: pid, window: element(kAXFocusedWindowAttribute), field: field, secure: secure,
                           editor: codex ? field.flatMap(EditorIdentity.init(field:)) : nil)
    }

    private static func same(_ first: AXUIElement?, _ second: AXUIElement?) -> Bool? {
        guard let first, let second else { return nil }
        return CFEqual(first, second)
    }

    private func spaced(_ text: String, in field: AXUIElement) -> String {
        guard let value = attribute(field, kAXSelectedTextRangeAttribute),
              CFGetTypeID(value) == AXValueGetTypeID() else { return text }
        var selection = CFRange()
        guard AXValueGetValue(value as! AXValue, .cfRange, &selection), selection.location >= 0 else { return text }
        func adjacent(_ index: Int) -> Character? {
            guard index >= 0 else { return nil }
            var range = CFRange(location: index, length: 1)
            guard let parameter = AXValueCreate(.cfRange, &range) else { return nil }
            var value: CFTypeRef?
            guard AXUIElementCopyParameterizedAttributeValue(field, kAXStringForRangeParameterizedAttribute as CFString,
                                                              parameter, &value) == .success else { return nil }
            return (value as? String)?.first
        }
        let before = adjacent(selection.location - 1)
        let after = adjacent(selection.location + selection.length)
        let prefix = before.map { $0.isLetter || $0.isNumber || ".!?,".contains($0) } == true
            && text.first.map { $0.isLetter || $0.isNumber } == true
        let suffix = after.map { $0.isLetter || $0.isNumber } == true
            && text.last.map { $0.isLetter || $0.isNumber || ".!?,".contains($0) } == true
        return (prefix ? " " : "") + text + (suffix ? " " : "")
    }

    static func copyForPaste(_ transcript: String, reason: String) -> String {
        let board = NSPasteboard.general
        board.clearContents()
        guard board.setString(transcript, forType: .string) else { return "Clipboard unavailable · choose Copy Last Dictation" }
        return reason + " · copied for ⌘V"
    }

    private func route(to now: Destination?) -> InsertionRoute {
        let sameWindow = Self.same(window, now?.window)
        var sameField = Self.same(field, now?.field)
        if codex, sameWindow == true, let editor, editor == now?.editor { sameField = true }
        return InsertionRoute.resolve(trusted: AXIsProcessTrusted(), sameApp: now?.pid == pid,
                                      secure: secure || now?.secure == true || IsSecureEventInputEnabled(),
                                      sameWindow: sameWindow, sameField: sameField,
                                      bothFieldsMissing: field == nil && now?.field == nil, codex: codex)
    }

    // Use Codex’s Paste menu action so its web editor receives a normal paste.
    // On macOS, zero AX menu modifiers means Command with no extra modifiers.
    private func pasteMenuItem() -> AXUIElement? {
        let app = AXUIElementCreateApplication(pid)
        AXUIElementSetMessagingTimeout(app, 0.25)
        guard let bar = attribute(app, kAXMenuBarAttribute), CFGetTypeID(bar) == AXUIElementGetTypeID(),
              let top = attribute(bar as! AXUIElement, kAXChildrenAttribute) as? [AXUIElement] else { return nil }
        // Prefer Edit in English; the shortcut also works with localized menu titles.
        let menus = top.filter { attribute($0, kAXTitleAttribute) as? String == "Edit" }
        for item in menus.isEmpty ? top : menus {
            guard let menu = (attribute(item, kAXChildrenAttribute) as? [AXUIElement])?.first,
                  let actions = attribute(menu, kAXChildrenAttribute) as? [AXUIElement] else { continue }
            for action in actions {
                guard (attribute(action, kAXMenuItemCmdCharAttribute) as? String)?.lowercased() == "v",
                      attribute(action, kAXMenuItemCmdModifiersAttribute) as? Int == 0,
                      attribute(action, kAXEnabledAttribute) as? Bool == true else { continue }
                return action
            }
        }
        return nil
    }

    func insert(_ transcript: String) -> String {
        let now = Destination.current()
        let route = route(to: now)
        var text = transcript
        switch route {
        case .secure: return "Secure input · automatic insertion paused"
        case .copy(let reason): return Self.copyForPaste(text, reason: reason)
        case .field:
            if let field = now?.field {
                text = spaced(transcript, in: field)
                if AXUIElementSetAttributeValue(field, kAXSelectedTextAttribute as CFString, text as CFString) == .success {
                    return "Inserted"
                }
            }
        case .codexPaste:
            if let field = now?.field { text = spaced(transcript, in: field) }
        case .windowPaste: break
        }
        let board = NSPasteboard.general
        board.clearContents()
        guard board.setString(text, forType: .string) else { return "Clipboard unavailable · choose Copy Last Dictation" }
        if route == .codexPaste, let paste = pasteMenuItem() {
            guard self.route(to: Destination.current()) == .codexPaste else { return "Focus changed · copied for ⌘V" }
            let result = AXUIElementPerformAction(paste, kAXPressAction as CFString)
            if result == .success { return "Codex Paste selected" }
            // A timeout can arrive after the editor already performed the paste.
            if result == .cannotComplete { return "Codex paste unconfirmed · transcript on clipboard" }
        }
        guard CGPreflightPostEventAccess() else { return "Enable Accessibility · copied for ⌘V" }
        guard let down = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(kVK_ANSI_V), keyDown: true),
              let up = CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(kVK_ANSI_V), keyDown: false),
              NSWorkspace.shared.frontmostApplication?.processIdentifier == pid else {
            return "Paste unavailable · copied for ⌘V"
        }
        if IsSecureEventInputEnabled() { return "Secure input · automatic insertion paused" }
        if codex && self.route(to: Destination.current()) != .codexPaste { return "Focus changed · copied for ⌘V" }
        down.flags = .maskCommand
        up.flags = .maskCommand
        down.postToPid(pid)
        up.postToPid(pid)
        return "Paste sent · transcript on clipboard"
    }
}
