<p align="center">
  <img src="docs/icon.png" width="96" alt="">
</p>

<h1 align="center">Presswrite</h1>

<p align="center">
  <b>Hold a key, talk, let go. Your words appear wherever you're typing.</b><br>
  Private, offline dictation for Windows and Mac.
</p>

<p align="center">
  <a href="https://github.com/PatrickSchaller/Presswrite/releases"><img src="https://img.shields.io/github/v/release/PatrickSchaller/Presswrite?include_prereleases&label=download&color=3bc8f5" alt="Download"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-181b21" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/macOS-14%2B-181b21" alt="macOS 14 and later">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-181b21" alt="MIT license"></a>
</p>

---

Patrick wanted the hold-to-talk dictation of apps like Wispr Flow without sending his voice to the cloud, so he built Presswrite. It listens while you hold a shortcut, turns your speech into text on your own computer, and types it into whatever app you're in: email, Teams, a browser, your code editor.

- **Private.** Speech recognition runs on your computer. No account, no subscription, nothing sent anywhere.
- **Fast.** Text usually lands within a second of letting go.
- **Works everywhere.** If you can type into it, Presswrite can dictate into it.

## Get started

### Windows

1. Download **PresswriteSetup.exe** from [Releases](https://github.com/PatrickSchaller/Presswrite/releases).
2. Run it. It installs just for you (no administrator rights) and downloads the speech model once, about 660 MB.
   > Windows may say it protected your PC, because the installer isn't signed yet. Choose **More info**, then **Run anyway**.
3. Click into any text box, hold **Ctrl+Shift+Space**, say something, and let go.

That's it. Presswrite lives in the notification area next to the clock.

### Mac

The Mac app is built from source for now. With macOS 14 or later and the Xcode Command Line Tools:

```sh
./scripts/build.sh
./scripts/package.sh dist/Presswrite.app
```

Open the disk image, drag Presswrite to Applications, and allow Microphone and Accessibility access when it asks. The default shortcut is **Control–Shift–Space**. See the [Mac guide](docs/mac.md) for details.

## How to use it

| Do this | What happens |
| --- | --- |
| **Hold** the shortcut, talk, let go | Your words are typed where your cursor is |
| **Double-tap** the shortcut | Hands-free: keep talking, then tap once to finish |
| **Tap** it quickly | Nothing. Quick taps are ignored. |
| Press **Escape** | Cancels what you just said |

A few examples:

- **Reply to a message.** Click in the reply box, hold the shortcut and say *"Thanks Dana, Thursday works for me. I'll send the agenda tomorrow."* Let go, and it's typed for you, punctuation included.
- **Think out loud.** For longer notes, double-tap and talk for as long as you like (up to three minutes). Pause whenever you want, then tap to finish.
- **Change your mind.** Halfway through and it's going wrong? Press Escape and nothing is typed.
- **Teach it your words.** If it keeps hearing a name or term wrong, add a fix like `SAS -> SaaS` or `clawed -> Claude`: under `vocabulary` in Settings on Windows, or in **Work Vocabulary…** on the Mac.
- **Let it hear your words** (Windows). List your names and terms under `vocabulary`, then choose **Teach My Words…** in the tray menu or **Teach my words** in Settings. Hold the shortcut and read each sentence aloud; when a term is heard wrong, Presswrite learns the fix. Press Escape to stop.
- **Use your mouse.** On Windows, pick **Mouse Shortcut…** in the tray menu and click a side button. Now that button dictates too.

## Make it yours

Right-click the Presswrite icon next to the clock on Windows, or click it in the menu bar on the Mac:

- **Keyboard Shortcut…** Press the keys you want. A single key works too, like Right Ctrl.
- **Mouse Shortcut…** Click a side or middle button to dictate with it.
- **Microphone** (Windows). Pick which microphone to use.
- **Open Settings…** and **Open Log** (Windows). The log shows how long each dictation took, never what you said.

## How it works

Presswrite records only while you hold the shortcut. [Silero](https://github.com/snakers4/silero-vad) trims the silence, and a speech model turns the rest into text: NVIDIA's [Parakeet](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) on Windows and OpenAI's [Whisper](https://github.com/ggml-org/whisper.cpp) on Mac. Presswrite then pastes the text into the app you were using and puts your clipboard back the way it was.

Long dictations are recognized in pieces while you're still talking, so even a long note shows up moments after you stop. On Windows, your words appear in the overlay as you pause, the text is fitted to what's around your cursor (a space where needed, lowercase when you're continuing a sentence), and your clipboard comes back as soon as the app has read the dictation. You can also have it typed instead, leaving the clipboard alone.

## For developers

- [Windows guide](windows/README.md): building from source, settings, troubleshooting, and how the code fits together. The Windows app is written in Rust.
- [Mac guide](docs/mac.md): building, evaluating models, and version history. The Mac app is written in Swift.

## Credits

Presswrite is Patrick Schaller's project. He built the Mac app, and the Windows version was written with Claude, his AI coding assistant.

It stands on great open work: [Parakeet](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2) by NVIDIA (CC-BY-4.0), [Silero VAD](https://github.com/snakers4/silero-vad), [whisper.cpp](https://github.com/ggml-org/whisper.cpp), [ONNX Runtime](https://onnxruntime.ai), and [transcribe-rs](https://github.com/cjpais/transcribe-rs) from the [Handy](https://github.com/cjpais/Handy) dictation app. Third-party notices are in [Notices](Notices) and the [Windows guide](windows/README.md#credits).

Presswrite is released under the [MIT license](LICENSE).
