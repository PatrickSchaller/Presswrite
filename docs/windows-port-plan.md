# Porting Presswrite to Windows

> The Windows app now exists as a Rust port in [`windows/`](../windows/README.md). The plan below is the original .NET outline, kept for reference. Where they differ, follow `windows/README.md`.

Start with a Windows 11 tray app that records a phrase and returns an offline transcript. Then add hold and double-tap gestures, automatic insertion, and the waveform. Keep the macOS app in `Sources/` and put the Windows host in `windows/`. Use the Swift files and their tests as the behavior reference for the port.

## 1. Prove the speech model works on your PC

Install Git, CMake, the .NET 10 SDK, and Visual Studio or Visual Studio Build Tools with **Desktop development with C++**. Run the following from PowerShell in the repository root. The commands put the external source and model in the ignored `.build` folder. [Install .NET on Windows](https://learn.microsoft.com/en-us/dotnet/core/install/windows) · [whisper.cpp v1.8.3](https://github.com/ggml-org/whisper.cpp/tree/v1.8.3)

```powershell
New-Item -ItemType Directory -Force .build\models | Out-Null
git clone --depth 1 --branch v1.8.3 https://github.com/ggml-org/whisper.cpp.git .build/whisper.cpp
cmake -S .build/whisper.cpp -B .build/whisper-win -DWHISPER_BUILD_EXAMPLES=ON -DGGML_NATIVE=OFF
cmake --build .build/whisper-win --config Release --target whisper-cli

$model = Join-Path (Get-Location) '.build\models\ggml-base.en-q5_1.bin'
Invoke-WebRequest 'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en-q5_1.bin?download=true' -OutFile $model
$expected = '4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f'
if ((Get-FileHash $model -Algorithm SHA256).Hash -ne $expected) { throw 'Whisper model checksum mismatch' }

$whisper = Get-ChildItem .build/whisper-win -Recurse -Filter whisper-cli.exe | Select-Object -First 1
if (-not $whisper) { throw 'whisper-cli.exe was not built' }
& $whisper.FullName -m $model -f .build/whisper.cpp/samples/jfk.wav -l en -nt
```

Expect English text beginning with “And so my fellow Americans.” Try a short 16 kHz mono PCM WAV with words you dictate for work. `scripts/voice-bench/start.sh` pins the larger `small.en` model and its checksum when you are ready to compare speed and accuracy.

## 2. Build the tray app

Create a .NET 10 WinForms project and use `NotifyIcon` and an `ApplicationContext` for the tray menu and application lifetime. A recording window can stay off the taskbar and use `WS_EX_NOACTIVATE` so it leaves the editor’s cursor focused. [WinForms NotifyIcon](https://learn.microsoft.com/en-us/dotnet/api/system.windows.forms.notifyicon?view=net-10.0) · [Extended window styles](https://learn.microsoft.com/en-us/windows/win32/winmsg/extended-window-styles)

```powershell
dotnet new winforms -n Presswrite.Windows -o windows/Presswrite.Windows -f net10.0
dotnet add windows/Presswrite.Windows/Presswrite.Windows.csproj package NAudio
```

| Work to port | Windows implementation | macOS reference |
| --- | --- | --- |
| Capture and waveform | Capture the default microphone with WASAPI through NAudio. Convert the device format to 16 kHz mono for inference, and derive a smoothed RMS level from the same samples. Update the waveform on the UI thread at about 30 Hz. Show a static cyan mark during transcription, cleanup, and delivery. | [`MicrophoneCapture.swift`](../mac/Sources/MicrophoneCapture.swift), [`AudioLevel.swift`](../mac/Sources/AudioLevel.swift), [`Indicator.swift`](../mac/Sources/Indicator.swift) |
| Trigger and gestures | Start with a keyboard chord. Read down and up edges with Raw Input, ignore repeats, and feed a monotonic clock into the gesture state machine. Use low-level keyboard and mouse hooks only if you need to suppress the configured Caps Lock or middle/side button’s original action. Queue work out of the hook callback. | [`DictationGesture.swift`](../mac/Sources/DictationGesture.swift), [`DictationGestureChecks.swift`](../mac/Tests/DictationGestureChecks.swift), [`HotKey.swift`](../mac/Sources/HotKey.swift) |
| Streaming recognition | Use `whisper-cli.exe` to validate WAV input first. Then load whisper.cpp through a small native C ABI wrapper or a persistent local helper so the model stays warm. Keep the silence check and vocabulary hints. Port pause-aware segmentation after the full-recording path works. | [`Transcription.swift`](../mac/Sources/Transcription.swift), [`PauseSegmenter.swift`](../mac/Sources/PauseSegmenter.swift), [`WorkVocabulary.swift`](../mac/Sources/WorkVocabulary.swift) |
| Cleanup | Port the deterministic corrections and tests first. Add the optional local editor by building `mac/Sources/CleanupHelper.cpp` with the pinned Windows llama.cpp release and keeping its anonymous-pipe protocol. Apple Intelligence is a macOS integration. | [`Cleanup.swift`](../mac/Sources/Cleanup.swift), [`NaturalCleanup.swift`](../mac/Sources/NaturalCleanup.swift), [`CleanupWorker.swift`](../mac/Sources/CleanupWorker.swift), [`CleanupChecks.swift`](../mac/Tests/CleanupChecks.swift) |
| Text insertion | Start with **Copy Last Dictation**. For automatic insertion, snapshot the foreground window and focused control on press, check them again before delivery, write Unicode text on the STA thread, and send Ctrl+V. If focus changed, the target is a password field, or input is blocked across privilege levels, offer a copy fallback. | [`Insertion.swift`](../mac/Sources/Insertion.swift), [`InsertionChecks.swift`](../mac/Tests/InsertionChecks.swift) |

[NAudio microphone capture](https://github.com/naudio/NAudio/tree/main/src/NAudio.Wasapi) · [Raw Input](https://learn.microsoft.com/en-us/windows/win32/inputdev/about-raw-input) · [Keyboard hook](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelkeyboardproc) · [Mouse hook](https://learn.microsoft.com/en-us/windows/win32/winmsg/lowlevelmouseproc) · [GetGUIThreadInfo](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getguithreadinfo) · [SendInput and UIPI](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-sendinput)

Keep recognized text and work audio on the device. Use synthetic or non-confidential files while prototyping with the CLI. Once the persistent worker is in place, pass live audio in memory or over local pipes. Keep the copy fallback and avoid overwriting clipboard changes made by another app during paste. If you restore the clipboard, recheck `GetClipboardSequenceNumber` first. [Clipboard sequence number](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclipboardsequencenumber)

For the cleanup helper, set its Windows stdin and stdout to binary mode using `_setmode` and `_O_BINARY` before the first pipe operation. Preserve the `R` ready byte, the four-byte little-endian length prefix, and the UTF-8 payload. Launch the helper with redirected standard streams and keep logs off stdout. [Microsoft C runtime `_setmode`](https://learn.microsoft.com/en-us/cpp/c-runtime-library/reference/setmode)

## 3. Test, then publish

1. Test hold and release, spaced single taps that insert nothing, double-tap and tap-to-stop, and Escape while recording or transcribing. Run the same checks with Caps Lock and the selected mouse button if you implement them.
2. Compare your own dictation in Notepad, a browser text field, and Codex. Include `TraceGains`, a restated weekday, a quiet phrase, and a long pause. Confirm changing focus copies the result without pasting into the new window.
3. Compare the smaller and larger models using the same audio and measure from release or tap-to-stop to usable text. Check that the overlay never steals focus and reacts only to microphone audio while listening.
4. Publish a self-contained folder for your CPU architecture and test it with the runtime, model files, and notices together. Start with `win-x64` on Intel or AMD and use `win-arm64` on an Arm dev machine once the matching native inference build is ready. [Microsoft’s Windows packaging guide](https://learn.microsoft.com/windows/apps/package-and-deploy/publish-first-app)

```powershell
dotnet publish windows/Presswrite.Windows -c Release -r win-x64 --self-contained true -o .build/presswrite-win-x64
```

The commands above are the starting point for a Windows port. This repository currently builds Presswrite for macOS.
