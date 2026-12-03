# Presswrite for Windows

Hold a shortcut, talk, and let go. Presswrite types what you said wherever your cursor is. Speech recognition runs on your PC with [whisper.cpp](https://github.com/ggml-org/whisper.cpp), on the graphics card through Vulkan. Nothing is sent anywhere.

This is a Rust port of the macOS app in `../Sources`. Gestures, pause-aware sections, vocabulary hints and fixes, and light cleanup all behave like they do on the Mac.

## Build

Install these once, then open a **new** terminal so it sees the updated `PATH` and `VULKAN_SDK`:

| Tool | Why | Install |
| --- | --- | --- |
| Visual Studio 2022 or 2026, or its Build Tools, with **Desktop development with C++** | The C++ compiler for whisper.cpp, and the linker for Rust | Visual Studio Installer |
| Rust | Builds the app | `winget install Rustlang.Rustup` |
| CMake | Builds whisper.cpp | `winget install Kitware.CMake` |
| LLVM | `bindgen` reads whisper.cpp's C header with libclang | `winget install LLVM.LLVM` |
| Vulkan SDK | Compiles the GPU shaders. Your graphics driver already provides the Vulkan runtime. | `winget install KhronosGroup.VulkanSDK` |

Then, from this `windows` folder:

```powershell
.\scripts\build.ps1
```

The script checks for the tools above and lists anything missing. It then runs `cargo build --release --features vulkan` and downloads the speech model (874 MB, SHA-256 checked) into `target\release\models`. The first build compiles whisper.cpp and its shaders, so it takes a few minutes. Later builds take seconds.

If PowerShell says running scripts is disabled, use `powershell -ExecutionPolicy Bypass -File .\scripts\build.ps1`.

To do it by hand instead:

```powershell
cargo build --release --features vulkan
.\scripts\get-model.ps1
```

Other builds:

- `.\scripts\build.ps1 -Cpu` builds without GPU support and doesn't need the Vulkan SDK.
- On an NVIDIA card, `cargo build --release --features cuda` with the [CUDA Toolkit](https://developer.nvidia.com/cuda-downloads) installed may be faster than Vulkan. That build hasn't been tried yet.

## Run

Start `target\release\presswrite.exe`. A tray icon appears, and once the model loads you'll see **Presswrite is ready · hold Ctrl+Shift+Space to talk**.

| Do this | What happens |
| --- | --- |
| Hold **Ctrl+Shift+Space**, talk, let go | The text goes in at your cursor |
| Tap the shortcut quickly | Nothing. A tap is discarded. |
| Double-tap the shortcut | Hands-free: keeps listening until you tap again |
| Press **Escape** while listening or transcribing | Cancels |

A dictation can run for up to 3 minutes. While you talk, Presswrite cuts the audio at natural pauses and transcribes each section in the background. Text arrives soon after you let go, even after a long dictation.

The tray icon is cyan when ready, red while listening, amber while transcribing or loading, and grey if the model couldn't load. Right-click it for:

- **Copy Last Dictation**
- **Open Settings…** opens `%APPDATA%\Presswrite\config.toml` in Notepad.
- **Reload Settings** applies your changes without restarting.
- **Open Models Folder**
- **Quit Presswrite**

To start Presswrite when you sign in, press Win+R, type `shell:startup`, and put a shortcut to `presswrite.exe` in that folder.

If you move `presswrite.exe`, take the `models` folder next to it along too.

## Settings

`%APPDATA%\Presswrite\config.toml` is created on first run. Its comments explain each setting:

| Setting | Default | Notes |
| --- | --- | --- |
| `shortcut` | `"Ctrl+Shift+Space"` | Also accepts keys like `"F13"`, `"CapsLock"`, `"RightCtrl"` and `"RightAlt"`. Those keys then only do dictation. |
| `model` | `"ggml-large-v3-turbo-q8_0.bin"` | A file name in `models`, or a full path |
| `use_gpu` | `true` | Set `false` to force the CPU |
| `beam_size` | `5` | `1` is fastest. Higher values can fix a word or two. |
| `vocabulary` | your work terms | Plain terms help spelling. `heard -> correct` fixes a recurring mistake. |
| `restore_clipboard` | `true` | Puts your previous clipboard text back after pasting |
| `trailing_space` | `true` | Adds a space so the next dictation doesn't run into this one |

Other models: `.\scripts\get-model.ps1 small.en-q8_0` (264 MB, good on CPU only), `medium.en-q8_0`, or `large-v3-turbo` (unquantized, 1.6 GB). Set `model` to the file name and reload.

## How text gets in

Presswrite puts the text on the clipboard and sends Ctrl+V to the window that was focused when you pressed the shortcut. Dictated text is kept out of clipboard history (Win+V) and cloud clipboard. Your previous clipboard text comes back 0.45 s later, unless something else changed the clipboard in the meantime.

Sometimes the text is copied instead of pasted. The overlay tells you which case you hit:

- **Focus changed**: you switched windows while it was transcribing.
- **That app runs as administrator**: Windows doesn't let a normal app type into an elevated one. Press Ctrl+V yourself, or run Presswrite as administrator too.
- **Password field · nothing inserted**: Presswrite won't put dictation into a password box.

## Test recognition without the app

`presswrite-transcribe` runs the same pipeline on a WAV file and reports timings. Use it to compare models, beam sizes, or GPU against CPU:

```powershell
.\target\release\presswrite-transcribe.exe sample.wav
.\target\release\presswrite-transcribe.exe sample.wav --cpu --beam 1
.\target\release\presswrite-transcribe.exe sample.wav --realtime   # feeds audio at speaking pace, like the app
```

It prints the text, then a line like `11.0 s of audio · 1/1 sections ready on release · 0.42 s from release to text`.

## Code map

| File | What it does | Mac counterpart |
| --- | --- | --- |
| `src/engine.rs` | Speech thread: loads Whisper once, resamples, splits at pauses, decodes | `Transcription.swift` |
| `src/segmenter.rs` | Finds pauses to cut sections; the silence check | `PauseSegmenter.swift` |
| `src/gesture.rs` | Hold, tap, double-tap | `DictationGesture.swift` |
| `src/vocabulary.rs` | Spelling hints and `heard -> correct` fixes | `WorkVocabulary.swift` |
| `src/cleanup.rs` | Removes fillers, fixes repeats and corrections | `Cleanup.swift` |
| `src/resample.rs` | Microphone rate to 16 kHz | AVAudioConverter |
| `src/config.rs`, `src/shortcut.rs` | Settings file and shortcut parsing | Settings window |
| `src/win/hook.rs` | Global shortcut through a low-level keyboard hook | `HotKey.swift` |
| `src/win/audio.rs` | Microphone through WASAPI (`cpal`) | `MicrophoneCapture.swift` |
| `src/win/insert.rs` | Clipboard and Ctrl+V into the focused app | `Insertion.swift` |
| `src/win/overlay.rs`, `src/win/tray.rs` | The floating status pill and tray icon | `Indicator.swift` |
| `src/win/app.rs` | Ties it together on the UI thread | `App.swift` |

Everything outside `src/win` is plain Rust with tests. On any OS, `cargo test --lib` runs them and `cargo run --release --bin presswrite-transcribe -- file.wav` transcribes.

## Not ported yet

- Natural Cleanup, the optional local LLM rewrite.
- Mouse-button triggers. The gesture logic supports them, but there's no mouse hook yet.
- Choosing a microphone in Presswrite. It uses the Windows default input device, read again at every press.
- If the clipboard held an image or files, they aren't restored after pasting. Only text is.
