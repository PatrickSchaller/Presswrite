import AppKit
import AVFoundation
import ApplicationServices
import Carbon

@MainActor
final class PresswriteApp: NSObject, NSApplicationDelegate {
    private let shortcuts = HotKey()
    private let indicator = Indicator()
    private let transcriber = Transcriber()
    private let cleanupWorker = CleanupWorker()
    private let queue = DispatchQueue(label: "local.presswrite.inference", qos: .userInitiated)
    private let status = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
    private let menu = NSMenu()
    private let message = NSMenuItem()
    private let shortcutHint = NSMenuItem()
    private let keyboardShortcutItem = NSMenuItem()
    private let mouseShortcutItem = NSMenuItem()
    private let naturalItem = NSMenuItem()
    private let accessibilityItem = NSMenuItem()
    private let polishItem = NSMenuItem()
    private var releaseTime: TimeInterval?
    private var recorder: MicrophoneCapture?
    private var session: TranscriptionSession?
    private var recordLimit: DispatchWorkItem?
    private var destination: Destination?
    private var job: InferenceJob?
    private var askingForMic = false
    private var dictationBindings = DictationBindings.load()
    private var shortcutPicker: ShortcutPicker?
    private var gesture = DictationGesture()
    private var naturalCleanupEnabled: Bool { !UserDefaults.standard.bool(forKey: "disableNaturalCleanup") }
    private var enablePolish: Bool { UserDefaults.standard.bool(forKey: "polish") }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(editorActivated(_:)),
            name: NSWorkspace.didActivateApplicationNotification, object: nil)
        Destination.prepareEditor(NSWorkspace.shared.frontmostApplication)
        menu.autoenablesItems = false
        status.menu = menu
        icon("waveform", "Presswrite")
        message.isEnabled = false
        menu.addItem(message)
        configure(shortcutHint, nil)
        shortcutHint.isEnabled = false
        keyboardShortcutItem.title = "Keyboard Shortcut…"
        configure(keyboardShortcutItem, #selector(editKeyboardShortcut))
        mouseShortcutItem.title = "Mouse Shortcut…"
        configure(mouseShortcutItem, #selector(editMouseShortcut))
        menu.addItem(.separator())
        item("Work Vocabulary…", #selector(editVocabulary))
        configure(naturalItem, #selector(toggleNaturalCleanup))
        configure(polishItem, #selector(togglePolish))
        menu.delegate = self
        configure(accessibilityItem, #selector(accessibility))
        item("Microphone Access…", #selector(microphone))
        menu.addItem(.separator())
        item("About Presswrite…", #selector(about))
        item("Quit Presswrite", #selector(quit))
        shortcuts.pressed = { [weak self] source, time in self?.shortcutPressed(from: source, at: time) }
        shortcuts.released = { [weak self] source, time in self?.shortcutReleased(from: source, at: time) }
        shortcuts.cancelled = { [weak self] in self?.cancel() }
        shortcuts.keyboardHoldInterrupted = { [weak self] in
            guard let self, self.gesture.interruptHold(from: .keyboard) else { return }
            self.discardShortcutTake()
        }
        if !shortcuts.register(dictationBindings.keyboard), dictationBindings.keyboard.needsKeyMonitoring {
            _ = shortcuts.register(.standard)
        }
        if let mouse = dictationBindings.mouse { _ = shortcuts.register(mouse) }
        updateShortcutHint()
        if !shortcuts.active.isEmpty { prewarmSpeechModel() }
        if !UserDefaults.standard.bool(forKey: "introduced"), let active = shortcuts.active.first {
            let alert = NSAlert()
            alert.messageText = "Dictate with Presswrite"
            alert.informativeText = "Click where you want to write. Hold \(active.label) to talk and release to stop. Double-tap to keep recording, then tap again to stop. Escape discards a dictation.\n\nEnable your microphone to record. Grant Accessibility from the waveform menu to insert text automatically."
            alert.addButton(withTitle: "Enable Microphone")
            alert.addButton(withTitle: "Later")
            NSApp.activate(ignoringOtherApps: true)
            let result = alert.runModal()
            UserDefaults.standard.set(true, forKey: "introduced")
            if result == .alertFirstButtonReturn { microphone() }
        }
    }

    private func configure(_ item: NSMenuItem, _ action: Selector?) {
        item.target = self
        item.action = action
        menu.addItem(item)
    }
    @discardableResult private func item(_ title: String, _ action: Selector?) -> NSMenuItem {
        let entry = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        configure(entry, action)
        return entry
    }

    private func updateShortcutHint() {
        let active = shortcuts.active.map(\.label).joined(separator: " or ")
        shortcutHint.title = active.isEmpty ? "Choose a dictation shortcut" : "Hold \(active) to dictate"
        if dictationBindings.keyboard.trigger != shortcuts.keyboardBinding?.trigger {
            message.title = "\(dictationBindings.keyboard.label) is unavailable"
        } else if let mouse = dictationBindings.mouse, mouse.trigger != shortcuts.mouseBinding?.trigger {
            message.title = "\(mouse.label) is unavailable · check permissions"
        } else {
            message.title = "Ready"
        }
    }

    private func shortcutPressed(from source: DictationGesture.Source, at time: TimeInterval) {
        if let shortcutPicker {
            let active = source == .keyboard ? shortcuts.keyboardBinding : shortcuts.mouseBinding
            if let active { shortcutPicker.captureCurrent(active) }
            return
        }
        guard recorder != nil || job == nil else { return }
        applyGesture(gesture.press(from: source, at: time))
    }

    private func shortcutReleased(from source: DictationGesture.Source, at time: TimeInterval) {
        guard recorder != nil else { return }
        applyGesture(gesture.release(from: source, at: time))
    }

    private func applyGesture(_ action: DictationGesture.Action) {
        switch action {
        case .none: break
        case .start:
            begin()
            if recorder == nil { gesture.reset() }
        case .discard:
            discardShortcutTake()
        case .keepListening:
            message.title = "Listening · tap shortcut to stop"
            icon("mic.fill", "Presswrite · listening · tap shortcut to stop")
            indicator.show("Listening · tap to stop", meter: recorder?.level)
        case .finish:
            finish()
        }
    }

    private func discardShortcutTake() {
        discardTake()
        indicator.hide()
        updateShortcutHint()
        icon("waveform", "Presswrite")
    }

    @objc private func editKeyboardShortcut() { editShortcut(.keyboard) }
    @objc private func editMouseShortcut() { editShortcut(.mouse) }

    private func editShortcut(_ source: DictationGesture.Source) {
        guard job == nil, shortcutPicker == nil else { return }
        let picker = ShortcutPicker(source: source, current: source == .keyboard ? dictationBindings.keyboard : dictationBindings.mouse)
        shortcutPicker = picker
        defer { shortcutPicker = nil }
        guard let result = picker.run() else { return }
        guard case .binding(let chosen) = result else {
            shortcuts.clearMouse()
            dictationBindings.mouse = nil
            saveBindings()
            return
        }
        if chosen.needsKeyMonitoring, !CGPreflightListenEventAccess(), !requestInputMonitoring(for: chosen) { return }
        if chosen.usesMouse, !AXIsProcessTrusted() { accessibility(); return }
        var registered = shortcuts.register(chosen)
        if !registered, chosen.usesMouse, !CGPreflightListenEventAccess(), requestInputMonitoring(for: chosen) {
            registered = shortcuts.register(chosen)
        }
        guard registered else {
            let alert = NSAlert()
            alert.messageText = "\(chosen.label) is unavailable"
            alert.informativeText = chosen.needsKeyMonitoring || chosen.usesMouse
                ? "Check permissions in Privacy & Security, then reopen Presswrite and try again."
                : "Choose another key in Keyboard Shortcut. macOS may reserve this one or another app may be using it."
            alert.runModal()
            return
        }
        if source == .keyboard { dictationBindings.keyboard = chosen }
        else { dictationBindings.mouse = chosen }
        saveBindings()
        prewarmSpeechModel()
    }

    private func saveBindings() {
        dictationBindings.save()
        gesture.reset()
        updateShortcutHint()
    }

    private func requestInputMonitoring(for shortcut: DictationShortcut) -> Bool {
        let alert = NSAlert()
        alert.messageText = "Allow \(shortcut.label) for Dictation"
        alert.informativeText = "Enable Presswrite in Input Monitoring, reopen the app if macOS asks, then select \(shortcut.label) again."
        alert.addButton(withTitle: "Open Input Monitoring")
        alert.addButton(withTitle: "Cancel")
        guard alert.runModal() == .alertFirstButtonReturn else { return false }
        if CGRequestListenEventAccess() { return true }
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent") {
            NSWorkspace.shared.open(url)
        }
        return false
    }

    @objc private func about() {
        let bundle = Bundle.main
        let version = bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "Development"
        let alert = NSAlert()
        alert.messageText = "Presswrite \(version)"
        alert.informativeText = "Offline dictation for macOS. Speech recognition uses OpenAI Whisper via whisper.cpp. Optional local cleanup uses the OpenWhispr model via llama.cpp."
        alert.addButton(withTitle: "Done")
        alert.addButton(withTitle: "Open GitHub")
        alert.addButton(withTitle: "Third-Party Notices")
        NSApp.activate(ignoringOtherApps: true)
        switch alert.runModal() {
        case .alertSecondButtonReturn:
            if let url = URL(string: "https://github.com/PatrickSchaller/Presswrite") { NSWorkspace.shared.open(url) }
        case .alertThirdButtonReturn:
            if let notices = bundle.resourceURL?.appendingPathComponent("Notices") { NSWorkspace.shared.open(notices) }
        default: break
        }
    }

    private lazy var menuMark: NSImage = {
        let image = NSImage(size: NSSize(width: 18, height: 18), flipped: false) { bounds in
            guard let context = NSGraphicsContext.current?.cgContext else { return false }
            context.saveGState()
            context.setFillColor(CGColor(gray: 0, alpha: 1))
            context.addPath(BrandMark.path(in: bounds.insetBy(dx: 1.5, dy: 2.5)))
            context.fillPath()
            context.restoreGState()
            return true
        }
        image.isTemplate = true
        return image
    }()

    private func icon(_ symbol: String, _ description: String) {
        let image = symbol == "waveform" ? menuMark : NSImage(systemSymbolName: symbol, accessibilityDescription: description)
        status.button?.image = image
        status.button?.setAccessibilityLabel(description)
        status.button?.toolTip = description
    }
    private func notify(_ text: String) {
        message.title = text
        indicator.show(text, temporary: true)
        icon("waveform", "Presswrite · " + text)
    }
    private func prewarmSpeechModel() {
        queue.async { [transcriber] in
            // A load failure is retried and reported if the model is used.
            try? transcriber.prepare(bundledModel())
        }
    }
    @objc private func toggleNaturalCleanup() {
        UserDefaults.standard.set(naturalCleanupEnabled, forKey: "disableNaturalCleanup")
        UserDefaults.standard.set(false, forKey: "polish")
    }
    @objc private func togglePolish() { UserDefaults.standard.set(!enablePolish, forKey: "polish") }
    @objc private func editVocabulary() {
        let alert = NSAlert()
        alert.messageText = "Work vocabulary"
        alert.informativeText = "Separate terms with commas. Use “heard -> correct” to fix a recurring misspelling. Only the correct spelling is sent to the local recognizer as a hint."
        let entry = NSTextField(string: WorkVocabulary.current)
        entry.frame.size = NSSize(width: 440, height: 24)
        alert.accessoryView = entry
        alert.window.initialFirstResponder = entry
        alert.addButton(withTitle: "Save")
        alert.addButton(withTitle: "Cancel")
        NSApp.activate(ignoringOtherApps: true)
        if alert.runModal() == .alertFirstButtonReturn { WorkVocabulary.current = entry.stringValue }
    }

    @objc private func accessibility() {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        if AXIsProcessTrustedWithOptions([key: true] as CFDictionary) {
            notify("Accessibility access enabled")
        } else if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(url)
        }
    }
    @objc private func microphone() {
        switch AVCaptureDevice.authorizationStatus(for: .audio) {
        case .authorized: notify(microphoneReadyMessage)
        case .notDetermined:
            guard !askingForMic else { return }
            askingForMic = true
            AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
                DispatchQueue.main.async {
                    guard let self else { return }
                    self.askingForMic = false
                    self.notify(granted ? self.microphoneReadyMessage : "Enable Microphone in System Settings")
                }
            }
        default:
            notify("Enable Microphone in System Settings")
            if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") {
                NSWorkspace.shared.open(url)
            }
        }
    }

    private var microphoneReadyMessage: String {
        shortcuts.active.first.map { "Microphone ready · hold \($0.label)" } ?? "Microphone ready · choose a dictation shortcut"
    }

    @objc private func editorActivated(_ notification: Notification) {
        Destination.prepareEditor(notification.userInfo?[NSWorkspace.applicationUserInfoKey] as? NSRunningApplication)
    }

    private func begin() {
        guard job == nil, recorder == nil else { return }
        guard AVCaptureDevice.authorizationStatus(for: .audio) == .authorized else { microphone(); return }
        let id = InferenceJob()
        do {
            let take = TranscriptionSession(transcriber: transcriber, queue: queue,
                                            model: try bundledModel(),
                                            vocabulary: WorkVocabulary.current, job: id)
            let capture = MicrophoneCapture()
            destination = Destination.current()
            try capture.start(samples: { take.append($0) }) { [weak self] in
                DispatchQueue.main.async { [weak self] in
                    guard let self, self.job === id, self.recorder != nil else { return }
                    self.cancel()
                    self.notify("Recording interrupted · try again")
                }
            }
            recorder = capture
            session = take
            job = id
            prewarmSpeechModel()
            if naturalCleanupEnabled && !(enablePolish && Cleanup.modelAvailable) { cleanupWorker.warm() }
            let limit = DispatchWorkItem { [weak self] in
                guard let self, self.job === id else { return }
                self.finish()
            }
            recordLimit = limit
            DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(TranscriptionSession.maxDuration), execute: limit)
            shortcuts.listenForCancel(true)
            message.title = "Listening"
            icon("mic.fill", "Presswrite · listening")
            indicator.show("Listening", meter: capture.level)
        } catch {
            id.cancel()
            destination = nil
            notify(error.localizedDescription)
        }
    }

    private func finish() {
        guard let capture = recorder, let take = session, let id = job else { return }
        let stoppedAt = ProcessInfo.processInfo.systemUptime
        gesture.reset()
        releaseTime = stoppedAt
        recorder = nil
        recordLimit?.cancel()
        recordLimit = nil
        capture.stop()
        let polish = enablePolish && Cleanup.modelAvailable
        let natural = naturalCleanupEnabled && !polish
        message.title = "Transcribing"
        icon("ellipsis", "Presswrite · transcribing")
        indicator.show("Transcribing")
        take.finish(onRelease: stoppedAt) { [weak self] result in
            DispatchQueue.main.async { [weak self] in
                guard let self, self.job === id else { return }
                switch result {
                case .failure(let error): self.reset(); self.notify(error.localizedDescription)
                case .success(let transcript):
                    let light = Cleanup.light(transcript.corrected)
                    if natural && NaturalCleanup.needsModel(light) {
                        self.indicator.show("Cleaning up")
                        self.message.title = "Cleaning up"
                        let worker = self.cleanupWorker
                        self.queue.async { [weak self] in
                            let text = NaturalCleanup.polish(light, job: id, worker: worker)
                            DispatchQueue.main.async { [weak self] in self?.deliver(text, id: id) }
                        }
                    } else if polish && !transcript.text.isEmpty {
                        self.indicator.show("Cleaning up")
                        Task { @MainActor in
                            let result = await Cleanup.polished(transcript.corrected)
                            self.deliver(result.text, id: id, fallback: !result.usedModel)
                        }
                    } else { self.deliver(light, id: id) }
                }
            }
        }
    }
    private func deliver(_ text: String, id: InferenceJob, fallback: Bool = false) {
        guard job === id else { return }
        let target = destination
        let released = releaseTime
        guard !text.isEmpty else { reset(); notify("No speech heard"); return }
        Task { @MainActor in
            guard job === id else { return }
            shortcuts.listenForCancel(false)
            let result: String
            if let target { result = await target.insert(text, cancelled: { id.isCancelled }) }
            else if IsSecureEventInputEnabled() { result = "Secure input · automatic insertion paused" }
            else { result = Destination.copyForPaste(text, reason: "No destination field") }
            guard job === id else { return }
            reset()
            notify(fallback ? result + " · light cleanup" : result)
            if let released {
                message.title += String(format: " (%.1f s after stop)", ProcessInfo.processInfo.systemUptime - released)
            }
        }
    }
    private func reset() {
        job = nil
        session = nil
        recordLimit?.cancel()
        recordLimit = nil
        releaseTime = nil
        destination = nil
        shortcuts.listenForCancel(false)
    }
    private func discardTake() {
        job?.cancel()
        recorder?.stop()
        recorder = nil
        reset()
    }

    private func cancel() {
        gesture.reset()
        guard job != nil else { return }
        discardTake()
        notify("Cancelled")
    }
    @objc private func quit() { NSApp.terminate(nil) }
    func applicationWillTerminate(_ notification: Notification) {
        cancel()
        cleanupWorker.shutdown()
    }
}

extension PresswriteApp: NSMenuDelegate {
    func menuNeedsUpdate(_ menu: NSMenu) {
        keyboardShortcutItem.isEnabled = job == nil
        mouseShortcutItem.isEnabled = job == nil
        accessibilityItem.title = AXIsProcessTrusted() ? "Accessibility Access Enabled" : "Enable Accessibility for Auto-Insert…"
        naturalItem.title = "Natural Speech Cleanup (Local)"
        naturalItem.state = naturalCleanupEnabled && !(enablePolish && Cleanup.modelAvailable) ? .on : .off
        polishItem.title = Cleanup.modelAvailable ? "Apple Intelligence Cleanup" : "Apple Intelligence Cleanup (unavailable)"
        polishItem.state = enablePolish && Cleanup.modelAvailable ? .on : .off
        polishItem.isEnabled = Cleanup.modelAvailable
    }
}
