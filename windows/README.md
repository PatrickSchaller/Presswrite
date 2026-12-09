# Presswrite for Windows

Hold a shortcut, talk, and let go. Presswrite types what you said wherever your cursor is. Speech recognition runs on your PC, and nothing is sent anywhere.

By default it uses NVIDIA's [Parakeet](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) model through ONNX Runtime: English only, accurate, and fast on an ordinary laptop CPU (about 0.3 s for a short phrase). [Silero](https://github.com/snakers4/silero-vad) voice detection trims the silence before and after you speak, and ignores takes with no speech. Whisper models through [whisper.cpp](https://github.com/ggml-org/whisper.cpp) are still available, and can use a graphics card through Vulkan.

This is a Rust port of the macOS app in `../Sources`. Gestures, pause-aware sections, vocabulary fixes, and light cleanup all behave like they do on the Mac.

## Install

1. Open the repository's **Releases** page and download **PresswriteSetup-<version>.exe** from the latest Windows release.
2. Run it. If SmartScreen says it protected your PC, choose **More info**, then **Run anyway**: the installer isn't code-signed.
3. Setup installs for your account only, so it doesn't ask for administrator rights. It downloads the speech model (about 660 MB) the first time, and offers to start Presswrite when you sign in.

Presswrite goes in `%LOCALAPPDATA%\Programs\Presswrite`, with a Start menu entry. To update, run a newer installer: it closes Presswrite, replaces it, and keeps the model and your settings. To remove it, use Settings › Apps › Installed apps. Your settings and log in `%APPDATA%\Presswrite` stay.

It needs the Visual C++ runtime, which most PCs already have. If Windows says `VCRUNTIME140.dll` or `MSVCP140.dll` is missing, install it with `winget install Microsoft.VCRedist.2015+.x64`. Whisper models also need `vulkan-1.dll`, which graphics drivers install: on a PC without one, such as a virtual machine, Presswrite says so when loading a Whisper model, and Parakeet works as usual.

### Publishing a release

