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
    private let shortcutItem = NSMenuItem()
    private let copyItem = NSMenuItem()
    private let copyRawItem = NSMenuItem()
    private let naturalItem = NSMenuItem()
    private let modelItem = NSMenuItem()
    private let accessibilityItem = NSMenuItem()
    private let polishItem = NSMenuItem()
    private var releaseTime: TimeInterval?
    private var recorder: MicrophoneCapture?
    private var session: TranscriptionSession?
    private var recordLimit: DispatchWorkItem?
    private var destination: Destination?
    private var job: InferenceJob?
    private var lastText = ""
    private var lastRaw = ""
    private var askingForMic = false
    private var dictationShortcut = DictationShortcut.load()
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
        shortcutItem.title = "Dictation Shortcut…"
        configure(shortcutItem, #selector(editShortcut))
        menu.addItem(.separator())
        copyItem.title = "Copy Last Dictation"
        configure(copyItem, #selector(copyLast))
        copyItem.isEnabled = false
        copyRawItem.title = "Copy Last Raw Transcript"
        configure(copyRawItem, #selector(copyRaw))
        copyRawItem.isEnabled = false
        configure(modelItem, #selector(toggleModel))
        item("Work Vocabulary…", #selector(editVocabulary))
        configure(naturalItem, #selector(toggleNaturalCleanup))
        configure(polishItem, #selector(togglePolish))
        menu.delegate = self
        configure(accessibilityItem, #selector(accessibility))
        item("Microphone Access…", #selector(microphone))
        menu.addItem(.separator())
        item("Quit Presswrite", #selector(quit))
        shortcuts.pressed = { [weak self] time in self?.shortcutPressed(at: time) }
        shortcuts.released = { [weak self] time in self?.shortcutReleased(at: time) }
        shortcuts.cancelled = { [weak self] in self?.cancel() }
        if !shortcuts.register(dictationShortcut), dictationShortcut.isCapsLock || dictationShortcut.usesMouse {
            _ = shortcuts.register(.standard)
        }
        updateShortcutHint()
        if shortcuts.active != nil { prewarmSpeechModel() }
        if !UserDefaults.standard.bool(forKey: "introduced"), let active = shortcuts.active {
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
        shortcutHint.title = shortcuts.active.map { "Hold \($0.label) to dictate" }
            ?? "\(dictationShortcut.label) is unavailable"
        if dictationShortcut.trigger != shortcuts.active?.trigger, dictationShortcut.isCapsLock || dictationShortcut.usesMouse {
            message.title = "\(dictationShortcut.label) is unavailable · check permissions"
        } else {
            message.title = shortcuts.active == nil ? "Choose a dictation shortcut" : "Ready"
        }
    }

    private func shortcutPressed(at time: TimeInterval) {
        if let shortcutPicker {
            if let active = shortcuts.active { shortcutPicker.captureCurrent(active) }
            return
        }
        guard recorder != nil || job == nil else { return }
        applyGesture(gesture.press(at: time))
    }

    private func shortcutReleased(at time: TimeInterval) {
        guard recorder != nil else { return }
        applyGesture(gesture.release(at: time))
    }

    private func applyGesture(_ action: DictationGesture.Action) {
        switch action {
        case .none: break
        case .start:
            begin()
            if recorder == nil { gesture.reset() }
        case .discard:
            discardTake()
            indicator.hide()
            updateShortcutHint()
            icon("waveform", "Presswrite")
        case .keepListening:
            message.title = "Listening · tap shortcut to stop"
            icon("mic.fill", "Presswrite · listening · tap shortcut to stop")
            indicator.show("Listening · tap to stop", meter: recorder?.level)
        case .finish:
            finish()
        }
    }

    @objc private func editShortcut() {
        guard job == nil, shortcutPicker == nil else { return }
        let picker = ShortcutPicker(current: dictationShortcut)
        shortcutPicker = picker
        defer { shortcutPicker = nil }
        guard let chosen = picker.run() else { return }
        if chosen.isCapsLock, !CapsLockMonitor.isAuthorized, !requestInputMonitoring(for: chosen) { return }
        if chosen.usesMouse, !AXIsProcessTrusted() { accessibility(); return }
        var registered = shortcuts.register(chosen)
        if !registered, chosen.usesMouse, !CGPreflightListenEventAccess(), requestInputMonitoring(for: chosen) {
            registered = shortcuts.register(chosen)
        }
        guard registered else {
            let alert = NSAlert()
            alert.messageText = "\(chosen.label) is unavailable"
            alert.informativeText = chosen.isCapsLock || chosen.usesMouse
                ? "Check permissions in Privacy & Security, then reopen Presswrite and try again."
                : "Choose another combination in Dictation Shortcut. macOS may reserve this one or another app may be using it."
            alert.runModal()
            return
        }
        dictationShortcut = chosen
        chosen.save()
        updateShortcutHint()
        prewarmSpeechModel()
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
    private var speechModel: SpeechModel {
        UserDefaults.standard.bool(forKey: "largerModel") ? .small : .base
    }
    @objc private func toggleModel() {
        UserDefaults.standard.set(speechModel == .base, forKey: "largerModel")
        if job == nil { prewarmSpeechModel() }
    }

    private func prewarmSpeechModel() {
        let model = speechModel
        queue.async { [transcriber] in
            // A load failure is retried and reported if the model is used.
            try? transcriber.prepare(bundledModel(model))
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

    @objc private func copyLast() { copy(lastText) }
    @objc private func copyRaw() { copy(lastRaw) }

    private func copy(_ text: String) {
        guard !text.isEmpty else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        notify("Copied")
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
        shortcuts.active.map { "Microphone ready · hold \($0.label)" } ?? "Microphone ready · choose a dictation shortcut"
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
                                            model: try bundledModel(speechModel),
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
                    let raw = transcript.text
                    let light = Cleanup.light(transcript.corrected)
                    if natural && NaturalCleanup.needsModel(light) {
                        self.indicator.show("Cleaning up")
                        self.message.title = "Cleaning up"
                        let worker = self.cleanupWorker
                        self.queue.async { [weak self] in
                            let text = NaturalCleanup.polish(light, job: id, worker: worker)
                            DispatchQueue.main.async { [weak self] in self?.deliver(text, raw: raw, id: id) }
                        }
                    } else if polish && !raw.isEmpty {
                        self.indicator.show("Cleaning up")
                        Task { @MainActor in
                            let result = await Cleanup.polished(transcript.corrected)
                            self.deliver(result.text, raw: raw, id: id, fallback: !result.usedModel)
                        }
                    } else { self.deliver(light, raw: raw, id: id) }
                }
            }
        }
    }
    private func deliver(_ text: String, raw: String, id: InferenceJob, fallback: Bool = false) {
        guard job === id else { return }
        let target = destination
        let released = releaseTime
        reset()
        guard !text.isEmpty else { notify("No speech heard"); return }
        lastText = text
        lastRaw = raw
        copyItem.isEnabled = true
        copyRawItem.isEnabled = !raw.isEmpty
        let result: String
        if let target { result = target.insert(text) }
        else if IsSecureEventInputEnabled() { result = "Secure input · automatic insertion paused" }
        else { result = Destination.copyForPaste(text, reason: "No destination field") }
        notify(fallback ? result + " · light cleanup" : result)
        if let released {
            message.title += String(format: " (%.1f s after stop)", ProcessInfo.processInfo.systemUptime - released)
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
        shortcutItem.isEnabled = job == nil
        accessibilityItem.title = AXIsProcessTrusted() ? "Accessibility Access Enabled" : "Enable Accessibility for Auto-Insert…"
        modelItem.title = "Use Larger Speech Model"
        modelItem.state = speechModel == .small ? .on : .off
        naturalItem.title = "Natural Speech Cleanup (Local)"
        naturalItem.state = naturalCleanupEnabled && !(enablePolish && Cleanup.modelAvailable) ? .on : .off
        polishItem.title = Cleanup.modelAvailable ? "Apple Intelligence Cleanup" : "Apple Intelligence Cleanup (unavailable)"
        polishItem.state = enablePolish && Cleanup.modelAvailable ? .on : .off
        polishItem.isEnabled = Cleanup.modelAvailable
    }
}
