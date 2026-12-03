# Presswrite for Mac

Hold **Control–Shift–Space** by default, speak when **Listening** appears, and release to insert English dictation at the cursor. Double-tap the shortcut to keep recording hands-free, then tap once to stop. Press **Escape** to discard a recording or a pending transcript. Presswrite is a macOS menu-bar app. The speech models and the optional transcript cleanup model run on the Mac and come in the app bundle. Dictation requires no account, API key, subscription, or network connection.

## First use

1. Open the versioned `Presswrite-*.dmg` and drag **Presswrite** to **Applications**. Quit any running copy from its menu-bar icon before installing an update.
2. Open **Presswrite** from Applications. Allow Microphone access, then choose **Enable Accessibility for Auto-Insert…** from the menu-bar icon. Enable the copy in Applications in System Settings → Privacy & Security → Accessibility.
3. Click a text field. Hold the shortcut shown in the Presswrite menu, speak when **Listening** appears, then release.

Choose **Keyboard Shortcut…** → **Record Shortcut** from the Presswrite menu to set a key or combination. Choose **Save** to apply it immediately or **Use Default** to restore Control–Shift–Space. Use **About Presswrite…** for the version, GitHub repository, and third-party notices.

Choose **Mouse Shortcut…** → **Record Shortcut**, click a mouse button over the picker, then choose **Save**. A left or right click requires a modifier such as Shift or Option. Middle and side buttons can be used on their own. Presswrite saves the keyboard and mouse bindings independently, and both stay active. Use **Disable Mouse Shortcut** to clear the mouse binding. Mouse shortcuts need Accessibility, and macOS may also ask for Input Monitoring. Each binding supports hold and double-tap. Use either one to stop a hands-free recording. A lone quick tap is discarded before transcription.