Push a tag named after the version in `Cargo.toml`, for example `windows-v0.1.0`. The GitHub Actions workflow builds and tests everything, builds the installer with [Inno Setup](https://jrsoftware.org/isinfo.php) from `installer/presswrite.iss`, installs it silently to check it works, and publishes a pre-release with the installer attached.

### Test builds

Every push that changes `windows/` also makes a test build. In the repository's **Actions** tab, open a green **Windows** run and download **presswrite-installer** (the installer) or **presswrite-windows** (the app as a zip) from the bottom of its Summary page. Each is kept for 30 days. For the zip: unblock it (Properties › Unblock) before extracting, run `powershell -ExecutionPolicy Bypass -File .\scripts\get-model.ps1` in the extracted folder, then start `app\presswrite.exe`.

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

The script checks for the tools above and lists anything missing. It then builds with `cargo build --release --features vulkan`. The finished app goes in the `app` folder: `presswrite.exe`, `presswrite-transcribe.exe`, `DirectML.dll` (which ONNX Runtime needs beside them), and `models\` with the speech and voice detection models (SHA-256 checked). The first build compiles whisper.cpp and its shaders and downloads ONNX Runtime, which is linked into the exe, so it takes a few minutes. Later builds take seconds.

`rust-toolchain.toml` pins Rust 1.97, which `rustup` installs on its own. A build dependency of ONNX Runtime fails on newer Rust versions.

The build happens in `C:\pw-build`. whisper.cpp's GPU shader build nests folders so deeply that a build folder inside the repository goes past Windows' 260-character path limit.

`.cargo/config.toml` sets two whisper.cpp build options that `cargo` picks up on its own: compiler optimization, which the Visual Studio build otherwise leaves out (about 30 times slower), and a portable CPU target (AVX2), so a build runs on any x64 PC from the last ten years.

If PowerShell says running scripts is disabled, use `powershell -ExecutionPolicy Bypass -File .\scripts\build.ps1`.

To build by hand, keep the build folder short, then copy the exes next to `models`:

```powershell
$env:CARGO_TARGET_DIR = 'C:\pw-build'
cargo build --release --features vulkan
Copy-Item C:\pw-build\release\presswrite*.exe, C:\pw-build\release\*.dll app\
```

Other builds:

- `.\scripts\build.ps1 -Cpu` builds without GPU support and doesn't need the Vulkan SDK.
- On an NVIDIA card, `cargo build --release --features cuda` with the [CUDA Toolkit](https://developer.nvidia.com/cuda-downloads) installed may be faster than Vulkan. That build hasn't been tried yet.

## Run

Start `app\presswrite.exe`. A tray icon appears, and once the model loads you'll see **Presswrite is ready · hold Ctrl+Shift+Space to talk**.

| Do this | What happens |
| --- | --- |
| Hold **Ctrl+Shift+Space** (or your mouse shortcut), talk, let go | The text goes in at your cursor |
| Tap the shortcut quickly | Nothing. A tap is discarded. |
| Double-tap the shortcut | Hands-free: keeps listening until you tap again |
| Press **Escape** while listening or transcribing | Cancels |

To change the shortcut, choose **Keyboard Shortcut…** from the tray menu, press the keys you want, and click **Save**. To use a modifier on its own, like Left Ctrl, press and release just that key. It still works in other shortcuts: listening starts once you've held it alone for 0.2 s, and pressing another key or clicking while you hold it (Ctrl+C, Ctrl+click) cancels quietly. The Fn key can't be used: on almost every Windows keyboard it never reaches Windows.

The pickers follow your Windows light or dark mode (Settings › Personalization › Colors).

**Mouse Shortcut…** works the same way: click a side button (or the middle button) to dictate with it, alongside the keyboard shortcut. Presswrite swallows that button, so the side button no longer goes Back in your browser. A left or right click needs a modifier, like Ctrl+click. **Turn Off** removes the mouse shortcut. Windows itself knows only two side buttons; mice with more buttons, and mouse software like Logitech Options+, send a key for them instead (often Browser Back or an F-key). The picker records that key, and it works the same way.

A dictation can run for up to 3 minutes. Long dictations are cut at natural pauses, and each section is transcribed in the background while you talk, so text arrives soon after you let go: whatever is left undecoded when you let go is what you wait for. Parakeet cuts at the first pause after 8 seconds (Whisper after 10). Decoded alone, a section would end with a period and the next would start with a capital, even if you only paused mid-sentence, so Parakeet decodes the last 4 seconds before each cut again with the next section and joins the two at a pause where both decodes had context.

While you talk, the overlay shows your words about a second behind you. After each second of new audio, Presswrite decodes the latest five seconds and joins them to the words so far, so an update never costs more than a fraction of a second. When you pause for 0.3 s, it decodes everything since the last cut instead. If you then let go without saying more, that decode is the last section, so the text lands almost at once (the log says `preview reused`).

By default the words show as captions: a fixed-size panel with two large lines, the newest brightest, under the meter. `overlay = "classic"` brings back the smaller panel that grows with your words, and `live_preview = false` keeps just the pill.

The tray icon is cyan when ready, red while listening, amber while transcribing or loading, and grey if the model couldn't load. Windows 11 may tuck a new icon under the **^** arrow next to the clock. Drag it onto the taskbar to keep it in view.

Click it for the settings panel, a Windows 11 style flyout by the clock. It has your shortcuts and microphone, switches for live preview, spoken corrections, screen spelling, learning from fixes, clipboard restore, smart spacing and formatting, and the preview style and insert method. A change is saved to the settings file at once, keeping its comments, and applies without a restart. Links at the bottom open the settings file (for your vocabulary and the rest), your learned spellings and the log. Arrow keys or Tab move between controls, Enter or Space uses one, and Escape or a click elsewhere closes it.

Right-click it for a plain menu:

- **Settings…** opens the panel.
- **Copy Last Dictation**
- **Keyboard Shortcut…** and **Mouse Shortcut…**
- **Microphone** lists your input devices. **Windows Default** follows Settings › System › Sound.
- **Open Settings File…** opens `%APPDATA%\Presswrite\config.toml` in Notepad.
- **Reload Settings** applies your changes without restarting.
- **Open Models Folder**
- **Open Log** shows what Presswrite did and how long each step took. It never records what you said.
- **Quit Presswrite**

The installer can start Presswrite when you sign in. Otherwise, press Win+R, type `shell:startup`, and put a shortcut to `presswrite.exe` in that folder.

The `app` folder holds everything Presswrite needs, so you can move it anywhere. To update, quit Presswrite, then run `.\scripts\build.ps1` again or replace the exes with a newer download.

## Settings

`%APPDATA%\Presswrite\config.toml` is created on first run. Its comments explain each setting:

| Setting | Default | Notes |
| --- | --- | --- |
| `shortcut` | `"Ctrl+Shift+Space"` | Also accepts keys like `"F13"` and `"CapsLock"`, which then only do dictation, or a modifier on its own like `"LeftCtrl"` or `"RightAlt"`, which keeps working in other shortcuts. |
| `mouse_shortcut` | `""` (off) | `"Mouse4"` and `"Mouse5"` are the side buttons, `"MiddleClick"` the wheel. Left and right clicks need a modifier: `"Ctrl+LeftClick"`. Or the key your mouse software sends for a button, like `"BrowserBack"` or `"F13"`. |
| `microphone` | `""` | A microphone's name, as the tray menu lists it. Empty uses the Windows default. If it's unplugged, the default is used. |
| `model` | `"parakeet-tdt-0.6b-v2-int8"` | A name in `models`, or a full path. A folder is a Parakeet model, a `.bin` file a Whisper model. |
| `use_gpu` | `true` | Whisper only. Set `false` to force the CPU. |
| `beam_size` | `5` | Whisper only. `1` is fastest. Higher values can fix a word or two. |
| `vocabulary` | your work terms | `heard -> correct` fixes a recurring mistake. With Whisper, plain terms also help spelling. |
| `live_preview` | `true` | Shows your words in the overlay while you talk, and reuses that work when you let go after a pause |
| `overlay` | `"captions"` | How the preview looks: `"captions"` (two large lines) or `"classic"` (the panel that grows with your words) |
| `insert` | `"paste"` | `"type"` types the text instead of pasting it, and never touches your clipboard. Remote desktops, terminals and dictations over 1,000 characters are still pasted. |
| `restore_clipboard` | `true` | Puts what was on your clipboard back after pasting: text, images, files |
| `smart_spacing` | `true` | Fits each dictation to the text around your cursor (see below) |
| `natural_cleanup` | `true` | Applies spoken corrections like "Thursday, no, I meant Friday" with a small local model (see below) |
| `formatting` | `true` | Lays messages out: a greeting on its own line, a list said after a colon as bullets, "new line" and "new paragraph" (see below) |
| `screen_spelling` | `true` | Spells names and terms the way the window you're dictating into does (see below) |
| `learn_fixes` | `true` | Learns a name you fix by hand right after a dictation, into `learned.txt` (see below) |
| `trailing_space` | `true` | Adds a space so the next dictation doesn't run into this one, where the text after the cursor isn't known |

### Models

| Model | Size | Notes |
| --- | --- | --- |
| `parakeet-tdt-0.6b-v2-int8` | 661 MB | The default. English only. About 0.3 s for a short phrase on a laptop CPU, and more accurate than Whisper large-v3 on the [Open ASR Leaderboard](https://huggingface.co/spaces/hf-audio/open_asr_leaderboard). Takes no spelling hints. |
| `ggml-large-v3-turbo-q8_0.bin` | 874 MB | Whisper's most accurate. Fast with a separate graphics card, several seconds per phrase without one. |
| `ggml-small.en-q8_0.bin` | 264 MB | A smaller Whisper model that runs on any CPU |

To switch, download the model with `.\scripts\get-model.ps1 <name>` (for example `large-v3-turbo-q8_0`), set `model` to its name in Settings, and choose **Reload Settings**. `get-model.ps1` without a name gets Parakeet.

## How text gets in

Presswrite puts the text on the clipboard and sends Ctrl+V to the window that was focused when you pressed the shortcut. Dictated text is kept out of clipboard history (Win+V) and cloud clipboard. Whatever was on the clipboard before (text, an image, copied files, formatted text) comes back once the app has read the text, unless something else changed the clipboard in the meantime. Presswrite saves it while you talk, so a big copy doesn't slow down the paste. Old-style bitmap and metafile formats aren't saved; Windows recreates bitmaps from the image data that is.

The text goes on the clipboard as a promise (Windows calls it delayed rendering): Windows asks Presswrite for it when an app reads it. So Presswrite knows when the paste happened and puts your clipboard back 0.25 s later, even if a busy app takes a few seconds to get to the Ctrl+V. If something else reads the clipboard first, like a clipboard manager, it waits 0.8 s as it used to; if nothing reads it, 5 s.

With `insert = "type"`, the text is typed as keystrokes instead, and your clipboard is never touched. Typing goes through remote desktops and terminals unreliably (letters dropped, or each line run as a command), so those, and dictations over 1,000 characters, are pasted as usual.

With `smart_spacing` on, Presswrite reads a few characters on each side of your cursor while you talk, through UI Automation, the interface screen readers use. Each dictation then gets a space before it when it would run into the previous word, a lowercase first word when you're continuing a sentence ("…and then we ship"), and no period when more of the sentence follows the cursor. Names and "I" keep their capitals. Notepad, Word, browsers and most Electron apps share their text this way; where an app doesn't, the dictation goes in as before. The same check recognizes password boxes in web pages.

Sometimes the text is copied instead of pasted. The overlay tells you which case you hit:

- **Window changed**: you switched to another window while it was transcribing. Clicking elsewhere in the same window is fine; the text goes where your cursor is.
- **Password field · nothing inserted**: Presswrite won't put dictation into a password box.

**Typed** instead of **Inserted** means `insert = "type"` typed the text.

Windows keeps normal apps from seeing keys typed into an app running as administrator. While one is in front, the shortcut goes to that app and Presswrite doesn't hear it. To dictate into admin apps, run Presswrite as administrator too.

## Spoken corrections

With `natural_cleanup` on, Presswrite applies the corrections you make out loud: "next Thursday, no, I meant Friday", "send 18 invoices, sorry, make that 28", "scratch that". It works the way the Mac app does. Only the sentences with a correction cue or a stutter go to OpenWhispr Cleanup 0.8B, a small model that runs on your PC, so most dictations never wait for it. Its edit is kept only if it adds no new words, keeps your words in order and keeps every "not" and "never"; otherwise the text goes in as you said it. The log says `cleaned up` when it changed something.

The model runs in `cleanup\presswrite-cleanup.exe`, built from the Mac app's `Sources/CleanupHelper.cpp` against llama.cpp. It starts loading when you press the shortcut, answers in under a second on a recent laptop, and quits after 90 seconds unused to free its memory (about 1 GB). Turn it off with `natural_cleanup = false` to compare. `presswrite-transcribe --polish "some text"` runs just the cleanup.

## Formatting

With `formatting` on, Presswrite lays a message out the way you'd type it, with plain rules that take no time. The Mac app doesn't do this yet.

- **A greeting** like "Hey, Caden." before two or more sentences goes on its own line as `Hey Caden,`, then a blank line. A sign-off at the end, like "Thanks, Patrick.", goes under the message as `Thanks,` with the name on the next line. "Hey Caden, can you send it?" stays on one line, as in a chat.
- **A list** said after a colon, "check all the things: sessions, GitHub, Jira, email and Teams", becomes a bulleted list, and so does one after "the following" or "as follows", since speech models rarely write the colon there. It needs at least three items of up to four words each, so "Note: we tried, it failed, we rolled back" stays a sentence.
- **"New line" and "new paragraph"** said on their own, between pauses, become a line break and a blank line. "A new line of products" stays as it is.

A list goes on the clipboard as HTML as well as text, so Outlook, Teams, Word and browsers paste a real bulleted list, and plain text editors get `- ` lines. A dictation with a line break is always pasted, even with `insert = "type"`, since a typed line break is Enter, which sends a chat message. A small model was tried for this instead: on a laptop CPU it added 2 to 5 seconds and still missed lists.

## Spelling from your screen, and from your fixes

With `screen_spelling` on, Presswrite reads the window you're dictating into while you talk, through UI Automation, the interface screen readers use. It keeps only distinctive words: ones with inner capitals or digits, like TraceGains, NavAPI or SCS2, and names in the middle of a sentence, like "ask Priya". A word you said that sounds like one of them is written the way the screen has it: "clawed" becomes Claude when Claude is on screen, "Trace Gains" becomes TraceGains, "github" becomes GitHub. Password fields are skipped, nothing read is saved or sent anywhere, and the log says `Spelled a word the way the screen does` when it changed one. The match is by sound, so a common word that sounds like a name on screen, like "cloud" with Claude showing, can be respelled too.

With `learn_fixes` on, Presswrite watches a dictation for 30 seconds after it goes in. If you change one to three words in it to a name or term that sounds like them, like "clawed" to Claude, it adds `clawed -> Claude` to `learned.txt` beside your settings, and the overlay shows `Learned · clawed → Claude`. From then on it's fixed like your `vocabulary` setting. Ordinary fixes, like "their" to "they're", and rewording aren't learned. Delete a line in `learned.txt` to forget it. Both need an app that shares its text with screen readers, as `smart_spacing` does.

## If something's not right

Open the log from the tray menu first. It records each step with timings, which usually points to the cause.

- **"No speech heard" every time**: check Settings › Privacy & security › Microphone, and turn on **Let desktop apps access your microphone**. Then check that **Microphone** in the tray menu is the one you're speaking into.
- **Which engine is it using?** The `Speech model ready` line in the log says Parakeet or Whisper, and whether voice detection is on. Voice detection needs `silero_vad_v4.onnx` in `models`, which the installer includes and `get-model.ps1` downloads.
- **Is Whisper using the GPU?** Parakeet always runs on the CPU. For Whisper, look for `whisper:` lines in the log. A `ggml_vulkan: 0 = <your card>` line and `using Vulkan0 backend` mean yes. `no GPU found` means it's on the CPU, so check that you built with `--features vulkan` and your graphics driver is current.
- **Only integrated graphics found**: `uma: 1` in the `ggml_vulkan` line means the GPU shares system memory, which is much slower than a separate graphics card. On a laptop with both, check that the separate card is enabled (some laptops turn it off in a power-saving or "integrated only" graphics mode). When both are visible, Presswrite uses the separate one. With integrated graphics only, compare it against the CPU (below) and keep the faster one with `use_gpu`.
- **Slow on the first dictation after starting**: the model loads and warms up for a few seconds at start. The log says when it's ready.
- **The model didn't load**: the message says why. After fixing it, choose **Reload Settings**.
- **Presswrite stopped**: a crash goes into the log, with where it happened. Start it again from `presswrite.exe`.

## Test recognition without the app

`presswrite-transcribe` runs the same pipeline on a WAV file and reports timings. Use it to compare models, beam sizes, or GPU against CPU:

```powershell
.\app\presswrite-transcribe.exe sample.wav                # Parakeet, the default
.\app\presswrite-transcribe.exe sample.wav --no-vad       # without voice detection
.\app\presswrite-transcribe.exe sample.wav --model app\models\ggml-large-v3-turbo-q8_0.bin
.\app\presswrite-transcribe.exe sample.wav --model app\models\ggml-large-v3-turbo-q8_0.bin --cpu --beam 1
.\app\presswrite-transcribe.exe sample.wav --model app\models\ggml-large-v3-turbo-q8_0.bin --full-window
.\app\presswrite-transcribe.exe sample.wav --realtime     # feeds audio at speaking pace, like the app
.\app\presswrite-transcribe.exe sample.wav --realtime --pause 1.5   # then 1.5 s of silence before letting go
```

It prints the text, then a line like `11.0 s of audio · 1/1 sections ready on release · 0.42 s from release to text`, ending in `· preview reused` when the live preview had already decoded the last section. Preview text goes to stderr as `preview:` lines; `--no-preview` turns it off.

Whisper always encodes a 30-second window, so a 3-second phrase would cost as much as 30 seconds of audio (Parakeet doesn't have this problem). Like the Mac app, Presswrite encodes only the phrase plus 4 seconds of padding, which is about four times faster for short dictations. A shortened window occasionally makes Whisper say a sentence twice. When that happens, Presswrite decodes that phrase again with the full window.

## Code map

| File | What it does | Mac counterpart |
| --- | --- | --- |
| `src/engine.rs` | Speech thread: loads the model once, resamples, splits at pauses, trims silence with Silero, decodes with Parakeet or Whisper | `Transcription.swift` |
| `src/segmenter.rs` | Finds pauses to cut sections; the loudness check used without Silero | `PauseSegmenter.swift` |
| `src/gesture.rs` | Hold, tap, double-tap | `DictationGesture.swift` |
| `src/vocabulary.rs` | `heard -> correct` fixes, and spelling hints for Whisper | `WorkVocabulary.swift` |
| `src/cleanup.rs` | Removes fillers, fixes repeats and corrections | `Cleanup.swift` |
| `src/natural.rs` | Spoken corrections: picks the sentences, checks the model's edit, and runs the helper | `NaturalCleanup.swift`, `CleanupWorker.swift` |
| `src/spelling.rs` | Picks the names and terms on screen, respells what sounds like them, and decides what a fix teaches | |
| `src/text.rs` | Fits a dictation to the text around the cursor; trims the preview | |
| `src/resample.rs` | Microphone rate to 16 kHz | AVAudioConverter |
| `src/config.rs`, `src/shortcut.rs` | Settings file and shortcut parsing | Settings window |
| `src/win/hook.rs` | Global shortcut through a low-level keyboard hook | `HotKey.swift` |
| `src/win/audio.rs` | Microphone through WASAPI (`cpal`) | `MicrophoneCapture.swift` |
| `src/win/insert.rs` | Clipboard and Ctrl+V (or typing) into the focused app, and putting the clipboard back | `Insertion.swift` |
| `src/win/caret.rs` | Reads the text around the cursor and the words on screen through UI Automation, and watches a dictation for fixes | |
| `src/win/settings.rs` | The settings panel the tray icon opens | Settings window |
| `src/win/overlay.rs`, `src/win/tray.rs` | The floating status pill and tray icon | `Indicator.swift` |
| `src/win/app.rs` | Ties it together on the UI thread | `App.swift` |

Everything outside `src/win` is plain Rust with tests. On any OS, `cargo test --lib` runs them and `cargo run --release --bin presswrite-transcribe -- file.wav` transcribes.

`scripts\e2e-test.ps1` tests the whole app on a Windows desktop. It presses the shortcut with simulated keys, plays a WAV file instead of the microphone (the `PRESSWRITE_TEST_AUDIO` setting), and checks the words land in a text box. It covers hold-to-talk, clipboard restore, a quick tap, Escape, double-tap, the side mouse button with an image on the clipboard, and typing mode leaving the clipboard alone. `-Screenshot preview.png` saves a picture of the screen while the live preview shows. It uses its own settings folder, so quit Presswrite before running it, and keep your hands off the keyboard and mouse:

```powershell
.\scripts\e2e-test.ps1 -Wav sample.wav -Expect 'a phrase you said'
```

The GitHub Actions workflow in `.github/workflows/windows.yml` runs the build, the tests, and this script on a Windows machine whenever something under `windows/` changes. It has no GPU, so speech runs on the CPU there.

## Credits

- [Parakeet TDT 0.6B v2](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) by NVIDIA, licensed [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/), in the ONNX conversion by [istupakov](https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx).
- [Silero VAD](https://github.com/snakers4/silero-vad) v4, MIT license.
- [transcribe-rs](https://github.com/cjpais/transcribe-rs) from the [Handy](https://github.com/cjpais/Handy) dictation app, MIT license, which runs both through [ONNX Runtime](https://onnxruntime.ai).
- [whisper.cpp](https://github.com/ggml-org/whisper.cpp) and OpenAI's Whisper models, MIT license.
- [llama.cpp](https://github.com/ggml-org/llama.cpp), MIT license, and [OpenWhispr Cleanup 0.8B](https://huggingface.co/OpenWhispr/openwhispr-cleanup-0.8b-GGUF), Apache-2.0, a fine-tune of Qwen3.5-0.8B. Their notices are in the `Notices` folder.
