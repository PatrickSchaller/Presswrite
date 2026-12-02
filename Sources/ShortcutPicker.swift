import AppKit
import Carbon

@MainActor
final class ShortcutPicker: NSObject {
    private let alert = NSAlert()
    private let value = NSTextField(labelWithString: "")
    private let record = NSButton()
    private let capsLock = NSButton()
    private let save: NSButton
    private let current: DictationShortcut
    private var selection: DictationShortcut?
    private var recording = false
    private var recordedKey: UInt16?

    init(current: DictationShortcut) {
        self.current = current
        save = alert.addButton(withTitle: "Save")
        super.init()
        alert.messageText = "Dictation Shortcut"
        alert.informativeText = "Choose a key or a middle or side mouse button. Hold to talk, or double-tap to keep recording and tap once to stop. A selected mouse button is reserved for dictation."
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Use Default")
        record.bezelStyle = .rounded
        record.target = self
        record.action = #selector(toggleRecording)
        capsLock.title = "Use Caps Lock"
        capsLock.bezelStyle = .rounded
        capsLock.target = self
        capsLock.action = #selector(selectCapsLock)
        value.font = .monospacedSystemFont(ofSize: NSFont.systemFontSize, weight: .medium)
        let buttons = NSStackView(views: [record, capsLock])
        buttons.orientation = .horizontal
        let controls = NSStackView(views: [value, buttons])
        controls.orientation = .vertical
        controls.alignment = .leading
        controls.spacing = 8
        controls.setFrameSize(NSSize(width: 400, height: 55))
        alert.accessoryView = controls
        refresh()
    }

    func run() -> DictationShortcut? {
        let monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp, .flagsChanged, .otherMouseDown]) { [weak self] event in
            guard let self else { return event }
            return self.handle(event)
        }
        defer { if let monitor { NSEvent.removeMonitor(monitor) } }
        NSApp.activate(ignoringOtherApps: true)
        switch alert.runModal() {
        case .alertFirstButtonReturn: return selection
        case .alertThirdButtonReturn: return .standard
        default: return nil
        }
    }

    // A global shortcut can be consumed before it reaches the local monitor.
    func captureCurrent(_ shortcut: DictationShortcut) {
        guard recording, alert.window.isKeyWindow else { return }
        select(shortcut)
    }

    private func handle(_ event: NSEvent) -> NSEvent? {
        guard event.window === alert.window else { return event }
        if event.type == .otherMouseDown {
            guard recording, let shortcut = DictationShortcut(mouseButton: event.buttonNumber) else { return event }
            select(shortcut)
            return nil
        }
        if event.type == .flagsChanged {
            if recording, let shortcut = DictationShortcut(event: event) { select(shortcut) }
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
        refresh()
    }

    @objc private func selectCapsLock() { select(.capsLock) }

    private func select(_ shortcut: DictationShortcut) {
        selection = shortcut
        recording = false
        refresh()
    }

    private func refresh() {
        record.title = recording ? "Cancel Recording" : "Record Shortcut"
        value.stringValue = recording ? "Press a key or click a middle or side button…" : (selection ?? current).label
        save.isEnabled = selection != nil && !recording
    }
}