Choose **Use Fn / Globe** or **Use Caps Lock** in the keyboard picker, or press and release another modifier to record it on its own. These bindings need Input Monitoring. If prompted, enable Presswrite under **Privacy & Security → Input Monitoring**, reopen it if macOS asks, and select the key again. If Fn opens another macOS feature, set **Press Fn/Globe key to → Do Nothing** in Keyboard settings. For Caps Lock, use **No Action** in Modifier Keys to dedicate it to dictation. [Apple’s Keyboard settings](https://support.apple.com/guide/mac-help/keyboard-settings-kbdm162/mac) · [Apple’s modifier key settings](https://support.apple.com/guide/mac-help/change-the-behavior-of-the-modifier-keys-mchlp1011/mac)

Updates use the same Applications location. If macOS asks again after an ad-hoc rebuild, remove the obsolete Accessibility entry and enable the installed copy. Apple’s distribution path uses a Developer ID signature and notarization. [Apple macOS distribution guide](https://developer.apple.com/macos/distribution/)

The app records up to three minutes per dictation in either mode. Presswrite uses the focused editor’s ordinary Paste command and can send its paste shortcut as a fallback. It shows **Inserted** when it can read the inserted text and caret back from the editor. Otherwise, check the editor before using **⌘V**. When an editor exposes only a window, automatic paste requires the same window to stay focused. Keep the cursor in place through transcription. If Accessibility is off or Presswrite detects a focus change, it copies the transcript and explains why. Secure input pauses automatic insertion. The waveform menu shows elapsed time from stopping to the insertion or copy attempt. Microphone audio is buffered in memory for recognition.

## Speech and cleanup

| Menu setting | What it changes |
| --- | --- |
| Default | Quantized Whisper base.en recognizes English and supplies punctuation. Light cleanup removes hesitation sounds and handles explicit weekday corrections such as “Tuesday. Actually, make that Thursday.” |
| Work Vocabulary… | Edit comma-separated spellings and exact corrections. Write `heard -> correct` for a recurring mistake. The preferred spelling doubles as a Whisper hint. An empty field disables this vocabulary. |
| Natural Speech Cleanup (Local) | On by default. Runs a dedicated offline transcript editor when light cleanup leaves a correction cue or repeated words. It checks edits against the recognized words and falls back to light cleanup when the edit fails those checks or the model times out. |
| Apple Intelligence Cleanup | On supported Macs with Apple Intelligence ready, an optional on-device editing pass handles broader spoken corrections and punctuation. Review edits to names, numbers, and negations. When the model is unavailable or a request fails, light cleanup supplies the output. |

Presswrite uses Whisper Base for live dictation. It preloads the model, reuses it between dictations, and shortens the encoder window for phrases up to 20 seconds. The speech model uses the work vocabulary as its recognition prompt. Insertion may read one character on each side of the selection to add spacing.

Use `--transcribe-raw` on WAV files for the recognition output or `--transcribe-light` for the output before the cleanup model. There are no cloud endpoints in this build.

## Build and evaluate

Run the commands in this guide from this `mac` folder.

The Windows app is in [`windows/`](../windows/README.md). Its README covers building and running it.

Use macOS 14 or newer and current Xcode Command Line Tools. The optional Apple Intelligence integration compiles when the SDK includes Foundation Models and runs on supported macOS 26+ systems. The first build downloads checksum-verified upstream dependencies. Rebuilds reuse the project cache.

```sh
./scripts/build.sh
./scripts/package.sh dist/Presswrite.app
```

To evaluate Base on three synthetic work phrases and silence, run the following on a Mac with the Samantha and Daniel system voices. The script also tests Small when its model file is available from the local voice comparison. The script prints the edited transcript, word-level edit count against an intended output, clip duration and cold process time. It ignores punctuation and capitalization when scoring and includes model load in the timing. For a public human speech sample, pass the path to whisper.cpp’s samples/jfk.wav with `--jfk`.

```sh
python3 scripts/evaluate.py
```

To transcribe your own mono 16 kHz WAV, use the bundled Base model. After the offline voice test has downloaded Small, you can also point the command at that local file.

```sh
dist/Presswrite.app/Contents/MacOS/Presswrite --transcribe recording.wav base
PRESSWRITE_SMALL_MODEL=.build/deps/small.en.bin dist/Presswrite.app/Contents/MacOS/Presswrite --transcribe recording.wav small
```

For a meaningful personal comparison, try the same sentences in Presswrite and Wispr Flow using your usual microphone. Include a colleague’s name, a technical term, a negation, and a change of mind. Count meaning-changing mistakes and time from release to usable text.

### Local voice comparison

After building Presswrite once, run `bash scripts/voice-bench/start.sh` and open [the local recorder](http://127.0.0.1:8765/) in Chrome. Allow microphone access, choose or type the words you plan to say, and use **Record** followed by **Stop and compare**. The recorder feeds the same PCM clip to Base, Small, and the English Parakeet TDT 0.6B v2 model. The results show raw text, word errors, and the per-model time with weights already loaded. A result’s time excludes the other models’ decoding and any clipboard operation. **Save WAV** and **Save results** are optional.

The benchmark listens only on `127.0.0.1`. It downloads model files during setup and performs recognition on the Mac. Use [the local Chrome paste test](http://127.0.0.1:8765/paste-test) to check the macOS app’s insert behavior against an empty rich-text field. [Parakeet model and runtime](https://k2-fsa.github.io/sherpa/onnx/pretrained_models/offline-transducer/nemo-transducer-models.html)

## Version 0.6.2

Work Vocabulary accepts local spelling hints and exact corrections such as `Trayskine’s -> TraceGains`. A correction rewrites only its matched word or phrase. The preferred spelling goes to Whisper as a hint and the wrong spelling stays out of the recognition prompt. The default dictionary includes TraceGains and its two observed variants. Custom saved vocabularies keep their entries.

**Copy Last Raw Transcript** and `--transcribe-raw` show Whisper’s output before dictionary corrections and cleanup.

## Version 0.6.1

When **Natural Speech Cleanup (Local)** is enabled, Presswrite starts the editor while you speak and reuses it across edits and dictations. The editor receives text over anonymous process pipes. It clears its inference context between requests and exits after 90 seconds of inactivity.

Use `--replay` to prewarm the editor and `--replay-cold` to load it when cleanup starts. Both replay the audio at recording speed and report elapsed times after release.

On the 34.83-second replay, the prewarmed editor produced the same output as 0.6 in 3.28 seconds after release, compared with 6.21 seconds in the earlier build. The new helper took 3.90 seconds when launched at cleanup time. Each measurement is one replay on the Intel development Mac. It excludes physical microphone capture and insertion.

## Version 0.6

Presswrite loads the selected speech model when the app starts. For longer recordings it decodes completed sections in the background. Cuts favor sustained pauses after roughly ten seconds. If speech continues without a suitable pause, Presswrite finds a quieter point before the section grows past 18 seconds. The app joins the recognized sections before cleanup. A spoken correction can refer to the previous sentence even when a pause put the two sentences in different audio sections. The local editor operates on that part of the transcript and preserves unrelated sentences.

The `--replay` option feeds a 16 kHz mono WAV through the same transcription queue at recording speed. It reports the number of sections ready on release and the time from release to recognition and final text. Use `--replay-raw` to inspect speech recognition alone.

In a realtime replay of the same 34.83-second synthetic recording used for the earlier engine comparison, two of three sections were ready on release. Recognition finished 0.83 seconds later and cleaned text was ready at 6.21 seconds. The previous full-recording recognition took about 20 seconds and lost the invoice correction. Version 0.6 preserved it, removed the abandoned shipping plan, and retained the later instruction to hold the 18 invoices. These timings come from file replay on Intel and exclude physical microphone capture and the paste operation.

## Version 0.5.1

Light cleanup handles explicit weekday corrections such as “Tuesday. I meant Thursday.” The transcript editor still runs when other repair cues remain. For quicker recognition, uncheck **Use Larger Speech Model** in the waveform menu. To prepare a second build at a separate path, set `PRESSWRITE_APP_OUTPUT` when running `./scripts/build.sh`.

## Version 0.5 comparison

Presswrite keeps the whole recording through key release and decodes it with Whisper. Light cleanup handles obvious fillers and weekday corrections. Remaining restart and repetition cues can invoke the bundled [OpenWhispr cleanup model](https://huggingface.co/OpenWhispr/openwhispr-cleanup-0.8b-GGUF) via llama.cpp. A text editor has no audio evidence for a sound-alike error. Work Vocabulary gives the speech model spelling hints during recognition.

On the Intel development Mac, the packaged app produced the intended wording on six synthetic work clips, counting words and ignoring punctuation. A simple weekday correction took 1.0 second from process launch. Three clips that invoked the cleanup model, including a restart and a changed invoice count, took about 4.4 to 7.3 seconds. In four human-voiced DisfluencySpeech excerpts, the speech recognizer already removed the repeated words and the editor made no further changes. Some conversational fillers were retained. These measurements do not include microphone capture or insertion. [DisfluencySpeech dataset](https://github.com/AMAAI-Lab/DisfluencySpeech)

## Version 0.2 comparison

On the same 5.99-second synthesized coding sentence, the previous faster model took 0.86 s and the previous larger model took 13.03 s. In 0.2 they took 1.04 s and 2.69 s. Both wrote “Wispr Flow,” “agentic coding,” and “Claude Code” correctly. These single-run cold times include loading the model. The app also starts loading during recording, and its menu reports release-to-delivery time during real use.

The larger model's shorter encoder window trades some recognition accuracy for speed. On the earlier technical sentence it rendered “PostgreSQL” as “post-GIR SQL.” Both models still turned “before lunch” into “before launch” in the synthetic budget message.

If both Notes and the Codex composer require a manual paste, check **Enable Accessibility for Auto-Insert…** in the waveform menu. Verify the entry matches the app you launched. To query the app’s permission state without posting events or recording audio, launch a separate copy from the project root:

```sh
open -n -g -W -o "$PWD/.build/insertion-access.txt" -a "$PWD/dist/Presswrite.app" --args --check-insertion-access
cat .build/insertion-access.txt
```

## Original results on the development Mac

The original 0.1 build was run on an Intel Mac using three synthetic work phrases, the upstream human JFK sample, and silence. Each measurement includes a fresh process and model load. Word edits are the number of insertions, deletions, or substitutions needed to reach the intended text after ignoring punctuation and case.

| Clip | Faster model | Larger model |
| --- | --- | --- |
| Work message, 3.2 s | 0.9 s · 1 edit | 18.6 s · 1 edit |
| Weekday correction, 4.1 s | 1.1 s · 0 edits | 24.8 s · 0 edits |
| Technical sentence, 4.8 s | 1.6 s · 5 edits | 25.0 s · 0 edits |
| Human speech, 11.0 s | 2.4 s · 1 edit | 19.8 s · 0 edits |
| Silence, 1.0 s | Empty | Empty |

Both models heard “before lunch” as “before launch.” The larger model preserved “PostgreSQL” and “Priya” in the technical sentence. These are small-sample results for prerecorded audio. Live microphone capture, insertion into your usual work apps, and Apple Intelligence cleanup still need hands-on verification. A direct accuracy comparison with Wispr Flow would require running both products on the same speech.

## Implementation basis

The project-local REA skill guided a read-only inspection of the installed Wispr Flow Info.plist. REA 7.0.0 reported version 1.6.1655 and a microphone usage declaration for transcription. The plist SHA-256 was `6b725abf808330cb50d38f74a10b2cfd3e2f8412e31bf88e0bea6bb7610d1b21`. Wispr’s public documentation describes hold-to-talk insertion, filler cleanup, and spoken corrections. Presswrite’s speech models, shortcut, editing rules and app code are independent implementation choices. [REA skill](https://github.com/morluto/rea/tree/main/.agents/skills/reverse-engineer-anything) · [Wispr dictation](https://docs.wisprflow.ai/articles/6409258247-starting-your-first-dictation) · [Wispr formatting](https://docs.wisprflow.ai/articles/5373093536-how-do-i-use-smart-formatting-and-backtrack)

The speech runtime is whisper.cpp v1.8.3. The model files are Q5_1 English Whisper conversions. Upstream license notices ship in the app. [whisper.cpp release](https://github.com/ggml-org/whisper.cpp/releases/tag/v1.8.3) · [Base model](https://huggingface.co/ggerganov/whisper.cpp/blob/main/ggml-base.en-q5_1.bin) · [Small model](https://huggingface.co/ggerganov/whisper.cpp/blob/main/ggml-small.en-q5_1.bin) · [Apple Foundation Models](https://developer.apple.com/documentation/foundationmodels)
