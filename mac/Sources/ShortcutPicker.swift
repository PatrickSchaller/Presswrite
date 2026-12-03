import AppKit
import Carbon

@MainActor
final class ShortcutPicker: NSObject {
    enum Result { case binding(DictationShortcut), disableMouse }

    private let alert = NSAlert()
    private let value = NSTextField(labelWithString: "")
    private let record = NSButton()
    private let save: NSButton
    private let source: DictationGesture.Source
    private let current: DictationShortcut?
    private var selection: DictationShortcut?
    private var recording = false
    private var recordedKey: UInt16?
    private var pressedModifier: DictationShortcut?

    init(source: DictationGesture.Source, current: DictationShortcut?) {
        self.source = source
        self.current = current
        save = alert.addButton(withTitle: "Save")
        super.init()
        alert.messageText = source == .keyboard ? "Keyboard Shortcut" : "Mouse Shortcut"
        alert.informativeText = source == .keyboard
            ? "Press a key or key combination. For a modifier by itself, press and release it."
            : "Click a mouse button over this window. For a left or right click, hold Command, Control, Option, or Shift while clicking."
        alert.addButton(withTitle: "Cancel")
        if source == .keyboard { alert.addButton(withTitle: "Use Default") }
        else if current != nil { alert.addButton(withTitle: "Disable Mouse Shortcut") }
        record.bezelStyle = .rounded
        record.target = self
        record.action = #selector(toggleRecording)
        value.font = .monospacedSystemFont(ofSize: NSFont.systemFontSize, weight: .medium)
        let buttons = NSStackView(views: [record])
        if source == .keyboard {
            buttons.addArrangedSubview(NSButton(title: "Use Fn / Globe", target: self, action: #selector(selectFn)))
            buttons.addArrangedSubview(NSButton(title: "Use Caps Lock", target: self, action: #selector(selectCapsLock)))
        }
        buttons.orientation = .horizontal
        let controls = NSStackView(views: [value, buttons])
        controls.orientation = .vertical
        controls.alignment = .leading
        controls.spacing = 8
        controls.setFrameSize(NSSize(width: 400, height: 55))
        alert.accessoryView = controls
        refresh()
    }

    func run() -> Result? {
        let mask: NSEvent.EventTypeMask = source == .keyboard
            ? [.keyDown, .keyUp, .flagsChanged]
            : [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]
        let monitor = NSEvent.addLocalMonitorForEvents(matching: mask) { [weak self] event in
            guard let self else { return event }
            return self.handle(event)
        }
        defer { if let monitor { NSEvent.removeMonitor(monitor) } }
        NSApp.activate(ignoringOtherApps: true)
        switch alert.runModal() {
        case .alertFirstButtonReturn: return selection.map(Result.binding)
        case .alertThirdButtonReturn: return source == .keyboard ? .binding(.standard) : .disableMouse
        default: return nil
        }
    }

    // A global shortcut can be consumed before it reaches the local monitor.
    func captureCurrent(_ shortcut: DictationShortcut) {
        guard recording, alert.window.isKeyWindow, shortcut.usesMouse == (source == .mouse) else { return }
        select(shortcut)
    }

    private func handle(_ event: NSEvent) -> NSEvent? {
        guard event.window === alert.window else { return event }
        if source == .mouse {
            guard recording else { return event }
            if event.type == .keyDown {
                if event.keyCode == kVK_Escape { toggleRecording(); return nil }
                return event
            }
            let modifiers = DictationShortcut.carbonModifiers(event.modifierFlags)
            guard let shortcut = DictationShortcut(mouseButton: event.buttonNumber, modifiers: modifiers) else { return event }
            select(shortcut)
            return nil
        }
        if event.type == .flagsChanged {
            if recording, let shortcut = DictationShortcut(event: event) {
                if shortcut.isCapsLock { select(shortcut) }
                else if ModifierShortcutMonitor.isDown(UInt32(event.keyCode), flags: UInt64(event.modifierFlags.rawValue)) {
                    if pressedModifier == nil { pressedModifier = shortcut }
                } else if pressedModifier == shortcut { select(shortcut) }
            }
            return event
        }
        if recordedKey == event.keyCode {
            if event.type == .keyUp { recordedKey = nil; return nil }
            if event.isARepeat { return nil }
            recordedKey = nil
        }
        guard recording, event.type == .keyDown else { return event }
        guard !event.isARepeat else { return nil }
        if event.keyCode == kVK_Escape {
            recording = false
            refresh()
        } else if let shortcut = DictationShortcut(event: event) {
            select(shortcut)
        }
        recordedKey = event.keyCode
        return nil
    }

    @objc private func toggleRecording() {
        recording.toggle()
        pressedModifier = nil
        refresh()
    }

    @objc private func selectCapsLock() { select(.capsLock) }
    @objc private func selectFn() { select(.fn) }

    private func select(_ shortcut: DictationShortcut) {
        selection = shortcut
        recording = false
        pressedModifier = nil
        refresh()
    }

    private func refresh() {
        record.title = recording ? "Cancel Recording" : "Record Shortcut"
        value.stringValue = recording
            ? (source == .keyboard ? "Press your key or combination…" : "Click your mouse button here…")
            : (selection ?? current)?.label ?? "None"
        save.isEnabled = selection != nil && !recording
    }
}
